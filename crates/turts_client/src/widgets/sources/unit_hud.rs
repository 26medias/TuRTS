//! Selected-unit information. Cargo remains unavailable.

use super::SourceContext;
use turts_mod_api::PrimaryField;

fn selected_repair<'a>(context: SourceContext<'a>) -> Option<&'a turts_net_protocol::RepairRecord> {
    let id = context.selection.first()?;
    let unit = context.replica.units.get(id)?;
    if unit.owner_slot != context.owner_slot {
        return None;
    }
    context.replica.repair(*id)
}

pub(in crate::widgets) fn primary_repair(
    field: PrimaryField,
    context: SourceContext<'_>,
) -> serde_json::Value {
    use turts_net_protocol::RepairState;
    let Some(record) = selected_repair(context) else {
        return serde_json::Value::Null;
    };
    match field {
        PrimaryField::RepairState => serde_json::json!(match &record.state {
            RepairState::Approaching => "approaching",
            RepairState::Working => "working",
            RepairState::WaitingForFunds(_) => "waiting_for_funds",
        }),
        PrimaryField::RepairTargetName => context
            .replica
            .units
            .get(&record.target.0)
            .and_then(|unit| turts_mod_api::ContentId::parse(&unit.content_id).ok())
            .and_then(|id| context.content.catalog.units.get(&id))
            .map_or(serde_json::Value::Null, |unit| serde_json::json!(unit.name)),
        PrimaryField::RepairResourceName => match &record.state {
            RepairState::WaitingForFunds(resource) => turts_mod_api::ContentId::parse(resource)
                .ok()
                .and_then(|id| context.content.catalog.resources.get(&id))
                .map_or(serde_json::Value::Null, |resource| {
                    serde_json::json!(resource.name)
                }),
            _ => serde_json::Value::Null,
        },
        _ => serde_json::Value::Null,
    }
}

pub(in crate::widgets) fn predicate_repair_state(
    kind: turts_mod_api::RepairStateKind,
    context: &SourceContext<'_>,
) -> bool {
    use turts_mod_api::RepairStateKind;
    use turts_net_protocol::RepairState;
    selected_repair(*context).is_some_and(|record| {
        matches!(
            (&record.state, kind),
            (RepairState::Approaching, RepairStateKind::Approaching)
                | (RepairState::Working, RepairStateKind::Working)
                | (
                    RepairState::WaitingForFunds(_),
                    RepairStateKind::WaitingForFunds
                )
        )
    })
}

/// The replicated activity of the first selected unit, as the text that a `Text` widget shows. The server sends the
/// activity word and no reason, so the text gives no reason. `Null` with no selection, for a
/// unit of another slot, and for a unit with no order record.
/// The words are fixed here: a mod cannot change or translate them, because a mapping from a
/// stable id to a label needs a schema change (UX note of 2026-11-23, accepted cost).
pub(in crate::widgets) fn primary_activity(context: SourceContext<'_>) -> serde_json::Value {
    use turts_net_protocol::Activity;
    let Some(id) = context.selection.first() else {
        return serde_json::Value::Null;
    };
    // The status effects are public (protocol 14): they show for a unit of any slot that the
    // client may see. The activity is the own units' only.
    let effects = effects_text(context, *id);
    if context
        .replica
        .units
        .get(id)
        .is_none_or(|unit| unit.owner_slot != context.owner_slot)
    {
        return effects.map_or(serde_json::Value::Null, |text| serde_json::json!(text));
    }
    let Some(record) = context.replica.unit_orders.get(id) else {
        return effects.map_or(serde_json::Value::Null, |text| serde_json::json!(text));
    };
    let activity = match record.activity {
        Activity::Idle => "Idle",
        Activity::Pending => "Order received",
        Activity::Moving => "Moving",
        Activity::Attacking => "Attacking",
        Activity::Holding => "Holding position",
        Activity::Gathering => "Gathering",
        // No text states a cause: the server sends none. A blocked unit with a current order
        // waits. With no current order, the order ended blocked (the server keeps `Blocked` after
        // a `Blocked` failure, `turts_sim` `economy/views.rs`), so the plain word stays.
        Activity::Blocked if record.current.is_some() => "Waiting (blocked)",
        Activity::Blocked => "Blocked",
    };
    match effects {
        Some(effects) => serde_json::json!(format!("{activity} ({effects})")),
        None => serde_json::json!(activity),
    }
}

/// The active status effects of unit `id` as text (protocol 14), or `None`. An effect is active
/// while the tick of the replica is at most its last tick. The words are fixed here, like the
/// words of the activity.
fn effects_text(context: SourceContext<'_>, id: u32) -> Option<String> {
    use turts_net_protocol::StatusKind;
    let now = context.replica.last_applied_tick?;
    let hz = u32::from(context.replica.tick_hz).max(1);
    let words: Vec<String> = context
        .replica
        .statuses
        .iter()
        .filter(|row| row.unit.0 == id && row.until_tick >= now)
        .map(|row| {
            let seconds = (row.until_tick - now).div_ceil(hz);
            match row.effect {
                StatusKind::Stun => format!("Stunned {seconds} s"),
                StatusKind::Slow { percent } => format!("Slowed to {percent} % {seconds} s"),
                StatusKind::DisableWeapon => format!("Weapon disabled {seconds} s"),
            }
        })
        .collect();
    (!words.is_empty()).then(|| words.join(", "))
}

/// The fields that reach unit `id` now (API 0.2.26): one `FieldDef` for each source type. The
/// client reads the positions of the units that it may see, with the same rule as the server
/// (`turts_mod_api::field::reaches`). A source that the client cannot see is not counted.
pub(in crate::widgets) fn fields_on<'a>(
    context: SourceContext<'a>,
    id: u32,
) -> Vec<&'a turts_mod_api::FieldDef> {
    let catalog = &context.content.catalog;
    let sources: Vec<(String, &turts_mod_api::FieldDef)> = catalog
        .units
        .iter()
        .filter_map(|(unit, def)| def.field.as_ref().map(|field| (unit.to_string(), field)))
        .collect();
    let Some(target) = context.replica.units.get(&id) else {
        return Vec::new();
    };
    let Some(&(_, at)) = target.samples.back() else {
        return Vec::new();
    };
    if sources.is_empty() {
        return Vec::new();
    }
    let names = turts_mod_api::field::armour_names(catalog, &target.content_id);
    let relation = |slots, a, b| crate::relation::holds_own_team(slots, a, b);
    sources
        .into_iter()
        .filter(|(type_id, field)| {
            context.replica.units.values().any(|unit| {
                unit.content_id == *type_id
                    && unit.samples.back().is_some_and(|&(_, point)| {
                        turts_mod_api::field::reaches(
                            field,
                            (point.x, point.y),
                            unit.owner_slot,
                            (at.x, at.y),
                            target.owner_slot,
                            &names,
                            &relation,
                        )
                    })
            })
        })
        .map(|(_, field)| field)
        .collect()
}

/// API 0.2.31: the effective whole-number stat of an own unit (research of the own slot). A unit of
/// another slot, and a slot with no `StatModifier`, give the base value.
pub(in crate::widgets) fn effective_u64(
    context: SourceContext<'_>,
    unit: &crate::replica::UnitReplica,
    stat: turts_mod_api::StatKind,
    base: u64,
) -> u64 {
    if unit.owner_slot != context.owner_slot {
        return base;
    }
    context
        .replica
        .own_stats(&context.content.catalog)
        .map_or(base, |(_, table)| {
            table.apply_u64(stat, &unit.content_id, None, None, base)
        })
}

/// API 0.2.31: the effective length stat of an own unit, rounded to thousandths for display.
pub(in crate::widgets) fn effective_f32(
    context: SourceContext<'_>,
    unit: &crate::replica::UnitReplica,
    stat: turts_mod_api::StatKind,
    base: f32,
) -> f64 {
    let value = if unit.owner_slot == context.owner_slot {
        context
            .replica
            .own_stats(&context.content.catalog)
            .map_or(base, |(_, table)| {
                table.apply_f32(stat, &unit.content_id, base)
            })
    } else {
        base
    };
    (f64::from(value) * 1000.0).round() / 1000.0
}

/// `Predicate::PrimaryUpgraded` (API 0.2.31): the value of `field` for the own selected unit is not
/// the base value of its type, because of research.
pub(in crate::widgets) fn predicate_primary_upgraded(
    field: PrimaryField,
    context: &SourceContext<'_>,
) -> bool {
    use turts_mod_api::StatKind;
    let stat = match field {
        PrimaryField::MaxHealth => StatKind::MaxHealth,
        PrimaryField::Range => StatKind::WeaponRange,
        PrimaryField::Speed => StatKind::MoveSpeed,
        PrimaryField::Sight => StatKind::SightRadius,
        PrimaryField::BuildRadius => StatKind::BuildRadius,
        _ => return false,
    };
    let Some(unit) = context
        .selection
        .first()
        .and_then(|id| context.replica.units.get(id))
        .filter(|unit| unit.owner_slot == context.owner_slot)
    else {
        return false;
    };
    context
        .replica
        .own_stats(&context.content.catalog)
        .is_some_and(|(_, table)| {
            !table
                .adjust(stat, &unit.content_id, None, None)
                .is_identity()
        })
}

pub(in crate::widgets) fn primary_cargo(_context: SourceContext<'_>) -> serde_json::Value {
    serde_json::Value::Null
}

pub(in crate::widgets) fn primary_armour(context: SourceContext<'_>) -> serde_json::Value {
    let Some(unit) = context
        .selection
        .first()
        .and_then(|id| context.replica.units.get(id))
    else {
        return serde_json::Value::Null;
    };
    // Research is owner-only. Never infer an enemy's upgraded armour from its base definition.
    if unit.owner_slot != context.owner_slot {
        return serde_json::Value::Null;
    }
    let Ok(id) = turts_mod_api::ContentId::parse(&unit.content_id) else {
        return serde_json::Value::Null;
    };
    let order = context
        .replica
        .research
        .iter()
        .find(|row| row.slot.0 == context.owner_slot)
        .map(|row| {
            row.armour_order
                .iter()
                .filter_map(|text| turts_mod_api::ContentId::parse(text).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let Ok(Some(mut armour)) =
        turts_mod_api::armour::armour_for(&context.content.catalog, &id, &order)
    else {
        return serde_json::Value::Null;
    };
    // API 0.2.26: the fields that reach the unit change its armour, as on the server.
    for field in fields_on(context, *context.selection.first().unwrap_or(&0)) {
        for row in &field.armour {
            if turts_mod_api::armour::apply_stat(&mut armour, &row.stat, row.add).is_err() {
                return serde_json::Value::Null;
            }
        }
    }
    armour
        .flat_by_type
        .sort_by(|left, right| left.0.cmp(&right.0));
    let mut parts = Vec::new();
    let curve = context
        .content
        .catalog
        .combat
        .as_ref()
        .map_or(turts_mod_api::ArmourCurve::None, |table| table.curve);
    let ratio = |r: turts_mod_api::Ratio| {
        turts_rules::Ratio::new(u64::from(r.numerator), u64::from(r.denominator))
    };
    let curve = match curve {
        turts_mod_api::ArmourCurve::None => None,
        turts_mod_api::ArmourCurve::Ratio { k } => {
            ratio(k).map(|k| turts_rules::damage::Curve::Ratio { k })
        }
        turts_mod_api::ArmourCurve::Percent { per_point, cap } => ratio(per_point)
            .zip(ratio(cap))
            .map(|(per_point, cap)| turts_rules::damage::Curve::Percent { per_point, cap }),
    };
    if let Some(curve) = curve {
        let Some((num, den)) = curve.factor(armour.points) else {
            return serde_json::Value::Null;
        };
        parts.push(format!("{} ({} %)", armour.points, (den - num) * 100 / den));
        if armour.flat != 0 {
            parts.push(format!("flat {}", armour.flat));
        }
    } else {
        parts.push(armour.flat.to_string());
    }
    for (damage, value) in &armour.flat_by_type {
        if *value != armour.flat {
            parts.push(format!(
                "{} {}",
                damage.rsplit(':').next().unwrap_or(damage),
                value
            ));
        }
    }
    serde_json::json!(parts.join("; "))
}

pub(in crate::widgets) fn primary_weapon_details(context: SourceContext<'_>) -> serde_json::Value {
    let Some(id) = context.selection.first() else {
        return serde_json::Value::Null;
    };
    let Some(unit) = context
        .replica
        .units
        .get(id)
        .filter(|unit| unit.owner_slot == context.owner_slot)
    else {
        return serde_json::Value::Null;
    };
    let Some(weapon) = turts_mod_api::ContentId::parse(&unit.content_id)
        .ok()
        .and_then(|id| context.content.catalog.units.get(&id))
        .and_then(|unit| unit.weapon.as_ref())
    else {
        return serde_json::Value::Null;
    };
    let Some(damage) = context
        .replica
        .weapons
        .iter()
        .find(|row| row.unit.0 == *id)
        .and_then(|row| row.damage.as_ref().ok())
    else {
        return serde_json::Value::Null;
    };
    let kind = weapon
        .damage_type
        .as_deref()
        .map(|kind| kind.rsplit(':').next().unwrap_or(kind))
        .unwrap_or("untyped");
    // API 0.2.26: the fields that reach the unit add to its damage.
    let fields = fields_on(context, *id);
    let field_damage: u64 = fields.iter().map(|field| field.weapon_damage).sum();
    let mut text = format!("Damage: {} {kind}", damage.saturating_add(field_damage));
    if field_damage > 0 {
        text.push_str(&format!(" (field +{field_damage})"));
    }
    for bonus in &weapon.bonus {
        text.push_str(&format!(
            "; +{} against {}",
            bonus.add,
            bonus.against.rsplit(':').next().unwrap_or(&bonus.against)
        ));
    }
    serde_json::json!(text)
}

pub(in crate::widgets) fn predicate_primary_has_value(
    field: PrimaryField,
    context: &SourceContext<'_>,
) -> bool {
    !super::primary_value(field, *context).is_null()
}
