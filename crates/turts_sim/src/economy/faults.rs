//! Engine faults for the tests of the audit (cargo feature `test-probes`; off in every shipped build).
//!
//! A rule of the audit is worth a test only if the test is red when the engine breaks the rule. A test
//! must break the engine, not the log: a log that is edited by hand proves that the audit refuses an
//! edit, not that it finds a fault of the engine. Each `Fault` is one place where the engine drops one
//! of its own rules. A test switches a fault on with the resource `EngineFaults`, or a process
//! with the environment variable `TURTS_ENGINE_FAULT` (the names of the faults, separated by
//! commas). With the feature off `on` is a constant `false`, so the checks cost nothing.
//! The faults are listed with their audit rule in `crates/turts_audit/src/combat_rules.rs`.

use bevy_ecs::{prelude::Resource, world::World};
use turts_mod_api::{ContentCatalog, ResolvedEffect, StatKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// A weapon fires while its unit is stunned or has its weapon disabled.
    StunnedWeaponFires,
    /// A stunned unit moves.
    StunnedUnitMoves,
    /// A weapon fires while its unit has no source (`powered_by`, `DisableWeapon`).
    UnpoweredWeaponFires,
    /// A producer advances a job while its unit has no source (`powered_by`, `StopProduction`).
    UnpoweredProducerAdvances,
    /// The damage of a hit is one more than the damage table gives.
    WrongDamage,
    /// A conversion completes after half of its channel time.
    EarlyConversion,
    /// A converter that died in this tick still converts its target (`combat::land_conversions`).
    DeadConverterConverts,
    /// A converter that is converted in this tick still converts, whatever the starts of the two
    /// channels (`combat::land_conversions`): two converters that convert each other with the
    /// same start both convert.
    ConvertedConverterConverts,
    /// A field repair gives health beyond the maximum.
    OverRepair,
    /// The damage of each shot lands at once, before the next weapon fires (the sequential combat
    /// phase of the builds before 2026-12-01): a unit that dies early in the tick does not fire.
    /// The audit rule is in `turts_audit/src/combat_rules.rs` (`record_shot`).
    SequentialDamage,
    /// The stat table of a slot is wrong for this stat (API 0.2.31): after the first technology of the
    /// slot, the engine applies 25 percent more of the stat than the technologies give (25 percent
    /// less for a time, a cooldown or a cost, so that the wrong value is the one that helps the
    /// slot; 50 percent less for the sight radius). The table of the engine is skewed in
    /// `stats::rebuild`; the audit derives its own.
    WrongStat(StatKind),
    /// A new unit starts with one health more than the maximum of its owner (`stats::adjust_rows`).
    WrongSpawnHealth,
    /// A new unit starts with one carry capacity more than its owner has (`stats::adjust_rows`).
    WrongSpawnCapacity,
    /// A unit that changes its owner keeps the health and the carry capacity of its old owner
    /// (`stats::retune_owner_change` does nothing).
    ConvertKeepsStats,
    /// A construction site ramps up to the base maximum health of its type, not to the maximum that
    /// research gives to its owner (`construction.rs`, at the placement and at each step of work).
    SiteIgnoresMaxHealth,
    /// A repairer takes a target that is outside its slot filter and its class filter
    /// (`repair::eligible_target`): an order on an enemy unit is accepted.
    RepairIgnoresFilter,
    /// The approach of a repair counts twice the reach of the capability (`repair::approach`): a repairer
    /// that is out of reach stops and works.
    RepairReachDoubled,
    /// The walk of a repair goes to a point one unit beside the stand-off point (`repair::approach`).
    RepairGoalOffset,
    /// A terrain worker earns one unit of work more than its tool gives in each tick (`terrain::work::work_one_actor`).
    TerrainOverCredit,
    /// A terrain worker earns nothing in every fifth tick (`terrain::work::work_one_actor`).
    TerrainMissedCredit,
    /// A committed terrain step charges one unit of work less than the step needs (`work_one_actor`).
    TerrainStepUndercharged,
    /// An excavation yields one more step of material than it took (`terrain::step::prepare_steps`).
    TerrainYieldExtra,
    /// A fill takes no input (`terrain::step::prepare_steps`).
    TerrainFillFree,
    /// A step is made from out of the reach of the tool (`prepare_steps`).
    TerrainIgnoresReach,
    /// A step edits a cell under a unit body (`prepare_steps`).
    TerrainEditsUnderBody,
    /// A step works a material that the tool does not allow, or that is too hard (`prepare_steps`).
    TerrainIgnoresHardness,
    /// A batch of excavation goes below the elevation that the order asks for (`work_one_actor`).
    TerrainPassesTarget,
    /// At tick 30 the engine lowers a column of the terrain with no step of work (`terrain::begin_tick`).
    TerrainEditOutsideStep,
    /// An unload of cargo moves one item more than its budget of the tick (`terrain::cargo`).
    CargoOverUnload,
    /// The stalemate draw (API 0.2.36) comes one tick before its limit (`outcome::run_stalemate`). The
    /// audit rule is in `turts_audit/src/outcome.rs`.
    StalemateEarlyDraw,
    /// The stalemate draw comes one tick after its limit.
    StalemateLateDraw,
    /// The stalemate clock does not start again when a unit of a slot takes damage.
    StalemateIgnoresDamage,
    /// In tick 30, after an operation, one is added to the first balance of the ledger through
    /// `bypass_change_detection`: a write with no change tick (`stray_write`). The audit reuses a stale state for the next
    /// operation unless `TURTS_AUDIT_VERIFY_REUSE` is on. The permanent red proof of the verify mode.
    UnstampedWrite,
}

impl Fault {
    pub const ALL: [Fault; 44] = [
        Fault::StunnedWeaponFires,
        Fault::StunnedUnitMoves,
        Fault::UnpoweredWeaponFires,
        Fault::UnpoweredProducerAdvances,
        Fault::WrongDamage,
        Fault::EarlyConversion,
        Fault::DeadConverterConverts,
        Fault::ConvertedConverterConverts,
        Fault::OverRepair,
        Fault::SequentialDamage,
        Fault::WrongStat(StatKind::MoveSpeed),
        Fault::WrongStat(StatKind::SightRadius),
        Fault::WrongStat(StatKind::MaxHealth),
        Fault::WrongStat(StatKind::WeaponRange),
        Fault::WrongStat(StatKind::WeaponCooldown),
        Fault::WrongStat(StatKind::ProductionTime),
        Fault::WrongStat(StatKind::SupplyProvided),
        Fault::WrongStat(StatKind::BuildRadius),
        Fault::WrongStat(StatKind::RecipeCost),
        Fault::WrongStat(StatKind::GatherRate),
        Fault::WrongStat(StatKind::CarryAmount),
        Fault::WrongStat(StatKind::RepairRate),
        Fault::WrongSpawnHealth,
        Fault::WrongSpawnCapacity,
        Fault::ConvertKeepsStats,
        Fault::SiteIgnoresMaxHealth,
        Fault::RepairIgnoresFilter,
        Fault::RepairReachDoubled,
        Fault::RepairGoalOffset,
        Fault::TerrainOverCredit,
        Fault::TerrainMissedCredit,
        Fault::TerrainStepUndercharged,
        Fault::TerrainYieldExtra,
        Fault::TerrainFillFree,
        Fault::TerrainIgnoresReach,
        Fault::TerrainEditsUnderBody,
        Fault::TerrainIgnoresHardness,
        Fault::TerrainPassesTarget,
        Fault::TerrainEditOutsideStep,
        Fault::CargoOverUnload,
        Fault::StalemateEarlyDraw,
        Fault::StalemateLateDraw,
        Fault::StalemateIgnoresDamage,
        Fault::UnstampedWrite,
    ];

    /// The name in `TURTS_ENGINE_FAULT`.
    pub fn name(self) -> &'static str {
        match self {
            Fault::StunnedWeaponFires => "stunned_weapon_fires",
            Fault::StunnedUnitMoves => "stunned_unit_moves",
            Fault::UnpoweredWeaponFires => "unpowered_weapon_fires",
            Fault::UnpoweredProducerAdvances => "unpowered_producer_advances",
            Fault::WrongDamage => "wrong_damage",
            Fault::EarlyConversion => "early_conversion",
            Fault::DeadConverterConverts => "dead_converter_converts",
            Fault::ConvertedConverterConverts => "converted_converter_converts",
            Fault::OverRepair => "over_repair",
            Fault::SequentialDamage => "sequential_damage",
            Fault::WrongStat(StatKind::MoveSpeed) => "wrong_move_speed",
            Fault::WrongStat(StatKind::SightRadius) => "wrong_sight_radius",
            Fault::WrongStat(StatKind::MaxHealth) => "wrong_max_health",
            Fault::WrongStat(StatKind::WeaponRange) => "wrong_weapon_range",
            Fault::WrongStat(StatKind::WeaponCooldown) => "wrong_weapon_cooldown",
            Fault::WrongStat(StatKind::ProductionTime) => "wrong_production_time",
            Fault::WrongStat(StatKind::SupplyProvided) => "wrong_supply_provided",
            Fault::WrongStat(StatKind::BuildRadius) => "wrong_build_radius",
            Fault::WrongStat(StatKind::RecipeCost) => "wrong_recipe_cost",
            Fault::WrongStat(StatKind::GatherRate) => "wrong_gather_rate",
            Fault::WrongStat(StatKind::CarryAmount) => "wrong_carry_amount",
            Fault::WrongStat(StatKind::RepairRate) => "wrong_repair_rate",
            Fault::WrongSpawnHealth => "wrong_spawn_health",
            Fault::WrongSpawnCapacity => "wrong_spawn_capacity",
            Fault::ConvertKeepsStats => "convert_keeps_stats",
            Fault::SiteIgnoresMaxHealth => "site_ignores_max_health",
            Fault::RepairIgnoresFilter => "repair_ignores_filter",
            Fault::RepairReachDoubled => "repair_reach_doubled",
            Fault::RepairGoalOffset => "repair_goal_offset",
            Fault::TerrainOverCredit => "terrain_over_credit",
            Fault::TerrainMissedCredit => "terrain_missed_credit",
            Fault::TerrainStepUndercharged => "terrain_step_undercharged",
            Fault::TerrainYieldExtra => "terrain_yield_extra",
            Fault::TerrainFillFree => "terrain_fill_free",
            Fault::TerrainIgnoresReach => "terrain_ignores_reach",
            Fault::TerrainEditsUnderBody => "terrain_edits_under_body",
            Fault::TerrainIgnoresHardness => "terrain_ignores_hardness",
            Fault::TerrainPassesTarget => "terrain_passes_target",
            Fault::TerrainEditOutsideStep => "terrain_edit_outside_step",
            Fault::CargoOverUnload => "cargo_over_unload",
            Fault::StalemateEarlyDraw => "stalemate_early_draw",
            Fault::StalemateLateDraw => "stalemate_late_draw",
            Fault::StalemateIgnoresDamage => "stalemate_ignores_damage",
            Fault::UnstampedWrite => "unstamped_write",
        }
    }
}

/// The faults that are on. A resource of the world; absent means none.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineFaults(pub std::collections::BTreeSet<Fault>);

impl EngineFaults {
    /// The faults that `TURTS_ENGINE_FAULT` names. An unknown name is a panic: a test that names a
    /// fault that does not exist must not pass.
    pub fn from_env() -> Option<Self> {
        let text = std::env::var("TURTS_ENGINE_FAULT").ok()?;
        let mut faults = std::collections::BTreeSet::new();
        for name in text
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let fault = Fault::ALL
                .into_iter()
                .find(|fault| fault.name() == name)
                .unwrap_or_else(|| panic!("TURTS_ENGINE_FAULT names an unknown fault `{name}`"));
            faults.insert(fault);
        }
        Some(Self(faults))
    }
}

#[cfg(feature = "test-probes")]
pub(crate) fn on(world: &World, fault: Fault) -> bool {
    world
        .get_resource::<EngineFaults>()
        .is_some_and(|faults| faults.0.contains(&fault))
}

/// The engine fault `UnstampedWrite`: the first balance of the ledger gains one in tick 30, once, through
/// `bypass_change_detection` (no change tick: `WorldMark` does not see it). This is the one place of `turts_sim`
/// that writes behind the change tick; `crates/turts_checks/tests/change_ticks.rs` allows it for this reason.
#[cfg(feature = "test-probes")]
pub(crate) fn stray_write(world: &mut World) {
    use bevy_ecs::change_detection::DetectChangesMut;
    if !on(world, Fault::UnstampedWrite)
        || world
            .get_resource::<crate::world::Tick>()
            .map(|tick| tick.0)
            != Some(30)
    {
        return;
    }
    // Once per process. (A resource would do, but its insert is a write that the audit sees.)
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Some(mut ledger) = world.get_resource_mut::<crate::economy::ledger::EconomyLedger>()
        && let Some(account) = ledger
            .bypass_change_detection()
            .balances
            .values_mut()
            .next()
    {
        account.on_hand += 1;
    }
}

#[cfg(feature = "test-probes")]
static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(feature = "test-probes"))]
#[inline(always)]
pub(crate) fn stray_write(_world: &mut World) {}

#[cfg(not(feature = "test-probes"))]
#[inline(always)]
pub(crate) fn on(_world: &World, _fault: Fault) -> bool {
    false
}

/// The rows that a `WrongStat` fault adds to the table of a slot: one percent row of every unit type
/// for each stat that is faulty. Empty in a build without `test-probes`.
#[cfg(feature = "test-probes")]
pub(crate) fn skew_effects(world: &World, catalog: &ContentCatalog) -> Vec<ResolvedEffect> {
    let Some(faults) = world.get_resource::<EngineFaults>() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for fault in &faults.0 {
        let Fault::WrongStat(stat) = fault else {
            continue;
        };
        let percent = match stat {
            StatKind::WeaponCooldown | StatKind::ProductionTime | StatKind::RecipeCost => -25,
            // The audit sees a sight that is too small (an order on a unit that it should see is
            // refused), not one that is too large (it does not model the refusal of a hidden target).
            StatKind::SightRadius => -50,
            _ => 25,
        };
        for unit in catalog.units.keys() {
            rows.push(ResolvedEffect::StatModifier {
                stat: *stat,
                unit: unit.clone(),
                recipe: None,
                resource: None,
                op: turts_mod_api::StatOp::Percent(percent),
            });
        }
    }
    rows
}

#[cfg(not(feature = "test-probes"))]
#[inline(always)]
pub(crate) fn skew_effects(_world: &World, _catalog: &ContentCatalog) -> Vec<ResolvedEffect> {
    Vec::new()
}
