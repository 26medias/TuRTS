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
    /// A field repair gives health beyond the maximum.
    OverRepair,
}

impl Fault {
    pub const ALL: [Fault; 7] = [
        Fault::StunnedWeaponFires,
        Fault::StunnedUnitMoves,
        Fault::UnpoweredWeaponFires,
        Fault::UnpoweredProducerAdvances,
        Fault::WrongDamage,
        Fault::EarlyConversion,
        Fault::OverRepair,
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
            Fault::OverRepair => "over_repair",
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

#[cfg(not(feature = "test-probes"))]
#[inline(always)]
pub(crate) fn on(_world: &World, _fault: Fault) -> bool {
    false
}
