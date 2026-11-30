//! Portable M3 validation, kept separate from typed reference resolution.

use std::collections::{BTreeMap, BTreeSet};

use turts_mod_api::content::{ContentCatalog, ResolvedEffect, ResolvedItemStack};
use turts_mod_api::{ContentId, Manifest, ModError, PackageId};

use crate::content::{check_finite_positive, error};

/// API 0.2.25, G11: each `requires` entry of a recipe is a unit or a technology of the merged
/// catalog, is not the output of the recipe itself (the first one could never be made), and is
/// named once.
fn validate_requires(manifest: &Manifest, catalog: &ContentCatalog) -> Result<(), ModError> {
    for recipe in catalog.production.values() {
        let file = catalog
            .source_files
            .get(&recipe.id)
            .map_or("content", String::as_str);
        let mut seen = BTreeSet::new();
        for (index, required) in recipe.requires.iter().enumerate() {
            let path = format!("requires[{index}]");
            let fail =
                |message: String| ModError::new(&manifest.id, &path, message).with_file(file);
            if !catalog.units.contains_key(required) && !catalog.technologies.contains_key(required)
            {
                return Err(fail(format!(
                    "`{required}` is neither a unit nor a technology"
                )));
            }
            if *required == recipe.output_unit {
                return Err(fail(format!(
                    "`{required}` is the output of the recipe: it could never be made"
                )));
            }
            if !seen.insert(required) {
                return Err(fail(format!("second entry for `{required}`")));
            }
        }
    }
    Ok(())
}

/// API 0.2.31: the rules of one `StatModifier`. The unit type must have the capability that the stat
/// belongs to, `recipe` and `resource` are allowed only for the stats that take them and must name a
/// recipe of the unit and a resource of that recipe or unit, and the operation must change something.
fn check_stat_modifier(
    origin: &PackageId,
    file: &str,
    index: usize,
    catalog: &ContentCatalog,
    effect: &ResolvedEffect,
) -> Result<(), ModError> {
    use turts_mod_api::{StatKind, StatOp};
    let ResolvedEffect::StatModifier {
        stat,
        unit,
        recipe,
        resource,
        op,
    } = effect
    else {
        return Ok(());
    };
    let fail = |field: &str, message: &str| {
        error(origin, file, &format!("effects[{index}].{field}"), message)
    };
    let Some(definition) = catalog.units.get(unit) else {
        return Err(fail("unit", "the unit type does not exist"));
    };
    let (has, need) = match stat {
        StatKind::MoveSpeed => (definition.movement.is_some(), "movement"),
        StatKind::SightRadius => (definition.vision.is_some(), "vision"),
        StatKind::MaxHealth => (definition.health.is_some(), "health"),
        StatKind::WeaponRange | StatKind::WeaponCooldown => (definition.weapon.is_some(), "weapon"),
        StatKind::ProductionTime | StatKind::RecipeCost => (
            definition.producer.is_some() || definition.constructor.is_some(),
            "producer or constructor",
        ),
        StatKind::SupplyProvided => (!definition.provides.is_empty(), "provides"),
        StatKind::BuildRadius => (definition.build_area.is_some(), "build_area"),
        StatKind::GatherRate => (definition.gatherer.is_some(), "gatherer"),
        StatKind::CarryAmount => (definition.inventory.is_some(), "inventory"),
        StatKind::RepairRate => (definition.repairer.is_some(), "repairer"),
    };
    if !has {
        return Err(fail(
            "unit",
            &format!("the stat {stat:?} needs a unit type with `{need}`"),
        ));
    }
    match *op {
        StatOp::Add(0) | StatOp::Percent(0) => {
            return Err(fail("op", "an operation of 0 changes nothing"));
        }
        StatOp::Percent(percent) if !(-100..=1000).contains(&percent) => {
            return Err(fail("op", "Percent must be from -100 to 1000"));
        }
        StatOp::Add(add) if add.unsigned_abs() > 1_000_000_000_000 => {
            return Err(fail(
                "op",
                "Add must be from -1000000000000 to 1000000000000",
            ));
        }
        _ => {}
    }
    if let Some(recipe) = recipe {
        if !stat.takes_recipe() {
            return Err(fail(
                "recipe",
                "only ProductionTime and RecipeCost take a recipe",
            ));
        }
        let listed = definition
            .producer
            .as_ref()
            .is_some_and(|producer| producer.recipes.contains(recipe))
            || definition
                .constructor
                .as_ref()
                .is_some_and(|constructor| constructor.buildings.contains(recipe));
        if !listed {
            return Err(fail(
                "recipe",
                "the recipe is not a recipe of this producer or constructor",
            ));
        }
        if *stat == StatKind::RecipeCost
            && catalog.production.get(recipe).is_some_and(|production| {
                production.payment == turts_mod_api::PaymentPolicy::ChargeOverTime
            })
        {
            return Err(fail(
                "recipe",
                "RecipeCost cannot change a recipe that pays over time (its cost is read in each tick)",
            ));
        }
    }
    if let Some(resource) = resource {
        if !stat.takes_resource() {
            return Err(fail(
                "resource",
                "only SupplyProvided and RecipeCost take a resource",
            ));
        }
        let known = match stat {
            StatKind::SupplyProvided => definition
                .provides
                .iter()
                .any(|row| ContentId::parse(&row.resource).is_ok_and(|id| id == *resource)),
            _ => {
                let costs = |id: &ContentId| {
                    catalog.production.get(id).is_some_and(|production| {
                        production
                            .costs
                            .iter()
                            .any(|cost| cost.resource == *resource)
                    })
                };
                match recipe {
                    Some(recipe) => costs(recipe),
                    None => definition
                        .producer
                        .iter()
                        .flat_map(|producer| producer.recipes.iter())
                        .chain(
                            definition
                                .constructor
                                .iter()
                                .flat_map(|constructor| constructor.buildings.iter()),
                        )
                        .any(costs),
                }
            }
        };
        if !known {
            return Err(fail(
                "resource",
                "the unit (or the recipe) has no cost or supply row of this resource",
            ));
        }
    }
    Ok(())
}

/// Portable rules for API 0.2.1. Keep this separate from reference resolution so the
/// frozen public catalog validator continues to serve API 0.2 callers.
pub(crate) fn validate_m3(manifest: &Manifest, catalog: &ContentCatalog) -> Result<(), ModError> {
    crate::operating_validation::validate(manifest, catalog)?;
    validate_requires(manifest, catalog)?;
    let origin = PackageId(manifest.id.clone());
    for unit in catalog.units.values() {
        let file = catalog
            .source_files
            .get(&unit.id)
            .map(String::as_str)
            .unwrap_or("content");
        if let Some(extractor) = &unit.extractor {
            check_finite_positive(
                &origin,
                file,
                "extractor.interaction_range",
                extractor.interaction_range,
                true,
            )?;
        }
        if let Some(inserter) = &unit.inserter {
            check_finite_positive(&origin, file, "inserter.reach", inserter.reach, true)?;
        }
        if let Some(weapon) = &unit.weapon {
            check_finite_positive(&origin, file, "weapon.range", weapon.range, true)?;
        }
    }
    for recipe in catalog.recipes.values() {
        let file = catalog
            .source_files
            .get(&recipe.id)
            .map(String::as_str)
            .unwrap_or("content");
        for (field, stacks) in [("inputs", &recipe.inputs), ("outputs", &recipe.outputs)] {
            if stacks.is_empty() {
                return Err(error(&origin, file, field, "must not be empty"));
            }
            for (index, stack) in stacks.iter().enumerate() {
                if stack.amount == 0 {
                    return Err(error(
                        &origin,
                        file,
                        &format!("{field}[{index}].amount"),
                        "must be positive",
                    ));
                }
                if catalog.resources.get(&stack.item).is_none_or(|resource| {
                    resource.kind != turts_mod_api::schema::ResourceKind::Item
                }) {
                    return Err(error(
                        &origin,
                        file,
                        &format!("{field}[{index}].item"),
                        "recipe stacks must name Item resources",
                    ));
                }
            }
        }
        if recipe.duration_ms == 0 {
            return Err(error(&origin, file, "duration_ms", "must be positive"));
        }
        for (name, ratio) in [
            ("running", recipe.cancel_refunds.running),
            ("output_blocked", recipe.cancel_refunds.output_blocked),
        ] {
            if ratio.denominator == 0 || ratio.numerator > ratio.denominator {
                return Err(error(
                    &origin,
                    file,
                    &format!("cancel_refunds.{name}"),
                    "denominator must be positive and numerator must not exceed it",
                ));
            }
        }
    }
    for technology in catalog.technologies.values() {
        let file = catalog
            .source_files
            .get(&technology.id)
            .map(String::as_str)
            .unwrap_or("content");
        for (index, prerequisite) in technology.prerequisites.iter().enumerate() {
            if !catalog.technologies.contains_key(prerequisite) {
                return Err(error(
                    &origin,
                    file,
                    &format!("prerequisites[{index}]"),
                    format!("unknown technology `{prerequisite}`"),
                ));
            }
        }
        if technology.duration_ms == 0 {
            return Err(error(&origin, file, "duration_ms", "must be positive"));
        }
        let mut seen = BTreeSet::new();
        for (index, cost) in technology.costs.iter().enumerate() {
            let field = format!("costs[{index}]");
            if cost.amount == 0 {
                return Err(error(
                    &origin,
                    file,
                    &format!("{field}.amount"),
                    "must be positive",
                ));
            }
            let expected_kind = match cost.source {
                turts_mod_api::schema::CostSource::SlotBalance => {
                    turts_mod_api::schema::ResourceKind::Balance
                }
                turts_mod_api::schema::CostSource::ProducerInventory => {
                    turts_mod_api::schema::ResourceKind::Item
                }
            };
            if catalog
                .resources
                .get(&cost.resource)
                .is_none_or(|resource| resource.kind != expected_kind)
            {
                return Err(error(
                    &origin,
                    file,
                    &format!("{field}.resource"),
                    "cost resource kind does not match its source",
                ));
            }
            if !seen.insert((cost.source, cost.resource.clone())) {
                return Err(error(
                    &origin,
                    file,
                    &field,
                    "duplicate cost source and resource",
                ));
            }
        }
        for (name, ratio) in [
            ("queued", technology.cancel_refunds.queued),
            ("running", technology.cancel_refunds.running),
            ("output_blocked", technology.cancel_refunds.output_blocked),
        ] {
            if ratio.denominator == 0 || ratio.numerator > ratio.denominator {
                return Err(error(
                    &origin,
                    file,
                    &format!("cancel_refunds.{name}"),
                    "denominator must be positive and numerator must not exceed it",
                ));
            }
        }
        if technology.payment == turts_mod_api::schema::PaymentPolicy::ReserveThenCharge
            && technology.cancel_refunds.queued
                != (turts_mod_api::schema::RefundRatio {
                    numerator: 1,
                    denominator: 1,
                })
        {
            return Err(error(
                &origin,
                file,
                "cancel_refunds.queued",
                "ReserveThenCharge queued refund must be 1/1",
            ));
        }
    }
    for unit in catalog.units.values() {
        let unit_file = catalog
            .source_files
            .get(&unit.id)
            .map(String::as_str)
            .unwrap_or("content");
        if let Some(station) = &unit.research {
            if station.queue_capacity == 0 {
                return Err(error(
                    &origin,
                    unit_file,
                    "research.queue_capacity",
                    "must be positive",
                ));
            }
            if station.technologies.is_empty() {
                return Err(error(
                    &origin,
                    unit_file,
                    "research.technologies",
                    "must not be empty",
                ));
            }
            for (index, technology_id) in station.technologies.iter().enumerate() {
                let technology = catalog.technologies.get(technology_id).ok_or_else(|| {
                    error(
                        &origin,
                        unit_file,
                        &format!("research.technologies[{index}]"),
                        format!("unknown technology `{technology_id}`"),
                    )
                })?;
                for cost in &technology.costs {
                    if cost.source == turts_mod_api::schema::CostSource::ProducerInventory
                        && !unit
                            .inventory
                            .as_ref()
                            .is_some_and(|inventory| inventory.accepts.contains(&cost.resource))
                    {
                        let file = catalog
                            .source_files
                            .get(&unit.id)
                            .map(String::as_str)
                            .unwrap_or("content");
                        return Err(error(
                            &origin,
                            file,
                            "research.technologies",
                            "ProducerInventory cost must be accepted by the station inventory",
                        ));
                    }
                }
            }
        }
    }
    for unit in catalog.units.values() {
        let file = catalog
            .source_files
            .get(&unit.id)
            .map(String::as_str)
            .unwrap_or("content");
        let fail = |field: &str, message: &str| error(&origin, file, field, message);
        if let Some(inserter) = &unit.inserter {
            if inserter.swing_ms == 0 {
                return Err(fail("inserter.swing_ms", "must be positive"));
            }
            if inserter.return_ms == 0 {
                return Err(fail("inserter.return_ms", "must be positive"));
            }
        }
        if unit.inserter.is_some() && unit.inventory.is_none() {
            return Err(fail(
                "inserter.inventory",
                "inserter requires a hand inventory",
            ));
        }
        if unit.extractor.is_some() && unit.inventory.is_none() {
            return Err(fail(
                "extractor.inventory",
                "extractor requires a main inventory",
            ));
        }
        if unit.extractor.is_some() && unit.movement.is_some() {
            return Err(fail("extractor", "extractors must be static"));
        }
        if let Some(output) = &unit.output_inventory {
            if output.capacity == 0 {
                return Err(fail("output_inventory.capacity", "must be positive"));
            }
            let mut seen = BTreeSet::new();
            for (index, item) in output.accepts.iter().enumerate() {
                if catalog.resources.get(item).is_none_or(|resource| {
                    resource.kind != turts_mod_api::schema::ResourceKind::Item
                }) {
                    return Err(fail(
                        &format!("output_inventory.accepts[{index}]"),
                        "must name an Item resource",
                    ));
                }
                if !seen.insert(item) {
                    return Err(fail(
                        &format!("output_inventory.accepts[{index}]"),
                        "duplicate accepted item",
                    ));
                }
            }
        }
        if let Some(conveyor) = &unit.conveyor {
            if unit.movement.is_some() {
                return Err(fail("conveyor", "conveyor pieces must be static"));
            }
            if !(1..=16).contains(&conveyor.slots_per_piece) {
                return Err(fail("conveyor.slots_per_piece", "must be between 1 and 16"));
            }
            let mut seen = BTreeSet::new();
            for (index, item) in conveyor.accepts.iter().enumerate() {
                if catalog.resources.get(item).is_none_or(|resource| {
                    resource.kind != turts_mod_api::schema::ResourceKind::Item
                }) {
                    return Err(fail(
                        &format!("conveyor.accepts[{index}]"),
                        "must name an Item resource",
                    ));
                }
                if !seen.insert(item) {
                    return Err(fail(
                        &format!("conveyor.accepts[{index}]"),
                        "duplicate accepted item",
                    ));
                }
            }
        }
        if let Some(machine) = &unit.machine {
            let recipe = catalog
                .recipes
                .get(&machine.recipe)
                .ok_or_else(|| fail("machine.recipe", "machine recipe does not exist"))?;
            let input = unit
                .inventory
                .as_ref()
                .ok_or_else(|| fail("machine.inventory", "machine requires an input inventory"))?;
            let output = unit
                .output_inventory
                .as_ref()
                .ok_or_else(|| fail("output_inventory", "machine requires an output inventory"))?;
            for (index, stack) in recipe.inputs.iter().enumerate() {
                if catalog
                    .resources
                    .get(&stack.item)
                    .is_none_or(|r| r.kind != turts_mod_api::schema::ResourceKind::Item)
                {
                    return Err(fail(
                        &format!("machine.recipe.inputs[{index}].item"),
                        "machine inputs must be Item resources",
                    ));
                }
                if !input.accepts.contains(&stack.item) {
                    return Err(fail(
                        &format!("inventory.accepts[{index}]"),
                        "machine input item is not accepted",
                    ));
                }
            }
            let input_sum =
                checked_stack_sum(&origin, file, "machine.recipe.inputs", &recipe.inputs)?;
            if input_sum > u128::from(input.capacity) {
                return Err(fail(
                    "inventory.capacity",
                    "machine inputs exceed input capacity",
                ));
            }
            for (index, stack) in recipe.outputs.iter().enumerate() {
                if catalog
                    .resources
                    .get(&stack.item)
                    .is_none_or(|r| r.kind != turts_mod_api::schema::ResourceKind::Item)
                {
                    return Err(fail(
                        &format!("machine.recipe.outputs[{index}].item"),
                        "machine outputs must be Item resources",
                    ));
                }
                if !output.accepts.contains(&stack.item) {
                    return Err(fail(
                        &format!("output_inventory.accepts[{index}]"),
                        "machine output item is not accepted",
                    ));
                }
            }
            let output_sum =
                checked_stack_sum(&origin, file, "machine.recipe.outputs", &recipe.outputs)?;
            if output_sum > u128::from(output.capacity) {
                return Err(fail(
                    "output_inventory.capacity",
                    "machine outputs exceed output capacity",
                ));
            }
            if unit.movement.is_some() {
                return Err(fail("machine", "machines must be static"));
            }
        }
        // Design 6.10 row K7 (lifted): a unit with `health` and no `removal` is the combination
        // `health without removal` of the version table (API 0.2.4). The row refuses it for an
        // older edition and `UNBUILT_FEATURES` holds it back until `L-DES` builds it.
        if unit.health.is_some_and(|health| health.max == 0) {
            return Err(fail("health.max", "must be positive"));
        }
        if let Some(weapon) = &unit.weapon
            && let Some(ammo) = &weapon.ammo
            && !unit
                .inventory
                .as_ref()
                .is_some_and(|inventory| inventory.accepts.contains(&ammo.item))
        {
            return Err(fail(
                "weapon.ammo.item",
                "weapon ammo item must be accepted by the inventory",
            ));
        }
        let mut work = Vec::new();
        if unit.gatherer.is_some() {
            work.push("gatherer");
        }
        if unit.producer.is_some() {
            work.push("producer");
        }
        if unit.machine.is_some() {
            work.push("machine");
        }
        if unit.research.is_some() {
            work.push("research");
        }
        if unit.extractor.is_some() {
            work.push("extractor");
        }
        if unit.inserter.is_some() {
            work.push("inserter");
        }
        if unit.conveyor.is_some() {
            work.push("conveyor");
        }
        // API 0.2.20: a weapon beside `producer` is allowed (the combination row
        // `weapon beside producer` of the version table). The weapon keeps its own state
        // (`Weapons`, the cooldown and the ammo) and the producer keeps its queue, so the two
        // never share a queue. A weapon beside any other work capability is still refused.
        if unit.weapon.is_some() && unit.producer.is_none() {
            work.push("weapon");
        }
        // API 0.2.4, row K1: `constructor` is not in this list, because the resolved unit does not
        // hold it: it is allowed beside `producer` and beside nothing else, and
        // `mp1_validation.rs` checks that on the parsed unit.
        if work.len() > 1 {
            return Err(fail(work[1], "a unit may have at most one work capability"));
        }
        // Design 6.10 row K8 (lifted): a unit with a queue and `removal` is the combination
        // `removal with a queue` of the version table (API 0.2.4); see row K7 above.
    }
    for production in catalog.production.values() {
        let output = catalog.units.get(&production.output_unit).ok_or_else(|| {
            let file = catalog
                .source_files
                .get(&production.id)
                .map(String::as_str)
                .unwrap_or("content");
            error(
                &origin,
                file,
                "output_unit",
                "production output unit does not exist",
            )
        })?;
        // API 0.2.28 (G7): a constructor gives the facing of an arm (the order carries it), so an
        // arm is a construction output. A producer has no facing to give.
        if output.inserter.is_some()
            && !catalog.units.values().any(|unit| {
                unit.constructor
                    .as_ref()
                    .is_some_and(|constructor| constructor.buildings.contains(&production.id))
            })
        {
            let file = catalog
                .source_files
                .get(&production.id)
                .map(String::as_str)
                .unwrap_or("content");
            return Err(error(
                &origin,
                file,
                "output_unit",
                "production output cannot declare an inserter because a producer has no facing to give; a constructor can build it",
            ));
        }
    }
    for tech in catalog.technologies.values() {
        let file = catalog
            .source_files
            .get(&tech.id)
            .map(String::as_str)
            .unwrap_or("content");
        for (index, effect) in tech.effects.iter().enumerate() {
            if let ResolvedEffect::StatModifier { .. } = effect {
                check_stat_modifier(&origin, file, index, catalog, effect)?;
                continue;
            }
            let ResolvedEffect::WeaponModifier { unit, .. } = effect else {
                if let ResolvedEffect::ArmourModifier { unit, .. } = effect
                    && !catalog
                        .units
                        .get(unit)
                        .is_some_and(|definition| definition.armour.is_some())
                {
                    return Err(error(
                        &origin,
                        file,
                        &format!("effects[{index}].unit"),
                        "armour modifier target must name a unit with armour",
                    ));
                }
                continue;
            };
            if !catalog
                .units
                .get(unit)
                .is_some_and(|definition| definition.weapon.is_some())
            {
                return Err(error(
                    &origin,
                    file,
                    &format!("effects[{index}].unit"),
                    "weapon modifier target must name a unit with a weapon",
                ));
            }
        }
    }
    check_prerequisite_cycles(&origin, catalog)?;
    let item_count = catalog
        .resources
        .values()
        .filter(|resource| resource.kind == turts_mod_api::schema::ResourceKind::Item)
        .count();
    if item_count > usize::from(u16::MAX) {
        let Some(excess) = catalog
            .resources
            .iter()
            .filter(|(_, resource)| resource.kind == turts_mod_api::schema::ResourceKind::Item)
            .nth(usize::from(u16::MAX))
            .map(|(id, _)| id)
        else {
            return Err(error(&origin, "content", "id", "item count exceeds 65535"));
        };
        let file = catalog
            .source_files
            .get(excess)
            .map(String::as_str)
            .unwrap_or("content");
        return Err(error(&origin, file, "id", "item count exceeds 65535"));
    }
    Ok(())
}

fn checked_stack_sum(
    origin: &PackageId,
    file: &str,
    field: &str,
    stacks: &[ResolvedItemStack],
) -> Result<u128, ModError> {
    stacks.iter().try_fold(0u128, |sum, stack| {
        sum.checked_add(u128::from(stack.amount)).ok_or_else(|| {
            error(
                origin,
                file,
                field,
                "item count sum exceeds the supported range",
            )
        })
    })
}

fn check_prerequisite_cycles(origin: &PackageId, catalog: &ContentCatalog) -> Result<(), ModError> {
    fn visit(
        id: &ContentId,
        catalog: &ContentCatalog,
        marks: &mut BTreeMap<ContentId, u8>,
    ) -> bool {
        match marks.get(id).copied() {
            Some(1) => return false,
            Some(2) => return true,
            _ => {}
        }
        marks.insert(id.clone(), 1);
        if let Some(technology) = catalog.technologies.get(id) {
            for prerequisite in &technology.prerequisites {
                if !visit(prerequisite, catalog, marks) {
                    return false;
                }
            }
        }
        marks.insert(id.clone(), 2);
        true
    }
    let mut marks = BTreeMap::new();
    for technology in catalog.technologies.values() {
        if !visit(&technology.id, catalog, &mut marks) {
            let file = catalog
                .source_files
                .get(&technology.id)
                .map(String::as_str)
                .unwrap_or("content");
            return Err(error(
                origin,
                file,
                "prerequisites",
                "technology prerequisites contain a cycle",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use crate::archive::PackageArchive;
    use crate::content::validate_content_with_m3;
    use crate::pack::pack_files;
    use turts_mod_api::SourceDef;

    fn read(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(root, &path, files);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                files.insert(name.to_string(), std::fs::read(&path).unwrap());
            }
        }
    }

    fn sources<T>(files: Vec<(String, T)>) -> Vec<SourceDef<T>> {
        files
            .into_iter()
            .map(|(file, value)| SourceDef { file, value })
            .collect()
    }

    /// The M3 rules `health requires removal` and `a unit with a queue cannot be removed` are
    /// lifted (design 6.10 rows K7 and K8, `L0-API2`). The package `val1` holds both cases: the
    /// `hauler` has no `health`, the `command_center` has a queue and a `removal`; the edit takes
    /// the `removal` from the `tank`, which has `health`. `PackageArchive::content` refuses the
    /// package before it reaches this validation (the version rows and the `UNBUILT` lines come
    /// first), so the test calls the validation on the parsed files: it is red when either rule is
    /// back.
    #[test]
    fn the_two_lifted_m3_rules_are_gone() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/val1/base");
        let mut files = BTreeMap::new();
        read(&root, &root, &mut files);
        let tank = String::from_utf8(files["units/tank.ron"].clone()).unwrap();
        let without_removal =
            tank.replace("removal: Some((by_command: false, contents: Destroy)),", "");
        assert_ne!(tank, without_removal, "the edit takes the removal away");
        files.insert("units/tank.ron".into(), without_removal.into_bytes());
        let package = PackageArchive::parse(&pack_files(&files).unwrap()).unwrap();
        let catalog = validate_content_with_m3(
            &package.id(),
            sources(package.resources().unwrap()),
            sources(package.units().unwrap()),
            sources(package.nodes().unwrap()),
            sources(package.production().unwrap()),
            sources(package.recipes().unwrap()),
            sources(package.technologies().unwrap()),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let tank = &catalog.units[&turts_mod_api::ContentId::new(&package.id(), "tank")];
        assert!(tank.health.is_some() && tank.removal.is_none());
        let centre =
            &catalog.units[&turts_mod_api::ContentId::new(&package.id(), "command_center")];
        assert!(centre.producer.is_some() && centre.removal.is_some());
        super::validate_m3(&package.manifest, &catalog).unwrap_or_else(|error| panic!("{error}"));
    }
}
