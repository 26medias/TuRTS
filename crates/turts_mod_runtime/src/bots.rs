//! Portable bot validation. A client need not link a profile's host controller factory.
use crate::content::{error, local_id};
use std::collections::{BTreeMap, BTreeSet};
use turts_mod_api::{
    BotDef, BotGoalAction, BotRecipeKind, BotValue, Capability, ContentCatalog, ContentId,
    MAX_VARIATION_DELAY_MS, MAX_VARIATION_PERCENT, ModError, PackageId,
};

/// The features of API 0.2.29 that a bot profile uses and that a raw-file walk cannot see,
/// because the file reader drops the name of an enum variant (`version_table.rs`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BotFeatures {
    /// A recipe of the kind `Research`, or the goal `Research`.
    pub research: bool,
    /// A `Gather` goal with `workers`.
    pub gather_workers: bool,
    /// An `EnsureSupply` goal with `include_pending: true`.
    pub supply_pending: bool,
}

impl BotFeatures {
    pub(crate) fn of(bots: &[(String, BotDef)]) -> Self {
        let mut features = Self::default();
        for (_, bot) in bots {
            let k = &bot.knowledge;
            features.research |= k.recipes.iter().any(|r| r.kind == BotRecipeKind::Research)
                || k.opening
                    .iter()
                    .chain(&k.recovery)
                    .any(|g| matches!(g.action, BotGoalAction::Research { .. }));
            for goal in k.opening.iter().chain(&k.recovery) {
                match &goal.action {
                    BotGoalAction::Gather { workers, .. } => {
                        features.gather_workers |= workers.is_some()
                    }
                    BotGoalAction::EnsureSupply {
                        include_pending, ..
                    } => features.supply_pending |= *include_pending,
                    _ => {}
                }
            }
        }
        features
    }
}

const MAX_CONFIG_DEPTH: usize = 16;
const MAX_CONFIG_ITEMS: usize = 4096;
const MAX_CONFIG_BYTES: usize = 65536;

/// Validate profiles against their complete available catalog. References remain portable.
/// Factory-specific configuration is validated later by the host registry.
pub fn validate_bots(
    origin: &PackageId,
    sources: Vec<(String, BotDef)>,
    catalog: &ContentCatalog,
) -> Result<BTreeMap<ContentId, BotDef>, ModError> {
    let mut result = BTreeMap::new();
    for (file, bot) in sources {
        let id = local_id(origin, &file, &bot.id)?;
        if catalog.bots.contains_key(&id)
            || catalog.source_files.contains_key(&id)
            || result.contains_key(&id)
            || catalog.units.contains_key(&id)
            || catalog.production.contains_key(&id)
            || catalog.resources.contains_key(&id)
            || catalog.orders.contains_key(&id)
        {
            return Err(error(origin, &file, "id", "duplicate content id"));
        }
        validate_bot(origin, &file, &bot, catalog)?;
        result.insert(id, bot);
    }
    Ok(result)
}

fn validate_bot(
    origin: &PackageId,
    file: &str,
    bot: &BotDef,
    catalog: &ContentCatalog,
) -> Result<(), ModError> {
    let fail = |path: &str, message: &str| error(origin, file, path, message);
    if bot.name.trim().is_empty() {
        return Err(fail("name", "must not be empty"));
    }
    if bot.decision_ms == 0 {
        return Err(fail("decision_ms", "must be positive"));
    }
    if bot.variation.start_delay_ms > MAX_VARIATION_DELAY_MS {
        return Err(fail(
            "variation.start_delay_ms",
            &format!("must be at most {MAX_VARIATION_DELAY_MS} (two minutes)"),
        ));
    }
    if bot.variation.squad_size_percent > MAX_VARIATION_PERCENT {
        return Err(fail(
            "variation.squad_size_percent",
            &format!("must be at most {MAX_VARIATION_PERCENT}"),
        ));
    }
    if bot.controllers.is_empty() || bot.controllers.len() > 32 {
        return Err(fail("controllers", "must contain 1 to 32 instances"));
    }
    let mut keys = BTreeSet::new();
    for (i, c) in bot.controllers.iter().enumerate() {
        let path = format!("controllers[{i}]");
        key(origin, file, &format!("{path}.key"), &c.key, &mut keys)?;
        reference(origin, file, &format!("{path}.factory"), &c.factory)?;
        let mut count = 0;
        let mut bytes = 0;
        validate_value(
            origin,
            file,
            &format!("{path}.config"),
            &c.config,
            0,
            &mut count,
            &mut bytes,
        )?;
        let encoded_bytes = serde_json::to_vec(&c.config)
            .map_err(|_| fail(&format!("{path}.config"), "configuration cannot be encoded"))?
            .len();
        if encoded_bytes > MAX_CONFIG_BYTES {
            return Err(fail(
                &format!("{path}.config"),
                "encoded configuration exceeds 65536 bytes",
            ));
        }
        if c.quota.queries == 0
            || c.quota.candidates == 0
            || c.quota.rows == 0
            || c.quota.proposals == 0
        {
            return Err(fail(
                &format!("{path}.quota"),
                "all quota dimensions must be positive",
            ));
        }
    }
    let k = &bot.knowledge;
    let mut roles = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (i, role) in k.roles.iter().enumerate() {
        let path = format!("knowledge.roles[{i}]");
        key(origin, file, &format!("{path}.key"), &role.key, &mut seen)?;
        if role.units.is_empty() {
            return Err(fail(&format!("{path}.units"), "must not be empty"));
        }
        let mut types = BTreeSet::new();
        for (j, unit) in role.units.iter().enumerate() {
            let field = format!("{path}.units[{j}]");
            let id = reference(origin, file, &field, unit)?;
            if !types.insert(id.clone()) {
                return Err(fail(&field, "duplicate unit reference"));
            }
            let definition = catalog
                .units
                .get(&id)
                .ok_or_else(|| fail(&field, "unknown unit"))?;
            for cap in &role.requires {
                if !has_capability(definition, *cap) {
                    return Err(fail(
                        &field,
                        "unit does not satisfy the required capability",
                    ));
                }
            }
        }
        roles.insert(role.key.as_str(), role);
    }
    let mut orders = BTreeMap::new();
    seen.clear();
    for (i, binding) in k.orders.iter().enumerate() {
        let path = format!("knowledge.orders[{i}]");
        key(
            origin,
            file,
            &format!("{path}.key"),
            &binding.key,
            &mut seen,
        )?;
        let role = roles.get(binding.actor_role.as_str()).ok_or_else(|| {
            unknown_role(
                origin,
                file,
                &format!("{path}.actor_role"),
                &binding.actor_role,
                &roles,
            )
        })?;
        let id = reference(origin, file, &format!("{path}.order"), &binding.order)?;
        let order = catalog
            .orders
            .get(&id)
            .ok_or_else(|| fail(&format!("{path}.order"), "unknown order"))?;
        for unit in &role.units {
            let def = &catalog.units[&ContentId::parse(unit).expect("validated reference")];
            let required = match order.behaviour {
                turts_mod_api::Behaviour::Move => Some(Capability::Movement),
                turts_mod_api::Behaviour::Attack => Some(Capability::Weapon),
                turts_mod_api::Behaviour::Gather => Some(Capability::Gatherer),
                turts_mod_api::Behaviour::Produce => Some(Capability::Producer),
                turts_mod_api::Behaviour::Construct => Some(Capability::Constructor),
                turts_mod_api::Behaviour::Repair => Some(Capability::Repairer),
                turts_mod_api::Behaviour::TerrainWork => Some(Capability::TerrainWorker),
                turts_mod_api::Behaviour::UnloadCargo => Some(Capability::CargoUnloader),
                _ => None,
            };
            // A research station orders its technologies with a `Produce` order (API 0.2.29).
            let capable = required.is_none_or(|cap| {
                has_capability(def, cap)
                    || (order.behaviour == turts_mod_api::Behaviour::Produce
                        && has_capability(def, Capability::Research))
            });
            if (!order.units.is_empty() && !order.units.contains(unit)) || !capable {
                return Err(fail(
                    &format!("{path}.actor_role"),
                    "role cannot issue this order",
                ));
            }
        }
        orders.insert(binding.key.as_str(), binding);
    }
    let mut recipes = BTreeMap::new();
    seen.clear();
    for (i, binding) in k.recipes.iter().enumerate() {
        let path = format!("knowledge.recipes[{i}]");
        key(
            origin,
            file,
            &format!("{path}.key"),
            &binding.key,
            &mut seen,
        )?;
        let role = roles.get(binding.actor_role.as_str()).ok_or_else(|| {
            unknown_role(
                origin,
                file,
                &format!("{path}.actor_role"),
                &binding.actor_role,
                &roles,
            )
        })?;
        let order = orders
            .get(binding.order.as_str())
            .ok_or_else(|| fail(&format!("{path}.order"), "unknown order binding"))?;
        if order.actor_role != binding.actor_role {
            return Err(fail(
                &format!("{path}.order"),
                "order and recipe actor roles differ",
            ));
        }
        let id = reference(origin, file, &format!("{path}.recipe"), &binding.recipe)?;
        if binding.kind == BotRecipeKind::Research {
            if !catalog.technologies.contains_key(&id) {
                return Err(fail(
                    &format!("{path}.recipe"),
                    "unknown technology; a recipe of the kind Research names a technology",
                ));
            }
        } else if !catalog.production.contains_key(&id) {
            return Err(fail(&format!("{path}.recipe"), "unknown production recipe"));
        }
        for unit in &role.units {
            let def = &catalog.units[&ContentId::parse(unit).expect("validated reference")];
            let eligible = match binding.kind {
                BotRecipeKind::Research => def
                    .research
                    .as_ref()
                    .is_some_and(|r| r.technologies.contains(&id)),
                BotRecipeKind::Produce => def
                    .producer
                    .as_ref()
                    .is_some_and(|p| p.recipes.contains(&id)),
                BotRecipeKind::Construct => def
                    .constructor
                    .as_ref()
                    .is_some_and(|c| c.buildings.contains(&id)),
            };
            if !eligible {
                return Err(fail(
                    &format!("{path}.actor_role"),
                    "actor cannot use this recipe",
                ));
            }
        }
        let expected = match binding.kind {
            BotRecipeKind::Produce | BotRecipeKind::Research => turts_mod_api::Behaviour::Produce,
            BotRecipeKind::Construct => turts_mod_api::Behaviour::Construct,
        };
        if catalog.orders[&ContentId::parse(&order.order).expect("validated order")].behaviour
            != expected
        {
            return Err(fail(
                &format!("{path}.order"),
                "order behaviour does not match recipe kind",
            ));
        }
        if !binding.placement.is_default() {
            let placement_path = format!("{path}.placement");
            if binding.kind != BotRecipeKind::Construct {
                return Err(fail(
                    &placement_path,
                    "a placement rule needs a recipe of the kind Construct",
                ));
            }
            validate_placement(
                origin,
                file,
                &placement_path,
                &binding.placement,
                &roles,
                catalog,
            )?;
        }
        recipes.insert(binding.key.as_str(), binding);
    }
    let check_output = |path: &str, role: &str, recipe: &str| -> Result<(), ModError> {
        let role = roles
            .get(role)
            .ok_or_else(|| unknown_role(origin, file, &format!("{path}.role"), role, &roles))?;
        let recipe = recipes
            .get(recipe)
            .ok_or_else(|| fail(&format!("{path}.recipe"), "unknown recipe binding"))?;
        if recipe.kind == BotRecipeKind::Research {
            return Err(fail(
                &format!("{path}.recipe"),
                "a recipe of the kind Research makes no unit; use the goal Research",
            ));
        }
        let output = &catalog.production
            [&ContentId::parse(&recipe.recipe).expect("validated recipe")]
            .output_unit;
        if !role.units.iter().any(|u| u == &output.to_string()) {
            return Err(fail(
                &format!("{path}.recipe"),
                "recipe output does not satisfy target role",
            ));
        }
        Ok(())
    };
    seen.clear();
    for (group, goals) in [("opening", &k.opening), ("recovery", &k.recovery)] {
        for (i, goal) in goals.iter().enumerate() {
            let path = format!("knowledge.{group}[{i}]");
            key(origin, file, &format!("{path}.key"), &goal.key, &mut seen)?;
            for (j, condition) in goal.when.iter().enumerate() {
                validate_condition(
                    origin,
                    file,
                    &format!("{path}.when[{j}]"),
                    condition,
                    &roles,
                    catalog,
                )?;
            }
            match &goal.action {
                BotGoalAction::EnsureUnits {
                    role,
                    count,
                    recipe,
                } => {
                    if *count == 0 {
                        return Err(fail(&format!("{path}.count"), "must be positive"));
                    }
                    check_output(&path, role, recipe)?;
                }
                BotGoalAction::Gather {
                    role,
                    resource,
                    order,
                    workers,
                } => {
                    if *workers == Some(0) {
                        return Err(fail(&format!("{path}.workers"), "must be positive"));
                    }
                    let r = roles.get(role.as_str()).ok_or_else(|| {
                        unknown_role(origin, file, &format!("{path}.role"), role, &roles)
                    })?;
                    let resource = reference(origin, file, &format!("{path}.resource"), resource)?;
                    if !catalog.resources.contains_key(&resource) {
                        return Err(fail(&format!("{path}.resource"), "unknown resource"));
                    }
                    let binding = orders
                        .get(order.as_str())
                        .ok_or_else(|| fail(&format!("{path}.order"), "unknown order binding"))?;
                    if binding.actor_role != *role
                        || catalog.orders
                            [&ContentId::parse(&binding.order).expect("validated order")]
                            .behaviour
                            != turts_mod_api::Behaviour::Gather
                    {
                        return Err(fail(
                            &format!("{path}.order"),
                            "requires a Gather order for this role",
                        ));
                    }
                    for u in &r.units {
                        if !catalog.units[&ContentId::parse(u).expect("validated")]
                            .gatherer
                            .as_ref()
                            .is_some_and(|g| g.items.contains(&resource))
                        {
                            return Err(fail(
                                &format!("{path}.resource"),
                                "gatherer cannot collect this resource",
                            ));
                        }
                    }
                }
                BotGoalAction::Research { recipe } => {
                    let binding = recipes
                        .get(recipe.as_str())
                        .ok_or_else(|| fail(&format!("{path}.recipe"), "unknown recipe binding"))?;
                    if binding.kind != BotRecipeKind::Research {
                        return Err(fail(
                            &format!("{path}.recipe"),
                            "the goal Research needs a recipe binding of the kind Research",
                        ));
                    }
                }
                BotGoalAction::EnsureSupply {
                    resource,
                    amount,
                    provider_role,
                    recipe,
                    ..
                } => {
                    if *amount == 0 {
                        return Err(fail(&format!("{path}.amount"), "must be positive"));
                    }
                    let resource = reference(origin, file, &format!("{path}.resource"), resource)?;
                    if !catalog.resources.contains_key(&resource) {
                        return Err(fail(&format!("{path}.resource"), "unknown resource"));
                    }
                    check_output(&path, provider_role, recipe)?;
                    for u in &roles[provider_role.as_str()].units {
                        if !catalog.units[&ContentId::parse(u).expect("validated")]
                            .provides
                            .iter()
                            .any(|p| p.resource == resource.to_string() && p.amount > 0)
                        {
                            return Err(fail(
                                &format!("{path}.provider_role"),
                                "role does not provide this supply",
                            ));
                        }
                    }
                }
            }
        }
    }
    for (i, target) in k.production.iter().enumerate() {
        let path = format!("knowledge.production[{i}]");
        key(origin, file, &format!("{path}.key"), &target.key, &mut seen)?;
        if target.count == 0 {
            return Err(fail(&format!("{path}.count"), "must be positive"));
        }
        check_output(&path, &target.role, &target.recipe)?;
    }
    let mut counter_keys = BTreeSet::new();
    for (i, counter) in k.counters.iter().enumerate() {
        let path = format!("knowledge.counters[{i}]");
        key(
            origin,
            file,
            &format!("{path}.key"),
            &counter.key,
            &mut counter_keys,
        )?;
        if counter.seen_roles.is_empty() {
            return Err(fail(&format!("{path}.seen_roles"), "must not be empty"));
        }
        for name in &counter.seen_roles {
            if !roles.contains_key(name.as_str()) {
                return Err(unknown_role(
                    origin,
                    file,
                    &format!("{path}.seen_roles"),
                    name,
                    &roles,
                ));
            }
        }
        if !k
            .production
            .iter()
            .any(|target| target.key == counter.target)
        {
            return Err(fail(
                &format!("{path}.target"),
                "unknown production target; name the key of a target in knowledge.production",
            ));
        }
        if counter.per == 0 || counter.add == 0 || counter.max_add < counter.add {
            return Err(fail(
                &path,
                "requires per and add above 0, and max_add of at least add",
            ));
        }
    }
    for (i, squad) in k.squads.iter().enumerate() {
        let path = format!("knowledge.squads[{i}]");
        key(origin, file, &format!("{path}.key"), &squad.key, &mut seen)?;
        for role in std::iter::once(&squad.role)
            .chain(std::iter::once(&squad.anchor_role))
            .chain(&squad.target_roles)
        {
            if !roles.contains_key(role.as_str()) {
                return Err(unknown_role(
                    origin,
                    file,
                    &format!("{path}.role"),
                    role,
                    &roles,
                ));
            }
        }
        if squad.min_units == 0
            || !squad.defend_radius.is_finite()
            || squad.defend_radius < 0.0
            || !squad.assemble_radius.is_finite()
            || squad.assemble_radius < 0.0
        {
            return Err(fail(
                &path,
                "requires positive units and finite nonnegative radii",
            ));
        }
        if let Some(retreat) = &squad.retreat
            && (!retreat.enemy_radius.is_finite()
                || retreat.enemy_radius <= 0.0
                || retreat.strength_percent == 0
                || retreat.strength_percent > 1000
                || retreat.regroup_secs == 0)
        {
            return Err(fail(
                &format!("{path}.retreat"),
                "requires a finite enemy_radius above 0, strength_percent from 1 to 1000, and regroup_secs above 0",
            ));
        }
        if squad.patience_secs > 0 && squad.patience_min_units == 0 {
            return Err(fail(
                &format!("{path}.patience_min_units"),
                "must be at least 1 when patience_secs is set",
            ));
        }
        for (key, behavior) in [
            (&squad.attack_order, turts_mod_api::Behaviour::Attack),
            (&squad.move_order, turts_mod_api::Behaviour::Move),
        ] {
            let binding = orders
                .get(key.as_str())
                .ok_or_else(|| fail(&path, "unknown squad order binding"))?;
            if binding.actor_role != squad.role
                || catalog.orders[&ContentId::parse(&binding.order).expect("validated")].behaviour
                    != behavior
            {
                return Err(fail(
                    &path,
                    "squad order has incompatible role or behaviour",
                ));
            }
        }
    }
    Ok(())
}

fn finite_positive(origin: &PackageId, file: &str, path: &str, value: f32) -> Result<(), ModError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(error(origin, file, path, "must be a finite number above 0"));
    }
    Ok(())
}

fn known_resources(
    origin: &PackageId,
    file: &str,
    path: &str,
    resources: &[String],
    catalog: &ContentCatalog,
) -> Result<(), ModError> {
    if resources.is_empty() {
        return Err(error(origin, file, path, "must not be empty"));
    }
    for (i, resource) in resources.iter().enumerate() {
        let id = reference(origin, file, &format!("{path}[{i}]"), resource)?;
        if !catalog.resources.contains_key(&id) {
            return Err(error(
                origin,
                file,
                &format!("{path}[{i}]"),
                "unknown resource",
            ));
        }
    }
    Ok(())
}

/// The rules of a placement (API 0.2.29): every role and resource resolves, every distance is a
/// finite number.
fn validate_placement(
    origin: &PackageId,
    file: &str,
    path: &str,
    rule: &turts_mod_api::BotPlacement,
    roles: &BTreeMap<&str, &turts_mod_api::BotRole>,
    catalog: &ContentCatalog,
) -> Result<(), ModError> {
    use turts_mod_api::{BotPlaceAround, BotToward};
    let role = |field: &str, name: &str| -> Result<(), ModError> {
        if roles.contains_key(name) {
            Ok(())
        } else {
            Err(unknown_role(
                origin,
                file,
                &format!("{path}.{field}"),
                name,
                roles,
            ))
        }
    };
    match &rule.around {
        BotPlaceAround::Actor => {}
        BotPlaceAround::Role { role: name, reach } => {
            role("around.role", name)?;
            finite_positive(origin, file, &format!("{path}.around.reach"), *reach)?;
        }
        BotPlaceAround::Field {
            resources,
            covered_by,
            radius,
        } => {
            known_resources(
                origin,
                file,
                &format!("{path}.around.resources"),
                resources,
                catalog,
            )?;
            role("around.covered_by", covered_by)?;
            finite_positive(origin, file, &format!("{path}.around.radius"), *radius)?;
        }
    }
    if let BotToward::Field {
        resources,
        covered_by,
        radius,
    } = &rule.toward
    {
        known_resources(
            origin,
            file,
            &format!("{path}.toward.resources"),
            resources,
            catalog,
        )?;
        role("toward.covered_by", covered_by)?;
        finite_positive(origin, file, &format!("{path}.toward.radius"), *radius)?;
    }
    if !rule.avoid_nodes.is_finite() || rule.avoid_nodes < 0.0 {
        return Err(error(
            origin,
            file,
            &format!("{path}.avoid_nodes"),
            "must be a finite number, 0 or more",
        ));
    }
    for (i, keep) in rule.keep_apart.iter().enumerate() {
        role(&format!("keep_apart[{i}].role"), &keep.role)?;
        finite_positive(
            origin,
            file,
            &format!("{path}.keep_apart[{i}].distance"),
            keep.distance,
        )?;
    }
    Ok(())
}

/// The conditions of a goal (API 0.2.29).
fn validate_condition(
    origin: &PackageId,
    file: &str,
    path: &str,
    condition: &turts_mod_api::BotCondition,
    roles: &BTreeMap<&str, &turts_mod_api::BotRole>,
    catalog: &ContentCatalog,
) -> Result<(), ModError> {
    use turts_mod_api::BotCondition;
    let role = |field: &str, name: &str| -> Result<(), ModError> {
        if roles.contains_key(name) {
            Ok(())
        } else {
            Err(unknown_role(
                origin,
                file,
                &format!("{path}.{field}"),
                name,
                roles,
            ))
        }
    };
    match condition {
        BotCondition::RoleAtLeast { role: name, count }
        | BotCondition::RoleBelow { role: name, count } => {
            role("role", name)?;
            if *count == 0 {
                return Err(error(
                    origin,
                    file,
                    &format!("{path}.count"),
                    "must be positive",
                ));
            }
        }
        BotCondition::StockAtLeast { resource, amount } => {
            let id = reference(origin, file, &format!("{path}.resource"), resource)?;
            if !matches!(
                catalog.resources.get(&id),
                Some(resource) if matches!(resource.kind, turts_mod_api::ResourceKind::Balance)
            ) {
                return Err(error(
                    origin,
                    file,
                    &format!("{path}.resource"),
                    "a stock condition needs a Balance resource",
                ));
            }
            if *amount == 0 {
                return Err(error(
                    origin,
                    file,
                    &format!("{path}.amount"),
                    "must be positive",
                ));
            }
        }
        BotCondition::FieldBelow {
            resources,
            near_role,
            radius,
            below,
        } => {
            known_resources(
                origin,
                file,
                &format!("{path}.resources"),
                resources,
                catalog,
            )?;
            role("near_role", near_role)?;
            finite_positive(origin, file, &format!("{path}.radius"), *radius)?;
            if *below == 0 {
                return Err(error(
                    origin,
                    file,
                    &format!("{path}.below"),
                    "must be positive",
                ));
            }
        }
    }
    Ok(())
}

/// The error for a role name that `knowledge.roles` does not declare. It names the role and
/// lists the declared keys.
fn unknown_role<V>(
    origin: &PackageId,
    file: &str,
    path: &str,
    name: &str,
    roles: &BTreeMap<&str, V>,
) -> ModError {
    let declared: Vec<String> = roles.keys().map(|key| key.to_string()).collect();
    if declared.is_empty() {
        error(
            origin,
            file,
            path,
            format!("unknown role `{name}`; knowledge.roles declares no role"),
        )
    } else {
        error(
            origin,
            file,
            path,
            format!("unknown role `{name}`; declare it in knowledge.roles"),
        )
        .with_allowed(declared)
    }
}

/// Refuse a controller whose factory is not in `known`. The host registry decides what is
/// known; `turts_pack` passes its names, so this crate needs no host crate. Without this check
/// the profile is refused only when the host starts.
pub fn check_factories(
    origin: &PackageId,
    sources: &[(String, BotDef)],
    known: &[String],
) -> Result<(), ModError> {
    for (file, bot) in sources {
        for (index, controller) in bot.controllers.iter().enumerate() {
            if known.contains(&controller.factory) {
                continue;
            }
            let hint =
                crate::parse::nearest_name(&controller.factory, known.iter().map(String::as_str))
                    .map(|name| format!("; did you mean `{name}`?"))
                    .unwrap_or_default();
            return Err(error(
                origin,
                file,
                &format!("controllers[{index}].factory"),
                format!("unknown controller factory `{}`{hint}", controller.factory),
            )
            .with_allowed(known.to_vec()));
        }
    }
    Ok(())
}

fn key(
    origin: &PackageId,
    file: &str,
    path: &str,
    value: &str,
    seen: &mut BTreeSet<String>,
) -> Result<(), ModError> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
    {
        return Err(error(
            origin,
            file,
            path,
            "requires a stable key of 1 to 128 ASCII letters, digits, _, -, . or /",
        ));
    }
    if !seen.insert(value.to_owned()) {
        return Err(error(origin, file, path, "duplicate authored key"));
    }
    Ok(())
}
fn reference(
    origin: &PackageId,
    file: &str,
    path: &str,
    value: &str,
) -> Result<ContentId, ModError> {
    crate::content::checked_content_ref(origin, file, path, value)
}
fn has_capability(unit: &turts_mod_api::content::ResolvedUnit, cap: Capability) -> bool {
    match cap {
        Capability::Movement => unit.movement.is_some(),
        Capability::Weapon => unit.weapon.is_some(),
        Capability::Gatherer => unit.gatherer.is_some(),
        Capability::Producer => unit.producer.is_some(),
        Capability::Research => unit.research.is_some(),
        Capability::Constructor => unit.constructor.is_some(),
        Capability::Repairer => unit.repairer.is_some(),
        Capability::TerrainWorker => !unit.terrain_tools.is_empty(),
        Capability::CargoUnloader => unit.terrain_cargo.is_some(),
    }
}
fn validate_value(
    origin: &PackageId,
    file: &str,
    path: &str,
    value: &BotValue,
    depth: usize,
    count: &mut usize,
    bytes: &mut usize,
) -> Result<(), ModError> {
    *count += 1;
    if depth > MAX_CONFIG_DEPTH || *count > MAX_CONFIG_ITEMS {
        return Err(error(
            origin,
            file,
            path,
            "configuration exceeds depth or item limit",
        ));
    }
    match value {
        BotValue::String(s) => *bytes += s.len(),
        BotValue::List(values) => {
            for (i, v) in values.iter().enumerate() {
                validate_value(
                    origin,
                    file,
                    &format!("{path}[{i}]"),
                    v,
                    depth + 1,
                    count,
                    bytes,
                )?;
            }
        }
        BotValue::Map(values) => {
            for (k, v) in &values.0 {
                *bytes += k.len();
                validate_value(
                    origin,
                    file,
                    &format!("{path}.{k}"),
                    v,
                    depth + 1,
                    count,
                    bytes,
                )?;
            }
        }
        _ => *bytes += 8,
    }
    if *bytes > MAX_CONFIG_BYTES {
        return Err(error(
            origin,
            file,
            path,
            "configuration exceeds 65536 bytes",
        ));
    }
    Ok(())
}
