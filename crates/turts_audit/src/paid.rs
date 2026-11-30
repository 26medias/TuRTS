//! Independent paid-work accounting. This module uses captured definitions and
//! integer arithmetic. It does not call simulation payment or repair helpers.
use crate::ContentText;
use std::collections::BTreeMap;
use turts_mod_api::{ContentId, CostSource, PaymentPolicy};
use turts_sim::economy::production::FundingState;
use turts_sim::economy::{
    events::{CostLine, EventSource},
    views::{CatalogRecipeAudit, ReservationEndpointView},
};
use turts_sim::{AuditState, OperationAudit};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Destination {
    Slot(u8),
    Inventory(u32),
    Output(u32),
}
type AccountKey = (Destination, ContentId);
type Amounts = BTreeMap<AccountKey, u128>;

fn event_key(row: &CostLine) -> AccountKey {
    let endpoint = match row.source {
        EventSource::Slot(id) => Destination::Slot(id),
        EventSource::Inventory(id) => Destination::Inventory(id),
        EventSource::Output(id) => Destination::Output(id),
    };
    (endpoint, row.resource.clone())
}
fn sum(rows: &[CostLine]) -> Result<Amounts, String> {
    let mut sums = Amounts::new();
    for row in rows {
        if row.amount == 0 {
            continue;
        }
        let total = sums.entry(event_key(row)).or_default();
        *total = total
            .checked_add(u128::from(row.amount))
            .ok_or("paid-work aggregate overflow")?;
    }
    Ok(sums)
}
fn recipe<'a>(state: &'a AuditState, id: &ContentId) -> Result<&'a CatalogRecipeAudit, String> {
    state
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.recipes.iter().find(|row| &row.id == id))
        .ok_or_else(|| format!("paid-work recipe {id} absent from catalog"))
}
#[derive(Clone)]
struct Job {
    unit: u32,
    job: u64,
    owner: u8,
    recipe: ContentId,
    done: u64,
    total: u64,
    charged: Vec<CostLine>,
    funding: FundingState,
    source: u32,
    site: bool,
}
fn jobs(state: &AuditState) -> Result<BTreeMap<(u32, u64), Job>, String> {
    let mut output = BTreeMap::new();
    for queue in &state.raw_queues {
        for job in &queue.jobs {
            if state.catalog.as_ref().is_some_and(|catalog| {
                catalog.recipes.iter().any(|recipe| {
                    recipe.id == job.recipe && recipe.payment == PaymentPolicy::ChargeOverTime
                })
            }) && job.funding.is_none()
            {
                return Err("paid-work catalog job omitted its authoritative funding state".into());
            }
            let Some(funding) = &job.funding else {
                continue;
            };
            let owner = state
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == queue.producer)
                .ok_or("paid producer is absent")?
                .owner_slot;
            let charged = job
                .charged
                .iter()
                .map(|row| CostLine {
                    source: match row.endpoint {
                        ReservationEndpointView::Slot(id) => EventSource::Slot(id),
                        ReservationEndpointView::Inventory(id) => EventSource::Inventory(id),
                        ReservationEndpointView::Output(id) => EventSource::Output(id),
                    },
                    resource: row.resource.clone(),
                    amount: row.amount,
                })
                .collect();
            let (done, total) = state
                .economy
                .operating
                .as_ref()
                .and_then(|view| {
                    view.jobs
                        .iter()
                        .find(|row| row.unit == queue.producer && row.job == job.id)
                })
                .map_or((job.elapsed_ticks, job.duration_ticks), |row| {
                    (row.done, row.total)
                });
            if let Some(view) = &state.economy.operating {
                let row = view
                    .jobs
                    .iter()
                    .find(|row| row.unit == queue.producer && row.job == job.id)
                    .ok_or("paid-work exact counter row missing")?;
                if view.rate_q == 0
                    || row.done / view.rate_q != job.elapsed_ticks
                    || job.duration_ticks.checked_mul(view.rate_q) != Some(row.total)
                    || row.funding.as_ref() != Some(funding)
                {
                    return Err(
                        "paid-work exact counters or hold/recovery funding mirrors differ".into(),
                    );
                }
            }
            let public = state
                .economy
                .queues
                .iter()
                .find(|row| row.producer == queue.producer)
                .and_then(|row| row.jobs.iter().find(|row| row.id == job.id))
                .ok_or("paid-work public job is missing")?;
            let public_charged = job
                .charged
                .iter()
                .map(|row| turts_sim::CostView {
                    source: match row.endpoint {
                        ReservationEndpointView::Slot(_) => CostSource::SlotBalance,
                        ReservationEndpointView::Inventory(_)
                        | ReservationEndpointView::Output(_) => CostSource::ProducerInventory,
                    },
                    resource: row.resource.clone(),
                    amount: row.amount,
                })
                .collect::<Vec<_>>();
            if public.charged != public_charged
                || public.elapsed_ticks != job.elapsed_ticks
                || public.duration_ticks != job.duration_ticks
                || public.stage != job.stage
            {
                return Err(
                    "paid-work public job differs from authoritative charged/progress state".into(),
                );
            }
            output.insert(
                (queue.producer, job.id),
                Job {
                    unit: queue.producer,
                    job: job.id,
                    owner,
                    recipe: job.recipe.clone(),
                    done,
                    total,
                    charged,
                    funding: funding.clone(),
                    source: queue.producer,
                    site: false,
                },
            );
        }
    }
    for (&unit, site) in &state.economy.construction.sites {
        if state.catalog.as_ref().is_some_and(|catalog| {
            catalog.recipes.iter().any(|recipe| {
                recipe.id == site.recipe && recipe.payment == PaymentPolicy::ChargeOverTime
            })
        }) && site.funding.is_none()
        {
            return Err("paid site omitted its authoritative funding state".into());
        }
        let Some(funding) = &site.funding else {
            continue;
        };
        let charged = site
            .charged_rows()
            .iter()
            .map(|row| CostLine {
                source: match row.endpoint {
                    ReservationEndpointView::Slot(id) => EventSource::Slot(id),
                    ReservationEndpointView::Inventory(id) => EventSource::Inventory(id),
                    ReservationEndpointView::Output(id) => EventSource::Output(id),
                },
                resource: row.resource.clone(),
                amount: row.amount,
            })
            .collect();
        output.insert(
            (unit, site.job.0),
            Job {
                unit,
                job: site.job.0,
                owner: site.owner_slot,
                recipe: site.recipe.clone(),
                done: site.done,
                total: site.total,
                charged,
                funding: funding.clone(),
                source: site.constructor,
                site: true,
            },
        );
    }
    Ok(output)
}
fn cumulative(state: &AuditState, job: &Job, done: u64) -> Result<Vec<CostLine>, String> {
    if job.total == 0 || done > job.total {
        return Err("paid-work progress is outside its total".into());
    }
    let definition = recipe(state, &job.recipe)?;
    if definition.payment != PaymentPolicy::ChargeOverTime {
        return Err("paid-work funding on another payment policy".into());
    }
    Ok(definition
        .costs
        .iter()
        .filter_map(|cost| {
            let amount =
                (u128::from(cost.amount) * u128::from(done) / u128::from(job.total)) as u64;
            (amount != 0).then(|| CostLine {
                source: match cost.source {
                    CostSource::SlotBalance => EventSource::Slot(job.owner),
                    CostSource::ProducerInventory => EventSource::Inventory(job.source),
                },
                resource: cost.resource.clone(),
                amount,
            })
        })
        .collect())
}
fn accounts(state: &AuditState) -> Amounts {
    let mut output = Amounts::new();
    for row in &state.economy.balances {
        output.insert(
            (Destination::Slot(row.slot), row.resource.clone()),
            u128::from(row.on_hand),
        );
    }
    for inventory in &state.economy.inventories {
        for row in &inventory.items {
            output.insert(
                (Destination::Inventory(inventory.unit), row.resource.clone()),
                u128::from(row.on_hand),
            );
        }
    }
    for inventory in &state.raw_output_inventories {
        for (resource, account) in &inventory.items {
            output.insert(
                (Destination::Output(inventory.unit), resource.clone()),
                u128::from(account.on_hand),
            );
        }
    }
    output
}
fn delta(old: &Amounts, new: &Amounts) -> Result<Amounts, String> {
    let mut changes = Amounts::new();
    for (key, amount) in new {
        let old = old.get(key).copied().unwrap_or(0);
        let change = amount
            .checked_sub(old)
            .ok_or("paid charged amount went backwards")?;
        if change != 0 {
            changes.insert(key.clone(), change);
        }
    }
    for (key, amount) in old {
        if *amount != 0 && !new.contains_key(key) {
            return Err("paid charged row disappeared".into());
        }
    }
    Ok(changes)
}

pub(crate) fn validate_state(state: &AuditState) -> Result<(), String> {
    validate_repair_state(state)?;
    for job in jobs(state)?.values() {
        if sum(&job.charged)? != sum(&cumulative(state, job, job.done)?)? {
            return Err("paid-work charged totals differ from cumulative catalog floors".into());
        }
        let paid = sum(&job.charged)?;
        for (key, amount) in sum(&job.funding.pending_charges)? {
            if amount > paid.get(&key).copied().unwrap_or(0) {
                return Err("paid-work pending buffer exceeds actual charged amount".into());
            }
        }
    }
    Ok(())
}

/// API 0.2.25 (G3): a job may start only when no `BlockStart` rule of its producer forbids it.
/// Independent derivation from the audited state before the start: the live supply of the slot,
/// plus the units that the running jobs of the other producers of the slot will make, plus the
/// output of this job, must not exceed what the slot provides. An output that uses none of the
/// resource is never held.
fn validate_start_allowed(state: &AuditState, producer: u32, job: u64) -> Result<(), String> {
    let (Some(catalog), Some(operating)) = (&state.catalog, &state.raw_operating) else {
        return Ok(());
    };
    let owner_of = |unit: u32| {
        state
            .raw_units
            .iter()
            .find(|raw| raw.unit_id == unit)
            .map(|raw| (raw.owner_slot, raw.unit_type))
    };
    let Some((owner, unit_type)) = owner_of(producer) else {
        return Ok(());
    };
    let Some(entry) = state
        .raw_queues
        .iter()
        .find(|queue| queue.producer == producer)
        .and_then(|queue| queue.jobs.iter().find(|row| row.id == job))
    else {
        return Ok(());
    };
    let definition = state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == unit_type)
        .and_then(|kind| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id.is_text(&kind.content_id))
        });
    let Some(definition) = definition else {
        return Ok(());
    };
    let uses = |recipe: &ContentId, resource: &ContentId| -> u128 {
        catalog
            .recipes
            .iter()
            .find(|row| row.id == *recipe)
            .and_then(|row| catalog.units.iter().find(|unit| unit.id == row.output_unit))
            .map_or(0, |unit| {
                unit.consumes
                    .iter()
                    .filter(|row| ContentId::parse(&row.resource).ok().as_ref() == Some(resource))
                    .map(|row| u128::from(row.amount))
                    .sum()
            })
    };
    for rule in &definition.producer_when_short {
        if rule.effect != turts_mod_api::ShortEffect::BlockStart {
            continue;
        }
        let Ok(resource) = ContentId::parse(&rule.resource) else {
            continue;
        };
        let added = uses(&entry.recipe, &resource);
        let Some(row) = operating
            .live_supply
            .iter()
            .find(|row| row.slot == owner && row.resource == resource)
        else {
            continue;
        };
        if added == 0 {
            continue;
        }
        let pending: u128 = state
            .raw_queues
            .iter()
            .filter(|queue| queue.producer != producer)
            .filter(|queue| owner_of(queue.producer).is_some_and(|(slot, _)| slot == owner))
            .filter_map(|queue| queue.jobs.first())
            .filter(|head| head.stage != turts_sim::economy::production::JobStage::Queued)
            .map(|head| uses(&head.recipe, &resource))
            .sum();
        if u128::from(row.consumed) + pending + added > u128::from(row.provided) {
            return Err(format!(
                "production job {job} of unit {producer} started while its BlockStart rule on {resource} forbids it"
            ));
        }
    }
    Ok(())
}

/// The health of a site that is not paid over time (it has no `funding`; a paid site is a job, see
/// `validate_operation`): a step of its work moves the health by the same ramp (`validate_site_health`).
/// The ramp reads the maximum of the owner from the research table of the operation, like the paid one.
fn validate_unfunded_site_health(operation: &OperationAudit) -> Result<(), String> {
    for (&unit, previous) in &operation.before.economy.construction.sites {
        if previous.funding.is_some() {
            continue;
        }
        let next = match operation.after.economy.construction.sites.get(&unit) {
            Some(next) => next.done,
            None if operation
                .after
                .economy
                .construction
                .completed
                .contains(&unit) =>
            {
                previous.total
            }
            None => continue,
        };
        if next <= previous.done {
            continue;
        }
        let job = Job {
            unit,
            job: previous.job.0,
            owner: previous.owner_slot,
            recipe: previous.recipe.clone(),
            done: previous.done,
            total: previous.total,
            charged: Vec::new(),
            funding: FundingState::default(),
            source: previous.constructor,
            site: true,
        };
        validate_site_health(operation, &job, next)?;
    }
    Ok(())
}

pub(crate) fn validate_operation(operation: &OperationAudit) -> Result<(), String> {
    use turts_sim::EconomyEventKind;
    validate_repair_operation(operation)?;
    crate::repair_rules::validate_action_changes(operation)?;
    validate_unfunded_site_health(operation)?;
    validate_released_claims(operation)?;
    let before = jobs(&operation.before)?;
    let after = jobs(&operation.after)?;
    let mut debits = Amounts::new();
    let mut involved = false;
    for event in &operation.events {
        if let EconomyEventKind::ProductionStarted { producer, job, .. } = &event.kind {
            validate_start_allowed(&operation.before, *producer, *job)?;
        }
        if let EconomyEventKind::ProductionStarted {
            producer,
            job,
            charged,
        } = &event.kind
            && before
                .get(&(*producer, *job))
                .or_else(|| after.get(&(*producer, *job)))
                .is_some()
            && !charged.is_empty()
        {
            return Err("paid-work start charges an upfront amount".into());
        }
        if let EconomyEventKind::ProgressCharged { unit, job, charged } = &event.kind {
            let source = before
                .get(&(*unit, *job))
                .ok_or("paid-work flush has no prior funded job")?;
            let done=after.get(&(*unit,*job)).map_or_else(||if operation.events.iter().any(|event|matches!(event.kind,EconomyEventKind::ProductionCompleted{producer,job:completed,..} if producer==*unit && completed==*job)) || source.site && operation.after.economy.construction.completed.contains(unit) {source.total}else{source.done},|next|next.done);
            let mut expected = sum(&source.funding.pending_charges)?;
            let differences = delta(
                &sum(&cumulative(&operation.before, source, source.done)?)?,
                &sum(&cumulative(&operation.before, source, done)?)?,
            )?;
            for (key, amount) in differences {
                *expected.entry(key).or_default() += amount;
            }
            if expected.is_empty()
                || expected != sum(charged)?
                || after
                    .get(&(*unit, *job))
                    .is_some_and(|next| !next.funding.pending_charges.is_empty())
            {
                return Err("paid-work flush does not consume its exact pending charges".into());
            }
        }
    }
    for (key, previous) in &before {
        let terminal;
        let removed = !after.contains_key(key);
        let next = if let Some(next) = after.get(key) {
            next
        } else {
            let completed=operation.events.iter().any(|event|matches!(event.kind,EconomyEventKind::ProductionCompleted{producer,job,..} if producer==previous.unit && job==previous.job))
                || previous.site && operation.after.economy.construction.completed.contains(&previous.unit);
            let cancelled=operation.events.iter().any(|event|matches!(event.kind,EconomyEventKind::ProductionCancelled{producer,job,..} if producer==previous.unit && job==previous.job));
            let destroyed=operation.events.iter().any(|event|matches!(event.kind,EconomyEventKind::Destroyed{unit,..} if unit==previous.unit));
            if !completed && !cancelled && !destroyed {
                return Err(
                    "paid-work job disappeared without completion/cancel/destruction".into(),
                );
            }
            terminal = Job {
                done: if completed {
                    previous.total
                } else {
                    previous.done
                },
                funding: FundingState {
                    pending_charges: Vec::new(),
                    ..previous.funding.clone()
                },
                ..previous.clone()
            };
            &terminal
        };
        if previous.done == next.done
            && previous.funding == next.funding
            && previous.charged == next.charged
        {
            continue;
        }
        involved = true;
        if previous.total != next.total
            || previous.recipe != next.recipe
            || previous.source != next.source
            || previous.site != next.site
        {
            return Err("paid-work job identity changed".into());
        }
        if next.done > previous.done {
            let step = progress_step(&operation.before, previous)?;
            if next.done - previous.done != step.min(previous.total - previous.done) {
                return Err("paid-work progress differs from immutable capability rate".into());
            }
            if previous.site {
                validate_site_health(operation, previous, next.done)?;
            }
        }
        let differences = delta(
            &sum(&cumulative(&operation.before, previous, previous.done)?)?,
            &sum(&cumulative(&operation.before, previous, next.done)?)?,
        )?;
        for (key, amount) in &differences {
            *debits.entry(key.clone()).or_default() += *amount;
        }
        let mut pending = sum(&previous.funding.pending_charges)?;
        for (key, amount) in &differences {
            *pending.entry(key.clone()).or_default() += *amount;
        }
        let flush = operation
            .events
            .iter()
            .filter_map(|event| {
                if let EconomyEventKind::ProgressCharged { unit, job, charged } = &event.kind {
                    (*unit == previous.unit && *job == previous.job).then_some(charged)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if flush.len() > 1 {
            return Err("paid-work flush is duplicated".into());
        }
        if let Some(flushed) = flush.first() {
            if sum(flushed)? != pending {
                return Err("paid-work flush differs from buffered intermediate debits".into());
            }
            pending.clear();
        }
        if sum(&next.funding.pending_charges)? != pending {
            return Err("paid-work pending buffer does not explain its actual debit".into());
        }
        let mut expected = previous.funding.clone();
        expected.pending_charges = next.funding.pending_charges.clone();
        if next.done > previous.done {
            expected.waiting_for_funds = None;
            if expected.held_since_tick.is_some() {
                expected.recovery_ticks = expected
                    .recovery_ticks
                    .checked_add(1)
                    .ok_or("paid recovery overflow")?;
                if expected.recovery_ticks
                    >= u32::from(
                        operation
                            .before
                            .tick_hz
                            .ok_or("paid work has no tick rate")?,
                    )
                {
                    expected.recovery_ticks = 0;
                    expected.held_since_tick = None;
                }
            }
        } else if let Some(resource) = &next.funding.waiting_for_funds {
            let step = progress_step(&operation.before, previous)?;
            let proposed = previous
                .done
                .checked_add(step.min(previous.total - previous.done))
                .ok_or("paid wait progress overflows")?;
            let mut missing = None;
            let original = sum(&cumulative(&operation.before, previous, previous.done)?)?;
            let proposed = sum(&cumulative(&operation.before, previous, proposed)?)?;
            let available = accounts(&operation.before);
            for cost in &recipe(&operation.before, &previous.recipe)?.costs {
                let endpoint = match cost.source {
                    CostSource::SlotBalance => Destination::Slot(previous.owner),
                    CostSource::ProducerInventory => Destination::Inventory(previous.source),
                };
                let key = (endpoint, cost.resource.clone());
                let on_hand = available.get(&key).ok_or(
                    "paid funding wait names absent endpoint rather than typed diagnostic",
                )?;
                let due = proposed.get(&key).copied().unwrap_or(0)
                    - original.get(&key).copied().unwrap_or(0);
                if on_hand
                    .checked_sub(reserved(&operation.before, &key))
                    .ok_or("paid reserved balance exceeds on hand")?
                    < due
                {
                    missing = Some(cost.resource.clone());
                    break;
                }
            }
            if missing.as_ref() != Some(resource) {
                return Err(
                    "paid funding wait differs from first unaffordable authored resource".into(),
                );
            }
            expected.waiting_for_funds = Some(resource.clone());
            expected
                .held_since_tick
                .get_or_insert(operation.before.economy.tick);
            expected.recovery_ticks = 0;
        }
        if !removed && expected != next.funding {
            return Err(
                "paid-work hold/recovery state differs from advancing or waiting tick".into(),
            );
        }
    }
    let refund_credits = validate_refunds(operation)?;
    involved |= operation.events.iter().any(|event| {
        matches!(
            event.kind,
            EconomyEventKind::DestructionRefunded { .. }
                | EconomyEventKind::ProductionCancelled { .. }
        )
    });
    if involved {
        let old = accounts(&operation.before);
        let actual = accounts(&operation.after);
        let mut expected = old;
        for (key, amount) in debits {
            let balance = expected.entry(key).or_default();
            *balance = balance
                .checked_sub(amount)
                .ok_or("paid-work debit exceeds account")?;
        }
        for (key, amount) in refund_credits {
            *expected.entry(key).or_default() += amount;
        }
        // Removing an inventory destroys its contents; this is separately
        // represented by Destroyed, rather than an unexplained debit.
        expected.retain(|(destination, _), _| match destination {
            Destination::Slot(_) => true,
            Destination::Inventory(unit) | Destination::Output(unit) => operation
                .after
                .raw_units
                .iter()
                .any(|row| row.unit_id == *unit),
        });
        expected.retain(|_, value| *value != 0);
        let actual = actual
            .into_iter()
            .filter(|(_, value)| *value != 0)
            .collect::<Amounts>();
        if expected != actual {
            return Err("paid-work ledger differs from cumulative progress debit".into());
        }
    }
    Ok(())
}

/// The repair rate of a source in thousandths of a health point each second (API 0.2.31: the rate of
/// the owner of the source after research).
fn repair_rate_milli(
    tables: &crate::stats::Tables,
    state: &AuditState,
    source: u32,
    whole: u64,
) -> u64 {
    let base = whole.saturating_mul(1000);
    crate::stats::unit_info(state, source).map_or(base, |(owner, content, _)| {
        tables.u64(
            owner,
            turts_mod_api::StatKind::RepairRate,
            content,
            None,
            None,
            base,
        )
    })
}
fn unit_definition(
    state: &AuditState,
    unit: u32,
) -> Result<&turts_sim::economy::views::CatalogUnitAudit, String> {
    let raw = state
        .raw_units
        .iter()
        .find(|row| row.unit_id == unit)
        .ok_or("repair unit is missing")?;
    let kind = state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == raw.unit_type)
        .ok_or("repair unit type missing")?;
    state
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|row| row.id.is_text(&kind.content_id))
        })
        .ok_or_else(|| "repair unit definition missing".into())
}
fn validate_repair_state(state: &AuditState) -> Result<(), String> {
    for row in &state.unit_orders {
        if row.orders.repair_stopped && !has_repairer(state, row.unit_id) {
            return Err("repair Stop latch belongs to a unit without repair capability".into());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in &state.raw_repairs {
        if !seen.insert(row.repairer) {
            return Err("repair audit repeats a source".into());
        }
        let definition = unit_definition(state, row.repairer)?
            .repairer
            .as_ref()
            .ok_or("repair state belongs to a unit without capability")?;
        let mut resources = std::collections::BTreeSet::new();
        for remainder in &row.remainders {
            let cost = definition
                .cost
                .iter()
                .find(|cost| cost.resource == remainder.resource.to_string())
                .ok_or("repair remainder has no authored cost")?;
            if !resources.insert(remainder.resource.clone())
                || cost.per_health == 0
                || remainder.remainder >= cost.per_health
            {
                return Err("repair remainder is duplicated or outside denominator".into());
            }
        }
        if let Some(action) = &row.action {
            if action.automatic
                && state
                    .unit_orders
                    .iter()
                    .any(|orders| orders.unit_id == row.repairer && orders.orders.repair_stopped)
            {
                return Err("automatic repair continued through Stop".into());
            }
            if !state
                .raw_units
                .iter()
                .any(|unit| unit.unit_id == action.target)
                || state
                    .economy
                    .construction
                    .sites
                    .contains_key(&action.target)
            {
                return Err("repair action names missing or unfinished target".into());
            }
            if let turts_sim::economy::repair::RepairStatus::WaitingForFunds(resource) =
                &action.state
                && !definition
                    .cost
                    .iter()
                    .any(|cost| cost.resource == resource.to_string())
            {
                return Err("repair funding resource is not an authored balance cost".into());
            }
        }
    }
    Ok(())
}

fn validate_repair_operation(operation: &OperationAudit) -> Result<(), String> {
    use turts_sim::economy::repair::{RepairRemainder, RepairStatus};
    let mut repair_debits = Amounts::new();
    let mut healings = BTreeMap::<u32, u64>::new();
    let mut advanced = false;
    for previous in &operation.before.raw_repairs {
        if !previous.remainders.is_empty()
            && operation
                .after
                .raw_units
                .iter()
                .any(|unit| unit.unit_id == previous.repairer)
            && !operation
                .after
                .raw_repairs
                .iter()
                .any(|row| row.repairer == previous.repairer)
        {
            return Err("repair fractional debt disappeared from a surviving source".into());
        }
    }
    for next in &operation.after.raw_repairs {
        let previous = operation
            .before
            .raw_repairs
            .iter()
            .find(|row| row.repairer == next.repairer);
        let old_remainders = previous
            .map(|row| row.remainders.as_slice())
            .unwrap_or_default();
        let old_action = previous.and_then(|row| row.action.as_ref());
        let new_action = next.action.as_ref();
        let advancement = match (old_action, new_action) {
            (Some(old), Some(new))
                if old.target == new.target
                    && old.automatic == new.automatic
                    && new.elapsed != old.elapsed =>
            {
                Some((old, new))
            }
            _ => None,
        };
        let Some((old, action)) = advancement else {
            if previous != Some(next)
                && let Some(action) = new_action
                && let RepairStatus::WaitingForFunds(resource) = &action.state
            {
                validate_repair_wait(
                    &operation.before,
                    next.repairer,
                    action,
                    old_remainders,
                    resource,
                )?;
            }
            if old_remainders != next.remainders.as_slice() {
                return Err("repair Stop, retarget or wait reset fractional cost debt".into());
            }
            continue;
        };
        advanced = true;
        if old.elapsed.checked_add(1) != Some(action.elapsed)
            || action.state != RepairStatus::Working
            || next.hold.is_some()
        {
            return Err("repair clock advances by other than one eligible working tick".into());
        }
        let definition = unit_definition(&operation.before, next.repairer)?
            .repairer
            .as_ref()
            .ok_or("repair advancement has no capability")?;
        let target = unit_definition(&operation.before, action.target)?;
        let max = target
            .health_max
            .ok_or("repair target has no captured health maximum")?;
        // API 0.2.31: research changes the maximum of the owner of the target and the rate of the source.
        let tables = crate::stats::Tables::of(&operation.before);
        let max = crate::stats::max_health(&tables, &operation.before, action.target, max);
        let rate_milli = repair_rate_milli(
            &tables,
            &operation.before,
            next.repairer,
            definition.rate_per_second,
        );
        let health = operation
            .before
            .raw_healths
            .iter()
            .find(|row| row.unit == action.target)
            .ok_or("repair target has no health")?
            .current;
        if health == 0 || health >= max {
            return Err("repair advances on dead or full target".into());
        }
        let source = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == next.repairer)
            .ok_or("repair source is absent")?;
        let target_unit = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == action.target)
            .ok_or("repair target is absent")?;
        let same = source.owner_slot == target_unit.owner_slot;
        let allowed = match definition.targets.slots {
            turts_mod_api::SlotRelation::Same | turts_mod_api::SlotRelation::Ally => same,
            turts_mod_api::SlotRelation::Other | turts_mod_api::SlotRelation::Enemy => !same,
            turts_mod_api::SlotRelation::Any => true,
        };
        if !allowed
            || !definition.classes.is_empty()
                && !target
                    .armour
                    .as_ref()
                    .is_some_and(|armour| definition.classes.contains(&armour.class))
        {
            return Err("repair heals a target outside its authored filters".into());
        }
        let origin = bevy::math::Vec2::new(source.pos.x, source.pos.y);
        let point = bevy::math::Vec2::new(target_unit.pos.x, target_unit.pos.y);
        let reach = unit_definition(&operation.before, next.repairer)?.radius
            + target.radius
            + definition.reach;
        if origin.distance_squared(point) > reach * reach {
            return Err("repair heals outside footprint reach".into());
        }
        let hz = u128::from(
            operation
                .before
                .tick_hz
                .filter(|hz| *hz != 0)
                .ok_or("repair has no tick rate")?,
        );
        let healed = (u128::from(rate_milli) * u128::from(action.elapsed) / (hz * 1000))
            - (u128::from(rate_milli) * u128::from(old.elapsed) / (hz * 1000));
        let applied = u64::try_from(healed.min(u128::from(max - health)))
            .map_err(|_| "repair heal overflow")?;
        *healings.entry(action.target).or_default() += applied;
        let owner = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == next.repairer)
            .ok_or("repair source missing")?
            .owner_slot;
        let mut remainders = old_remainders
            .iter()
            .map(|row| (row.resource.clone(), row.remainder))
            .collect::<BTreeMap<_, _>>();
        for cost in &definition.cost {
            let resource =
                ContentId::parse(&cost.resource).map_err(|_| "repair cost reference invalid")?;
            if cost.per_health == 0 {
                return Err("repair cost denominator is zero".into());
            }
            let numerator = u128::from(applied) * u128::from(cost.amount)
                + u128::from(remainders.get(&resource).copied().unwrap_or(0));
            let debit = numerator / u128::from(cost.per_health);
            remainders.insert(
                resource.clone(),
                (numerator % u128::from(cost.per_health)) as u64,
            );
            *repair_debits
                .entry((Destination::Slot(owner), resource))
                .or_default() += debit;
        }
        let expected = remainders
            .into_iter()
            .map(|(resource, remainder)| RepairRemainder {
                resource,
                remainder,
            })
            .collect::<Vec<_>>();
        if next.remainders != expected {
            return Err("repair remainder differs from applied healing cost fraction".into());
        }
    }
    if !advanced
        && operation.before.raw_repairs != operation.after.raw_repairs
        && operation.events.is_empty()
        && (accounts(&operation.before) != accounts(&operation.after)
            || operation.before.raw_healths != operation.after.raw_healths)
    {
        return Err("repair approach, wait, Stop, or retarget changed health or money without an eligible heal tick".into());
    }
    if advanced {
        let mut expected = accounts(&operation.before);
        for (key, amount) in repair_debits {
            let account = expected.entry(key).or_default();
            *account = account
                .checked_sub(amount)
                .ok_or("repair debit exceeds balance")?;
        }
        expected.retain(|_, amount| *amount != 0);
        let mut actual = accounts(&operation.after);
        actual.retain(|_, amount| *amount != 0);
        if expected != actual {
            return Err("repair ledger differs from cost of applied healing".into());
        }
        let mut expected = operation.before.raw_healths.clone();
        for (unit, applied) in healings {
            let health = expected
                .iter_mut()
                .find(|row| row.unit == unit)
                .ok_or("repair target health missing")?;
            health.current = health
                .current
                .checked_add(applied)
                .ok_or("repair health overflow")?;
        }
        if expected != operation.after.raw_healths {
            return Err("repair health differs from capped fractional healing".into());
        }
    }
    Ok(())
}

fn refund_rows(
    state: &AuditState,
    unit: u32,
    job_filter: Option<u64>,
    destroyed: bool,
) -> Result<Vec<CostLine>, String> {
    let mut result = Vec::new();
    let catalog = state.catalog.as_ref().ok_or("refund has no catalog")?;
    for queue in state
        .raw_queues
        .iter()
        .filter(|queue| queue.producer == unit)
    {
        for job in queue
            .jobs
            .iter()
            .filter(|job| job_filter.is_none_or(|id| id == job.id))
        {
            let (refunds, payment) = if let Some(recipe) = catalog
                .recipes
                .iter()
                .find(|recipe| recipe.id == job.recipe)
            {
                (recipe.refunds, recipe.payment)
            } else if let Some(technology) = catalog
                .technologies
                .iter()
                .find(|tech| tech.id == job.recipe)
            {
                (technology.refunds, technology.payment)
            } else if let Some(recipe) = catalog
                .item_recipes
                .iter()
                .find(|recipe| recipe.id == job.recipe)
            {
                (
                    turts_mod_api::CancelRefunds {
                        queued: turts_mod_api::RefundRatio::ZERO,
                        running: recipe.refunds.running,
                        output_blocked: recipe.refunds.output_blocked,
                        destroyed: turts_mod_api::RefundRatio::ZERO,
                    },
                    PaymentPolicy::ChargeOnQueue,
                )
            } else {
                return Err("refund job definition missing".into());
            };
            let ratio = if destroyed {
                refunds.destroyed
            } else {
                match job.stage {
                    turts_sim::economy::production::JobStage::Queued => refunds.queued,
                    turts_sim::economy::production::JobStage::Running => refunds.running,
                    turts_sim::economy::production::JobStage::OutputBlocked => {
                        refunds.output_blocked
                    }
                }
            };
            if job.stage == turts_sim::economy::production::JobStage::Queued
                && payment != PaymentPolicy::ChargeOnQueue
            {
                continue;
            }
            if ratio.denominator == 0 {
                return Err("refund ratio denominator is zero".into());
            }
            for charged in &job.charged {
                result.push(CostLine {
                    source: match charged.endpoint {
                        ReservationEndpointView::Slot(id) => EventSource::Slot(id),
                        ReservationEndpointView::Inventory(id) => EventSource::Inventory(id),
                        ReservationEndpointView::Output(id) => EventSource::Output(id),
                    },
                    resource: charged.resource.clone(),
                    amount: (u128::from(charged.amount) * u128::from(ratio.numerator)
                        / u128::from(ratio.denominator)) as u64,
                });
            }
        }
    }
    if let Some(site) = state.economy.construction.sites.get(&unit)
        && job_filter.is_none_or(|id| id == site.job.0)
    {
        let definition = recipe(state, &site.recipe)?;
        let ratio = if destroyed {
            definition.refunds.destroyed
        } else {
            definition.refunds.running
        };
        if ratio.denominator == 0 {
            return Err("site refund ratio denominator is zero".into());
        }
        for charged in site.charged_rows() {
            result.push(CostLine {
                source: match charged.endpoint {
                    ReservationEndpointView::Slot(id) => EventSource::Slot(id),
                    ReservationEndpointView::Inventory(id) => EventSource::Inventory(id),
                    ReservationEndpointView::Output(id) => EventSource::Output(id),
                },
                resource: charged.resource,
                amount: (u128::from(charged.amount) * u128::from(ratio.numerator)
                    / u128::from(ratio.denominator)) as u64,
            });
        }
    }
    Ok(result)
}
fn validate_refunds(operation: &OperationAudit) -> Result<Amounts, String> {
    use turts_sim::EconomyEventKind;
    let mut refund_totals = Amounts::new();
    for event in &operation.events {
        if let EconomyEventKind::Destroyed { unit, cause, .. } = &event.kind
            && !matches!(
                cause,
                turts_sim::economy::events::RemoveCause::CancelledConstruction
            )
        {
            let desired = refund_rows(&operation.before, *unit, None, true)?;
            if desired.iter().any(|row|row.amount!=0) && operation.events.iter().filter(|event|matches!(event.kind,EconomyEventKind::DestructionRefunded{unit:source,..} if source==*unit)).count()!=1 {return Err("destruction omitted or duplicated mandatory refund accounting".into())}
        }
    }
    for event in &operation.events {
        match &event.kind {
            EconomyEventKind::ProductionCancelled {
                producer,
                job,
                refunded,
                ..
            } => {
                let expected = refund_rows(&operation.before, *producer, Some(*job), false)?;
                if sum(&expected)? != sum(refunded)? {
                    return Err("manual refund differs from actual paid stage ratio".into());
                }
                for (key, amount) in sum(&expected)? {
                    *refund_totals.entry(key).or_default() += amount;
                }
            }
            EconomyEventKind::DestructionRefunded {
                unit,
                desired,
                credited,
                discarded,
            } => {
                if desired
                    .iter()
                    .chain(credited)
                    .chain(discarded)
                    .any(|row| row.amount == 0)
                {
                    return Err("destruction refund includes a forbidden zero row".into());
                }
                let expected = refund_rows(&operation.before, *unit, None, true)?;
                if sum(&expected)? != sum(desired)? {
                    return Err(
                        "destruction desired refunds differ from per-cost actual-paid floors"
                            .into(),
                    );
                }
                let desired = sum(&expected)?;
                let old = accounts(&operation.before);
                let mut expected_credits = Amounts::new();
                let mut destination_batches = BTreeMap::<Destination, Amounts>::new();
                for (key, amount) in &desired {
                    destination_batches
                        .entry(key.0.clone())
                        .or_default()
                        .insert(key.clone(), *amount);
                }
                for (destination, batch) in destination_batches {
                    match destination {
                        Destination::Slot(slot) => {
                            for (key, amount) in batch {
                                if operation
                                    .before
                                    .economy
                                    .balances
                                    .iter()
                                    .any(|row| row.slot == slot && row.resource == key.1)
                                {
                                    expected_credits.insert(
                                        key.clone(),
                                        amount.min(
                                            u128::from(u64::MAX)
                                                - old.get(&key).copied().unwrap_or(0),
                                        ),
                                    );
                                }
                            }
                        }
                        Destination::Inventory(unit) => {
                            if let Some(inventory) = operation
                                .before
                                .economy
                                .inventories
                                .iter()
                                .find(|row| row.unit == unit)
                                && operation
                                    .after
                                    .raw_units
                                    .iter()
                                    .any(|row| row.unit_id == unit)
                                && operation
                                    .after
                                    .economy
                                    .inventories
                                    .iter()
                                    .any(|row| row.unit == unit)
                            {
                                let contents = inventory
                                    .items
                                    .iter()
                                    .map(|row| u128::from(row.on_hand))
                                    .sum::<u128>();
                                if contents + batch.values().sum::<u128>()
                                    <= u128::from(inventory.capacity)
                                {
                                    expected_credits.extend(batch);
                                }
                            }
                        }
                        Destination::Output(_) => {
                            return Err("refund uses unsupported output destination".into());
                        }
                    }
                }
                let mut expected_discard = Amounts::new();
                for (key, amount) in desired {
                    expected_discard.insert(
                        key.clone(),
                        amount - expected_credits.get(&key).copied().unwrap_or(0),
                    );
                }
                let positive = |mut rows: Amounts| {
                    rows.retain(|_, amount| *amount != 0);
                    rows
                };
                if positive(expected_credits.clone()) != positive(sum(credited)?)
                    || positive(expected_discard) != positive(sum(discarded)?)
                {
                    return Err("destruction refund credited/discarded split differs from destination headroom".into());
                }
                for (key, amount) in expected_credits {
                    *refund_totals.entry(key).or_default() += amount;
                }
            }
            _ => {}
        }
    }
    Ok(refund_totals)
}

fn progress_step(state: &AuditState, job: &Job) -> Result<u64, String> {
    let q = state
        .raw_operating
        .as_ref()
        .map_or(1, |operating| operating.rate_q);
    let mut rate = (1_u64, 1_u64);
    let rules = if job.site {
        state
            .economy
            .construction
            .sites
            .get(&job.unit)
            .ok_or("paid site is missing")?
            .constructor_when_short
            .as_slice()
    } else {
        unit_definition(state, job.unit)?
            .producer_when_short
            .as_slice()
    };
    if state.disabled.contains(&job.source) {
        return Ok(0);
    }
    for rule in rules {
        let short = state.raw_operating.as_ref().is_some_and(|operating| {
            operating.effects.iter().any(|row| {
                row.slot == job.owner
                    && row.resource.is_text(&rule.resource)
                    && row.consumed > row.provided
            })
        });
        if short && let turts_mod_api::ShortEffect::Rate(ratio) = rule.effect {
            let candidate = (u64::from(ratio.numerator), u64::from(ratio.denominator));
            if u128::from(candidate.0) * u128::from(rate.1)
                < u128::from(rate.0) * u128::from(candidate.1)
            {
                rate = candidate;
            }
        }
    }
    if rate.1 == 0 || !q.is_multiple_of(rate.1) {
        return Err("paid work has invalid exact rate scale".into());
    }
    (q / rate.1)
        .checked_mul(rate.0)
        .ok_or_else(|| "paid rate step overflows".into())
}
fn validate_site_health(operation: &OperationAudit, job: &Job, next: u64) -> Result<(), String> {
    let recipe = recipe(&operation.before, &job.recipe)?;
    let output = operation
        .before
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id == recipe.output_unit)
        })
        .ok_or("paid site output definition missing")?;
    if let (Some(max), Some(placement)) = (output.health_max, output.placement) {
        // API 0.2.31: a site ramps up to the maximum that research gives to its owner.
        let max = crate::stats::Tables::of(&operation.before).u64(
            job.owner,
            turts_mod_api::StatKind::MaxHealth,
            &output.id.to_string(),
            None,
            None,
            max,
        );
        let ratio = placement.site_health;
        if ratio.denominator == 0 {
            return Err("paid site initial health denominator is zero".into());
        }
        let denominator = u128::from(ratio.denominator) * u128::from(job.total);
        let numerator = u128::from(ratio.numerator.min(ratio.denominator));
        let target = |done: u64| {
            let part = numerator * u128::from(job.total)
                + (u128::from(ratio.denominator) - numerator) * u128::from(done);
            wide_fraction(max, part, denominator)
        };
        let gain = target(next)?
            .checked_sub(target(job.done)?)
            .ok_or("paid site health target went backwards")?;
        let old = operation
            .before
            .raw_healths
            .iter()
            .find(|health| health.unit == job.unit)
            .ok_or("paid site health missing")?
            .current;
        let expected = old
            .checked_add(gain)
            .ok_or("paid site health gain overflow")?
            .min(max);
        let actual = operation
            .after
            .raw_healths
            .iter()
            .find(|health| health.unit == job.unit)
            .ok_or("paid site lost its health")?
            .current;
        if expected != actual {
            return Err("paid site health differs from scaled progress gain".into());
        }
    }
    Ok(())
}

// Exact floor(amount * numerator / denominator) without a 192-bit product.
fn wide_fraction(amount: u64, numerator: u128, denominator: u128) -> Result<u64, String> {
    if denominator == 0 {
        return Err("wide fraction has zero denominator".into());
    }
    let mut quotient = 0_u128;
    let mut remainder = 0_u128;
    for bit in (0..64).rev() {
        quotient = quotient.checked_mul(2).ok_or("wide quotient overflows")?;
        remainder = remainder.checked_mul(2).ok_or("wide remainder overflows")?;
        if (amount >> bit) & 1 != 0 {
            remainder = remainder
                .checked_add(numerator)
                .ok_or("wide numerator overflows")?;
        }
        quotient = quotient
            .checked_add(remainder / denominator)
            .ok_or("wide quotient overflows")?;
        remainder %= denominator;
    }
    u64::try_from(quotient).map_err(|_| "wide fraction result overflows".into())
}

fn reserved(state: &AuditState, key: &AccountKey) -> u128 {
    match key.0 {
        Destination::Slot(slot) => state
            .economy
            .balances
            .iter()
            .find(|row| row.slot == slot && row.resource == key.1)
            .map_or(0, |row| u128::from(row.reserved)),
        Destination::Inventory(unit) => state
            .economy
            .inventories
            .iter()
            .find(|row| row.unit == unit)
            .and_then(|row| row.items.iter().find(|row| row.resource == key.1))
            .map_or(0, |row| u128::from(row.reserved)),
        Destination::Output(unit) => state
            .raw_output_inventories
            .iter()
            .find(|row| row.unit == unit)
            .and_then(|row| row.items.iter().find(|(id, _)| *id == key.1))
            .map_or(0, |(_, row)| u128::from(row.reserved)),
    }
}

fn reserved_accounts(state: &AuditState) -> Amounts {
    let mut amounts = Amounts::new();
    for row in &state.economy.balances {
        amounts.insert(
            (Destination::Slot(row.slot), row.resource.clone()),
            u128::from(row.reserved),
        );
    }
    for inventory in &state.economy.inventories {
        for row in &inventory.items {
            amounts.insert(
                (Destination::Inventory(inventory.unit), row.resource.clone()),
                u128::from(row.reserved),
            );
        }
    }
    for inventory in &state.raw_output_inventories {
        for (resource, account) in &inventory.items {
            amounts.insert(
                (Destination::Output(inventory.unit), resource.clone()),
                u128::from(account.reserved),
            );
        }
    }
    amounts
}
fn validate_released_claims(operation: &OperationAudit) -> Result<(), String> {
    let mut expected = reserved_accounts(&operation.before);
    let mut claims = operation.before.ledger_claims.clone();
    let mut changed = false;
    for queue in &operation.before.raw_queues {
        for job in &queue.jobs {
            let present = operation.after.raw_queues.iter().any(|next| {
                next.producer == queue.producer && next.jobs.iter().any(|next| next.id == job.id)
            });
            if present {
                continue;
            }
            let Some(reservation) = &job.reservation else {
                continue;
            };
            changed = true;
            for row in &reservation.lines {
                let destination = match row.endpoint {
                    ReservationEndpointView::Slot(id) => Destination::Slot(id),
                    ReservationEndpointView::Inventory(id) => Destination::Inventory(id),
                    ReservationEndpointView::Output(id) => Destination::Output(id),
                };
                let amount = expected
                    .get_mut(&(destination, row.resource.clone()))
                    .ok_or("refund reservation account missing")?;
                *amount = amount
                    .checked_sub(u128::from(row.amount))
                    .ok_or("refund reservation releases twice")?;
            }
            for claim in &mut claims {
                if matches!(claim,turts_sim::ReservationClaimView::Active{map_job_id,..} if *map_job_id==job.id)
                {
                    *claim = turts_sim::ReservationClaimView::Closed { map_job_id: job.id };
                }
            }
        }
    }
    if changed {
        expected.retain(|(destination, _), _| match destination {
            Destination::Slot(_) => true,
            Destination::Inventory(unit) | Destination::Output(unit) => operation
                .after
                .raw_units
                .iter()
                .any(|row| row.unit_id == *unit),
        });
        expected.retain(|_, amount| *amount != 0);
        let mut actual = reserved_accounts(&operation.after);
        actual.retain(|_, amount| *amount != 0);
        if expected != actual || claims != operation.after.ledger_claims {
            return Err(
                "refund removal did not release exactly its original reservation claims".into(),
            );
        }
    }
    Ok(())
}

pub(crate) fn has_repairer(state: &AuditState, unit: u32) -> bool {
    unit_definition(state, unit).is_ok_and(|definition| definition.repairer.is_some())
}

fn validate_repair_wait(
    state: &AuditState,
    source: u32,
    action: &turts_sim::economy::repair::RepairAction,
    remainders: &[turts_sim::economy::repair::RepairRemainder],
    resource: &ContentId,
) -> Result<(), String> {
    let definition = unit_definition(state, source)?
        .repairer
        .as_ref()
        .ok_or("repair funding wait has no capability")?;
    let maximum = unit_definition(state, action.target)?
        .health_max
        .ok_or("repair funding wait has no health maximum")?;
    // API 0.2.31: research changes the maximum of the owner of the target and the rate of the source.
    let tables = crate::stats::Tables::of(state);
    let maximum = crate::stats::max_health(&tables, state, action.target, maximum);
    let rate_milli = repair_rate_milli(&tables, state, source, definition.rate_per_second);
    let health = state
        .raw_healths
        .iter()
        .find(|row| row.unit == action.target)
        .ok_or("repair funding wait has no target health")?
        .current;
    let next = action
        .elapsed
        .checked_add(1)
        .ok_or("repair funding wait conceals clock overflow")?;
    let hz = u128::from(
        state
            .tick_hz
            .filter(|hz| *hz != 0)
            .ok_or("repair wait has no tick rate")?,
    );
    let applied = (u128::from(rate_milli) * u128::from(next) / (hz * 1000)
        - u128::from(rate_milli) * u128::from(action.elapsed) / (hz * 1000))
        .min(u128::from(
            maximum
                .checked_sub(health)
                .ok_or("repair target exceeds maximum health")?,
        ));
    let owner = state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == source)
        .ok_or("repair funding source missing")?
        .owner_slot;
    let balances = accounts(state);
    let mut missing = None;
    for cost in &definition.cost {
        if cost.per_health == 0 {
            return Err("repair cost denominator is zero".into());
        }
        let id = ContentId::parse(&cost.resource).map_err(|_| "repair wait cost is invalid")?;
        let remainder = remainders
            .iter()
            .find(|row| row.resource == id)
            .map_or(0, |row| row.remainder);
        let due = (applied * u128::from(cost.amount) + u128::from(remainder))
            / u128::from(cost.per_health);
        if due > u128::from(u64::MAX) {
            return Err("repair funding wait conceals charge overflow".into());
        }
        let key = (Destination::Slot(owner), id.clone());
        let available = balances
            .get(&key)
            .ok_or("repair wait names an absent Balance account")?
            .checked_sub(reserved(state, &key))
            .ok_or("repair reserved amount exceeds balance")?;
        if available < due {
            missing = Some(id);
            break;
        }
    }
    if missing.as_ref() != Some(resource) {
        return Err("repair funding wait differs from first unaffordable authored resource".into());
    }
    Ok(())
}

pub(crate) fn has_constructor(state: &AuditState, unit: u32) -> bool {
    unit_definition(state, unit).is_ok_and(|definition| definition.constructor.is_some())
}
pub(crate) fn validate_constructor_stop(
    operation: &OperationAudit,
    unit: u32,
) -> Result<(), String> {
    let mut expected = operation.before.economy.construction.clone();
    expected.held.remove(&unit);
    if expected != operation.after.economy.construction
        || operation.before.raw_queues != operation.after.raw_queues
        || operation.before.economy.queues != operation.after.economy.queues
        || accounts(&operation.before) != accounts(&operation.after)
    {
        return Err("Stop must clear only its held construction requests and preserve placed sites, hybrid jobs and accounts".into());
    }
    Ok(())
}

pub(crate) fn validate_published_state(state: &AuditState) -> Result<(), String> {
    validate_state(state)?;
    for row in &state.raw_repairs {
        if row.action.as_ref().is_some_and(|action| action.automatic)
            && state.unit_orders.iter().any(|orders| {
                orders.unit_id == row.repairer
                    && (orders.orders.current.is_some() || !orders.orders.queue.is_empty())
            })
        {
            return Err("automatic repair continued through published explicit work".into());
        }
    }
    Ok(())
}
