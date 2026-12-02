//! L0-API1: the version rows and the `UNBUILT_FEATURES` refusals of the mod API 0.2.4
//! (design 6.10, revision 6.2; plan section 5.3), tested on whole packages.
//!
//! Each case edits the repository package `cedar` so that it uses ONE 0.2.4 feature, and packs
//! it twice:
//! - at `engine_api: "^0.2.3"` the version table refuses it, with the text of today
//!   (`cedar/manifest.ron: engine_api: `<feature>` needs engine api 0.2.4; `^0.2.3` admits 0.2.3`)
//!   and, for a feature written outside the manifest, the file and the field path;
//! - at `engine_api: "^0.2.4"` the version table passes, and the `UNBUILT_FEATURES` list refuses it
//!   with `cedar/<file>: <path>: `<feature>` is not built in this engine build; leave it out until
//!   an engine build supports it` (the text names no plan task: a modder cannot act on one),
//!   or (for a feature with no line, `owner` empty) the package loads.
//!
//! A case that passes on a tree with no 0.2.4 row would be a test that cannot fail: the control
//! test packs `cedar` unchanged at both requirements, and every other case is red on a tree
//! where its row is missing (the plants of the task).

use std::collections::BTreeMap;

mod common;

use common::{package_dir, read_files};
use turts_mod_api::{ENGINE_API_VERSION, ModError, RELEASED_ENGINE_APIS};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};

/// One edit of a file: the exact `old` text occurs once.
type Edit = (&'static str, &'static str, &'static str);

struct Case {
    /// The name of the version row, as in the message.
    feature: &'static str,
    /// The task that builds the feature (plan 5.3); empty when no line holds the feature back.
    owner: &'static str,
    /// The file in which the feature is written, and the field path in the message.
    file: &'static str,
    path: &'static str,
    edits: &'static [Edit],
    /// New files: `(path, text)`. The edits add them to the manifest.
    adds: &'static [(&'static str, &'static str)],
}

const MANIFEST: &str = "manifest.ron";

fn archive(engine_api: &str, case: &Case) -> PackageArchive {
    let mut files: BTreeMap<String, Vec<u8>> = read_files(&package_dir("cedar"));
    let text = String::from_utf8(files[MANIFEST].clone()).unwrap();
    assert!(
        text.contains("engine_api: \"^0.2.3\""),
        "cedar requires ^0.2.3"
    );
    let manifest = text.replace(
        "engine_api: \"^0.2.3\"",
        &format!("engine_api: \"{engine_api}\""),
    );
    files.insert(MANIFEST.into(), manifest.into_bytes());
    for (file, old, new) in case.edits {
        let text = String::from_utf8(files[*file].clone()).unwrap();
        assert_eq!(
            text.matches(old).count(),
            1,
            "{}: the edit target `{old}` must occur once in {file}",
            case.feature
        );
        files.insert((*file).to_string(), text.replacen(old, new, 1).into_bytes());
    }
    for (file, text) in case.adds {
        files.insert((*file).to_string(), text.as_bytes().to_vec());
    }
    if [
        "AlertTrigger::SupplyShort",
        "AlertTrigger::SupplyRestored",
        "Value::Supply",
        "Predicate::SupplyShort",
    ]
    .contains(&case.feature)
        && engine_api == "^0.2.13"
    {
        let manifest = String::from_utf8(files[MANIFEST].clone()).unwrap();
        files.insert(
            MANIFEST.into(),
            manifest
                .replace(
                    "resources: [\"resources/wood.ron\"],",
                    "resources: [\"resources/wood.ron\", \"resources/power.ron\"],",
                )
                .into_bytes(),
        );
        files.insert("resources/power.ron".into(), b"(id: \"power\", name: \"Power\", unit_name: \"amps\", kind: Supply(scope: Slot, counts: Completed))".to_vec());
        let hud = String::from_utf8(files[HUD].clone()).unwrap();
        files.insert(
            HUD.into(),
            hud.replace("\"cedar:wood\"", "\"cedar:power\"")
                .into_bytes(),
        );
    }
    if engine_api == "^0.2.14" {
        if case.feature == "behaviour Repair" {
            let mut worker: turts_mod_api::UnitDef = ron::de::from_bytes(&files[WORKER]).unwrap();
            worker.repairer = Some(turts_mod_api::RepairerDef {
                rate_per_second: 1,
                reach: 1.,
                cost: vec![],
                targets: turts_mod_api::TargetFilter::new(turts_mod_api::SlotRelation::Same),
                classes: vec![],
                auto_range: None,
            });
            files.insert(
                WORKER.into(),
                ron::ser::to_string(&worker).unwrap().into_bytes(),
            );
        }
        if case.feature == "behaviour CancelConstruction" {
            let mut depot: turts_mod_api::UnitDef = ron::de::from_bytes(&files[DEPOT]).unwrap();
            depot.placement = Some(turts_mod_api::SitePlacementDef {
                gap: 2.,
                node_clearance: 0.,
                in_build_area: false,
                site_health: turts_mod_api::Ratio {
                    numerator: 1,
                    denominator: 4,
                },
            });
            files.insert(
                DEPOT.into(),
                ron::ser::to_string(&depot).unwrap().into_bytes(),
            );
        }
    }
    PackageArchive::parse(&pack_files(&files).expect("pack in memory")).expect("package parses")
}

/// The server path and the client path: `content` never reads a visual, and `visuals` does.
fn load(archive: &PackageArchive) -> Result<(), ModError> {
    archive.content()?;
    archive.visuals()?;
    Ok(())
}

fn refusal(archive: &PackageArchive, what: &str) -> ModError {
    match load(archive) {
        Ok(()) => panic!("{what}: the package packs, a refusal was expected"),
        Err(error) => error,
    }
}

fn check(case: &Case) {
    let written_in = if case.file == MANIFEST {
        String::new()
    } else {
        format!(" (written in {}: {})", case.file, case.path)
    };
    if [
        "repairer",
        "cancel_refunds.destroyed",
        "technology cancel_refunds.destroyed",
        "payment: ChargeOverTime",
        "behaviour CancelConstruction",
        "behaviour Repair",
        "smart target OwnDamaged",
        "needs: Repairer",
        "health without removal",
        "ItemField::State",
        "ItemField::Paid",
        "ItemField::Refund",
        "Source::ConstructionQueue",
    ]
    .contains(&case.feature)
    {
        for requirement in ["^0.2.3", "^0.2.4", "^0.2.13"] {
            let error = refusal(&archive(requirement, case), case.feature);
            assert_eq!(
                error.to_string(),
                format!(
                    "cedar/manifest.ron: engine_api: `{}` needs engine api 0.2.14; `{requirement}` admits 0.2.13{written_in}",
                    case.feature
                )
            );
        }
        load(&archive("^0.2.14", case))
            .unwrap_or_else(|error| panic!("{} now ships: {error}", case.feature));
        return;
    }
    if [
        "provides",
        "consumes",
        "producer.when_short",
        "constructor.when_short",
        "weapon.when_short",
        "income",
        "kind: Supply",
        "AlertTrigger::SupplyShort",
        "AlertTrigger::SupplyRestored",
        "Value::Supply",
        "Predicate::SupplyShort",
    ]
    .contains(&case.feature)
    {
        for requirement in ["^0.2.3", "^0.2.4", "^0.2.12"] {
            let error = refusal(&archive(requirement, case), case.feature);
            assert_eq!(
                error.to_string(),
                format!(
                    "cedar/manifest.ron: engine_api: `{}` needs engine api 0.2.13; `{requirement}` admits 0.2.12{written_in}",
                    case.feature
                )
            );
        }
        load(&archive("^0.2.13", case))
            .unwrap_or_else(|error| panic!("{} now ships: {error}", case.feature));
        return;
    }
    let error = refusal(&archive("^0.2.3", case), case.feature);
    assert_eq!(
        error.to_string(),
        format!(
            "cedar/manifest.ron: engine_api: `{}` needs engine api 0.2.4; `^0.2.3` admits 0.2.3{written_in}",
            case.feature
        ),
        "{} at ^0.2.3",
        case.feature
    );
    let current = archive("^0.2.4", case);
    if case.owner.is_empty() {
        load(&current).unwrap_or_else(|error| panic!("{} at ^0.2.4: {error}", case.feature));
    } else {
        assert_eq!(
            refusal(&current, case.feature).to_string(),
            format!(
                "cedar/{}: {}: `{}` is not built in this engine build; leave it out until an engine build supports it",
                case.file, case.path, case.feature
            ),
            "{} at ^0.2.4",
            case.feature
        );
    }
}

// ---- Anchors in the text of `cedar` ----

const WORKER: &str = "units/worker.ron";
const WORKER_TAIL: &str = "drop_off: None, producer: None,";
const DEPOT: &str = "units/depot.ron";
const DEPOT_TAIL: &str = "(x: 0.0, y: -4.0)])),";
const HIRE: &str = "production/hire.ron";
const HIRE_TAIL: &str = "payment: ReserveThenCharge,";
const HUD: &str = "interface/hud.ron";
const RULES: &str = "orders/rules.ron";
const MAP: &str = "maps/clearing.ron";
const MAP_ANCHOR: &str =
    r#"(unit: "cedar:worker", owner_slot: 0, pos: (x: 12.0, y: 8.0), contents: []),"#;
const ASSETS: &str = "assets/assets.ron";
const VISUAL: &str = "visuals/worker.ron";
const EXPORT_ANCHOR: &str = r#"interface: ["interface/hud.ron"],"#;
const ROOT: &str = "    root: [\n";
const ALERTS: &str = "    alerts: [],\n";
const WORLD_END: &str = r##"health: "#00ff00")),"##;
const GUIDE: &str = "    guide: [],";

/// A new order file, listed in the manifest.
const ORDER_FILE: &str = "orders/order_new.ron";
const ORDERS_EXPORT: &str = r#""orders/rules.ron"],"#;

/// A new `Text` widget at the top of the interface file, with `slot` as its text value.
fn text_widget(text: &str) -> String {
    format!(
        r##"{ROOT}        (id: "t_new", at: Some((anchor: TopLeft, offset: (0.0, 0.0), pivot: None)), size: (w: Px(10.0), h: Px(10.0)), widget: Text(text: {text}, font: None, size: 12, colour: "#ffffff", align: Left, wrap: false)),
"##
    )
}

// ---- RAW rows: a field that is written in the file, with any value, also an empty one ----

macro_rules! raw_case {
    ($name:ident, $feature:expr, $owner:expr, $file:expr, $path:expr, $edits:expr) => {
        #[test]
        fn $name() {
            check(&Case {
                feature: $feature,
                owner: $owner,
                file: $file,
                path: $path,
                edits: $edits,
                adds: &[],
            });
        }
    };
}

/// A1, A2, A3: the three export groups of the manifest (an explicit empty list is a use).
#[test]
fn a1_a2_a3_new_export_groups() {
    for (feature, owner, group) in [
        ("exports.combat", "", "combat"),
        ("exports.match", "", "match"),
        ("exports.visual_effects", "", "visual_effects"),
    ] {
        let edits: &'static [Edit] = Box::leak(Box::new([(
            MANIFEST,
            EXPORT_ANCHOR,
            leak(format!("{EXPORT_ANCHOR} {group}: [],")),
        )]));
        check(&Case {
            feature,
            owner,
            file: MANIFEST,
            path: Box::leak(format!("exports.{group}").into_boxed_str()),
            edits,
            adds: &[],
        });
    }
}

raw_case!(
    u1_armour,
    "armour",
    "",
    WORKER,
    "armour",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, armour: None,"
    )]
);
raw_case!(
    u2_weapon_damage_type,
    "weapon.damage_type",
    "",
    WORKER,
    "weapon.damage_type",
    &[
        (
            WORKER,
            WORKER_TAIL,
            "drop_off: None, producer: None, weapon: Some((range: 1.0, cooldown_ms: 1, damage: 1, ammo: None, targets: (slots: Other), damage_type: None)),"
        ),
        (
            WORKER,
            "gatherer: Some((items: [\"cedar:wood\"], gather_per_second: 5,\n        unload_per_second: 10, interaction_range: 0.5)),",
            "gatherer: None,"
        )
    ]
);
raw_case!(
    u4_acquire,
    "acquire",
    "",
    WORKER,
    "acquire",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, acquire: None,"
    )]
);
raw_case!(
    u5_provides,
    "provides",
    "L-PWR",
    WORKER,
    "provides",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, provides: [],"
    )]
);
raw_case!(
    u5_consumes,
    "consumes",
    "L-PWR",
    WORKER,
    "consumes",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, consumes: [],"
    )]
);
raw_case!(
    u6_weapon_when_short,
    "weapon.when_short",
    "L-PWR",
    WORKER,
    "weapon.when_short",
    &[
        (
            WORKER,
            WORKER_TAIL,
            "drop_off: None, producer: None, weapon: Some((range: 1.0, cooldown_ms: 1, damage: 1, ammo: None, targets: (slots: Other), when_short: [])),"
        ),
        (
            WORKER,
            "gatherer: Some((items: [\"cedar:wood\"], gather_per_second: 5,\n        unload_per_second: 10, interaction_range: 0.5)),",
            "gatherer: None,"
        )
    ]
);
raw_case!(
    u6_producer_when_short,
    "producer.when_short",
    "L-PWR",
    DEPOT,
    "producer.when_short",
    &[(DEPOT, DEPOT_TAIL, "(x: 0.0, y: -4.0)], when_short: [])),")]
);
raw_case!(
    u7_income,
    "income",
    "L-INC",
    DEPOT,
    "income",
    &[(DEPOT, DEPOT_TAIL, "(x: 0.0, y: -4.0)])), income: None,")]
);
raw_case!(
    u8_spawn_order,
    "spawn_order",
    "",
    WORKER,
    "spawn_order",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, spawn_order: None,"
    )]
);
raw_case!(
    k1_constructor,
    "constructor",
    "",
    DEPOT,
    "constructor",
    &[(
        DEPOT,
        DEPOT_TAIL,
        "(x: 0.0, y: -4.0)])), constructor: None,"
    )]
);
raw_case!(
    k2_placement,
    "placement",
    "",
    DEPOT,
    "placement",
    &[(DEPOT, DEPOT_TAIL, "(x: 0.0, y: -4.0)])), placement: None,")]
);
raw_case!(
    k3_build_area,
    "build_area",
    "",
    DEPOT,
    "build_area",
    &[(DEPOT, DEPOT_TAIL, "(x: 0.0, y: -4.0)])), build_area: None,")]
);
raw_case!(
    r1_repairer,
    "repairer",
    "L-REP",
    WORKER,
    "repairer",
    &[(
        WORKER,
        WORKER_TAIL,
        "drop_off: None, producer: None, repairer: None,"
    )]
);
raw_case!(
    k5_cancel_refunds_destroyed,
    "cancel_refunds.destroyed",
    "L-DES",
    HIRE,
    "cancel_refunds.destroyed",
    &[(
        HIRE,
        "output_blocked: (numerator: 1, denominator: 1),",
        "output_blocked: (numerator: 1, denominator: 1), destroyed: (numerator: 0, denominator: 1),"
    )]
);
raw_case!(
    o8_hotkey,
    "hotkey",
    "",
    HIRE,
    "hotkey",
    &[(HIRE, HIRE_TAIL, "payment: ReserveThenCharge, hotkey: None,")]
);
raw_case!(
    o10_card,
    "card",
    "UI-HUD",
    HIRE,
    "card",
    &[(HIRE, HIRE_TAIL, "payment: ReserveThenCharge, card: None,")]
);
raw_case!(
    m3_start_order,
    "start_order",
    "",
    MAP,
    "placements.start_order",
    &[(
        MAP,
        MAP_ANCHOR,
        r#"(unit: "cedar:worker", owner_slot: 0, pos: (x: 12.0, y: 8.0), contents: [], start_order: None),"#
    )]
);
raw_case!(
    o7_rally,
    "rally",
    "L-RLY",
    RULES,
    "rally",
    &[(RULES, "    ])", "    ], rally: None)")]
);
raw_case!(
    h14_hints,
    "hints",
    "",
    HUD,
    "hints",
    &[(HUD, GUIDE, "    guide: [],\n    hints: [],")]
);
raw_case!(
    h14_hint_fallback,
    "hint_fallback",
    "",
    HUD,
    "hint_fallback",
    &[(HUD, GUIDE, "    guide: [],\n    hint_fallback: None,")]
);
raw_case!(
    h18_start_selection,
    "start_selection",
    "UI-HINT",
    HUD,
    "start_selection",
    &[(HUD, GUIDE, "    guide: [],\n    start_selection: None,")]
);
raw_case!(
    h3_states,
    "states",
    "",
    HUD,
    "states",
    &[(HUD, GUIDE, "    guide: [],\n    states: {},")]
);
raw_case!(
    h20_alert_sound_gap,
    "alert_sound_gap_secs",
    "",
    HUD,
    "alert_sound_gap_secs",
    &[(
        HUD,
        GUIDE,
        "    guide: [],\n    alert_sound_gap_secs: None,"
    )]
);
raw_case!(
    h16_effects_voices,
    "effects_voices",
    "",
    HUD,
    "effects_voices",
    &[(HUD, GUIDE, "    guide: [],\n    effects_voices: None,")]
);
raw_case!(
    h16_audible_range,
    "audible_range",
    "",
    HUD,
    "audible_range",
    &[(HUD, GUIDE, "    guide: [],\n    audible_range: None,")]
);
raw_case!(
    h19_role,
    "role",
    "UI-HUD",
    HUD,
    "units.*.role",
    &[(
        HUD,
        "    units: {},",
        r#"    units: {"cedar:worker": (icon: None, portrait: None, responses: {}, role: None)},"#
    )]
);
raw_case!(
    h2_cursor_place,
    "cursors.place",
    "",
    HUD,
    "cursors.place",
    &[
        (HUD, "    cursors: {},", r#"    cursors: {"place": "cur"},"#),
        (
            ASSETS,
            "cursors: [])",
            r#"cursors: [(id: "cur", image: "icon_order_move", hotspot: (0, 0))])"#
        )
    ]
);
raw_case!(
    h2_cursor_repair,
    "cursors.repair",
    "",
    HUD,
    "cursors.repair",
    &[
        (
            HUD,
            "    cursors: {},",
            r#"    cursors: {"repair": "cur"},"#
        ),
        (
            ASSETS,
            "cursors: [])",
            r#"cursors: [(id: "cur", image: "icon_order_move", hotspot: (0, 0))])"#
        )
    ]
);
raw_case!(
    h2_cursor_rally,
    "cursors.rally",
    "",
    HUD,
    "cursors.rally",
    &[
        (HUD, "    cursors: {},", r#"    cursors: {"rally": "cur"},"#),
        (
            ASSETS,
            "cursors: [])",
            r#"cursors: [(id: "cur", image: "icon_order_move", hotspot: (0, 0))])"#
        )
    ]
);
raw_case!(
    h6_alert_kind,
    "alerts.kind",
    "",
    HUD,
    "alerts.kind",
    &[(
        HUD,
        ALERTS,
        r#"    alerts: [(id: "a", trigger: OwnUnitDamaged, kind: Event, sound: None, text: "t", minimap_ping: false, cooldown: 1.0, priority: 0, coalesce_radius: 0.0)],
"#
    )]
);
raw_case!(
    h11_world_rally,
    "world.rally",
    "",
    HUD,
    "world.rally",
    &[(HUD, WORLD_END, r##"health: "#00ff00"), rally: None),"##)]
);
raw_case!(
    h11_world_progress_bar,
    "world.progress_bar",
    "",
    HUD,
    "world.progress_bar",
    &[(
        HUD,
        WORLD_END,
        r##"health: "#00ff00"), progress_bar: None),"##
    )]
);
raw_case!(
    h11_world_cargo_bar,
    "world.cargo_bar",
    "",
    HUD,
    "world.cargo_bar",
    &[(HUD, WORLD_END, r##"health: "#00ff00"), cargo_bar: None),"##)]
);
raw_case!(
    h11_world_placement,
    "world.placement",
    "",
    HUD,
    "world.placement",
    &[(HUD, WORLD_END, r##"health: "#00ff00"), placement: None),"##)]
);
raw_case!(
    h11_world_float_text,
    "world.float_text",
    "L-FX-PRES",
    HUD,
    "world.float_text",
    &[(
        HUD,
        WORLD_END,
        r##"health: "#00ff00"), float_text: None),"##
    )]
);
raw_case!(
    h12_scale_to_footprint,
    "world.health_bar.scale_to_footprint",
    "",
    HUD,
    "world.health_bar.scale_to_footprint",
    &[(
        HUD,
        WORLD_END,
        r##"health: "#00ff00", scale_to_footprint: false)),"##
    )]
);
raw_case!(
    h24_unit_labels,
    "world.unit_labels",
    "",
    HUD,
    "world.unit_labels",
    &[(
        HUD,
        WORLD_END,
        r##"health: "#00ff00"), unit_labels: None),"##
    )]
);
raw_case!(
    v1_models,
    "models",
    "",
    ASSETS,
    "models",
    &[(ASSETS, "cursors: [])", "cursors: [], models: [])")]
);
raw_case!(
    v2_model,
    "model",
    "",
    VISUAL,
    "model",
    &[(VISUAL, "shape:", "model: None, shape:")]
);
raw_case!(
    v4_effects,
    "effects",
    "",
    VISUAL,
    "effects",
    &[(VISUAL, "shape:", "effects: None, shape:")]
);

// ---- VAR rows: the parsed value holds the new variant ----

macro_rules! var_case {
    ($name:ident, $feature:expr, $owner:expr, $file:expr, $path:expr, $edits:expr, $adds:expr) => {
        #[test]
        fn $name() {
            check(&Case {
                feature: $feature,
                owner: $owner,
                file: $file,
                path: $path,
                edits: $edits,
                adds: $adds,
            });
        }
    };
}

// S1: a `Supply` resource, in a new resource file.
var_case!(
    s1_supply_resource,
    "kind: Supply",
    "L-PWR",
    "resources/power.ron",
    "kind",
    &[(
        MANIFEST,
        r#"resources: ["resources/wood.ron"],"#,
        r#"resources: ["resources/wood.ron", "resources/power.ron"],"#
    )],
    &[(
        "resources/power.ron",
        r#"(id: "power", name: "Power", unit_name: "amps", kind: Supply(scope: Slot, counts: Completed))"#
    )]
);

// P1: `payment: ChargeOverTime`.
var_case!(
    p1_charge_over_time,
    "payment: ChargeOverTime",
    "L-PAY",
    HIRE,
    "payment",
    &[(HIRE, HIRE_TAIL, "payment: ChargeOverTime,")],
    &[]
);

// L1: the new relations; no line holds them back (the relation function of `turts_rules`
// serves them in this task).
var_case!(
    l1_ally,
    "SlotRelation::Ally",
    "",
    "units/turret.ron",
    "weapon.targets.slots",
    &[(
        MANIFEST,
        r#"units: ["units/depot.ron", "units/worker.ron"],"#,
        r#"units: ["units/depot.ron", "units/worker.ron", "units/turret.ron"],"#
    )],
    &[(
        "units/turret.ron",
        r#"(id: "turret", name: "Turret", footprint: Circle(radius: 1.0), movement: None, inventory: None, gatherer: None, drop_off: None, producer: None, health: Some((max: 10)), removal: Some((by_command: false, contents: Destroy)), weapon: Some((range: 5.0, cooldown_ms: 900, damage: 8, ammo: None, targets: (slots: Ally))))"#
    )]
);
var_case!(
    l1_enemy,
    "SlotRelation::Enemy",
    "",
    "units/turret.ron",
    "weapon.targets.slots",
    &[(
        MANIFEST,
        r#"units: ["units/depot.ron", "units/worker.ron"],"#,
        r#"units: ["units/depot.ron", "units/worker.ron", "units/turret.ron"],"#
    )],
    &[(
        "units/turret.ron",
        r#"(id: "turret", name: "Turret", footprint: Circle(radius: 1.0), movement: None, inventory: None, gatherer: None, drop_off: None, producer: None, health: Some((max: 10)), removal: Some((by_command: false, contents: Destroy)), weapon: Some((range: 5.0, cooldown_ms: 900, damage: 8, ammo: None, targets: (slots: Enemy))))"#
    )]
);

// O2 to O5, O9: a new order file with a new behaviour or target. `behaviour Construct` and the
// rows of the smart rules cannot be isolated on a whole package (a `Construct` order needs the
// target `ContentAtPoint`, and a smart rule needs its order): the unit tests of
// `version_table.rs` and `variants.rs` test them one by one.
macro_rules! order_case {
    ($name:ident, $feature:expr, $owner:expr, $behaviour:expr, $target:expr, $units:expr, $path:expr) => {
        var_case!($name, $feature, $owner, ORDER_FILE, $path,
            &[(MANIFEST, ORDERS_EXPORT, r#""orders/rules.ron", "orders/order_new.ron"],"#)],
            &[(ORDER_FILE, concat!(r#"(id: "order_new", name: "N", behaviour: "#, $behaviour, ", target: ", $target, r#", fire: None, engage: None, icon: "icon_order_move", hotkey: "key_move", cursor: None, card: None, units: "#, $units, r#", description: "d")"#))]);
    };
}
order_case!(
    o2_cancel_construction,
    "behaviour CancelConstruction",
    "L-CON3",
    "CancelConstruction",
    "None",
    r#"["cedar:depot"]"#,
    "behaviour"
);
order_case!(
    o3_set_rally,
    "behaviour SetRally",
    "",
    "SetRally",
    "Point",
    r#"["cedar:depot"]"#,
    "behaviour"
);
order_case!(
    o4_repair,
    "behaviour Repair",
    "L-REP",
    "Repair",
    "Unit",
    r#"["cedar:worker"]"#,
    "behaviour"
);
order_case!(
    o9_surrender,
    "behaviour Surrender",
    "",
    "Surrender",
    "None",
    "[]",
    "behaviour"
);
// `Construct` with its target: the row of the target comes first in the table.
order_case!(
    o5_content_at_point,
    "target: ContentAtPoint",
    "",
    "Construct",
    "ContentAtPoint",
    "[]",
    "target"
);

// H4: the new alert triggers.
macro_rules! trigger_case {
    ($name:ident, $trigger:expr, $feature:expr, $owner:expr) => {
        var_case!($name, $feature, $owner, HUD, "alerts[0].trigger",
            &[(HUD, ALERTS, concat!(r#"    alerts: [(id: "a", trigger: "#, $trigger, r#", sound: None, text: "t", minimap_ping: false, cooldown: 1.0, priority: 0, coalesce_radius: 0.0)],
"#))], &[]);
    };
}
trigger_case!(
    h4_construction_complete,
    "ConstructionComplete",
    "AlertTrigger::ConstructionComplete",
    ""
);
trigger_case!(
    h4_supply_short,
    r#"SupplyShort("cedar:wood")"#,
    "AlertTrigger::SupplyShort",
    "UI-ALERT"
);
trigger_case!(
    h4_supply_restored,
    r#"SupplyRestored("cedar:wood")"#,
    "AlertTrigger::SupplyRestored",
    ""
);
trigger_case!(
    h4_gatherer_idle,
    "GathererIdle(5.0)",
    "AlertTrigger::GathererIdle",
    ""
);
trigger_case!(
    h4_slot_disconnected,
    "SlotDisconnected",
    "AlertTrigger::SlotDisconnected",
    ""
);
trigger_case!(
    h4_slot_reconnected,
    "SlotReconnected",
    "AlertTrigger::SlotReconnected",
    ""
);

/// H7 to H10: new widget variants, in the text of a widget.
// `text_widget` builds a `String`; a case holds `&'static str`, so the table tests leak it.
fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

#[test]
fn h7_value_variants_in_a_text_widget() {
    for (value, feature, owner) in [
        (
            r#"Bind(Supply("cedar:wood", Provided))"#,
            "Value::Supply",
            "UI-HUD",
        ),
        ("Bind(Connection)", "Value::Connection", ""),
        ("Bind(Outcome)", "Value::Outcome", ""),
        ("Bind(OutcomeReason)", "Value::OutcomeReason", ""),
        ("Bind(MatchClock)", "Value::MatchClock", ""),
        ("Bind(MatchStats(UnitsTrained))", "Value::MatchStats", ""),
        ("Bind(Hint)", "Value::Hint", ""),
        (
            "Bind(SelectionPrimary(Activity))",
            "PrimaryField::Activity",
            "",
        ),
        (
            "Bind(SelectionPrimary(Cargo))",
            "PrimaryField::Cargo",
            "UI2-HUD",
        ),
        ("Bind(SelectionPrimary(Armour))", "PrimaryField::Armour", ""),
        ("Item(Role)", "ItemField::Role", "UI-HUD"),
        ("Item(State)", "ItemField::State", "UI-HUD"),
        ("Item(Paid)", "ItemField::Paid", "UI-HUD"),
        ("Item(Refund)", "ItemField::Refund", "UI-HUD"),
        ("Item(Badge)", "ItemField::Badge", "UI-HUD"),
        ("Item(BuildTimeNow)", "ItemField::BuildTimeNow", "UI2-HUD"),
        ("Item(SupplyChange)", "ItemField::SupplyChange", "UI2-HUD"),
        (
            "Item(CausesShortage)",
            "ItemField::CausesShortage",
            "UI2-HUD",
        ),
    ] {
        let edit: &'static [Edit] = Box::leak(Box::new([(HUD, ROOT, leak(text_widget(value)))]));
        check(&Case {
            feature,
            owner,
            file: HUD,
            path: "root[t_new].widget.text",
            edits: edit,
            adds: &[],
        });
    }
}

/// H10: the new predicates, in the `visible` list of a widget.
#[test]
fn h10_predicates_in_a_visible_list() {
    for (predicate, feature, owner) in [
        ("Placing", "Predicate::Placing", ""),
        ("MatchOver", "Predicate::MatchOver", ""),
        ("OutcomeIs(Victory)", "Predicate::OutcomeIs", ""),
        ("HintShown", "Predicate::HintShown", ""),
        (
            r#"SupplyShort("cedar:wood")"#,
            "Predicate::SupplyShort",
            "UI-HUD",
        ),
        ("ItemHas(Count)", "Predicate::ItemHas", "UI-HUD"),
        ("PrimaryHasValue(Health)", "Predicate::PrimaryHasValue", ""),
    ] {
        let widget = format!(
            r##"{ROOT}        (id: "t_new", at: Some((anchor: TopLeft, offset: (0.0, 0.0), pivot: None)), size: (w: Px(10.0), h: Px(10.0)), visible: [{predicate}], widget: Text(text: Literal("x"), font: None, size: 12, colour: "#ffffff", align: Left, wrap: false)),
"##
        );
        let edit: &'static [Edit] = Box::leak(Box::new([(HUD, ROOT, leak(widget))]));
        check(&Case {
            feature,
            owner,
            file: HUD,
            path: "root[t_new].visible",
            edits: edit,
            adds: &[],
        });
    }
}

/// H7: a new `Source` variant, in a list widget.
#[test]
fn h7_source_variants_in_a_list_widget() {
    for (source, feature, owner) in [
        ("ConstructionQueue", "Source::ConstructionQueue", "UI-HUD"),
        ("Sites", "Source::Sites", ""),
        ("Notices", "Source::Notices", ""),
        ("SelectionTypes", "Source::SelectionTypes", "UI-HUD"),
    ] {
        let widget = format!(
            r##"{ROOT}        (id: "t_new", at: Some((anchor: TopLeft, offset: (0.0, 0.0), pivot: None)), size: (w: Px(10.0), h: Px(10.0)), widget: List(source: {source}, direction: Vertical, gap: 1, max_items: 2, item: (id: "t_item", size: (w: Fill, h: Px(8.0)), widget: Text(text: Literal("x"), font: None, size: 12, colour: "#ffffff", align: Left, wrap: false)))),
"##
        );
        let edit: &'static [Edit] = Box::leak(Box::new([(HUD, ROOT, leak(widget))]));
        check(&Case {
            feature,
            owner,
            file: HUD,
            path: "root[t_new].widget.source",
            edits: edit,
            adds: &[],
        });
    }
}

/// H13: `font` and `size` of a `Button`, detected on the parsed value; a `Text` that writes
/// `font` and `size` (every package does) is not a use.
#[test]
fn h13_button_font_and_size_are_a_use_but_a_text_font_is_not() {
    for (tail, feature, path) in [
        (
            ", font: None",
            "Button.font",
            "root[hud_order_move_button].widget.font",
        ),
        (
            ", size: None",
            "Button.size",
            "root[hud_order_move_button].widget.size",
        ),
    ] {
        let old = r#"widget: Button(icon: None, label: Some(Literal("Move selected units")), action: Order("cedar:order_move"), hotkey_label: true)"#;
        let new = format!(
            r#"widget: Button(icon: None, label: Some(Literal("Move selected units")), action: Order("cedar:order_move"), hotkey_label: true{tail})"#
        );
        let edit: &'static [Edit] = Box::leak(Box::new([(HUD, old, leak(new))]));
        check(&Case {
            feature,
            owner: "",
            file: HUD,
            path,
            edits: edit,
            adds: &[],
        });
    }
}

/// H17: a placeholder in an alert text is a use only for the edition 0.2.4 (T4): a `^0.2.3`
/// package shows `{unit}` as written, and packs.
#[test]
fn h17_placeholder_is_a_use_in_the_edition_0_2_4_only() {
    let edit = (
        HUD,
        ALERTS,
        r#"    alerts: [(id: "a", trigger: OwnUnitDamaged, sound: None, text: "{unit} hit", minimap_ping: false, cooldown: 1.0, priority: 0, coalesce_radius: 0.0)],
"#,
    );
    let case = Case {
        feature: "placeholder {unit}",
        owner: "",
        file: HUD,
        path: "alerts[0].text",
        edits: Box::leak(Box::new([edit])),
        adds: &[],
    };
    archive("^0.2.3", &case)
        .content()
        .expect("edition 0.2.3: `{unit}` is text, not a placeholder");
    archive("^0.2.4", &case)
        .content()
        .expect("edition 0.2.4: `{unit}` is built");
}

// ---- The control and the bump ----

/// The package with no 0.2.4 feature packs at both requirements: the rows do not fire on
/// today's forms. Every repository package (they all require `^0.2.3`) is checked in
/// `tests/mc_content.rs`, `tests/forge_package.rs` and by the `turts-pack` run of the task.
#[test]
fn a_package_with_no_new_feature_is_accepted_at_both_requirements() {
    let none = Case {
        feature: "none",
        owner: "",
        file: MANIFEST,
        path: "",
        edits: &[],
        adds: &[],
    };
    archive("^0.2.3", &none).content().expect("^0.2.3");
    archive("^0.2.4", &none).content().expect("^0.2.4");
}

/// The current release preserves the historical releases used by feature-floor fixtures.
#[test]
fn the_engine_api_retains_historical_releases_and_adds_0_2_32() {
    assert_eq!(ENGINE_API_VERSION, "0.2.40");
    assert_eq!(RELEASED_ENGINE_APIS.last(), Some(&"0.2.40"));
    assert_eq!(RELEASED_ENGINE_APIS.len(), 42);
    assert_eq!(RELEASED_ENGINE_APIS[19], "0.2.18");
    assert_eq!(RELEASED_ENGINE_APIS[18], "0.2.17");
    assert_eq!(RELEASED_ENGINE_APIS[19], "0.2.18");
    assert_eq!(RELEASED_ENGINE_APIS[15], "0.2.14");
    assert_eq!(RELEASED_ENGINE_APIS[16], "0.2.15");
    assert_eq!(RELEASED_ENGINE_APIS[17], "0.2.16");
}

/// The order rules keep their `rally` list on the way through the archive reader (the raw rules
/// type of `archive.rs` had to learn the field, or the list was lost or refused).
#[test]
fn the_order_rules_reader_keeps_the_rally_list() {
    let case = Case {
        feature: "rally",
        owner: "L-RLY",
        file: RULES,
        path: "rally",
        edits: &[(
            RULES,
            "    ])",
            r#"    ], rally: Some([(target: Ground, needs: Movement, order: "cedar:order_move")]))"#,
        )],
        adds: &[],
    };
    let rules = archive("^0.2.4", &case)
        .order_rules()
        .expect("the rules file parses");
    let [(_, definition)] = rules.as_slice() else {
        panic!("one rules file: {rules:?}");
    };
    assert_eq!(definition.rally.as_ref().map(Vec::len), Some(1));
    // The control: a rules file with no `rally` has `None`.
    let plain = archive("^0.2.4", &Case { edits: &[], ..case })
        .order_rules()
        .unwrap();
    assert_eq!(plain[0].1.rally, None);
}

// ---- API 0.2.24: the result table, the away predicate and two statistics ----

/// The four new names of API 0.2.24 each need it: a package that says `^0.2.23` is refused with the
/// feature and the version, and a package that says `^0.2.24` packs. Red when a row of the version
/// table or a detector in `variants.rs` is missing (the package packs at `^0.2.23`).
#[test]
fn the_result_table_features_need_api_0_2_24() {
    let credits: Edit = (
        MANIFEST,
        r#"resources: ["resources/wood.ron"],"#,
        r#"resources: ["resources/wood.ron", "resources/credits.ron"],"#,
    );
    let credits_file: (&'static str, &'static str) = (
        "resources/credits.ron",
        r#"(id: "credits", name: "Credits", unit_name: "credit", kind: Balance)"#,
    );
    let list = r##"List(source: MatchSlots, direction: Vertical, gap: 2, max_items: 2, item: (id: "r", size: (w: Fill, h: Px(10.0)), widget: Text(text: Item(Name), font: None, size: 12, colour: "#ffffff", align: Left, wrap: false)))"##;
    let list_widget = format!(
        r##"{ROOT}        (id: "t_new", at: Some((anchor: TopLeft, offset: (0.0, 0.0), pivot: None)), size: (w: Px(10.0), h: Px(10.0)), widget: {list}),
"##
    );
    let away_widget = format!(
        r##"{ROOT}        (id: "t_new", at: Some((anchor: TopLeft, offset: (0.0, 0.0), pivot: None)), size: (w: Px(10.0), h: Px(10.0)), visible: [SlotAway], widget: Text(text: Bind(Connection), font: None, size: 12, colour: "#ffffff", align: Left, wrap: false)),
"##
    );
    let cases: [(&str, String); 4] = [
        ("Source::MatchSlots", list_widget),
        ("Predicate::SlotAway", away_widget),
        (
            "StatField::StructuresDestroyed",
            text_widget("Bind(MatchStats(StructuresDestroyed))"),
        ),
        (
            "StatField::Spent",
            text_widget(r#"Bind(MatchStats(Spent("cedar:credits")))"#),
        ),
    ];
    for (feature, widget) in cases {
        let edits: &'static [Edit] = Box::leak(Box::new([(HUD, ROOT, leak(widget)), credits]));
        let adds: &'static [(&str, &str)] = Box::leak(Box::new([credits_file]));
        let case = Case {
            feature,
            owner: "",
            file: HUD,
            path: "",
            edits,
            adds,
        };
        let error = refusal(&archive("^0.2.23", &case), feature).to_string();
        assert!(
            error.contains(&format!(
                "`{feature}` needs engine api 0.2.24; `^0.2.23` admits 0.2.23"
            )),
            "{feature}: {error}"
        );
        load(&archive("^0.2.24", &case))
            .unwrap_or_else(|error| panic!("{feature} at ^0.2.24: {error}"));
    }
}

// ---- API 0.2.25 (lane E economy): BlockStart (G3) and `requires` (G11) ----

/// A feature of API 0.2.25: `^0.2.24` is refused with the row and the version, `^0.2.25` packs.
/// Red when a row of the version table or a detector in `variants.rs` is missing.
fn check_0_2_25(case: &Case) {
    let error = refusal(&archive("^0.2.24", case), case.feature).to_string();
    assert_eq!(
        error,
        format!(
            "cedar/manifest.ron: engine_api: `{}` needs engine api 0.2.25; `^0.2.24` admits 0.2.24 (written in {}: {})",
            case.feature, case.file, case.path
        )
    );
    load(&archive("^0.2.25", case))
        .unwrap_or_else(|error| panic!("{} at ^0.2.25: {error}", case.feature));
}

const POWER_RESOURCE: (&str, &str, &str) = (
    MANIFEST,
    r#"resources: ["resources/wood.ron"],"#,
    r#"resources: ["resources/wood.ron", "resources/power.ron"],"#,
);
const POWER_FILE: (&str, &str) = (
    "resources/power.ron",
    r#"(id: "power", name: "Power", unit_name: "amps", kind: Supply(scope: Slot, counts: Completed))"#,
);

#[test]
fn g3_block_start_needs_api_0_2_25() {
    check_0_2_25(&Case {
        feature: "ShortEffect::BlockStart",
        owner: "",
        file: DEPOT,
        path: "producer.when_short[0].effect",
        edits: &[
            POWER_RESOURCE,
            (
                DEPOT,
                DEPOT_TAIL,
                r#"(x: 0.0, y: -4.0)], when_short: [(resource: "cedar:power", effect: BlockStart)])),"#,
            ),
        ],
        adds: &[POWER_FILE],
    });
}

#[test]
fn g11_requires_needs_api_0_2_25() {
    check_0_2_25(&Case {
        feature: "production.requires",
        owner: "",
        file: HIRE,
        path: "requires",
        edits: &[(
            HIRE,
            HIRE_TAIL,
            r#"payment: ReserveThenCharge, requires: ["cedar:depot"],"#,
        )],
        adds: &[],
    });
}

/// G11. A `requires` entry must be a unit or a technology, must not be the output of the recipe
/// (the first one could never be made) and must be named once. Red when `validate_requires` is
/// missing: each package packs.
#[test]
fn g11_requires_is_checked() {
    let cases: [(&str, &str); 3] = [
        (
            r#"requires: ["cedar:nothing"],"#,
            "requires[0]: `cedar:nothing` is neither a unit nor a technology",
        ),
        (
            r#"requires: ["cedar:worker"],"#,
            "requires[0]: `cedar:worker` is the output of the recipe: it could never be made",
        ),
        (
            r#"requires: ["cedar:depot", "cedar:depot"],"#,
            "requires[1]: second entry for `cedar:depot`",
        ),
    ];
    for (requires, message) in cases {
        let edits: &'static [Edit] = Box::leak(Box::new([(
            HIRE,
            HIRE_TAIL,
            leak(format!("payment: ReserveThenCharge, {requires}")),
        )]));
        let case = Case {
            feature: "production.requires",
            owner: "",
            file: HIRE,
            path: "requires",
            edits,
            adds: &[],
        };
        let error = refusal(&archive("^0.2.25", &case), requires).to_string();
        assert!(error.contains(message), "{requires}: {error}");
    }
}

const CREDITS_RESOURCE: (&str, &str, &str) = (
    MANIFEST,
    r#"resources: ["resources/wood.ron"],"#,
    r#"resources: ["resources/wood.ron", "resources/credits.ron"],"#,
);
const CREDITS_FILE: (&str, &str) = (
    "resources/credits.ron",
    r#"(id: "credits", name: "Credits", unit_name: "credit", kind: Balance)"#,
);
const WORKER_GATHERER: &str = "gatherer: Some((items: [\"cedar:wood\"], gather_per_second: 5,\n        unload_per_second: 10, interaction_range: 0.5)),";
const UPKEEP_ROW: &str = r#"upkeep: [(resource: "cedar:credits", amount: 1, period_ms: 1000, when_short: [DisableWeapon])],"#;
const ARMED: &str = "drop_off: None, producer: None, weapon: Some((range: 1.0, cooldown_ms: 1, damage: 1, ammo: None, targets: (slots: Other))),";

#[test]
fn g13_upkeep_needs_api_0_2_25() {
    let edits: &'static [Edit] = Box::leak(Box::new([
        CREDITS_RESOURCE,
        (WORKER, WORKER_TAIL, leak(format!("{ARMED} {UPKEEP_ROW}"))),
        (WORKER, WORKER_GATHERER, "gatherer: None,"),
    ]));
    check_0_2_25(&Case {
        feature: "upkeep",
        owner: "",
        file: WORKER,
        path: "upkeep",
        edits,
        adds: &[CREDITS_FILE],
    });
}

#[test]
fn g15_powered_by_needs_api_0_2_25() {
    check_0_2_25(&Case {
        feature: "powered_by",
        owner: "",
        file: DEPOT,
        path: "powered_by",
        edits: &[(
            DEPOT,
            DEPOT_TAIL,
            r#"(x: 0.0, y: -4.0)])), powered_by: Some((sources: ["cedar:worker"], range: 5.0, when_unpowered: [StopProduction])),"#,
        )],
        adds: &[],
    });
}

/// G13 and G15. The packer refuses an upkeep or a source rule that cannot work. Red when the checks
/// of `operating_validation` are missing: each package packs.
#[test]
fn g13_g15_rules_are_checked() {
    let armed = leak(format!("{ARMED} "));
    let upkeep = |row: &str| leak(format!("{armed}upkeep: [{row}],"));
    let row = |body: &str| format!(r#"(resource: "cedar:credits", {body})"#);
    let cases: Vec<(&str, &'static str, &str)> = vec![
        (
            WORKER,
            upkeep(&row(
                "amount: 0, period_ms: 1000, when_short: [DisableWeapon]",
            )),
            "upkeep[0]: amount and period_ms must be positive",
        ),
        (
            WORKER,
            upkeep(&row("amount: 1, period_ms: 1000, when_short: []")),
            "upkeep[0].when_short: name at least one effect",
        ),
        (
            WORKER,
            upkeep(&row(
                "amount: 1, period_ms: 1000, when_short: [StopProduction]",
            )),
            "upkeep[0].when_short[0]: StopProduction needs a producer on the same unit",
        ),
        (
            WORKER,
            upkeep(&row(
                "amount: 1, period_ms: 1000, when_short: [DisableWeapon, DisableWeapon]",
            )),
            "upkeep[0].when_short[1]: second entry for DisableWeapon",
        ),
        (
            WORKER,
            leak(format!(
                "{armed}upkeep: [(resource: \"cedar:wood\", amount: 1, period_ms: 1000, when_short: [DisableWeapon])],"
            )),
            "upkeep[0].resource: `cedar:wood` must be a Balance resource",
        ),
    ];
    for (file, replacement, message) in cases {
        let edits: &'static [Edit] = Box::leak(Box::new([
            CREDITS_RESOURCE,
            (file, WORKER_TAIL, replacement),
            (WORKER, WORKER_GATHERER, "gatherer: None,"),
        ]));
        let case = Case {
            feature: "upkeep",
            owner: "",
            file,
            path: "upkeep",
            edits,
            adds: &[CREDITS_FILE],
        };
        let error = refusal(&archive("^0.2.25", &case), message).to_string();
        assert!(error.contains(message), "{message}: {error}");
    }
    let powered = |body: &str| -> &'static str {
        leak(format!("(x: 0.0, y: -4.0)])), powered_by: Some(({body})),"))
    };
    let cases: Vec<(&'static str, &str)> = vec![
        (
            powered(r#"sources: [], range: 5.0, when_unpowered: [StopProduction]"#),
            "powered_by.sources: name at least one unit",
        ),
        (
            powered(r#"sources: ["cedar:nothing"], range: 5.0, when_unpowered: [StopProduction]"#),
            "powered_by.sources[0]: unknown unit `cedar:nothing`",
        ),
        (
            powered(r#"sources: ["cedar:worker"], range: 0.0, when_unpowered: [StopProduction]"#),
            "powered_by.range: must be finite and positive",
        ),
        (
            powered(r#"sources: ["cedar:worker"], range: 5.0, when_unpowered: []"#),
            "powered_by.when_unpowered: name at least one effect",
        ),
        (
            powered(r#"sources: ["cedar:worker"], range: 5.0, when_unpowered: [DisableWeapon]"#),
            "powered_by.when_unpowered[0]: DisableWeapon needs a weapon on the same unit",
        ),
    ];
    for (replacement, message) in cases {
        let edits: &'static [Edit] = Box::leak(Box::new([(DEPOT, DEPOT_TAIL, replacement)]));
        let case = Case {
            feature: "powered_by",
            owner: "",
            file: DEPOT,
            path: "powered_by",
            edits,
            adds: &[],
        };
        let error = refusal(&archive("^0.2.25", &case), message).to_string();
        assert!(error.contains(message), "{message}: {error}");
    }
}

// ---- API 0.2.30: the placement of a model, the models fixed to bones, the clip range, the owner marker ----

/// Each new field of API 0.2.30 needs it: a package that says `^0.2.29` is refused with the field, the
/// version and the file, and the package packs at `^0.2.30`. Red when a row of the version table is
/// missing (the package then packs at `^0.2.29`).
#[test]
fn the_model_placement_and_owner_marker_fields_need_api_0_2_30() {
    const MODEL_ANCHOR: &str = "shape:";
    let cases: [(&str, &str, &str, &str, &str); 5] = [
        (
            "model.yaw_deg",
            VISUAL,
            MODEL_ANCHOR,
            r#"model: Some((asset: "cedar:x", yaw_deg: 90.0)), shape:"#,
            "model.yaw_deg",
        ),
        (
            "model.lift",
            VISUAL,
            MODEL_ANCHOR,
            r#"model: Some((asset: "cedar:x", lift: 1.5)), shape:"#,
            "model.lift",
        ),
        (
            "model.attachments",
            VISUAL,
            MODEL_ANCHOR,
            r#"model: Some((asset: "cedar:x", attachments: [])), shape:"#,
            "model.attachments",
        ),
        (
            "model.animations.attack.range",
            VISUAL,
            MODEL_ANCHOR,
            r#"model: Some((asset: "cedar:x", animations: Some((attack: Some((clip: "a", range: Some((0.0, 1.0)))))))), shape:"#,
            "model.animations.attack.range",
        ),
        (
            "world.owner_marker",
            HUD,
            WORLD_END,
            r##"health: "#00ff00"), owner_marker: None),"##,
            "world.owner_marker",
        ),
    ];
    for (feature, file, anchor, new, path) in cases {
        let edits: &'static [Edit] = Box::leak(Box::new([(file, anchor, new)]));
        let case = Case {
            feature,
            owner: "",
            file,
            path,
            edits,
            adds: &[],
        };
        let error = refusal(&archive("^0.2.29", &case), feature).to_string();
        assert_eq!(
            error,
            format!(
                "cedar/manifest.ron: engine_api: `{feature}` needs engine api 0.2.30; `^0.2.29` admits 0.2.29 (written in {file}: {path})"
            ),
            "{feature}"
        );
        load(&archive("^0.2.30", &case))
            .unwrap_or_else(|error| panic!("{feature} at ^0.2.30: {error}"));
    }
}

// ---- API 0.2.32: the turret that turns, the spinning nodes, the node of an attachment for each action, the models of a site and a wreck ----

/// Each new field of API 0.2.32 needs it: a package that says `^0.2.30` is refused with the field, the
/// version and the file, and the package packs at `^0.2.32`. Red when a row of the version table is
/// missing (the package then packs at `^0.2.30`).
#[test]
fn the_turret_spin_node_and_prop_model_fields_need_api_0_2_32() {
    const MODEL_ANCHOR: &str = "shape:";
    let cases: [(&str, &str); 9] = [
        (
            "model.turret_rate_deg",
            r#"model: Some((asset: "cedar:x", turret_node: Some("t"), turret_rate_deg: Some(90.0))), shape:"#,
        ),
        (
            "model.turret_return_secs",
            r#"model: Some((asset: "cedar:x", turret_node: Some("t"), turret_return_secs: Some(2.0))), shape:"#,
        ),
        (
            "model.spin",
            r#"model: Some((asset: "cedar:x", spin: [])), shape:"#,
        ),
        (
            "model.attachments.idle",
            r#"model: Some((asset: "cedar:x", attachments: [(asset: "cedar:y", bone: "b", idle: Some("c"))])), shape:"#,
        ),
        (
            "model.attachments.move",
            r#"model: Some((asset: "cedar:x", attachments: [(asset: "cedar:y", bone: "b", move: Some("c"))])), shape:"#,
        ),
        (
            "model.attachments.attack",
            r#"model: Some((asset: "cedar:x", attachments: [(asset: "cedar:y", bone: "b", attack: Some("c"))])), shape:"#,
        ),
        (
            "model.attachments.death",
            r#"model: Some((asset: "cedar:x", attachments: [(asset: "cedar:y", bone: "b", death: Some("c"))])), shape:"#,
        ),
        (
            "visual.site.model",
            r#"site: Some((outline: false, model: Some((asset: "cedar:x")))), shape:"#,
        ),
        (
            "visual.wreck.model",
            r##"wreck: Some((prop: (shape: Cuboid(x: 1.0, y: 1.0, z: 1.0), colour: "#808080"), secs: 5, model: Some((asset: "cedar:x")))), shape:"##,
        ),
    ];
    for (feature, new) in cases {
        let path = feature.strip_prefix("visual.").unwrap_or(feature);
        let edits: &'static [Edit] = Box::leak(Box::new([(VISUAL, MODEL_ANCHOR, new)]));
        let case = Case {
            feature,
            owner: "",
            file: VISUAL,
            path,
            edits,
            adds: &[],
        };
        let error = refusal(&archive("^0.2.31", &case), feature).to_string();
        assert_eq!(
            error,
            format!(
                "cedar/manifest.ron: engine_api: `{feature}` needs engine api 0.2.32; `^0.2.31` admits 0.2.31 (written in {VISUAL}: {path})"
            ),
            "{feature}"
        );
        load(&archive("^0.2.32", &case))
            .unwrap_or_else(|error| panic!("{feature} at ^0.2.32: {error}"));
    }
}

// ---- API 0.2.38: the visual of a unit says whether the model tilts to a ramp ----

/// `model.slope_tilt` needs API 0.2.38: a package that says `^0.2.37` is refused with the field, the version and
/// the file, and the package packs at `^0.2.38`. Red when the row of the version table is missing (the package
/// then packs at `^0.2.37`) or when the field is not in the schema (the package is refused at `^0.2.38`).
#[test]
fn the_slope_tilt_field_needs_api_0_2_38() {
    const EDITS: &[Edit] = &[(
        VISUAL,
        "shape:",
        r#"model: Some((asset: "cedar:x", slope_tilt: Some(false))), shape:"#,
    )];
    let case = Case {
        feature: "model.slope_tilt",
        owner: "",
        file: VISUAL,
        path: "model.slope_tilt",
        edits: EDITS,
        adds: &[],
    };
    let error = refusal(&archive("^0.2.37", &case), "model.slope_tilt").to_string();
    assert_eq!(
        error,
        format!(
            "cedar/manifest.ron: engine_api: `model.slope_tilt` needs engine api 0.2.38; `^0.2.37` admits 0.2.37 (written in {VISUAL}: model.slope_tilt)"
        )
    );
    load(&archive("^0.2.38", &case))
        .unwrap_or_else(|error| panic!("slope_tilt at ^0.2.38: {error}"));
}

// ---- API 0.2.33: the guide panel that can start closed ----

/// `guide_open_at_start` needs API 0.2.33: a package that says `^0.2.32` is refused with the field, the
/// version and the file, and the package packs at `^0.2.33`. Red when the row of the version table is
/// missing (the package then packs at `^0.2.32`).
#[test]
fn the_guide_open_at_start_field_needs_api_0_2_33() {
    const EDITS: &[Edit] = &[(
        HUD,
        GUIDE,
        "    guide: [],\n    guide_open_at_start: Some(false),",
    )];
    let case = Case {
        feature: "guide_open_at_start",
        owner: "",
        file: HUD,
        path: "guide_open_at_start",
        edits: EDITS,
        adds: &[],
    };
    let error = refusal(&archive("^0.2.32", &case), "guide_open_at_start").to_string();
    assert_eq!(
        error,
        format!(
            "cedar/manifest.ron: engine_api: `guide_open_at_start` needs engine api 0.2.33; `^0.2.32` admits 0.2.32 (written in {HUD}: guide_open_at_start)"
        )
    );
    load(&archive("^0.2.33", &case)).unwrap_or_else(|error| panic!("at ^0.2.33: {error}"));
}

// ---- API 0.2.35: gatherers that pass through each other ----

/// `gatherer.pass_own_gatherers` needs API 0.2.35: a package that says `^0.2.34` is refused with the
/// field and the version, and the package packs at `^0.2.35`. Red when the row of the version table is
/// missing (the package then packs at `^0.2.34`).
#[test]
fn the_pass_own_gatherers_field_needs_api_0_2_35() {
    const EDITS: &[Edit] = &[(
        WORKER,
        "unload_per_second: 10, interaction_range: 0.5)",
        "unload_per_second: 10, interaction_range: 0.5, pass_own_gatherers: true)",
    )];
    let case = Case {
        feature: "gatherer.pass_own_gatherers",
        owner: "",
        file: WORKER,
        path: "gatherer.pass_own_gatherers",
        edits: EDITS,
        adds: &[],
    };
    let error = refusal(&archive("^0.2.34", &case), "pass_own_gatherers").to_string();
    assert!(
        error.contains("engine_api: `gatherer.pass_own_gatherers` needs engine api 0.2.35; `^0.2.34` admits 0.2.34"),
        "{error}"
    );
    load(&archive("^0.2.35", &case)).unwrap_or_else(|error| panic!("at ^0.2.35: {error}"));
    // A package that does not write the field packs at the old API, as before.
    let plain = Case { edits: &[], ..case };
    load(&archive("^0.2.33", &plain)).unwrap_or_else(|error| panic!("without the field: {error}"));
}
