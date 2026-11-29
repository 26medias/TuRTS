//! Pack-time checks of authoring mistakes that the server and the client let through.
//!
//! `check_hud` refuses a colour that the client cannot read and a `Format` text whose
//! placeholders do not fit its values. `authoring_warnings` lists a `.ron` file that no
//! `exports` list names, and a HUD that cannot show an order or a production list. A warning
//! never stops the pack. Where a rule cannot match the client exactly, it gives no warning.

use std::collections::BTreeSet;

use turts_mod_api::{
    Behaviour, ButtonAction, ContentCatalog, Exports, Fill, InterfaceDef, ModError, PackageId,
    PackageKind, Primitive, ResolvedUnit, Source, TargetKind, TextValue, Value, Widget,
};

use crate::archive::{MANIFEST_PATH, PackageArchive};
use crate::content::error;

/// Every path that an `exports` list names. The destructure has no `..`: a new list in
/// `Exports` stops the build here until it is added, so it cannot cause a false warning.
fn listed_paths(exports: &Exports) -> BTreeSet<&str> {
    let Exports {
        units,
        maps,
        visuals,
        resources,
        nodes,
        production,
        recipes,
        technologies,
        orders,
        interface,
        input,
        assets,
        combat,
        match_files,
        visual_effects,
        terrain_materials,
        terrain_movement_classes,
        terrain_tools,
        bots,
        utilities,
        scripts,
    } = exports;
    [
        units,
        maps,
        visuals,
        resources,
        nodes,
        production,
        recipes,
        technologies,
        orders,
        interface,
        input,
        assets,
        combat,
        match_files,
        visual_effects,
        terrain_materials,
        terrain_movement_classes,
        terrain_tools,
        bots,
        utilities,
        scripts,
    ]
    .into_iter()
    .flatten()
    .map(String::as_str)
    .collect()
}

/// One warning for each `.ron` file that no `exports` list names. `manifest.ron` is the
/// manifest. Other files (README, images, sounds, fonts, models) are not `.ron` files: the
/// asset index `assets.ron` is a `.ron` file and has its own `exports.assets` entry.
pub fn unlisted_ron_warnings(archive: &PackageArchive) -> Vec<String> {
    let listed = listed_paths(&archive.manifest.exports);
    archive
        .file_paths()
        .filter(|path| {
            (path.ends_with(".ron") || path.ends_with(".rn"))
                && *path != MANIFEST_PATH
                && !listed.contains(path)
        })
        .map(|path| {
            format!(
                "{}: {path} is not listed in exports and is not part of the game",
                archive.manifest.id
            )
        })
        .collect()
}

/// The colour forms that the client reads (`parse_colour` in
/// `crates/turts_client/src/widgets/primitives.rs`): `#` and 3, 4, 6 or 8 hex digits. The client
/// shows any other text as white or black, or leaves the colour off, and says nothing.
fn is_colour(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// Refuse a bad HUD colour and a `Format` text that does not fit its values, in every
/// interface file of the package.
pub fn check_hud(archive: &PackageArchive) -> Result<(), ModError> {
    let package = archive.id();
    for (file, interface) in archive.interfaces()? {
        let colour = |field: &str, value: &str| -> Result<(), ModError> {
            if is_colour(value) {
                return Ok(());
            }
            Err(error(
                &package,
                &file,
                field,
                format!(
                    "`{value}` is not a colour; write # and 6 hex digits (#RRGGBB), or 8 with alpha (#RRGGBBAA)"
                ),
            ))
        };
        colour(
            "tooltip_style.background",
            &interface.tooltip_style.background,
        )?;
        colour("tooltip_style.colour", &interface.tooltip_style.colour)?;
        for (path, widget) in widgets(&interface) {
            check_widget(&package, &file, &path, widget, &colour)?;
        }
    }
    Ok(())
}

/// Every widget of the interface (the root tree and the guide pages), at any depth, with its
/// field path. The paths follow `validate_widget`.
fn widgets(interface: &InterfaceDef) -> Vec<(String, &Widget)> {
    fn walk<'a>(path: String, widget: &'a Widget, out: &mut Vec<(String, &'a Widget)>) {
        match &widget.widget {
            Primitive::Box { children, .. } => {
                for (index, child) in children.iter().enumerate() {
                    walk(format!("{path}.widget.children[{index}]"), child, out);
                }
            }
            Primitive::List { item, .. } | Primitive::Grid { item, .. } => {
                walk(format!("{path}.item"), item, out);
            }
            _ => {}
        }
        out.push((path, widget));
    }
    let mut out = Vec::new();
    for (index, widget) in interface.root.iter().enumerate() {
        walk(format!("root[{index}]"), widget, &mut out);
    }
    for (page_index, page) in interface.guide.iter().enumerate() {
        for (index, widget) in page.widgets.iter().enumerate() {
            walk(
                format!("guide[{page_index}].widgets[{index}]"),
                widget,
                &mut out,
            );
        }
    }
    out
}

fn check_widget(
    package: &PackageId,
    file: &str,
    path: &str,
    widget: &Widget,
    colour: &dyn Fn(&str, &str) -> Result<(), ModError>,
) -> Result<(), ModError> {
    let fill = |field: &str, fill: &Fill| match fill {
        Fill::Colour(value) => colour(&format!("{path}.widget.{field}"), value),
        Fill::Image { .. } => Ok(()),
    };
    let format_value =
        |field: &str, value: &Value| check_value(package, file, &format!("{path}.{field}"), value);
    if let Some(tooltip) = &widget.tooltip {
        format_value("tooltip", tooltip)?;
    }
    match &widget.widget {
        Primitive::Box {
            fill: fill_value,
            border,
            ..
        } => {
            if let Some(value) = fill_value {
                fill("fill", value)?;
            }
            if let Some(value) = border {
                colour(&format!("{path}.widget.border"), value)?;
            }
        }
        Primitive::Image { tint, .. } => {
            if let Some(value) = tint {
                colour(&format!("{path}.widget.tint"), value)?;
            }
        }
        Primitive::Text {
            text,
            colour: value,
            ..
        } => {
            colour(&format!("{path}.widget.colour"), value)?;
            check_text(package, file, &format!("{path}.widget.text"), text)?;
        }
        Primitive::Bar {
            value,
            max,
            fill: bar_fill,
            background,
            ..
        } => {
            fill("fill", bar_fill)?;
            fill("background", background)?;
            format_value("widget.value", value)?;
            format_value("widget.max", max)?;
        }
        Primitive::Button {
            label: Some(label), ..
        } => {
            check_text(package, file, &format!("{path}.widget.label"), label)?;
        }
        Primitive::Tooltip { value } => format_value("widget.value", value)?,
        Primitive::MinimapView {
            background,
            frame,
            ping,
            ..
        } => {
            if let Some(value) = background {
                fill("background", value)?;
            }
            colour(&format!("{path}.widget.frame"), frame)?;
            if let Some(value) = ping {
                colour(&format!("{path}.widget.ping"), value)?;
            }
        }
        Primitive::Button { .. }
        | Primitive::List { .. }
        | Primitive::Grid { .. }
        | Primitive::Cursor { .. } => {}
    }
    Ok(())
}

fn check_text(
    package: &PackageId,
    file: &str,
    field: &str,
    text: &TextValue,
) -> Result<(), ModError> {
    match text {
        TextValue::Bind(value) => check_value(package, file, field, value),
        TextValue::Format(pattern, values) => check_format(package, file, field, pattern, values),
        TextValue::Literal(_) | TextValue::Item(_) => Ok(()),
    }
}

fn check_value(
    package: &PackageId,
    file: &str,
    field: &str,
    value: &Value,
) -> Result<(), ModError> {
    match value {
        Value::Format(pattern, values) => check_format(package, file, field, pattern, values),
        _ => Ok(()),
    }
}

/// The client fills `{0}`, `{1}`, ... from the values, counted from 0 (`format_value` in
/// `crates/turts_client/src/widgets/sources.rs`). A `{N}` with no value N stays in the text
/// as it is, and a value that no placeholder names never shows. Both are mistakes. `{slot}`
/// and other words are not numbers and the client does not use them here.
fn check_format(
    package: &PackageId,
    file: &str,
    field: &str,
    pattern: &str,
    values: &[Value],
) -> Result<(), ModError> {
    let mut used = vec![false; values.len()];
    let bytes = pattern.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'{' {
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if digits > 0 && bytes.get(at + 1 + digits) == Some(&b'}') {
                let number = &pattern[at + 1..at + 1 + digits];
                match number.parse::<usize>().ok().filter(|n| *n < values.len()) {
                    Some(index) => used[index] = true,
                    None => {
                        let have = match values.len() {
                            0 => "the Format has no values".to_string(),
                            1 => "the Format has 1 value, {0}".to_string(),
                            count => {
                                format!("the Format has {count} values, {{0}} to {{{}}}", count - 1)
                            }
                        };
                        return Err(error(
                            package,
                            file,
                            field,
                            format!(
                                "placeholder {{{number}}} has no value: {have} (numbers start at 0)"
                            ),
                        ));
                    }
                }
                at += digits + 2;
                continue;
            }
        }
        at += 1;
    }
    if let Some(index) = used.iter().position(|used| !used) {
        return Err(error(
            package,
            file,
            field,
            format!("value {index} is never shown: the text has no placeholder {{{index}}}"),
        ));
    }
    Ok(())
}

/// The warnings of `unlisted_ron_warnings`, then the HUD coverage warnings.
pub fn authoring_warnings(archive: &PackageArchive) -> Result<Vec<String>, ModError> {
    let mut warnings = unlisted_ron_warnings(archive);
    warnings.extend(hud_coverage_warnings(archive)?);
    Ok(warnings)
}

/// Warn when a unit can receive an order, or has production recipes, that no HUD widget can show.
///
/// The client reads one interface: the first file of the first package that has one
/// (`crates/turts_client/src/widgets/`, `acquire.rs`). The rule checks that file. It is silent
/// for a library, for a package with dependencies (which package supplies the interface is
/// NOT TRACED), for a package with no interface, and for a visible-but-never-true widget (the
/// rule counts every placed widget). The client shows an order in three ways: a `Button` with
/// `Order(id)`, a `List` or `Grid` with the `CommandCard` source (every order that fits the
/// selected unit), and a `TerrainTools` or `UtilityRoutes` list that names the order. It shows production in a `BuildMenu` list only. An order
/// that a smart or rally rule names is reachable by a mouse click, so the rule skips it, and
/// it skips the orders that other lists serve (`Produce`, `Construct`, `CancelProduction`,
/// `CancelConstruction`, `UtilityRoute`, `Surrender`).
fn hud_coverage_warnings(archive: &PackageArchive) -> Result<Vec<String>, ModError> {
    let manifest = &archive.manifest;
    if manifest.kind != PackageKind::Game || !manifest.dependencies.0.is_empty() {
        return Ok(Vec::new());
    }
    let package = archive.id();
    let Some((file, interface)) = archive.interfaces()?.into_iter().next() else {
        return Ok(Vec::new());
    };
    let catalog = archive.content()?;
    let mut order_buttons = BTreeSet::new();
    let (mut command_card, mut build_menu) = (false, false);
    for (_, widget) in widgets(&interface) {
        match &widget.widget {
            Primitive::Button {
                action: ButtonAction::Order(id),
                ..
            } => {
                order_buttons.insert(id.as_str());
            }
            Primitive::List { source, .. } | Primitive::Grid { source, .. } => match source {
                Source::CommandCard => command_card = true,
                Source::BuildMenu => build_menu = true,
                // These lists show the orders that they name, one row for each tool or route.
                Source::TerrainTools { order } | Source::UtilityRoutes { order } => {
                    order_buttons.insert(order.as_str());
                }
                _ => {}
            },
            _ => {}
        }
    }
    let mut served: BTreeSet<String> = BTreeSet::new();
    for (_, rules) in archive.order_rules()? {
        let smart = rules.smart.iter();
        let rally = rules.rally.iter().flatten();
        served.extend(smart.chain(rally).map(|rule| rule.order.clone()));
    }
    let warn = |message: String| error(&package, &file, "root", message).to_string();
    let mut warnings = Vec::new();
    if !build_menu {
        for unit in catalog.units.values() {
            if let Some(what) = production_of(unit) {
                warnings.push(warn(format!(
                    "unit `{}` {what}, but no HUD widget can show them (no List or Grid with the BuildMenu source)",
                    unit.id
                )));
            }
        }
    }
    if !command_card {
        warnings.extend(unshown_orders(&catalog, &order_buttons, &served, &warn));
    }
    Ok(warnings)
}

fn unshown_orders(
    catalog: &ContentCatalog,
    order_buttons: &BTreeSet<&str>,
    served: &BTreeSet<String>,
    warn: &dyn Fn(String) -> String,
) -> Vec<String> {
    let mut warnings = Vec::new();
    for (id, order) in &catalog.orders {
        let name = id.to_string();
        let other_list = matches!(
            order.behaviour,
            Behaviour::Produce
                | Behaviour::Construct
                | Behaviour::CancelProduction
                | Behaviour::CancelConstruction
                | Behaviour::UtilityRoute
                | Behaviour::Surrender
        );
        if other_list || order_buttons.contains(name.as_str()) || served.contains(&name) {
            continue;
        }
        let receiver = catalog.units.values().find(|unit| {
            (order.units.is_empty() || order.units.contains(&unit.id.to_string()))
                && can_receive(order.behaviour, order.target, unit)
        });
        if let Some(unit) = receiver {
            warnings.push(warn(format!(
                "unit `{}` can receive order `{name}`, but no HUD widget can show it (no Button with Order(\"{name}\") and no List or Grid with the CommandCard source)",
                unit.id
            )));
        }
    }
    warnings
}

/// What of the unit the BuildMenu lists, or `None` when it lists nothing for this unit.
fn production_of(unit: &ResolvedUnit) -> Option<&'static str> {
    if unit
        .producer
        .as_ref()
        .is_some_and(|p| !p.recipes.is_empty())
    {
        Some("has production recipes")
    } else if unit
        .constructor
        .as_ref()
        .is_some_and(|c| !c.buildings.is_empty())
    {
        Some("has buildings to construct")
    } else if unit
        .research
        .as_ref()
        .is_some_and(|r| !r.technologies.is_empty())
    {
        Some("has technologies to research")
    } else {
        None
    }
}

/// The same rule as `capability_matches` in `crates/turts_client/src/widgets/sources.rs` (the
/// client keeps its copy in the client crate; a change there needs the same change here).
fn can_receive(behaviour: Behaviour, target: TargetKind, unit: &ResolvedUnit) -> bool {
    match behaviour {
        Behaviour::Move => unit.movement.is_some(),
        Behaviour::Attack => match target {
            TargetKind::Point => unit.movement.is_some(),
            TargetKind::Unit => unit.weapon.is_some(),
            TargetKind::PointOrUnit => unit.movement.is_some() || unit.weapon.is_some(),
            _ => false,
        },
        Behaviour::Gather => unit.gatherer.is_some(),
        Behaviour::TerrainWork => !unit.terrain_tools.is_empty(),
        Behaviour::UnloadCargo => unit.terrain_cargo.is_some(),
        Behaviour::SetRally => unit.producer.is_some(),
        Behaviour::Produce => unit.producer.is_some() || unit.research.is_some(),
        Behaviour::CancelProduction => match target {
            TargetKind::Job => {
                unit.producer.is_some() || unit.research.is_some() || unit.machine.is_some()
            }
            _ => unit.producer.is_some() || unit.research.is_some(),
        },
        Behaviour::Remove => unit
            .removal
            .as_ref()
            .is_some_and(|policy| policy.by_command),
        Behaviour::SetEnabled(_) => {
            unit.extractor.is_some()
                || unit.inserter.is_some()
                || unit.machine.is_some()
                || unit.research.is_some()
                || unit.producer.is_some()
                || unit.constructor.is_some()
                || unit.repairer.is_some()
                || unit.weapon.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Stop => {
            unit.movement.is_some()
                || unit.weapon.is_some()
                || unit.constructor.is_some()
                || unit.repairer.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Hold => {
            unit.movement.is_some()
                || unit.weapon.is_some()
                || !unit.terrain_tools.is_empty()
                || unit.terrain_cargo.is_some()
        }
        Behaviour::Construct => unit.constructor.is_some(),
        Behaviour::CancelConstruction => unit.placement.is_some(),
        Behaviour::Repair => unit.repairer.is_some(),
        Behaviour::Surrender => false,
        Behaviour::UtilityRoute => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{check_format, is_colour};
    use turts_mod_api::{PackageId, Value};

    #[test]
    fn colour_forms_are_the_four_that_the_client_reads() {
        for good in ["#fff", "#FFFF", "#0072B2", "#07111ed0"] {
            assert!(is_colour(good), "{good}");
        }
        for bad in [
            "",
            "#",
            "fff",
            "white",
            "#ff",
            "#fffff",
            "#fffffff",
            "#ggg",
            "#+fffff",
            "#ffffffffff",
        ] {
            assert!(!is_colour(bad), "{bad}");
        }
    }

    fn format(pattern: &str, values: usize) -> Result<(), String> {
        let values = vec![Value::Literal("x".into()); values];
        check_format(&PackageId("p".into()), "f.ron", "text", pattern, &values)
            .map_err(|error| error.message)
    }

    #[test]
    fn format_placeholders_must_match_the_values() {
        assert_eq!(format("{0} and {1}", 2), Ok(()));
        assert_eq!(format("{0} {0}", 1), Ok(()));
        assert_eq!(format("no placeholder", 0), Ok(()));
        // `{slot}` and `{}` are not numbers: the client leaves them, and so does the rule.
        assert_eq!(format("{slot} {}", 0), Ok(()));
        assert!(format("{2}", 2).unwrap_err().contains("{2} has no value"));
        assert!(
            format("{0}", 0)
                .unwrap_err()
                .contains("the Format has no values")
        );
        assert!(
            format("{0}", 3)
                .unwrap_err()
                .contains("value 1 is never shown")
        );
    }
}
