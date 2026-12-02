//! The simulation plugin.

use bevy_app::{App, FixedPostUpdate, FixedPreUpdate, FixedUpdate, Plugin};
use bevy_ecs::prelude::*;
use bevy_time::{Fixed, Time};
use std::collections::BTreeSet;

use crate::SimClock;
use crate::command::{CommandQueue, CommandResults, drain_commands};
use crate::economy::events::{EconomyEvent, MatchStopped, StopReason};
use crate::economy::views::{economy_changes, world_view};
use crate::match_config::match_started;
use crate::movement::integrate_movement;
use crate::orders::run_orders;
use crate::registry::UnitTypes;
use crate::slots::{SLOT_COUNT, Slots};
use crate::world::snapshot;
use crate::world::{ChangedThisTick, Tick, collect_changes};
use crate::{
    economy::{
        EconomyOrders, SurfaceNodes,
        events::{
            CommittedTick, CompletedWorld, NextEventOrdinal, PendingEconomyEvents, RemovedThisTick,
            SpawnedThisTick, StopDiagnostic,
        },
        ledger::EconomyLedger,
        production::{ProductionQueues, run_production},
    },
    ids::IdAllocators,
};

/// The sets of the fixed step, in the order in which they run inside one tick (design 6.2, 6.4,
/// 6.7.8; the ruling `ruling-l0-sim-order.md`):
///
/// `FixedPreUpdate`: `Advance`, `Supply`, `Construction`, `GameOps`, `Commands`. `FixedUpdate`: `Income`,
/// `Orders`, `Movement`, `Gather`, `Extract`, `Transport`, `Inserters`, `Production`, `Acquire`,
/// `Repair`, `Combat`, `Outcome`, `Utilities`. `FixedPostUpdate`: `Collect`.
///
/// `Supply` runs before the commands, so a removal in tick t counts from tick t+1. `Construction`
/// places the held orders before the commands. `Production` is the one pay pass (producers and
/// sites, ascending unit id). `Supply`, `Income`, `Construction`, `Acquire`, `Repair` and
/// `Outcome` are the system slots of plan task `L0-SIM`: each holds one empty system until its
/// lane fills it, and the order above is pinned by the test
/// `the_sets_of_one_tick_run_in_the_pinned_order`. A system that must run between `Advance` and
/// `Commands` (the admission systems of the server) goes `.after(SimSet::Construction)`. Every
/// set has the run condition `match_started`: with no sim `MatchConfig`, no sim system runs and
/// the tick does not advance.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimSet {
    Advance,
    Supply,
    Construction,
    /// Game operations (`crate::gameops`): the operations of a script or another host, applied
    /// after `Construction` and before `Commands`. The script step of the server runs before
    /// this set (design 14.6).
    GameOps,
    Commands,
    Income,
    Orders,
    Movement,
    Gather,
    Extract,
    Transport,
    Inserters,
    Production,
    Acquire,
    TerrainWork,
    Repair,
    Combat,
    Outcome,
    /// M6: port removal, exposure, then the networks. Runs after `Outcome`.
    Utilities,
    Collect,
}

/// Ordering anchors around the three immutable sight phases.
/// These markers add no systems or state. Hosts can bracket sight without
/// including tick bookkeeping, target acquisition, or full-world publication.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisibilityBoundary {
    StartBefore,
    TacticalAfter,
    CompletedBefore,
    CompletedAfter,
}

/// Adds the simulation to an app that has `bevy_time::TimePlugin`. `MapBounds` is not inserted
/// here: `load_map` inserts it.
pub struct SimPlugin {
    pub tick_hz: u16,
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "test-probes")]
        if let Some(faults) = crate::economy::faults::EngineFaults::from_env() {
            app.insert_resource(faults);
        }
        assert!(self.tick_hz > 0, "tick_hz must be above 0");
        crate::economy::extractor::install(app);
        crate::economy::conveyor::install(app);
        crate::economy::inserter::install(app);
        crate::economy::combat::install(app);
        app.insert_resource(Time::<Fixed>::from_hz(f64::from(self.tick_hz)))
            .init_resource::<Tick>()
            .init_resource::<UnitTypes>()
            .init_resource::<crate::unit_index::UnitIndex>()
            .init_resource::<crate::economy::power::RateQ>()
            .init_resource::<IdAllocators>()
            .init_resource::<EconomyLedger>()
            .init_resource::<crate::survey::SurveyState>()
            .init_resource::<crate::economy::conveyor::Conveyors>()
            .init_resource::<crate::economy::conveyor::ItemTable>()
            .init_resource::<crate::economy::inserter::Inserters>()
            .init_resource::<crate::economy::extractor::Extractors>()
            .init_resource::<crate::economy::combat::Weapons>()
            .init_resource::<crate::economy::combat::Healths>()
            .init_resource::<crate::economy::research::ResearchState>()
            .init_resource::<crate::economy::research::Disabled>()
            .init_resource::<SurfaceNodes>()
            .init_resource::<EconomyOrders>()
            .init_resource::<ProductionQueues>()
            .init_resource::<crate::economy::construction::ConstructionState>()
            .init_resource::<CommandQueue>()
            .init_resource::<CommandResults>()
            .init_resource::<crate::movement::MovementPools>()
            .init_resource::<crate::orders::PendingMovementOrders>()
            .init_resource::<crate::orders::MovementDispatchState>()
            .init_resource::<crate::economy::transaction::AuditTrail>()
            .init_resource::<ChangedThisTick>()
            .init_resource::<CommittedTick>()
            .init_resource::<crate::orders::writer::OrderChanges>()
            .init_resource::<CompletedWorld>()
            .init_resource::<PendingEconomyEvents>()
            .init_resource::<NextEventOrdinal>()
            .init_resource::<SpawnedThisTick>()
            .init_resource::<crate::economy::events::OwnerChangesThisTick>()
            .init_resource::<crate::economy::status::StatusEffects>()
            .init_resource::<crate::economy::convert::ConvertChannels>()
            .init_resource::<crate::economy::field::FieldEffects>()
            .init_resource::<RemovedThisTick>()
            .init_resource::<crate::gameops::GameOpQueue>()
            .init_resource::<crate::gameops::ScriptSpawnLimits>()
            .init_resource::<crate::gameops::ScriptSpawns>()
            .init_resource::<crate::gameops::GameOpResults>()
            .init_resource::<crate::gameops::triggers::GameTimers>()
            .init_resource::<crate::gameops::triggers::GameAreas>()
            .init_resource::<crate::gameops::notices::Notices>()
            .init_resource::<crate::gameops::events::PendingGameFacts>()
            .init_resource::<crate::match_stats::MatchStatistics>()
            .init_resource::<crate::gameops::events::TickGameEvents>()
            .init_resource::<crate::economy::views_m3::RemovedHistory>()
            .insert_resource(Slots::new(SLOT_COUNT))
            .insert_resource(SimClock {
                tick_hz: self.tick_hz,
            })
            .configure_sets(
                FixedPreUpdate,
                (
                    SimSet::Advance,
                    SimSet::Supply,
                    SimSet::Construction,
                    SimSet::GameOps,
                    SimSet::Commands,
                )
                    .chain()
                    .run_if(match_started)
                    .run_if(crate::outcome::match_running),
            )
            .configure_sets(
                FixedUpdate,
                (
                    SimSet::Income,
                    SimSet::Orders,
                    SimSet::Movement,
                    SimSet::Gather,
                    SimSet::Extract,
                    SimSet::Transport,
                    SimSet::Inserters,
                    SimSet::Production,
                    SimSet::Acquire,
                    SimSet::TerrainWork,
                    SimSet::Repair,
                    SimSet::Combat,
                    SimSet::Outcome,
                    SimSet::Utilities,
                )
                    .chain()
                    .run_if(match_started)
                    .run_if(crate::outcome::match_running),
            )
            .configure_sets(FixedPostUpdate, SimSet::Collect.run_if(match_started))
            .add_systems(
                FixedPreUpdate,
                crate::economy::transaction::begin_tick_audit
                    .in_set(SimSet::Advance)
                    .in_set(VisibilityBoundary::StartBefore)
                    .before(advance_tick),
            )
            .add_systems(
                FixedPreUpdate,
                advance_tick
                    .in_set(SimSet::Advance)
                    .in_set(VisibilityBoundary::StartBefore),
            )
            .add_systems(
                FixedPreUpdate,
                crate::visibility::refresh_start
                    .in_set(SimSet::Advance)
                    .after(advance_tick),
            )
            .add_systems(
                FixedPreUpdate,
                drain_commands.in_set(SimSet::Commands).after(advance_tick),
            )
            .add_systems(
                FixedPreUpdate,
                crate::gameops::run_game_ops
                    .in_set(SimSet::GameOps)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedPreUpdate,
                crate::economy::power::run_supply
                    .in_set(SimSet::Supply)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::economy::income::run_income
                    .in_set(SimSet::Income)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedPreUpdate,
                crate::economy::construction::run_construction
                    .in_set(SimSet::Construction)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::visibility::refresh_tactical
                    .in_set(SimSet::Acquire)
                    .before(crate::economy::acquire::run_acquire)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::economy::acquire::run_acquire
                    .in_set(SimSet::Acquire)
                    .in_set(VisibilityBoundary::TacticalAfter)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::terrain::work::run
                    .in_set(SimSet::TerrainWork)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::terrain::cargo::run
                    .in_set(SimSet::TerrainWork)
                    .after(crate::terrain::work::run)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::economy::repair::run_repair
                    .in_set(SimSet::Repair)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::outcome::run_outcome_check
                    .in_set(SimSet::Outcome)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::utilities::run_pass
                    .in_set(SimSet::Utilities)
                    .run_if(not_stopped),
            )
            // Both are exclusive systems of one set: with no edge their order is the whim of the
            // executor, so the survey is ordered after the pass (the order that the build gave so far).
            .add_systems(
                FixedUpdate,
                crate::survey::run_survey
                    .in_set(SimSet::Utilities)
                    .after(crate::utilities::run_pass)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                run_orders.in_set(SimSet::Orders).run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                integrate_movement
                    .in_set(SimSet::Movement)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                crate::economy::gather::run_gather
                    .in_set(SimSet::Gather)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedUpdate,
                run_production
                    .in_set(SimSet::Production)
                    .run_if(not_stopped),
            )
            .add_systems(
                FixedPostUpdate,
                (
                    collect_changes.in_set(VisibilityBoundary::CompletedBefore),
                    crate::orders::writer::collect_order_inputs
                        .in_set(VisibilityBoundary::CompletedBefore),
                    crate::visibility::refresh_completed,
                    crate::gameops::triggers::run_triggers,
                    publish_completed_tick.in_set(VisibilityBoundary::CompletedAfter),
                    crate::economy::transaction::finish_tick_audit
                        .in_set(VisibilityBoundary::CompletedAfter),
                )
                    .chain()
                    .in_set(SimSet::Collect)
                    .run_if(not_stopped),
            );
    }
}

/// FixedPreUpdate: count the tick.
fn advance_tick(world: &mut World) {
    crate::terrain::begin_tick(world);
    if world.contains_resource::<MatchStopped>() {
        return;
    }
    let next = world.resource::<Tick>().0.checked_add(1);
    if let Some(tick) = next {
        world.resource_mut::<Tick>().0 = tick;
    } else {
        world.insert_resource(MatchStopped {
            reason: StopReason::TickExhausted,
        });
        world.insert_resource(StopDiagnostic(
            StopReason::TickExhausted.as_str().to_string(),
        ));
    }
}

fn not_stopped(stopped: Option<Res<MatchStopped>>) -> bool {
    stopped.is_none()
}

fn publish_completed_tick(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let changed = world.resource::<ChangedThisTick>().0.clone();
    let mut completed = world_view(world);
    completed.tick = tick;
    completed.units = snapshot(world);
    let nodes = completed.nodes.clone();
    let economy_changes = economy_changes(
        &world.resource::<CompletedWorld>().0.economy,
        &completed.economy,
    );
    let mut m3_changes = crate::economy::views_m3::m3_changes(
        &world.resource::<CompletedWorld>().0.m3,
        &completed.m3,
    );
    let mut events = std::mem::take(&mut world.resource_mut::<PendingEconomyEvents>().0);
    events.sort_by_key(|event: &EconomyEvent| event.ordinal);
    let mut healths = m3_changes.healths;
    let killed_units: BTreeSet<_> = events
        .iter()
        .filter_map(|event| match &event.kind {
            crate::economy::events::EconomyEventKind::Destroyed {
                unit,
                cause:
                    crate::economy::events::RemoveCause::Killed { .. }
                    | crate::economy::events::RemoveCause::KilledNoKiller,
                ..
            } => Some(*unit),
            _ => None,
        })
        .collect();
    for unit in killed_units {
        // The unit is gone: its last known maximum goes with the record of its death.
        let max = healths
            .iter()
            .find(|row| row.unit == unit)
            .or_else(|| {
                world
                    .resource::<CompletedWorld>()
                    .0
                    .m3
                    .raw_healths
                    .iter()
                    .find(|row| row.unit == unit)
            })
            .map_or(0, |row| row.max);
        healths.retain(|row| row.unit != unit);
        healths.push(crate::economy::views_m3::RawHealthAudit {
            unit,
            current: 0,
            max,
        });
    }
    healths.sort_by_key(|row| row.unit);
    let mut spawned = std::mem::take(&mut world.resource_mut::<SpawnedThisTick>().0);
    let mut removed = std::mem::take(&mut world.resource_mut::<RemovedThisTick>().0);
    let overlap = removed
        .iter()
        .copied()
        .filter(|unit| spawned.iter().any(|state| state.unit_id == *unit))
        .collect::<BTreeSet<_>>();
    debug_assert!(
        overlap.is_empty(),
        "a unit cannot be spawned and removed in one tick"
    );
    spawned.retain(|state| !overlap.contains(&state.unit_id));
    removed.retain(|unit| !overlap.contains(unit));
    removed.sort_unstable();
    m3_changes
        .enabled
        .retain(|change| !removed.contains(&change.unit));
    // The order records that changed (design 6.8). The previous completed world holds the
    // records of the previous tick; the candidates come from the writer and the movement inputs.
    let candidates = crate::orders::writer::take_candidates(
        world,
        spawned.iter().map(|state| state.unit_id),
        economy_changes.orders.iter().map(|order| order.unit),
    );
    let order_list = crate::orders::writer::order_change_list(
        &candidates,
        &world.resource::<CompletedWorld>().0.unit_orders,
        &completed.unit_orders,
        &removed,
    );
    #[cfg(feature = "test-probes")]
    crate::orders::writer::check_order_changes(
        &order_list,
        &world.resource::<CompletedWorld>().0.unit_orders,
        &completed.unit_orders,
        &removed,
        &completed.units,
    );
    let previous_supply = world
        .resource::<CompletedWorld>()
        .0
        .operating
        .as_ref()
        .map(|view| view.supply.as_slice())
        .unwrap_or_default();
    let previous_supply: std::collections::BTreeMap<_, _> = previous_supply
        .iter()
        .map(|row| ((row.slot, &row.resource), row))
        .collect();
    let supply = completed.operating.as_ref().map_or_else(Vec::new, |view| {
        view.supply
            .iter()
            .filter(|row| {
                previous_supply
                    .get(&(row.slot, &row.resource))
                    .is_none_or(|previous| *previous != *row)
            })
            .map(|row| crate::economy::events::SupplyRow {
                slot: row.slot,
                resource: row.resource.clone(),
                provided: row.provided,
                consumed: row.consumed,
            })
            .collect()
    });
    let previous_repairs: std::collections::BTreeMap<_, _> = world
        .resource::<CompletedWorld>()
        .0
        .economy
        .repairs
        .iter()
        .map(|row| (row.repairer, row))
        .collect();
    let current_repairs: std::collections::BTreeMap<_, _> = completed
        .economy
        .repairs
        .iter()
        .map(|row| (row.repairer, row))
        .collect();
    let repairs = completed
        .economy
        .repairs
        .iter()
        .filter(|row| {
            previous_repairs
                .get(&row.repairer)
                .is_none_or(|old| *old != *row)
        })
        .cloned()
        .collect();
    let repairs_cleared = previous_repairs
        .values()
        .filter(|row| {
            !current_repairs.contains_key(&row.repairer) && !removed.contains(&row.repairer)
        })
        .map(|row| row.repairer)
        .collect();
    let terminal_work = world
        .get_resource_mut::<crate::receipts::CommandWorkReceipts>()
        .map(|mut receipts| receipts.drain_terminals())
        .unwrap_or_default();
    let batch = CommittedTick {
        terminal_work,
        repairs,
        repairs_cleared,
        job_progress: crate::economy::production::progress_changes(
            &world.resource::<CompletedWorld>().0,
            &completed,
        ),
        supply,
        match_outcomes: (completed.match_outcomes
            != world.resource::<CompletedWorld>().0.match_outcomes)
            .then(|| completed.match_outcomes.clone())
            .flatten(),
        tick,
        spawned,
        removed,
        positions: changed,
        nodes,
        economy: economy_changes,
        output_inventories: m3_changes.output_inventories,
        belts: m3_changes.belts,
        inserters: m3_changes.inserters,
        extractors: m3_changes.extractors,
        weapons: m3_changes.weapons,
        healths,
        research: m3_changes.research,
        enabled: m3_changes.enabled,
        effects: crate::economy::events::visual_effects(&events),
        owner_changes: std::mem::take(
            &mut world
                .resource_mut::<crate::economy::events::OwnerChangesThisTick>()
                .0,
        ),
        events,
        unit_orders: order_list.records,
        orders_cleared: order_list.cleared,
        sites_completed: std::mem::take(
            &mut world
                .resource_mut::<crate::economy::construction::ConstructionState>()
                .completed,
        ),
        site_progress: crate::economy::construction::progress_rows(&completed),
        construction_queues: crate::economy::construction::queue_changes(
            &world.resource::<CompletedWorld>().0,
            &completed,
        ),
    };
    let game_events = crate::gameops::events::build(world, &batch, &completed.units);
    crate::match_stats::record(world, &batch, &game_events.events);
    world.insert_resource(game_events);
    world.insert_resource(batch);
    world.insert_resource(CompletedWorld(completed));
    world.resource_mut::<NextEventOrdinal>().0 = Some(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless_app;

    #[derive(Resource, Default)]
    struct Ran(Vec<SimSet>);

    /// The order of the sets inside one tick (design 6.2, 6.7.8; plan task `L0-SIM`; ruling
    /// `ruling-l0-sim-order.md`). Parallel lanes that put a system in a slot depend on this
    /// list, so the test pins it.
    /// `Supply` is the first set after the tick advance: a removal in tick t counts from tick
    /// t+1 (6.2). `Construction` places the held orders before the commands, so a cap freed in
    /// tick t is free for the placement of tick t+1. `Income` is the first set of the economy
    /// phase: it pays after the commands of the tick and before every per-tick charge.
    /// `Production` is the one pay pass, over producers and sites in ascending unit id.
    /// `Acquire` builds the grids, `Repair` heals before `Combat` damages, and `Outcome` runs
    /// after the death path of `Combat` and before `Collect`.
    const TICK_ORDER: [SimSet; 20] = [
        SimSet::Advance,
        SimSet::Supply,
        SimSet::Construction,
        SimSet::GameOps,
        SimSet::Commands,
        SimSet::Income,
        SimSet::Orders,
        SimSet::Movement,
        SimSet::Gather,
        SimSet::Extract,
        SimSet::Transport,
        SimSet::Inserters,
        SimSet::Production,
        SimSet::Acquire,
        SimSet::TerrainWork,
        SimSet::Repair,
        SimSet::Combat,
        SimSet::Outcome,
        SimSet::Utilities,
        SimSet::Collect,
    ];

    fn mark(app: &mut App, set: SimSet) {
        let system = move |mut ran: ResMut<Ran>| ran.0.push(set);
        match set {
            SimSet::Advance
            | SimSet::Supply
            | SimSet::Construction
            | SimSet::GameOps
            | SimSet::Commands => {
                app.add_systems(FixedPreUpdate, system.in_set(set));
            }
            SimSet::Collect => {
                app.add_systems(FixedPostUpdate, system.in_set(set));
            }
            _ => {
                app.add_systems(FixedUpdate, system.in_set(set));
            }
        }
    }

    /// Spec 6.1: the order of the systems is explicit. Two exclusive systems of one set with no edge
    /// between them have an order that the executor picks (`run_pass` and `run_survey` had none).
    /// Red when the schedule build finds a pair of systems of the `FixedUpdate` with conflicting
    /// access and no order: the build then fails with an error.
    #[test]
    fn the_systems_of_the_fixed_update_have_a_total_order() {
        use bevy_ecs::schedule::{LogLevel, ScheduleBuildSettings};
        let mut app = App::new();
        app.add_plugins((bevy_time::TimePlugin, SimPlugin { tick_hz: 20 }));
        app.insert_resource(crate::match_config::MatchConfig::immediate(20));
        app.edit_schedule(FixedUpdate, |schedule| {
            schedule.set_build_settings(ScheduleBuildSettings {
                ambiguity_detection: LogLevel::Error,
                ..Default::default()
            });
        });
        app.world_mut().run_schedule(FixedUpdate);
    }

    #[test]
    fn the_sets_of_one_tick_run_in_the_pinned_order() {
        let mut app = headless_app(20);
        app.init_resource::<Ran>();
        // The marks are added in the reverse of the pinned order, so an unordered set cannot
        // land in the pinned place by the order of registration.
        for set in TICK_ORDER.into_iter().rev() {
            mark(&mut app, set);
        }
        app.update();
        assert_eq!(app.world().resource::<Ran>().0, TICK_ORDER);
    }

    #[test]
    fn each_slot_set_holds_a_system_in_its_schedule() {
        use bevy_ecs::schedule::{ScheduleLabel, SystemSet as _};
        let mut app = headless_app(20);
        app.update();
        let schedules = app.world().resource::<bevy_ecs::schedule::Schedules>();
        // One system at least: the empty system of the slot, or the system of the lane that
        // filled it. A lane that fills a slot may add more, so the test does not pin the count.
        // `Supply` and `Construction` run before the commands, so they are in `FixedPreUpdate`.
        let slots: [(SimSet, bevy_ecs::intern::Interned<dyn ScheduleLabel>); 9] = [
            (SimSet::Supply, FixedPreUpdate.intern()),
            (SimSet::Construction, FixedPreUpdate.intern()),
            (SimSet::Income, FixedUpdate.intern()),
            (SimSet::Acquire, FixedUpdate.intern()),
            (SimSet::TerrainWork, FixedUpdate.intern()),
            (SimSet::Repair, FixedUpdate.intern()),
            (SimSet::Outcome, FixedUpdate.intern()),
            (SimSet::Utilities, FixedUpdate.intern()),
            (SimSet::Collect, FixedPostUpdate.intern()),
        ];
        for (slot, label) in slots {
            let schedule = schedules
                .get(label)
                .unwrap_or_else(|| panic!("{slot:?}: no schedule {label:?}"));
            let systems = schedule
                .graph()
                .systems_in_set(slot.intern())
                .unwrap_or_else(|error| panic!("{slot:?} in {label:?}: {error:?}"));
            assert!(
                !systems.is_empty(),
                "the slot {slot:?} holds no system in {label:?}"
            );
        }
    }
}
