//! Invariants of the combat phase (status effects, the supply of `powered_by`, the damage table,
//! take control and the repair of a field). They are cheap and independent: the audit does not run a
//! second combat simulation. It does not choose a target, a path or a victim. It reads the events and the
//! states of the log and checks the rules that no engine choice can change.
//!
//! | Rule | Reads | Engine fault that makes it red (`turts_sim::economy::faults`) |
//! | --- | --- | --- |
//! | A weapon never fires while its unit is stunned or has its weapon disabled. | `StatusApplied` events (the audit keeps the end tick of each effect) and `Fired` events | `StunnedWeaponFires` |
//! | A stunned unit never moves; a slowed unit moves at most the share of its speed. | the position of the unit in two states of the same tick | `StunnedUnitMoves` |
//! | A weapon never fires, and a producer never advances a job, while the unit has no source (`powered_by`). | the set of units without a source, derived again from the state at the start of the tick | `UnpoweredWeaponFires`, `UnpoweredProducerAdvances` |
//! | The damage that a hit applied is the damage of the table: base, bonus, cell, curve, armour, minimum, and no more than the health. | the `Fired` event (`damage`, `applied`, `armour`), the catalog and the health before | `WrongDamage` |
//! | A conversion happens only after its channel time, with the converter alive and the target in range. | the `UnitConverted` event, the catalog, and the ticks in which the target stood in range of the converter | `EarlyConversion`, `DeadConverterConverts` (a converter that died in the tick is absent from the state) |
//! | A field repair never gives health beyond the maximum. | the `FieldRepaired` event and the health after | `OverRepair` |
//! | Damage in one tick lands together (simultaneous damage). No operation that holds a `Fired` event changes the health of its target; no `Fired` event comes after the damage of the tick landed; each target that was hit ends the landing with its health at the start of the shots less the sum of the `applied` values of its hits (not below 0); every hit of the tick has landed at the end of the tick. | the `Fired` events, the health in the state before and after each operation, the `Tick` record | `SequentialDamage` |
//! | A unit is converted at most once in a tick. A converter converts before it is converted, and only when its own channel started strictly earlier (a longer channel: all conversions of a tick end in it) than the channel that converts it. | the `UnitConverted` events of the tick and the channel lengths of the catalog | `ConvertedConverterConverts` (two converters that convert each other with the same start both convert). Not checked: the conversions that the engine dropped (an exact tie, or a later start) are not in the log |
//!
//! Limits (open): the armour of a hit after research and fields (`armour` of the event) is the one input
//! that the audit takes from the engine; its class must be the catalog class. The channel of a conversion
//! needs only that the target was in range for the whole channel time (a necessary condition: the audit
//! does not know which target the weapon chose). The rule of the supply is derived for `DisableWeapon`
//! and `StopProduction` of `powered_by`; the upkeep effects are in `replay.rs`.

use crate::ContentText;
use std::collections::{BTreeMap, BTreeSet};

use bevy::math::Vec2;
use turts_mod_api::{LossEffect, StatKind, StatusEffect};
use turts_sim::economy::views::CatalogUnitAudit;
use turts_sim::{AuditState, EconomyEvent, EconomyEventKind};

use crate::EconomyLogRecord;

/// The last tick of each effect of one unit (0: none).
#[derive(Debug, Clone, Copy, Default)]
struct Status {
    stun_until: u32,
    disable_until: u32,
    slow_until: u32,
    slow_percent: u8,
}

impl Status {
    fn stunned(&self, tick: u32) -> bool {
        self.stun_until != 0 && self.stun_until >= tick
    }

    fn weapon_blocked(&self, tick: u32) -> bool {
        self.stunned(tick) || (self.disable_until != 0 && self.disable_until >= tick)
    }

    fn slow(&self, tick: u32) -> Option<u8> {
        (self.slow_until != 0 && self.slow_until >= tick).then_some(self.slow_percent)
    }
}

pub(crate) struct CombatRules {
    status: BTreeMap<u32, Status>,
    tick: u32,
    /// Units with `DisableWeapon` in `when_unpowered` that have no source in this tick.
    unpowered_weapon: BTreeSet<u32>,
    /// Units with `StopProduction` in `when_unpowered` that have no source in this tick.
    unpowered_production: BTreeSet<u32>,
    /// For each pair (converter, unit): the ticks in a row (up to the last Tick record) in which the
    /// unit stood within the reach of the converter.
    streaks: BTreeMap<(u32, u32), u32>,
    /// The targets that the shots of the tick `tick` hit (the tick of the last operation seen).
    hits: BTreeMap<u32, Hits>,
    /// True when the damage of this tick has landed: a `Fired` event after it is a defect.
    landed: bool,
    /// The units that a conversion changed in this tick, and the units that converted them.
    /// (the converters map to the length of their channel in ticks: all conversions of a tick end in
    /// that tick, so a longer channel started earlier).
    converted: BTreeSet<u32>,
    converters: BTreeMap<u32, u64>,
}

/// The shots of one tick at one target: its health at the start of the shots, the sum of the damage
/// that the hits applied (each against that health), and whether the damage has landed.
#[derive(Debug, Clone, Copy)]
struct Hits {
    start: u64,
    applied: u64,
    landed: bool,
}

fn catalog_unit(state: &AuditState, unit: u32) -> Option<&CatalogUnitAudit> {
    let raw = state.raw_units.iter().find(|row| row.unit_id == unit)?;
    let content = &state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == raw.unit_type)?
        .content_id;
    state
        .catalog
        .as_ref()?
        .units
        .iter()
        .find(|definition| definition.id.is_text(&*content))
}

fn position(state: &AuditState, unit: u32) -> Option<Vec2> {
    state
        .raw_units
        .iter()
        .find(|row| row.unit_id == unit)
        .map(|row| Vec2::new(row.pos.x, row.pos.y))
}

fn health(state: &AuditState, unit: u32) -> Option<u64> {
    state
        .raw_healths
        .iter()
        .find(|row| row.unit == unit)
        .map(|row| row.current)
}

impl CombatRules {
    pub(crate) fn new(initial: &AuditState) -> Self {
        Self {
            status: BTreeMap::new(),
            tick: initial.economy.tick,
            unpowered_weapon: BTreeSet::new(),
            unpowered_production: BTreeSet::new(),
            streaks: BTreeMap::new(),
            hits: BTreeMap::new(),
            landed: false,
            converted: BTreeSet::new(),
            converters: BTreeMap::new(),
        }
    }

    /// Check one record. `previous` is the state that the earlier records left (the cursor of the
    /// validator).
    pub(crate) fn observe(
        &mut self,
        record: &EconomyLogRecord,
        previous: &AuditState,
    ) -> Result<(), String> {
        match record {
            EconomyLogRecord::Operation(operation) => {
                self.sequence(previous, &[&operation.before, &operation.after])?;
                self.events(&operation.events, &operation.before, &operation.after)?;
                self.check_landing(&operation.before, &operation.after)
            }
            EconomyLogRecord::Tick { before, state, .. } => {
                self.sequence(previous, &[before, state])?;
                self.check_all_landed(state.economy.tick)?;
                self.end_of_tick(state)
            }
            EconomyLogRecord::CommandBoundary(command) => {
                self.sequence(previous, &[&command.before, &command.after])
            }
            EconomyLogRecord::Admission { before, after, .. } => {
                self.sequence(previous, &[before, after])
            }
            EconomyLogRecord::Initial(_)
            | EconomyLogRecord::Actor(_)
            | EconomyLogRecord::Claim { .. } => Ok(()),
        }
    }

    fn sequence(&mut self, previous: &AuditState, states: &[&AuditState]) -> Result<(), String> {
        let mut before = previous;
        for state in states {
            if state.economy.tick != self.tick {
                self.tick = state.economy.tick;
                self.refresh_unpowered(before);
                self.hits.clear();
                self.landed = false;
                self.converted.clear();
                self.converters.clear();
            }
            if state.economy.tick == before.economy.tick {
                self.check_movement(before, state)?;
                self.check_production(before, state)?;
            }
            before = state;
        }
        Ok(())
    }

    /// The units without a source in the tick that starts now, from the state at the end of the tick
    /// before (`powered::refresh` runs at the start of the tick, before any command or movement).
    fn refresh_unpowered(&mut self, state: &AuditState) {
        self.unpowered_weapon.clear();
        self.unpowered_production.clear();
        let Some(catalog) = &state.catalog else {
            return;
        };
        if catalog.units.iter().all(|unit| unit.powered_by.is_none()) {
            return;
        }
        let content_of = |unit_type: u32| {
            state
                .unit_types
                .iter()
                .find(|kind| kind.type_id == unit_type)
                .map(|kind| kind.content_id.as_str())
        };
        let mut sources: Vec<(u8, &str, Vec2)> = Vec::new();
        let mut wanting: Vec<(u32, u8, &CatalogUnitAudit, Vec2)> = Vec::new();
        for raw in &state.raw_units {
            if state.economy.construction.sites.contains_key(&raw.unit_id)
                || health(state, raw.unit_id) == Some(0)
            {
                continue;
            }
            let Some(content) = content_of(raw.unit_type) else {
                continue;
            };
            let at = Vec2::new(raw.pos.x, raw.pos.y);
            sources.push((raw.owner_slot, content, at));
            if let Some(definition) = catalog
                .units
                .iter()
                .find(|definition| definition.id.is_text(content))
                && definition.powered_by.is_some()
            {
                wanting.push((raw.unit_id, raw.owner_slot, definition, at));
            }
        }
        for (unit, slot, definition, at) in wanting {
            let rule = definition.powered_by.as_ref().expect("filtered above");
            let powered = sources.iter().any(|(source_slot, content, source_at)| {
                *source_slot == slot
                    && rule
                        .sources
                        .iter()
                        .any(|source| source.as_str() == *content)
                    && source_at.distance(at) <= rule.range
            });
            if powered {
                continue;
            }
            if rule.when_unpowered.contains(&LossEffect::DisableWeapon) {
                self.unpowered_weapon.insert(unit);
            }
            if rule.when_unpowered.contains(&LossEffect::StopProduction) {
                self.unpowered_production.insert(unit);
            }
        }
    }

    /// A stunned unit stays where it is; a slowed unit moves at most its share of the speed.
    fn check_movement(&self, before: &AuditState, after: &AuditState) -> Result<(), String> {
        let tick = after.economy.tick;
        for (unit, status) in &self.status {
            let stunned = status.stunned(tick);
            let slow = status.slow(tick);
            if !stunned && slow.is_none() {
                continue;
            }
            let (Some(from), Some(to)) = (position(before, *unit), position(after, *unit)) else {
                continue;
            };
            let moved = f64::from(from.distance(to));
            if stunned {
                if moved > 1.0e-6 {
                    return Err(format!(
                        "unit {unit} moved {moved} in tick {tick} while it was stunned until tick {}",
                        status.stun_until
                    ));
                }
                continue;
            }
            let (Some(percent), Some(hz)) = (slow, after.tick_hz.filter(|hz| *hz > 0)) else {
                continue;
            };
            // API 0.2.31: the speed that the owner of the unit has (the table of the state before).
            let Some((owner, content, base)) =
                crate::stats::unit_info(before, *unit).and_then(|(owner, content, definition)| {
                    definition.movement_speed.map(|base| (owner, content, base))
                })
            else {
                continue;
            };
            let speed = crate::stats::Tables::of(before)
                .f32(owner, StatKind::MoveSpeed, content, base)
                .min(crate::stats::MAX_SPEED);
            let limit =
                f64::from(speed) * f64::from(percent) / 100.0 / f64::from(hz) * 1.001 + 1.0e-6;
            if moved > limit {
                return Err(format!(
                    "unit {unit} moved {moved} in tick {tick} while slowed to {percent} percent; its limit is {limit}"
                ));
            }
        }
        Ok(())
    }

    /// No job of a producer without a source advances.
    fn check_production(&self, before: &AuditState, after: &AuditState) -> Result<(), String> {
        if self.unpowered_production.is_empty() {
            return Ok(());
        }
        let (Some(was), Some(now)) = (&before.economy.operating, &after.economy.operating) else {
            return Ok(());
        };
        for job in &now.jobs {
            if !self.unpowered_production.contains(&job.unit) {
                continue;
            }
            let earlier = was
                .jobs
                .iter()
                .find(|row| row.unit == job.unit && row.job == job.job);
            if earlier.is_some_and(|row| job.done > row.done) {
                return Err(format!(
                    "producer {} advanced job {} in tick {} while it had no source (powered_by, StopProduction)",
                    job.unit, job.job, after.economy.tick
                ));
            }
        }
        Ok(())
    }

    fn events(
        &mut self,
        events: &[EconomyEvent],
        before: &AuditState,
        after: &AuditState,
    ) -> Result<(), String> {
        // The checks use the effects of the tick before: a hit puts its effects on at the end of the
        // phase, after every weapon of the tick has fired.
        let tables = crate::stats::Tables::of(before);
        for event in events {
            match &event.kind {
                EconomyEventKind::Fired {
                    weapon,
                    target,
                    damage,
                    applied,
                    reduced,
                    armour,
                    ..
                } => {
                    self.check_fired(
                        event.tick, *weapon, *target, *damage, *applied, *reduced, *armour, before,
                    )?;
                    check_fire_stats(*weapon, *target, before, after, &tables)?;
                    self.record_shot(event.tick, *weapon, *target, *applied, before, after)?;
                }
                EconomyEventKind::UnitConverted { unit, from, to, by } => {
                    self.check_converter_first(event.tick, *unit, *by)?;
                    let channel =
                        self.check_conversion(event.tick, *unit, *from, *to, *by, before, &tables)?;
                    self.record_conversion(event.tick, *unit, *by, channel)?;
                }
                EconomyEventKind::FieldRepaired { unit, amount } => {
                    check_field_repair(*unit, *amount, before, after)?;
                }
                _ => {}
            }
        }
        for event in events {
            if let EconomyEventKind::StatusApplied {
                target,
                effect,
                until_tick,
            } = &event.kind
            {
                let status = self.status.entry(*target).or_default();
                match effect {
                    StatusEffect::Stun => status.stun_until = *until_tick,
                    StatusEffect::DisableWeapon => status.disable_until = *until_tick,
                    StatusEffect::Slow { percent } => {
                        status.slow_until = *until_tick;
                        status.slow_percent = *percent;
                    }
                }
            }
        }
        Ok(())
    }

    /// Simultaneous damage, the shots. A shot only records: its operation does not change the health
    /// of the target, and it comes before the damage of the tick lands. The sum of the `applied`
    /// values of the shots at one target is kept for `check_landing`.
    fn record_shot(
        &mut self,
        tick: u32,
        weapon: u32,
        target: u32,
        applied: u64,
        before: &AuditState,
        after: &AuditState,
    ) -> Result<(), String> {
        let start = health(before, target);
        if start != health(after, target) {
            return Err(format!(
                "unit {weapon} hit unit {target} at tick {tick} and the health of the target changed in the same operation: all damage of a tick must land after the last shot"
            ));
        }
        if self.landed {
            return Err(format!(
                "unit {weapon} fired at unit {target} at tick {tick} after the damage of this tick had landed: every weapon fires before the damage lands"
            ));
        }
        let hits = self.hits.entry(target).or_insert(Hits {
            start: start.unwrap_or(0),
            applied: 0,
            landed: false,
        });
        hits.applied = hits.applied.saturating_add(applied);
        Ok(())
    }

    /// Simultaneous damage, the landing. An operation that lowers the health of a unit that the shots
    /// of the tick hit (or removes it) must leave the health at the start of the shots less the sum of
    /// the `applied` values of all its hits, not below 0.
    fn check_landing(&mut self, before: &AuditState, after: &AuditState) -> Result<(), String> {
        if self.hits.values().all(|hits| hits.landed) || before.raw_healths == after.raw_healths {
            return Ok(());
        }
        let now: BTreeMap<u32, u64> = after
            .raw_healths
            .iter()
            .map(|row| (row.unit, row.current))
            .collect();
        for row in &before.raw_healths {
            let current = now.get(&row.unit).copied().unwrap_or(0);
            if current >= row.current {
                continue;
            }
            let Some(hits) = self.hits.get_mut(&row.unit).filter(|hits| !hits.landed) else {
                continue;
            };
            let expected = hits.start.saturating_sub(hits.applied);
            if current != expected {
                return Err(format!(
                    "unit {} had {} health at the start of the shots of tick {}, its hits applied {} together, and its health after the damage landed is {current}, not {expected}",
                    row.unit, hits.start, self.tick, hits.applied
                ));
            }
            hits.landed = true;
            self.landed = true;
        }
        Ok(())
    }

    /// The end of the tick: no hit of the tick is left without its landing.
    fn check_all_landed(&self, tick: u32) -> Result<(), String> {
        for (target, hits) in &self.hits {
            if !hits.landed && hits.applied > 0 {
                return Err(format!(
                    "the hits of tick {tick} on unit {target} applied {} but the damage never landed",
                    hits.applied
                ));
            }
        }
        Ok(())
    }

    /// Simultaneous damage, the conversions (`land_conversions`): a unit is converted at most once in
    /// a tick; a converter is never converted before it converts; and a unit that converts and is
    /// converted in the same tick converts with a channel that started strictly earlier than the
    /// channel that converts it. All conversions of a tick end in that tick, so the start is earlier
    /// exactly when the channel is longer (`channel` is in ticks). The audit cannot see the channel
    /// of a conversion that the engine dropped (an exact tie, or a later start): the log holds only
    /// the conversions that landed.
    fn record_conversion(
        &mut self,
        tick: u32,
        unit: u32,
        by: u32,
        channel: u64,
    ) -> Result<(), String> {
        if !self.converted.insert(unit) {
            return Err(format!("unit {unit} was converted twice in tick {tick}"));
        }
        if let Some(own) = self.converters.get(&unit)
            && *own <= channel
        {
            return Err(format!(
                "unit {unit} was converted in tick {tick} by unit {by} (a channel of {channel} ticks) and converted another unit in the same tick (a channel of {own} ticks): it converts only when its own channel started strictly earlier"
            ));
        }
        self.converters.insert(by, channel);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // The fields of one `Fired` event.
    fn check_fired(
        &self,
        tick: u32,
        weapon: u32,
        target: u32,
        damage: u64,
        applied: u64,
        reduced: bool,
        armour: Option<(u64, u64)>,
        before: &AuditState,
    ) -> Result<(), String> {
        if self
            .status
            .get(&weapon)
            .is_some_and(|status| status.weapon_blocked(tick))
        {
            return Err(format!(
                "unit {weapon} fired at tick {tick} while a stun or a disabled weapon held its weapon"
            ));
        }
        if self.unpowered_weapon.contains(&weapon) {
            return Err(format!(
                "unit {weapon} fired at tick {tick} while it had no source (powered_by, DisableWeapon)"
            ));
        }
        let health_before = health(before, target)
            .ok_or_else(|| format!("unit {weapon} fired at unit {target}, which has no health"))?;
        let hit = expected_hit(before, weapon, target, damage, armour)?;
        if applied != hit.min(health_before) || reduced != (hit < damage) {
            return Err(format!(
                "unit {weapon} hit unit {target} at tick {tick}: the damage table gives {hit} (damage {damage}, health {health_before}) but the hit applied {applied} (reduced {reduced})"
            ));
        }
        Ok(())
    }

    /// A converter converts before it is converted. This check comes before `check_conversion`: a
    /// converter that was converted earlier in the tick has its new owner in the state, and the
    /// owner check would hide the rule that the engine broke.
    fn check_converter_first(&self, tick: u32, unit: u32, by: u32) -> Result<(), String> {
        if self.converted.contains(&by) {
            return Err(format!(
                "unit {by} converted unit {unit} in tick {tick} after it was converted itself: a converter converts before it is converted"
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // The fields of one `UnitConverted` event, the state and the tables.
    fn check_conversion(
        &self,
        tick: u32,
        unit: u32,
        from: u8,
        to: u8,
        by: u32,
        before: &AuditState,
        tables: &crate::stats::Tables,
    ) -> Result<u64, String> {
        let converter = catalog_unit(before, by).ok_or_else(|| {
            format!("unit {unit} was converted at tick {tick} by the absent unit {by}")
        })?;
        let convert = converter.weapon_convert.as_ref().ok_or_else(|| {
            format!("unit {by} converted unit {unit} but its weapon has no convert rule")
        })?;
        let owner = |id: u32| {
            before
                .raw_units
                .iter()
                .find(|row| row.unit_id == id)
                .map(|row| row.owner_slot)
        };
        if health(before, by) == Some(0)
            || owner(by) != Some(to)
            || owner(unit) != Some(from)
            || from == to
        {
            return Err(format!(
                "unit {by} converted unit {unit} from slot {from} to slot {to} at tick {tick}, but the owners or the health in the state do not agree"
            ));
        }
        let hz = u64::from(before.tick_hz.filter(|hz| *hz > 0).ok_or("no tick rate")?);
        let channel = (convert.channel_ms * hz).div_ceil(1000).max(1);
        let streak = u64::from(self.streaks.get(&(by, unit)).copied().unwrap_or(0));
        // The ticks before this one are in the streak; this tick counts when the target is in reach now.
        let in_reach_now = in_reach(before, converter, by, unit, tables);
        if !in_reach_now {
            return Err(format!(
                "unit {by} converted unit {unit} at tick {tick} but the unit was not in its reach"
            ));
        }
        if streak + 1 < channel {
            return Err(format!(
                "unit {by} converted unit {unit} at tick {tick} after {} ticks in reach; the channel needs {channel}",
                streak + 1
            ));
        }
        Ok(channel)
    }

    /// The end of a tick: count the ticks in a row in which a unit stood in the reach of a converter.
    fn end_of_tick(&mut self, state: &AuditState) -> Result<(), String> {
        let Some(catalog) = &state.catalog else {
            return Ok(());
        };
        if catalog
            .units
            .iter()
            .all(|unit| unit.weapon_convert.is_none())
        {
            return Ok(());
        }
        let mut next = BTreeMap::new();
        let tables = crate::stats::Tables::of(state);
        for converter in &state.raw_units {
            let Some(definition) = catalog_unit(state, converter.unit_id) else {
                continue;
            };
            if definition.weapon_convert.is_none() || health(state, converter.unit_id) == Some(0) {
                continue;
            }
            for other in &state.raw_units {
                if other.unit_id == converter.unit_id {
                    continue;
                }
                if in_reach(state, definition, converter.unit_id, other.unit_id, &tables) {
                    let key = (converter.unit_id, other.unit_id);
                    next.insert(key, self.streaks.get(&key).copied().unwrap_or(0) + 1);
                }
            }
        }
        self.streaks = next;
        Ok(())
    }
}

/// The target is within the reach of the weapon of `converter` (centre distance with the radii of the
/// range mode of the weapon).
fn in_reach(
    state: &AuditState,
    definition: &CatalogUnitAudit,
    converter: u32,
    target: u32,
    tables: &crate::stats::Tables,
) -> bool {
    let (Some(from), Some(to), Some(range), Some(owner)) = (
        position(state, converter),
        position(state, target),
        definition.weapon_range,
        state
            .raw_units
            .iter()
            .find(|row| row.unit_id == converter)
            .map(|row| row.owner_slot),
    ) else {
        return false;
    };
    // API 0.2.31: the range that the owner of the weapon has now.
    let range = tables.f32(
        owner,
        StatKind::WeaponRange,
        &definition.id.to_string(),
        range,
    );
    let radius = |unit: u32| catalog_unit(state, unit).map_or(0.0, |definition| definition.radius);
    let reach = definition
        .weapon_range_mode
        .centre_reach(range, radius(converter), radius(target));
    f64::from(from.distance(to)) <= f64::from(reach) * 1.0001 + 1.0e-4
}

/// The damage of one hit from the table (`resolve_hit` of the engine, read again from the catalog).
fn expected_hit(
    before: &AuditState,
    weapon: u32,
    target: u32,
    damage: u64,
    armour: Option<(u64, u64)>,
) -> Result<u64, String> {
    use turts_rules::damage::{Curve, Hit};
    let catalog = before.catalog.as_ref().ok_or("no catalog")?;
    let Some(table) = &catalog.combat else {
        return Ok(damage);
    };
    let (points, flat) = armour.ok_or("a hit under a damage table has no armour in its event")?;
    let shooter = catalog_unit(before, weapon).ok_or("the weapon unit has no catalog row")?;
    let victim = catalog_unit(before, target).ok_or("the target has no catalog row")?;
    let class = victim.armour.as_ref();
    let mut bonus = 0_u64;
    for row in &shooter.weapon_bonus {
        if class
            .is_some_and(|armour| armour.class == row.against || armour.tags.contains(&row.against))
        {
            bonus = bonus.checked_add(row.add).ok_or("damage bonus overflows")?;
        }
    }
    let cell = table
        .cells
        .iter()
        .find(|cell| {
            shooter.weapon_damage_type.as_ref() == Some(&cell.damage.to_string())
                && class.is_some_and(|armour| armour.class == cell.armour)
        })
        .map_or(Some(turts_rules::Ratio::ONE), |cell| {
            turts_rules::Ratio::new(
                u64::from(cell.ratio.numerator),
                u64::from(cell.ratio.denominator),
            )
        })
        .ok_or("a table cell has a zero denominator")?;
    let ratio = |ratio: turts_mod_api::Ratio| {
        turts_rules::Ratio::new(u64::from(ratio.numerator), u64::from(ratio.denominator))
            .ok_or("a curve ratio has a zero denominator")
    };
    let curve = match table.curve {
        turts_mod_api::ArmourCurve::None => Curve::None,
        turts_mod_api::ArmourCurve::Ratio { k } => Curve::Ratio { k: ratio(k)? },
        turts_mod_api::ArmourCurve::Percent { per_point, cap } => Curve::Percent {
            per_point: ratio(per_point)?,
            cap: ratio(cap)?,
        },
    };
    Hit {
        base: damage,
        bonus,
        cell,
        curve,
        points,
        flat,
        minimum: table.minimum,
    }
    .resolve()
    .ok_or_else(|| "the damage of a hit overflows".to_string())
}

fn check_field_repair(
    unit: u32,
    amount: u64,
    before: &AuditState,
    after: &AuditState,
) -> Result<(), String> {
    let max = catalog_unit(after, unit)
        .and_then(|definition| definition.max_health)
        .ok_or_else(|| {
            format!(
                "unit {unit} was repaired by a field but the catalog has no maximum health for it"
            )
        })?;
    // API 0.2.31: the maximum that research gives to the owner of the unit.
    let max = crate::stats::max_health(&crate::stats::Tables::of(before), before, unit, max);
    let (Some(was), Some(now)) = (health(before, unit), health(after, unit)) else {
        return Err(format!(
            "unit {unit} was repaired by a field and has no health in the state"
        ));
    };
    if now > max || was.saturating_add(amount) != now || amount == 0 {
        return Err(format!(
            "a field repaired unit {unit} by {amount}: health {was} then {now}, maximum {max}"
        ));
    }
    Ok(())
}

/// `WeaponRange` and `WeaponCooldown` (API 0.2.31): a shot is fired from inside the range that the
/// owner of the weapon has, and the weapon waits the cooldown that its owner has. The tables are those of
/// the state before the shot (a technology that completes later in the tick does not count).
fn check_fire_stats(
    weapon: u32,
    target: u32,
    before: &AuditState,
    after: &AuditState,
    tables: &crate::stats::Tables,
) -> Result<(), String> {
    let Some((owner, content, definition)) = crate::stats::unit_info(before, weapon) else {
        return Ok(());
    };
    if let (Some(base), Some(from), Some(to)) = (
        definition.weapon_range,
        position(before, weapon),
        position(before, target),
    ) {
        let range = tables.f32(owner, StatKind::WeaponRange, content, base);
        let radius =
            |unit: u32| catalog_unit(before, unit).map_or(0.0, |definition| definition.radius);
        let reach =
            definition
                .weapon_range_mode
                .centre_reach(range, radius(weapon), radius(target));
        let distance = f64::from(from.distance(to));
        if distance > f64::from(reach) * 1.0001 + 1.0e-4 {
            return Err(format!(
                "unit {weapon} ({content}) of slot {owner} fired at unit {target} from {distance}; its reach is {reach} (range {range})"
            ));
        }
    }
    if let (Some(base), Some(hz)) = (
        definition.weapon_cooldown_ms,
        before.tick_hz.filter(|hz| *hz > 0),
    ) {
        let ms = tables.u64(owner, StatKind::WeaponCooldown, content, None, None, base);
        let want = (u128::from(ms) * u128::from(hz)).div_ceil(1000);
        let got = after
            .raw_weapons
            .iter()
            .find(|row| row.unit == weapon)
            .map(|row| u128::from(row.cooldown));
        if got != Some(want) {
            return Err(format!(
                "unit {weapon} ({content}) of slot {owner} fired and waits {got:?} ticks; its cooldown of {ms} ms is {want} ticks"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod conversion_rule_tests {
    use super::*;

    fn rules() -> CombatRules {
        CombatRules {
            status: BTreeMap::new(),
            tick: 10,
            unpowered_weapon: BTreeSet::new(),
            unpowered_production: BTreeSet::new(),
            streaks: BTreeMap::new(),
            hits: BTreeMap::new(),
            landed: false,
            converted: BTreeSet::new(),
            converters: BTreeMap::new(),
        }
    }

    /// Red when the rule is dropped: unit 1 converts unit 3 (channel 30), then unit 3 is converted by
    /// unit 2 (channel 20) and unit 4 (channel 30, an exact tie), or by unit 5 (channel 40).
    #[test]
    fn a_converter_that_is_converted_needs_the_strictly_longer_channel() {
        let mut ok = rules();
        ok.record_conversion(10, 3, 1, 30).unwrap();
        ok.record_conversion(10, 1, 2, 20)
            .expect("1 started earlier than 2");
        let mut tie = rules();
        tie.record_conversion(10, 3, 1, 30).unwrap();
        let _ = tie
            .record_conversion(10, 1, 2, 30)
            .expect_err("an exact tie");
        let mut later = rules();
        later.record_conversion(10, 3, 1, 30).unwrap();
        later
            .record_conversion(10, 1, 5, 40)
            .expect_err("1 started later than 5");
    }

    /// Red when a unit can be converted twice, or when a converter converts after it was converted.
    #[test]
    fn a_unit_is_converted_once_and_a_converter_converts_first() {
        let mut twice = rules();
        twice.record_conversion(10, 3, 1, 30).unwrap();
        twice
            .record_conversion(10, 3, 2, 30)
            .expect_err("converted twice");
        let mut order = rules();
        order.record_conversion(10, 1, 2, 30).unwrap();
        order
            .check_converter_first(10, 4, 1)
            .expect_err("1 was converted first");
        order
            .check_converter_first(10, 4, 3)
            .expect("3 was not converted");
    }
}
