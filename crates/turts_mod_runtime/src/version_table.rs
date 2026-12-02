use crate::content_mc_validation::ParsedMcContent;
use crate::raw_presence::{ANY_KEY, RawDocuments, RawGroup};
use crate::variants::{self, VariantUse};
use semver::{Version, VersionReq};
use turts_mod_api::{Manifest, ModError, RELEASED_ENGINE_APIS};

use crate::archive::MANIFEST_PATH;

/// How a row finds out that a package uses its feature (design 6.10, "Version-table
/// detection"). This table is the one source of truth: a feature has one row, one text.
#[derive(Clone, Copy)]
pub(crate) enum Detect {
    /// RAW: the field is written in the source file, also with an empty or default value
    /// (`orders: []`, `armour: None`). `path` is a list of field names from the root of a file
    /// of one group; a list on the path is looked through (`["placements", "facing"]`). The
    /// files are read as `ron::Value`, which drops the name of an enum variant: do not use RAW
    /// for a field inside an enum variant.
    Raw {
        group: RawGroup,
        path: &'static [&'static str],
    },
    RawSequence {
        group: RawGroup,
        path: &'static [&'static str],
    },
    /// The parsed value. Use it for a VAR row (the parsed value holds the new variant, and no
    /// default makes a new variant), for a COMBO row (a combination of written fields on one
    /// parsed unit), and for a field that every file writes, so that a key walk cannot tell its
    /// use. For a field inside an enum variant, the field has the type `turts_mod_api::Written`:
    /// the function reads `is_written()`, which is true when the key is written, also with
    /// `None`. A plain `Option` field would accept `font: None` that an older engine refuses.
    Parsed(fn(&Manifest, &ParsedMcContent) -> bool),
    /// VAR and COMBO rows of API 0.2.4: the parsed value holds a new variant, or a combination
    /// of fields on one unit. `variants::collect` walks the parsed files once and lists every
    /// use by name; the row finds the use with its own name and reports the file and the field
    /// path where the value knows them. A `Written` field of a variant (`Button.font`) is
    /// listed there too.
    Variant(&'static str),
    /// A VAR row of a file that only the client reads (a visual). `variants::presentation` lists the uses
    /// from the parsed visuals, and the client path gives them to `check_rows`.
    PresentationVariant(&'static str),
}

/// Where a row found its feature: the file and the field path. Both are empty for a row of the
/// parsed value that knows no place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Located {
    pub(crate) file: String,
    pub(crate) path: String,
}

impl Located {
    /// The text that a version message appends: empty for the manifest or for no place,
    /// ` (written in <file>: <path>)` otherwise (design 6.10, [mod L3]).
    pub(crate) fn written_in(&self) -> String {
        if self.file.is_empty() || self.file == MANIFEST_PATH {
            String::new()
        } else {
            format!(" (written in {}: {})", self.file, self.path)
        }
    }
}

/// Find the feature of `detect` in the package. `uses` is `variants::collect` of the parsed
/// value (empty while there is no parsed value).
pub(crate) fn locate(
    detect: &Detect,
    manifest: &Manifest,
    content: Option<&ParsedMcContent>,
    raw: &RawDocuments,
    uses: &[VariantUse],
) -> Option<Located> {
    match detect {
        Detect::Raw { group, path } => {
            let file = raw.written(*group, path)?;
            Some(Located {
                file: file.to_string(),
                // `*` (any key of a map) stays in the path: `units.*.role`.
                path: path.join("."),
            })
        }
        Detect::RawSequence { group, path } => Some(Located {
            file: raw.sequence_written(*group, path)?.to_owned(),
            path: path.join("."),
        }),
        Detect::Parsed(present) => present(manifest, content?).then(|| Located {
            file: String::new(),
            path: String::new(),
        }),
        Detect::Variant(variant) | Detect::PresentationVariant(variant) => uses
            .iter()
            .find(|used| used.name == *variant)
            .map(|used| Located {
                file: used.file.clone(),
                path: used.path.clone(),
            }),
    }
}

/// The uses of the variants in the parsed value, or none while there is no parsed value.
pub(crate) fn variant_uses(
    manifest: &Manifest,
    content: Option<&ParsedMcContent>,
) -> Vec<VariantUse> {
    content.map_or_else(Vec::new, |content| variants::collect(manifest, content))
}

#[derive(Clone, Copy)]
pub(crate) struct VersionTableRow {
    pub(crate) name: &'static str,
    pub(crate) detect: Detect,
    pub(crate) since_api: &'static str,
}

/// `dependencies` is a required field of the manifest: every manifest writes it, also `{}`.
/// A key walk would refuse every package below 0.2.2, so the row reads the parsed value.
fn has_dependencies(manifest: &Manifest, _: &ParsedMcContent) -> bool {
    !manifest.dependencies.0.is_empty()
}

/// VAR.
fn is_library(manifest: &Manifest, _: &ParsedMcContent) -> bool {
    manifest.kind == turts_mod_api::PackageKind::Library
}

/// VAR: a bot recipe of the kind `Research`, or the bot goal `Research` (API 0.2.29).
fn bot_research(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.bot_features.research
}

/// VAR: a `Gather` goal with a worker target (API 0.2.29).
fn bot_gather_workers(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.bot_features.gather_workers
}

/// VAR: an `EnsureSupply` goal that counts the work in progress (API 0.2.29).
fn bot_supply_pending(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.bot_features.supply_pending
}

/// COMBO: a unit with a weapon and movement.
fn mobile_weapon_present(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.mobile_weapon_present
}

/// A RAW row.
const fn raw(
    name: &'static str,
    since_api: &'static str,
    group: RawGroup,
    path: &'static [&'static str],
) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Raw { group, path },
        since_api,
    }
}

/// A RAW row for an M3 field of a unit file (API 0.2.1).
const fn unit_field(name: &'static str, field: &'static [&'static str]) -> VersionTableRow {
    raw(name, "0.2.1", RawGroup::Units, field)
}

/// A RAW row of API 0.2.4.
const fn raw_0_2_4(
    name: &'static str,
    group: RawGroup,
    path: &'static [&'static str],
) -> VersionTableRow {
    raw(name, "0.2.4", group, path)
}

/// A VAR or COMBO row of API 0.2.4: the parsed value holds the use (`variants.rs`).
const fn variant_0_2_4(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.4",
    }
}

/// Operating resource behavior first ships in API 0.2.13.
const fn raw_0_2_13(
    name: &'static str,
    group: RawGroup,
    path: &'static [&'static str],
) -> VersionTableRow {
    raw(name, "0.2.13", group, path)
}

const fn variant_0_2_13(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.13",
    }
}

fn weapon_details(manifest: &Manifest, content: &ParsedMcContent) -> bool {
    variants::collect(manifest, content)
        .iter()
        .any(|used| used.name == "PrimaryField::WeaponDetails")
}
fn target_surface(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.units.iter().any(|(_, unit)| {
        unit.weapon.as_ref().is_some_and(|weapon| {
            weapon.range_mode == turts_mod_api::WeaponRangeMode::TargetSurface
        })
    })
}
fn gather_milli(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.units.iter().any(|(_, unit)| {
        unit.gatherer
            .as_ref()
            .is_some_and(|gatherer| gatherer.gather_per_second_milli.is_some())
    })
}
fn pass_own_gatherers(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.units.iter().any(|(_, unit)| {
        unit.gatherer
            .as_ref()
            .is_some_and(|gatherer| gatherer.pass_own_gatherers)
    })
}
/// API 0.2.28 (G7): a constructor builds a drill, an arm or a belt piece. The packer refused it
/// before. The recipe names the output unit, so the row reads the unit that the recipe makes.
fn constructor_builds_logistics(_: &Manifest, content: &ParsedMcContent) -> bool {
    let local = |reference: &str| reference.rsplit(':').next().unwrap_or(reference).to_owned();
    content.units.iter().any(|(_, builder)| {
        builder.constructor.as_ref().is_some_and(|constructor| {
            constructor.buildings.iter().any(|recipe| {
                let recipe = local(recipe);
                content.production.iter().any(|(_, production)| {
                    production.id == recipe
                        && content.units.iter().any(|(_, output)| {
                            output.id == local(&production.output_unit)
                                && (output.extractor.is_some()
                                    || output.inserter.is_some()
                                    || output.conveyor.is_some())
                        })
                })
            })
        })
    })
}
/// API 0.2.28 (G7): a unit with `placement.gap: 0.0` (a packed unit). The packer refused any gap
/// below the least gap before.
fn packed_placement(_: &Manifest, content: &ParsedMcContent) -> bool {
    content
        .units
        .iter()
        .any(|(_, unit)| unit.placement.is_some_and(|placement| placement.gap == 0.0))
}
/// API 0.2.31: a technology with a `StatModifier` effect.
fn stat_modifier(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.technologies.iter().any(|(_, technology)| {
        technology
            .effects
            .iter()
            .any(|effect| matches!(effect, turts_mod_api::EffectDef::StatModifier { .. }))
    })
}
fn armour_modifier(_: &Manifest, content: &ParsedMcContent) -> bool {
    content.technologies.iter().any(|(_, technology)| {
        technology
            .effects
            .iter()
            .any(|effect| matches!(effect, turts_mod_api::EffectDef::ArmourModifier { .. }))
    })
}

const fn variant_0_2_14(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.14",
    }
}

/// A RAW row of API 0.2.19 (music and the sounds of the interface).
const fn raw_0_2_19(
    name: &'static str,
    group: RawGroup,
    path: &'static [&'static str],
) -> VersionTableRow {
    raw(name, "0.2.19", group, path)
}

const fn variant_0_2_18(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.18",
    }
}

const fn variant_0_2_19(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.19",
    }
}

/// API 0.2.27 (lane E: lobby options, start sets, neutral owner). The orchestrator renumbers this
/// number at the merge: it is the only place that names it besides `RELEASED_ENGINE_APIS`.
const API_LANE_E: &str = "0.2.27";

const fn variant_0_2_31(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.31",
    }
}

const fn variant_0_2_27(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: API_LANE_E,
    }
}

const fn variant_0_2_24(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.24",
    }
}

const fn variant_0_2_25(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.25",
    }
}

const fn variant_0_2_20(name: &'static str) -> VersionTableRow {
    VersionTableRow {
        name,
        detect: Detect::Variant(name),
        since_api: "0.2.20",
    }
}

/// Add one row for each new feature of a released API. A later API adds its rows here with the
/// detection kind that its design row names, and nowhere else. The order is the order of the
/// first refusal when one package has several problems.
pub(crate) const VERSION_TABLE: &[VersionTableRow] = &[
    // API 0.2.29: the stall breaker and the retreat of a squad rule (plain fields: RAW rows).
    raw(
        "knowledge.squads.patience_secs",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "squads", "patience_secs"],
    ),
    raw(
        "knowledge.squads.patience_min_units",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "squads", "patience_min_units"],
    ),
    raw(
        "knowledge.squads.retreat",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "squads", "retreat"],
    ),
    // API 0.2.29: counter rules of a bot profile (a plain field: a RAW row).
    raw(
        "knowledge.counters",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "counters"],
    ),
    // API 0.2.29: placement rules and goal conditions of a bot profile (plain fields: RAW rows).
    raw(
        "knowledge.recipes.placement",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "recipes", "placement"],
    ),
    raw(
        "knowledge.opening.when",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "opening", "when"],
    ),
    raw(
        "knowledge.recovery.when",
        "0.2.29",
        RawGroup::Bots,
        &["knowledge", "recovery", "when"],
    ),
    VersionTableRow {
        name: "bot goal Gather workers",
        detect: Detect::Parsed(bot_gather_workers),
        since_api: "0.2.29",
    },
    VersionTableRow {
        name: "bot goal EnsureSupply include_pending",
        detect: Detect::Parsed(bot_supply_pending),
        since_api: "0.2.29",
    },
    // API 0.2.29: the computer researches (a recipe kind and a goal of a bot profile).
    VersionTableRow {
        name: "bot recipe kind Research",
        detect: Detect::Parsed(bot_research),
        since_api: "0.2.29",
    },
    // API 0.2.21: the lifetimes of a notice line and of an alert row.
    raw(
        "notice_secs",
        "0.2.21",
        RawGroup::Interface,
        &["notice_secs"],
    ),
    raw(
        "alert_row_secs",
        "0.2.21",
        RawGroup::Interface,
        &["alert_row_secs"],
    ),
    // API 0.2.19: music, its Ogg assets, and the sounds of the interface.
    raw_0_2_19("music", RawGroup::Interface, &["music"]),
    raw_0_2_19("ui_sounds", RawGroup::Interface, &["ui_sounds"]),
    raw_0_2_19("assets.music", RawGroup::Assets, &["music"]),
    // API 0.2.23: the seeded variation of a computer player.
    raw("variation", "0.2.23", RawGroup::Bots, &["variation"]),
    // COMBO row of 0.2.20: a unit with `producer` and `weapon`.
    variant_0_2_20("weapon beside producer"),
    VersionTableRow {
        name: "gatherer.gather_per_second_milli",
        detect: Detect::Parsed(gather_milli),
        since_api: "0.2.20",
    },
    raw(
        "exports.scripts",
        "0.2.19",
        RawGroup::Manifest,
        &["exports", "scripts"],
    ),
    variant_0_2_19("VictoryRule::Scripted"),
    // API 0.2.19, the HUD of a script: two list sources and a predicate for a scripted result.
    variant_0_2_19("Source::Messages"),
    variant_0_2_19("Source::Objectives"),
    variant_0_2_19("Predicate::OutcomeScriptKeyIs"),
    // API 0.2.27 (G1, G10, G14): lobby options, start sets, neutral units, the HUD predicates for the
    // faction and for what the player has, and the bot profile for a choice.
    raw("options", API_LANE_E, RawGroup::Match, &["options"]),
    raw("start_sets", API_LANE_E, RawGroup::Match, &["start_sets"]),
    raw("neutral", API_LANE_E, RawGroup::Match, &["neutral"]),
    raw("for_option", API_LANE_E, RawGroup::Bots, &["for_option"]),
    variant_0_2_27("Predicate::SlotOption"),
    variant_0_2_27("Predicate::OwnHas"),
    variant_0_2_27("HintCondition::SlotOption"),
    variant_0_2_27("StatField::NeutralDestroyed"),
    // API 0.2.24: the result table (a list of the slots that have a result, and two more
    // statistics), and the predicate for an away opponent.
    variant_0_2_24("Source::MatchSlots"),
    variant_0_2_24("Predicate::SlotAway"),
    variant_0_2_24("StatField::StructuresDestroyed"),
    variant_0_2_24("StatField::Spent"),
    // API 0.2.25 (lane E economy): G3 a producer that does not start a job while short.
    variant_0_2_25("ShortEffect::BlockStart"),
    // G8: ports of one owner inside a radius join one network with no route.
    raw(
        "utilities.auto_join",
        "0.2.25",
        RawGroup::Utilities,
        &["auto_join"],
    ),
    // G13: the upkeep of a unit. G15: a unit that needs a source in range.
    raw("upkeep", "0.2.25", RawGroup::Units, &["upkeep"]),
    raw("powered_by", "0.2.25", RawGroup::Units, &["powered_by"]),
    // G11: a recipe that needs a unit or a technology.
    raw(
        "production.requires",
        "0.2.25",
        RawGroup::Production,
        &["requires"],
    ),
    raw(
        "exports.utilities",
        "0.2.18",
        RawGroup::Manifest,
        &["exports", "utilities"],
    ),
    // API 0.2.19 (the commit of these two fields is after the release of 0.2.18).
    raw(
        "visibility.start_locations",
        "0.2.19",
        RawGroup::Maps,
        &["visibility", "start_locations"],
    ),
    raw(
        "knowledge.squads.search_starts",
        "0.2.19",
        RawGroup::Bots,
        &["knowledge", "squads", "search_starts"],
    ),
    variant_0_2_18("SupplyScope::Network"),
    variant_0_2_18("behaviour UtilityRoute"),
    variant_0_2_18("target: UtilityRoute"),
    variant_0_2_18("Source::UtilityRoutes"),
    variant_0_2_18("engine action utility view"),
    VersionTableRow {
        name: "Source::TerrainTools",
        detect: Detect::Variant("Source::TerrainTools"),
        since_api: "0.2.17",
    },
    raw("terrain", "0.2.17", RawGroup::Maps, &["terrain"]),
    raw(
        "terrain_class",
        "0.2.17",
        RawGroup::Units,
        &["terrain_class"],
    ),
    raw(
        "terrain_cargo",
        "0.2.17",
        RawGroup::Units,
        &["terrain_cargo"],
    ),
    raw(
        "terrain_foundation",
        "0.2.17",
        RawGroup::Units,
        &["terrain_foundation"],
    ),
    raw(
        "terrain_tools",
        "0.2.17",
        RawGroup::Units,
        &["terrain_tools"],
    ),
    raw(
        "exports.terrain_materials",
        "0.2.17",
        RawGroup::Manifest,
        &["exports", "terrain_materials"],
    ),
    raw(
        "exports.terrain_movement_classes",
        "0.2.17",
        RawGroup::Manifest,
        &["exports", "terrain_movement_classes"],
    ),
    raw(
        "exports.terrain_tools",
        "0.2.17",
        RawGroup::Manifest,
        &["exports", "terrain_tools"],
    ),
    VersionTableRow {
        name: "behaviour TerrainWork",
        detect: Detect::Variant("behaviour TerrainWork"),
        since_api: "0.2.17",
    },
    VersionTableRow {
        name: "behaviour UnloadCargo",
        detect: Detect::Variant("behaviour UnloadCargo"),
        since_api: "0.2.17",
    },
    VersionTableRow {
        name: "target: TerrainDesignation",
        detect: Detect::Variant("target: TerrainDesignation"),
        since_api: "0.2.17",
    },
    VersionTableRow {
        name: "Capability::TerrainWorker",
        detect: Detect::Variant("Capability::TerrainWorker"),
        since_api: "0.2.17",
    },
    VersionTableRow {
        name: "Capability::CargoUnloader",
        detect: Detect::Variant("Capability::CargoUnloader"),
        since_api: "0.2.17",
    },
    raw("visibility", "0.2.16", RawGroup::Maps, &["visibility"]),
    raw("vision", "0.2.16", RawGroup::Units, &["vision"]),
    raw(
        "exports.bots",
        "0.2.15",
        RawGroup::Manifest,
        &["exports", "bots"],
    ),
    variant_0_2_14("PrimaryField::RepairState"),
    variant_0_2_14("PrimaryField::RepairTargetName"),
    variant_0_2_14("PrimaryField::RepairResourceName"),
    variant_0_2_14("Predicate::RepairStateIs"),
    variant_0_2_14("Predicate::PrimaryHas(Repairer)"),
    VersionTableRow {
        name: "PrimaryField::WeaponDetails",
        detect: Detect::Parsed(weapon_details),
        since_api: "0.2.12",
    },
    VersionTableRow {
        name: "TargetSurface",
        detect: Detect::Parsed(target_surface),
        since_api: "0.2.12",
    },
    VersionTableRow {
        name: "ArmourModifier",
        detect: Detect::Parsed(armour_modifier),
        since_api: "0.2.12",
    },
    raw(
        "weapon.bonus",
        "0.2.12",
        RawGroup::Units,
        &["weapon", "bonus"],
    ),
    raw(
        "armour.tags",
        "0.2.12",
        RawGroup::Units,
        &["armour", "tags"],
    ),
    raw(
        "armour.points",
        "0.2.12",
        RawGroup::Units,
        &["armour", "points"],
    ),
    raw(
        "armour.flat_by_type",
        "0.2.12",
        RawGroup::Units,
        &["armour", "flat_by_type"],
    ),
    raw("combat.tags", "0.2.12", RawGroup::Combat, &["tags"]),
    raw("combat.curve", "0.2.12", RawGroup::Combat, &["curve"]),
    VersionTableRow {
        name: "AllSeated",
        detect: Detect::Variant("AllSeated"),
        since_api: "0.2.9",
    },
    VersionTableRow {
        name: "AllSeated with countdown_secs above 0",
        detect: Detect::Variant("AllSeated with countdown_secs above 0"),
        since_api: "0.2.9",
    },
    VersionTableRow {
        name: "AllSeatedReady",
        detect: Detect::Variant("AllSeatedReady"),
        since_api: "0.2.9",
    },
    raw(
        "weapon.range_mode",
        "0.2.8",
        RawGroup::Units,
        &["weapon", "range_mode"],
    ),
    VersionTableRow {
        name: "engine action jump_to_alert",
        detect: Detect::Variant("engine action jump_to_alert"),
        since_api: "0.2.7",
    },
    raw(
        "effects.layers",
        "0.2.7",
        RawGroup::VisualEffects,
        &["effects", "layers"],
    ),
    raw(
        "effects.cost",
        "0.2.7",
        RawGroup::VisualEffects,
        &["effects", "cost"],
    ),
    raw(
        "effects.projectile",
        "0.2.7",
        RawGroup::Visuals,
        &["effects", "projectile"],
    ),
    raw(
        "effects.work",
        "0.2.7",
        RawGroup::Visuals,
        &["effects", "work"],
    ),
    raw(
        "effects.site",
        "0.2.7",
        RawGroup::Visuals,
        &["effects", "site"],
    ),
    VersionTableRow {
        name: "effects.damaged list",
        since_api: "0.2.7",
        detect: Detect::RawSequence {
            group: RawGroup::Visuals,
            path: &["effects", "damaged"],
        },
    },
    raw(
        "alerts.offscreen_only",
        "0.2.7",
        RawGroup::Interface,
        &["alerts", "offscreen_only"],
    ),
    raw("model.lods", "0.2.5", RawGroup::Visuals, &["model", "lods"]),
    raw(
        "model.scale",
        "0.2.5",
        RawGroup::Visuals,
        &["model", "scale"],
    ),
    raw(
        "model.animations",
        "0.2.5",
        RawGroup::Visuals,
        &["model", "animations"],
    ),
    raw(
        "model.animations.idle.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "idle", "clip"],
    ),
    raw(
        "model.animations.idle.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "idle", "stride"],
    ),
    raw(
        "model.animations.idle.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "idle", "fire_at"],
    ),
    raw(
        "model.animations.idle.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "idle", "hold"],
    ),
    raw(
        "model.animations.idle.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "idle", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.move.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "move", "clip"],
    ),
    raw(
        "model.animations.move.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "move", "stride"],
    ),
    raw(
        "model.animations.move.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "move", "fire_at"],
    ),
    raw(
        "model.animations.move.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "move", "hold"],
    ),
    raw(
        "model.animations.move.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "move", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.attack.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "attack", "clip"],
    ),
    raw(
        "model.animations.attack.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "attack", "stride"],
    ),
    raw(
        "model.animations.attack.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "attack", "fire_at"],
    ),
    raw(
        "model.animations.attack.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "attack", "hold"],
    ),
    raw(
        "model.animations.attack.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "attack", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.death.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "death", "clip"],
    ),
    raw(
        "model.animations.death.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "death", "stride"],
    ),
    raw(
        "model.animations.death.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "death", "fire_at"],
    ),
    raw(
        "model.animations.death.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "death", "hold"],
    ),
    raw(
        "model.animations.death.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "death", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.work.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "work", "clip"],
    ),
    raw(
        "model.animations.work.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "work", "stride"],
    ),
    raw(
        "model.animations.work.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "work", "fire_at"],
    ),
    raw(
        "model.animations.work.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "work", "hold"],
    ),
    raw(
        "model.animations.work.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "work", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.hit.clip",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit", "clip"],
    ),
    raw(
        "model.animations.hit.stride",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit", "stride"],
    ),
    raw(
        "model.animations.hit.fire_at",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit", "fire_at"],
    ),
    raw(
        "model.animations.hit.hold",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit", "hold"],
    ),
    raw(
        "model.animations.hit.yaw_offset_deg",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit", "yaw_offset_deg"],
    ),
    raw(
        "model.animations.hit",
        "0.2.6",
        RawGroup::Visuals,
        &["model", "animations", "hit"],
    ),
    raw(
        "ground.overlay",
        "0.2.11",
        RawGroup::Maps,
        &["ground", "overlay"],
    ),
    raw("ground", "0.2.5", RawGroup::Maps, &["ground"]),
    raw("environment", "0.2.10", RawGroup::Maps, &["environment"]),
    // API 0.2.2.
    VersionTableRow {
        name: "dependencies",
        detect: Detect::Parsed(has_dependencies),
        since_api: "0.2.2",
    },
    VersionTableRow {
        name: "kind: Library",
        detect: Detect::Parsed(is_library),
        since_api: "0.2.2",
    },
    // API 0.2.3.
    raw(
        "exports.orders",
        "0.2.3",
        RawGroup::Manifest,
        &["exports", "orders"],
    ),
    raw(
        "exports.interface",
        "0.2.3",
        RawGroup::Manifest,
        &["exports", "interface"],
    ),
    raw(
        "exports.input",
        "0.2.3",
        RawGroup::Manifest,
        &["exports", "input"],
    ),
    raw(
        "exports.assets",
        "0.2.3",
        RawGroup::Manifest,
        &["exports", "assets"],
    ),
    VersionTableRow {
        name: "weapon with movement",
        detect: Detect::Parsed(mobile_weapon_present),
        since_api: "0.2.3",
    },
    // API 0.2.4 (design 6.10, revision 6.2): one row for each new field, variant and
    // combination. A RAW row reads the source file (any value, also an empty one); a VAR or
    // COMBO row reads the parsed value (`Detect::Variant`, `variants.rs`). The order is the
    // order of the first refusal. The rows of the rules come before the rows of the orders,
    // and `target: ContentAtPoint` before `behaviour Construct`, so that a package whose rule
    // names a new order hears about the rule first. The edition rows T1 to T4 refuse nothing:
    // see `edition.rs`.
    // A1, A2, A3: the export groups.
    raw_0_2_4("exports.combat", RawGroup::Manifest, &["exports", "combat"]),
    raw_0_2_4("exports.match", RawGroup::Manifest, &["exports", "match"]),
    raw_0_2_4(
        "exports.visual_effects",
        RawGroup::Manifest,
        &["exports", "visual_effects"],
    ),
    // U1 to U8, K1 to K3, R1: the fields of a unit.
    raw_0_2_4("armour", RawGroup::Units, &["armour"]),
    raw_0_2_4(
        "weapon.damage_type",
        RawGroup::Units,
        &["weapon", "damage_type"],
    ),
    raw_0_2_4("acquire", RawGroup::Units, &["acquire"]),
    raw_0_2_13("provides", RawGroup::Units, &["provides"]),
    raw_0_2_13("consumes", RawGroup::Units, &["consumes"]),
    raw_0_2_13(
        "weapon.when_short",
        RawGroup::Units,
        &["weapon", "when_short"],
    ),
    raw_0_2_13(
        "producer.when_short",
        RawGroup::Units,
        &["producer", "when_short"],
    ),
    raw_0_2_13("income", RawGroup::Units, &["income"]),
    raw_0_2_4("spawn_order", RawGroup::Units, &["spawn_order"]),
    raw_0_2_4("constructor", RawGroup::Units, &["constructor"]),
    raw_0_2_13(
        "constructor.when_short",
        RawGroup::Units,
        &["constructor", "when_short"],
    ),
    raw_0_2_4("placement", RawGroup::Units, &["placement"]),
    raw_0_2_4("build_area", RawGroup::Units, &["build_area"]),
    raw("repairer", "0.2.14", RawGroup::Units, &["repairer"]),
    // K5, O8, O10: the fields of a production and a technology.
    raw(
        "cancel_refunds.destroyed",
        "0.2.14",
        RawGroup::Production,
        &["cancel_refunds", "destroyed"],
    ),
    raw(
        "technology cancel_refunds.destroyed",
        "0.2.14",
        RawGroup::Technologies,
        &["cancel_refunds", "destroyed"],
    ),
    raw_0_2_4("hotkey", RawGroup::Production, &["hotkey"]),
    raw_0_2_4("card", RawGroup::Production, &["card"]),
    // M3: a map placement.
    raw_0_2_4(
        "start_order",
        RawGroup::Maps,
        &["placements", "start_order"],
    ),
    // O7: the rally list of the order rules.
    raw_0_2_4("rally", RawGroup::Orders, &["rally"]),
    // H1 to H3, H5, H6, H11, H12, H14, H16 to H22, H24: the fields of an interface file.
    raw_0_2_4("hints", RawGroup::Interface, &["hints"]),
    raw_0_2_4("hint_fallback", RawGroup::Interface, &["hint_fallback"]),
    raw_0_2_4("start_selection", RawGroup::Interface, &["start_selection"]),
    raw_0_2_4("states", RawGroup::Interface, &["states"]),
    raw_0_2_4(
        "alert_sound_gap_secs",
        RawGroup::Interface,
        &["alert_sound_gap_secs"],
    ),
    raw_0_2_4("effects_voices", RawGroup::Interface, &["effects_voices"]),
    raw_0_2_4("audible_range", RawGroup::Interface, &["audible_range"]),
    raw_0_2_4("alerts.units", RawGroup::Interface, &["alerts", "units"]),
    raw_0_2_4("alerts.kind", RawGroup::Interface, &["alerts", "kind"]),
    raw_0_2_4(
        "alerts.clear_after",
        RawGroup::Interface,
        &["alerts", "clear_after"],
    ),
    raw_0_2_4(
        "alerts.select_on_click",
        RawGroup::Interface,
        &["alerts", "select_on_click"],
    ),
    raw_0_2_4("alerts.focus", RawGroup::Interface, &["alerts", "focus"]),
    raw_0_2_4(
        "alerts.sound_when",
        RawGroup::Interface,
        &["alerts", "sound_when"],
    ),
    raw_0_2_4("role", RawGroup::Interface, &["units", ANY_KEY, "role"]),
    raw_0_2_4("cursors.place", RawGroup::Interface, &["cursors", "place"]),
    raw_0_2_4(
        "cursors.repair",
        RawGroup::Interface,
        &["cursors", "repair"],
    ),
    raw_0_2_4("cursors.rally", RawGroup::Interface, &["cursors", "rally"]),
    raw_0_2_4(
        "world.placement",
        RawGroup::Interface,
        &["world", "placement"],
    ),
    raw_0_2_4(
        "world.build_area_ring",
        RawGroup::Interface,
        &["world", "build_area_ring"],
    ),
    raw_0_2_4(
        "world.gap_ring",
        RawGroup::Interface,
        &["world", "gap_ring"],
    ),
    raw_0_2_4(
        "world.progress_bar",
        RawGroup::Interface,
        &["world", "progress_bar"],
    ),
    raw_0_2_4(
        "world.cargo_bar",
        RawGroup::Interface,
        &["world", "cargo_bar"],
    ),
    raw_0_2_4("world.rally", RawGroup::Interface, &["world", "rally"]),
    raw_0_2_4(
        "world.float_text",
        RawGroup::Interface,
        &["world", "float_text"],
    ),
    raw_0_2_4(
        "world.float_text.sound",
        RawGroup::Interface,
        &["world", "float_text", "sound"],
    ),
    raw_0_2_4(
        "world.unit_labels",
        RawGroup::Interface,
        &["world", "unit_labels"],
    ),
    raw_0_2_4(
        "world.health_bar.scale_to_footprint",
        RawGroup::Interface,
        &["world", "health_bar", "scale_to_footprint"],
    ),
    // V1 to V4: models, visuals and effects.
    raw_0_2_4("models", RawGroup::Assets, &["models"]),
    raw_0_2_4("model", RawGroup::Visuals, &["model"]),
    raw_0_2_4("effects", RawGroup::Visuals, &["effects"]),
    raw_0_2_4("effects.hit", RawGroup::Visuals, &["effects", "hit"]),
    raw_0_2_4(
        "effects.hit_reduced",
        RawGroup::Visuals,
        &["effects", "hit_reduced"],
    ),
    raw_0_2_4(
        "effects.damaged",
        RawGroup::Visuals,
        &["effects", "damaged"],
    ),
    raw_0_2_4(
        "visual effect sound",
        RawGroup::VisualEffects,
        &["effects", "sound"],
    ),
    // O6: the new smart targets and capabilities (the rules come first).
    variant_0_2_14("smart target OwnDamaged"),
    variant_0_2_4("needs: Constructor"),
    variant_0_2_14("needs: Repairer"),
    // O5, O1 to O4, O9: the new target and behaviours.
    variant_0_2_4("target: ContentAtPoint"),
    variant_0_2_4("behaviour Construct"),
    variant_0_2_14("behaviour CancelConstruction"),
    variant_0_2_4("behaviour SetRally"),
    variant_0_2_14("behaviour Repair"),
    variant_0_2_4("behaviour Surrender"),
    // S1, P1, L1.
    variant_0_2_13("kind: Supply"),
    variant_0_2_14("payment: ChargeOverTime"),
    variant_0_2_4("SlotRelation::Ally"),
    variant_0_2_4("SlotRelation::Enemy"),
    // COMBO rows K1, K4.
    variant_0_2_4("constructor beside producer"),
    variant_0_2_4("production with a static output"),
    // K7 and K8: the two M3 rules that `L0-API2` lifted (`content_m3_validation.rs`). The rows
    // refuse the combination for an older edition, with the advice to use 0.2.4; the lines in
    // `unbuilt.rs` hold it back for the edition 0.2.4 until `L-DES` builds it.
    variant_0_2_14("health without removal"),
    variant_0_2_4("removal with a queue"),
    // H4: the new alert triggers.
    variant_0_2_4("AlertTrigger::ConstructionComplete"),
    variant_0_2_13("AlertTrigger::SupplyShort"),
    variant_0_2_13("AlertTrigger::SupplyRestored"),
    variant_0_2_4("AlertTrigger::InsufficientFunds"),
    variant_0_2_4("AlertTrigger::SlotDisconnected"),
    variant_0_2_4("AlertTrigger::SlotReconnected"),
    variant_0_2_4("AlertTrigger::GathererIdle"),
    // H7: the new values and sources.
    variant_0_2_13("Value::Supply"),
    variant_0_2_4("Value::Connection"),
    variant_0_2_4("Value::Outcome"),
    variant_0_2_4("Value::OutcomeReason"),
    variant_0_2_4("Value::MatchStats"),
    variant_0_2_4("Value::MatchClock"),
    variant_0_2_4("Value::Hint"),
    variant_0_2_14("Source::ConstructionQueue"),
    variant_0_2_4("Source::Sites"),
    variant_0_2_4("Source::Notices"),
    variant_0_2_4("Source::SelectionTypes"),
    // H8, H9: the new primary and item fields.
    variant_0_2_4("PrimaryField::Activity"),
    variant_0_2_4("PrimaryField::Cargo"),
    variant_0_2_4("PrimaryField::Armour"),
    variant_0_2_4("ItemField::Role"),
    variant_0_2_4("ItemField::BuildTimeNow"),
    variant_0_2_4("ItemField::SupplyChange"),
    variant_0_2_4("ItemField::CausesShortage"),
    variant_0_2_14("ItemField::State"),
    variant_0_2_14("ItemField::Paid"),
    variant_0_2_14("ItemField::Refund"),
    variant_0_2_4("ItemField::Badge"),
    // H10: the new predicates.
    variant_0_2_4("Predicate::ItemHas"),
    variant_0_2_4("Predicate::PrimaryHasValue"),
    variant_0_2_13("Predicate::SupplyShort"),
    variant_0_2_4("Predicate::MatchOver"),
    variant_0_2_4("Predicate::OutcomeIs"),
    variant_0_2_4("Predicate::OutcomeReasonIs"),
    variant_0_2_4("Predicate::Placing"),
    variant_0_2_4("Predicate::HintShown"),
    // H13: `font` and `size` of a `Button`, a key marker on the typed value (`Written`).
    variant_0_2_4("Button.font"),
    variant_0_2_4("Button.size"),
    // H23: the engine input action `leave_match`.
    variant_0_2_4("engine action leave_match"),
    // H25: the sound switch of a mod: the engine action `toggle_sound`, the value `SoundState`
    // and the predicate `SoundOn`. They are built (no `UNBUILT` line).
    variant_0_2_4("engine action toggle_sound"),
    variant_0_2_4("Value::SoundState"),
    variant_0_2_4("Predicate::SoundOn"),
    // API 0.2.1 (M3), last in the order: a field that the file writes, with any value. The meaning is the same as the
    // check that these rows replace: `exports.recipes` and `exports.technologies`, the nine unit
    // fields, the map field `belts`, and `facing` in a placement. They come after the rows of the later APIs so
    // that the first refusal of a package with several problems is the one that it was before.
    raw(
        "exports.recipes",
        "0.2.1",
        RawGroup::Manifest,
        &["exports", "recipes"],
    ),
    raw(
        "exports.technologies",
        "0.2.1",
        RawGroup::Manifest,
        &["exports", "technologies"],
    ),
    unit_field("unit.output_inventory", &["output_inventory"]),
    unit_field("unit.extractor", &["extractor"]),
    unit_field("unit.conveyor", &["conveyor"]),
    unit_field("unit.inserter", &["inserter"]),
    unit_field("unit.machine", &["machine"]),
    unit_field("unit.research", &["research"]),
    unit_field("unit.health", &["health"]),
    unit_field("unit.weapon", &["weapon"]),
    unit_field("unit.removal", &["removal"]),
    raw("map.belts", "0.2.1", RawGroup::Maps, &["belts"]),
    raw(
        "map.placements.facing",
        "0.2.1",
        RawGroup::Maps,
        &["placements", "facing"],
    ),
    // API 0.2.26: combat mechanisms (flight, status effects, take control, fields).
    raw(
        "movement.layer",
        "0.2.26",
        RawGroup::Units,
        &["movement", "layer"],
    ),
    raw(
        "weapon.targets.layers",
        "0.2.26",
        RawGroup::Units,
        &["weapon", "targets", "layers"],
    ),
    raw(
        "weapon.on_hit",
        "0.2.26",
        RawGroup::Units,
        &["weapon", "on_hit"],
    ),
    raw(
        "weapon.convert",
        "0.2.26",
        RawGroup::Units,
        &["weapon", "convert"],
    ),
    raw("field", "0.2.26", RawGroup::Units, &["field"]),
    // API 0.2.22: the title of a package, in the manifest. It is the last row on purpose: the
    // order is the order of the first refusal, and a package that writes a `title` below 0.2.22
    // and also uses an older feature is refused for the older feature first, as before.
    raw("title", "0.2.22", RawGroup::Manifest, &["title"]),
    // API 0.2.28 (G16 and the site and wreck looks): client-only props of a visual.
    raw(
        "visual.work_prop",
        "0.2.28",
        RawGroup::Visuals,
        &["work_prop"],
    ),
    raw("visual.site", "0.2.28", RawGroup::Visuals, &["site"]),
    raw("visual.wreck", "0.2.28", RawGroup::Visuals, &["wreck"]),
    // API 0.2.28 (G9): a ground survey (`vision.survey`) and the marker of a surveyed deposit.
    raw(
        "vision.survey",
        "0.2.28",
        RawGroup::Units,
        &["vision", "survey"],
    ),
    raw(
        "terrain material survey_marker",
        "0.2.28",
        RawGroup::TerrainMaterials,
        &["survey_marker"],
    ),
    // API 0.2.28 (G7): the engine action that turns an arm or a belt piece before it is placed.
    VersionTableRow {
        name: "engine action rotate",
        detect: Detect::Variant("engine action rotate"),
        since_api: "0.2.28",
    },
    // API 0.2.28 (G7): a packed unit (`placement.gap: 0.0`).
    VersionTableRow {
        name: "placement.gap: 0.0",
        detect: Detect::Parsed(packed_placement),
        since_api: "0.2.28",
    },
    // API 0.2.28 (G7): a constructor that builds a drill, an arm or a belt piece.
    VersionTableRow {
        name: "constructor builds a drill, an arm or a belt",
        detect: Detect::Parsed(constructor_builds_logistics),
        since_api: "0.2.28",
    },
    // API 0.2.30: the placement of a model (yaw and lift), the models fixed to bones, the part of a
    // clip that plays, and the owner marker on the ground. Last on purpose, as the title row.
    raw(
        "model.yaw_deg",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "yaw_deg"],
    ),
    raw(
        "model.lift",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "lift"],
    ),
    raw(
        "model.attachments",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "attachments"],
    ),
    raw(
        "model.animations.idle.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "idle", "range"],
    ),
    raw(
        "model.animations.move.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "move", "range"],
    ),
    raw(
        "model.animations.attack.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "attack", "range"],
    ),
    raw(
        "model.animations.death.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "death", "range"],
    ),
    raw(
        "model.animations.work.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "work", "range"],
    ),
    raw(
        "model.animations.hit.range",
        "0.2.30",
        RawGroup::Visuals,
        &["model", "animations", "hit", "range"],
    ),
    raw(
        "world.owner_marker",
        "0.2.30",
        RawGroup::Interface,
        &["world", "owner_marker"],
    ),
    // API 0.2.31 (lane research): the effect `StatModifier` of a
    // technology, the three primary fields, the marker field and predicate of an upgraded value, and
    // the `visible` list of a guide page.
    VersionTableRow {
        name: "StatModifier",
        detect: Detect::Parsed(stat_modifier),
        since_api: "0.2.31",
    },
    variant_0_2_31("PrimaryField::Speed"),
    variant_0_2_31("PrimaryField::Sight"),
    variant_0_2_31("PrimaryField::BuildRadius"),
    variant_0_2_31("ItemField::Upgraded"),
    variant_0_2_31("Predicate::PrimaryUpgraded"),
    raw(
        "guide.visible",
        "0.2.31",
        RawGroup::Interface,
        &["guide", "visible"],
    ),
    // API 0.2.32: the turret that turns, the nodes that spin, the node of an attachment for each
    // action, and the models of a site and of a wreck.
    raw(
        "model.turret_rate_deg",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "turret_rate_deg"],
    ),
    raw(
        "model.turret_return_secs",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "turret_return_secs"],
    ),
    raw(
        "model.spin",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "spin"],
    ),
    raw(
        "model.attachments.idle",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "attachments", "idle"],
    ),
    raw(
        "model.attachments.move",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "attachments", "move"],
    ),
    raw(
        "model.attachments.attack",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "attachments", "attack"],
    ),
    raw(
        "model.attachments.death",
        "0.2.32",
        RawGroup::Visuals,
        &["model", "attachments", "death"],
    ),
    raw(
        "visual.site.model",
        "0.2.32",
        RawGroup::Visuals,
        &["site", "model"],
    ),
    raw(
        "visual.wreck.model",
        "0.2.32",
        RawGroup::Visuals,
        &["wreck", "model"],
    ),
    // API 0.2.35: gatherers of one owner pass through each other while they are on a gather order.
    VersionTableRow {
        name: "gatherer.pass_own_gatherers",
        detect: Detect::Parsed(pass_own_gatherers),
        since_api: "0.2.35",
    },
    // API 0.2.36: a draw when no slot took damage for a time (the match file).
    raw(
        "stalemate_draw",
        "0.2.36",
        RawGroup::Match,
        &["stalemate_draw"],
    ),
    // API 0.2.33: the guide panel can start closed.
    raw(
        "guide_open_at_start",
        "0.2.33",
        RawGroup::Interface,
        &["guide_open_at_start"],
    ),
    // API 0.2.34: ground layers with anti-tiling, and scattered decoration.
    raw(
        "ground.layers",
        "0.2.34",
        RawGroup::Maps,
        &["ground", "layers"],
    ),
    raw(
        "ground.decoration",
        "0.2.34",
        RawGroup::Maps,
        &["ground", "decoration"],
    ),
    // API 0.2.37: the look of the cliff walls, ramps drawn as a slope, and the terrain rules of the
    // decoration. (Decoration on a map with terrain, with no new field written, has no row: a row
    // reads one written field.)
    raw(
        "ground.cliff",
        "0.2.37",
        RawGroup::Maps,
        &["ground", "cliff"],
    ),
    raw(
        "ground.ramps",
        "0.2.37",
        RawGroup::Maps,
        &["ground", "ramps"],
    ),
    // API 0.2.38: the visual of a unit can say whether the model tilts to a ramp.
    raw(
        "model.slope_tilt",
        "0.2.38",
        RawGroup::Visuals,
        &["model", "slope_tilt"],
    ),
    // API 0.2.40: the look of a belt piece (the carrying height and the moving surface).
    raw("visual.belt", "0.2.40", RawGroup::Visuals, &["belt"]),
    // API 0.2.39: the look of one item (an item on a belt).
    VersionTableRow {
        name: "visual.target.Resource",
        detect: Detect::PresentationVariant("visual.target.Resource"),
        since_api: "0.2.39",
    },
    // API 0.2.37: two new reason keys (the placement ghost on a map with terrain).
    raw(
        "reasons.placement_nonflat",
        "0.2.37",
        RawGroup::Interface,
        &["reasons", "placement_nonflat"],
    ),
    raw(
        "reasons.placement_terrain_refused",
        "0.2.37",
        RawGroup::Interface,
        &["reasons", "placement_terrain_refused"],
    ),
    raw(
        "ground.decoration.terrain",
        "0.2.37",
        RawGroup::Maps,
        &["ground", "decoration", "terrain"],
    ),
];

impl Detect {
    /// True for a RAW detector on a file that only the client reads.
    pub(crate) fn is_presentation(&self) -> bool {
        matches!(self, Detect::Raw { group, .. } | Detect::RawSequence {group,..} if group.is_presentation())
            || matches!(self, Detect::PresentationVariant(_))
    }
}

/// The rows that run on the server path (`presentation` false) or on the client path (true).
pub(crate) fn rows_for(presentation: bool) -> Vec<VersionTableRow> {
    VERSION_TABLE
        .iter()
        .filter(|row| row.detect.is_presentation() == presentation)
        .copied()
        .collect()
}

/// The groups that the RAW rows of `rows` read.
pub(crate) fn raw_groups(rows: &[VersionTableRow]) -> impl Iterator<Item = RawGroup> + '_ {
    rows.iter().filter_map(|row| match row.detect {
        Detect::Raw { group, .. } | Detect::RawSequence { group, .. } => Some(group),
        Detect::Parsed(_) | Detect::Variant(_) | Detect::PresentationVariant(_) => None,
    })
}

impl VersionTableRow {
    /// `Some(where)` when the package uses the feature of this row. `where` is the text that
    /// the message appends: empty, or ` (written in <file>: <path>)` for a RAW row on a file
    /// other than the manifest (design 6.10, [mod L3]). A parsed row is skipped while there is
    /// no parsed value yet (`content` is `None`).
    fn used(
        &self,
        manifest: &Manifest,
        content: Option<&ParsedMcContent>,
        raw: &RawDocuments,
        uses: &[VariantUse],
    ) -> Option<String> {
        locate(&self.detect, manifest, content, raw, uses).map(|located| located.written_in())
    }
}

/// Refuse the first row that the package uses and that its `engine_api` requirement admits an
/// older API for. The error is in the form of today: file `manifest.ron`, field `engine_api`.
/// Call it first with `content = None`: the RAW rows need only the raw documents, so a modder
/// hears about the version before a content cross-check fails for the same reason. Call it again
/// with the parsed value for the parsed rows.
pub(crate) fn check_version_table(
    manifest: &Manifest,
    content: Option<&ParsedMcContent>,
    raw: &RawDocuments,
    rows: &[VersionTableRow],
) -> Result<(), ModError> {
    check_rows(
        manifest,
        content,
        raw,
        rows,
        &variant_uses(manifest, content),
    )
}

/// The VAR rows of the files that only the client reads (API 0.2.39): the same refusal as
/// `check_version_table`, on the uses that `variants::presentation` lists from the parsed visuals.
pub(crate) fn check_presentation_variants(
    manifest: &Manifest,
    raw: &RawDocuments,
    visuals: &[(String, turts_mod_api::VisualDef)],
) -> Result<(), ModError> {
    let rows: Vec<VersionTableRow> = VERSION_TABLE
        .iter()
        .filter(|row| matches!(row.detect, Detect::PresentationVariant(_)))
        .copied()
        .collect();
    check_rows(manifest, None, raw, &rows, &variants::presentation(visuals))
}

fn check_rows(
    manifest: &Manifest,
    content: Option<&ParsedMcContent>,
    raw: &RawDocuments,
    rows: &[VersionTableRow],
    uses: &[VariantUse],
) -> Result<(), ModError> {
    let requirement = VersionReq::parse(&manifest.engine_api).map_err(|error| {
        ModError::new(
            &manifest.id,
            "engine_api",
            format!(
                "engine api `{}` is not a version requirement: {error}",
                manifest.engine_api
            ),
        )
        .with_file(MANIFEST_PATH)
    })?;

    for row in rows {
        let Some(written_in) = row.used(manifest, content, raw, uses) else {
            continue;
        };
        let since_api = Version::parse(row.since_api).expect("version table API is valid");
        let admitted = RELEASED_ENGINE_APIS
            .iter()
            .rev()
            .map(|version| Version::parse(version).expect("released engine API is valid"))
            .find(|version| version < &since_api && requirement.matches(version));
        if let Some(version) = admitted {
            return Err(ModError::new(
                &manifest.id,
                "engine_api",
                format!(
                    "`{}` needs engine api {}; `{}` admits {version}{written_in}",
                    row.name, row.since_api, manifest.engine_api
                ),
            )
            .with_file(MANIFEST_PATH));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Detect, VERSION_TABLE, VersionTableRow, check_version_table, raw_groups};
    use crate::content_mc_validation::ParsedMcContent;
    use crate::raw_presence::{RawDocuments, RawGroup};
    use turts_mod_api::{Manifest, ModError};

    fn manifest_text(engine_api: &str) -> String {
        format!(
            r#"(id: "zeta", version: "0.1.0", kind: Game, engine_api: "{engine_api}", dependencies: {{}}, exports: (units: [], maps: ["maps/test.ron"], visuals: [], resources: [], nodes: [], production: []), context: Shared, capabilities: [], license: "test")"#
        )
    }

    fn always_present(_: &Manifest, _: &ParsedMcContent) -> bool {
        true
    }

    fn row() -> VersionTableRow {
        VersionTableRow {
            name: "new field",
            detect: Detect::Parsed(always_present),
            since_api: "0.2.1",
        }
    }

    fn manifest_text_with_export(engine_api: &str, field: &str) -> String {
        format!(
            r#"(id: "zeta", version: "0.1.0", kind: Game, engine_api: "{engine_api}", dependencies: {{}}, exports: (units: [], maps: ["maps/test.ron"], visuals: [], resources: [], nodes: [], production: [], {field}: ["new/content.ron"]), context: Shared, capabilities: [], license: "test")"#
        )
    }

    /// The raw documents of a manifest text for the RAW rows of `rows`.
    fn raw_of(text: &str, rows: &[VersionTableRow]) -> RawDocuments {
        let manifest: Manifest = ron::from_str(text).unwrap();
        RawDocuments::read(&manifest, raw_groups(rows), |path| {
            (path == "manifest.ron").then_some(text.as_bytes())
        })
        .unwrap()
    }

    fn check(text: &str, rows: &[VersionTableRow]) -> Result<(), ModError> {
        let manifest: Manifest = ron::from_str(text).unwrap();
        check_version_table(
            &manifest,
            Some(&ParsedMcContent::default()),
            &raw_of(text, rows),
            rows,
        )
    }

    #[test]
    fn sc4_new_export_groups_require_api_0_2_3() {
        for field in ["orders", "interface", "input", "assets"] {
            let old = manifest_text_with_export("^0.2.2", field);
            assert!(
                check(&old, VERSION_TABLE).is_err(),
                "{field} exports accepted engine_api ^0.2.2"
            );
            let current = manifest_text_with_export("^0.2.3", field);
            assert!(
                check(&current, VERSION_TABLE).is_ok(),
                "{field} exports rejected engine_api ^0.2.3"
            );
        }
    }

    /// Every RAW row on the manifest finds an explicit empty value: the version table reads the
    /// file, not the parsed value. (The rows on unit and map files are in
    /// `tests/raw_presence.rs`, which packs files.)
    #[test]
    fn every_manifest_raw_row_refuses_an_explicit_empty_value() {
        let mut raw_rows = 0;
        for row in VERSION_TABLE {
            let Detect::Raw {
                group: RawGroup::Manifest,
                path,
            } = row.detect
            else {
                continue;
            };
            // The `title` row is a plain field, not an export list: it has its own test in
            // `crates/turts_pack/tests/bad_packages.rs` (a_manifest_title_packs_at_0_2_22_and_not_below).
            if path == ["title"] {
                continue;
            }
            raw_rows += 1;
            let [exports, field] = path else {
                panic!("row {}: the test knows the exports paths only", row.name);
            };
            assert_eq!(*exports, "exports", "row {}", row.name);
            let (requirement, admits) = match row.since_api {
                "0.2.1" => ("^0.2", "0.2.0"),
                "0.2.3" => ("^0.2.2", "0.2.2"),
                "0.2.4" => ("^0.2.3", "0.2.3"),
                "0.2.15" => ("^0.2.14", "0.2.14"),
                "0.2.17" => ("^0.2.16", "0.2.16"),
                "0.2.18" => ("^0.2.17", "0.2.17"),
                "0.2.19" => ("^0.2.18", "0.2.18"),
                other => panic!("row {}: the test has no requirement for {other}", row.name),
            };
            let text = manifest_text_with_export(requirement, field)
                .replace("[\"new/content.ron\"]", "[]");
            let error = check(&text, VERSION_TABLE).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "zeta/manifest.ron: engine_api: `{}` needs engine api {}; `{requirement}` admits {admits}",
                    row.name, row.since_api
                )
            );
        }
        // 6 rows of 0.2.1 and 0.2.3, and `exports.combat`, `exports.match`,
        // `exports.visual_effects` of 0.2.4, plus `exports.bots` of 0.2.15, plus
        // `exports.utilities` of 0.2.18, plus `exports.scripts` of 0.2.19.
        assert_eq!(raw_rows, 15);
    }

    /// A row on a `Written` field of an enum variant fires when the key is written, also with
    /// `None`, and stays quiet when the key is absent (design 6.10, a field inside a variant).
    #[test]
    fn a_written_marker_row_fires_on_an_explicit_none() {
        use turts_mod_api::Written;

        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        enum Scratch {
            Button {
                #[serde(default)]
                font: Written<Option<String>>,
            },
        }
        fn font_written(text: &str) -> bool {
            let Scratch::Button { font } = ron::from_str(text).unwrap();
            font.is_written()
        }
        fn written_none(_: &Manifest, _: &ParsedMcContent) -> bool {
            font_written("Button(font: None)")
        }
        fn absent(_: &Manifest, _: &ParsedMcContent) -> bool {
            font_written("Button()")
        }
        let row = |detect| VersionTableRow {
            name: "Button.font",
            detect: Detect::Parsed(detect),
            since_api: "0.2.1",
        };
        let text = manifest_text("^0.2");
        assert_eq!(
            check(&text, &[row(written_none)]).unwrap_err().to_string(),
            "zeta/manifest.ron: engine_api: `Button.font` needs engine api 0.2.1; `^0.2` admits 0.2.0"
        );
        assert!(check(&text, &[row(absent)]).is_ok());
    }

    /// Every RAW row of API 0.2.4 finds its path on its own: written with an empty value in the
    /// file of its group, a `^0.2.3` package is refused with the file and the path; at `^0.2.4`
    /// the table passes; with the field absent there is no refusal at all. A row that reads
    /// the wrong group or path is red here.
    #[test]
    fn every_raw_row_of_0_2_4_is_found_on_its_own() {
        use super::support::raw_for;
        let mut tested = 0;
        for row in VERSION_TABLE {
            let Detect::Raw { group, path } = row.detect else {
                continue;
            };
            if row.since_api != "0.2.4" {
                continue;
            }
            tested += 1;
            let rows = std::slice::from_ref(row);
            let (manifest, raw) = raw_for(row, "^0.2.3", true);
            let error = check_version_table(&manifest, None, &raw, rows).unwrap_err();
            let written_in = if group == RawGroup::Manifest {
                String::new()
            } else {
                format!(" (written in f.ron: {})", path.join("."))
            };
            assert_eq!(
                error.to_string(),
                format!(
                    "zeta/manifest.ron: engine_api: `{}` needs engine api 0.2.4; `^0.2.3` admits 0.2.3{written_in}",
                    row.name
                ),
                "row {}",
                row.name
            );
            let (manifest, raw) = raw_for(row, "^0.2.4", true);
            check_version_table(&manifest, None, &raw, rows)
                .unwrap_or_else(|error| panic!("row {} at ^0.2.4: {error}", row.name));
            let (manifest, raw) = raw_for(row, "^0.2.3", false);
            check_version_table(&manifest, None, &raw, rows)
                .unwrap_or_else(|error| panic!("row {}, field absent: {error}", row.name));
        }
        assert_eq!(
            tested, 48,
            "the remaining RAW rows first supported in 0.2.4"
        );
    }

    #[test]
    fn visibility_fields_require_api16_even_when_explicitly_none() {
        use super::support::raw_for;
        let rows = VERSION_TABLE
            .iter()
            .filter(|row| row.since_api == "0.2.16")
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 2);
        for row in rows {
            let single = std::slice::from_ref(row);
            let (manifest, raw) = raw_for(row, "^0.2.15", true);
            let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
            assert!(
                error.to_string().contains("needs engine api 0.2.16"),
                "{error}"
            );
            assert!(
                error.to_string().contains(&format!("f.ron: {}", row.name)),
                "{error}"
            );
            let (manifest, raw) = raw_for(row, "^0.2.16", true);
            check_version_table(&manifest, None, &raw, single).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.15", false);
            check_version_table(&manifest, None, &raw, single).unwrap();
        }
    }

    /// Red when a row is missing or names a release that did not have the field: the package that
    /// writes a start location or a squad search with an older `engine_api` range would load, and
    /// an engine of an older API would refuse it with an unknown-field error and no hint. The two
    /// fields were added after the release of 0.2.18 (commit e3728f06), so the first API that has
    /// them is 0.2.19; a package that wrote `^0.2.18` for them was wrong.
    #[test]
    fn start_location_and_squad_search_fields_require_api_0_2_19() {
        use super::support::raw_for;
        let rows = VERSION_TABLE
            .iter()
            .filter(|row| {
                matches!(
                    row.name,
                    "visibility.start_locations" | "knowledge.squads.search_starts"
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 2);
        for row in rows {
            let single = std::slice::from_ref(row);
            for older in ["^0.2.17", "^0.2.18"] {
                let (manifest, raw) = raw_for(row, older, true);
                let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
                assert!(
                    error.to_string().contains("needs engine api 0.2.19"),
                    "{older}: {error}"
                );
            }
            let (manifest, raw) = raw_for(row, "^0.2.19", true);
            check_version_table(&manifest, None, &raw, single).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.18", false);
            check_version_table(&manifest, None, &raw, single).unwrap();
        }
    }

    /// Red when a row of the lobby options, the start sets, the neutral owner or the profile of a bot for a
    /// choice is missing: a package would load on an engine that does not know the field.
    #[test]
    fn lobby_option_fields_require_api_0_2_27() {
        use super::support::raw_for;
        for name in ["options", "start_sets", "neutral", "for_option"] {
            let row = VERSION_TABLE
                .iter()
                .find(|row| row.name == name)
                .unwrap_or_else(|| panic!("a row for the field {name}"));
            let single = std::slice::from_ref(row);
            // `^0.2.24` admits the released API 0.2.24, which has no such field.
            let (manifest, raw) = raw_for(row, "^0.2.24", true);
            let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
            assert!(
                error.to_string().contains("needs engine api 0.2.27"),
                "{name}: {error}"
            );
            let (manifest, raw) = raw_for(row, "^0.2.27", true);
            check_version_table(&manifest, None, &raw, single).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.24", false);
            check_version_table(&manifest, None, &raw, single).unwrap();
        }
    }

    /// Red when the row of `stalemate_draw` is missing or has an older `since_api`: a package with the
    /// field would load under `^0.2.35`, and an engine of that API would refuse the match file with an
    /// unknown-field error and no hint.
    #[test]
    fn the_stalemate_draw_field_requires_api_0_2_36() {
        use super::support::raw_for;
        let row = VERSION_TABLE
            .iter()
            .find(|row| row.name == "stalemate_draw")
            .expect("a row for the field stalemate_draw");
        let single = std::slice::from_ref(row);
        let (manifest, raw) = raw_for(row, "^0.2.35", true);
        let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
        assert!(
            error.to_string().contains("needs engine api 0.2.36"),
            "{error}"
        );
        let (manifest, raw) = raw_for(row, "^0.2.36", true);
        check_version_table(&manifest, None, &raw, single).unwrap();
        let (manifest, raw) = raw_for(row, "^0.2.35", false);
        check_version_table(&manifest, None, &raw, single).unwrap();
    }

    /// Red when the row of `variation` is missing: a package with a seeded computer player would
    /// load under an API that does not have the field.
    #[test]
    fn the_variation_field_requires_api_0_2_23() {
        use super::support::raw_for;
        let row = VERSION_TABLE
            .iter()
            .find(|row| row.name == "variation")
            .expect("a row for the field variation");
        let single = std::slice::from_ref(row);
        let (manifest, raw) = raw_for(row, "^0.2.22", true);
        let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
        assert!(
            error.to_string().contains("needs engine api 0.2.23"),
            "{error}"
        );
        let (manifest, raw) = raw_for(row, "^0.2.23", true);
        check_version_table(&manifest, None, &raw, single).unwrap();
        let (manifest, raw) = raw_for(row, "^0.2.22", false);
        check_version_table(&manifest, None, &raw, single).unwrap();
    }

    /// Red when a row of API 0.2.26 is missing or has an older `since_api`: a package that writes
    /// flight, a status effect, a conversion or a field would load under `^0.2.24`, and an engine
    /// of that API would refuse it with an unknown-field error and no hint.
    #[test]
    fn the_combat_fields_require_api_0_2_26() {
        use super::support::raw_for;
        for name in [
            "movement.layer",
            "weapon.targets.layers",
            "weapon.on_hit",
            "weapon.convert",
            "field",
        ] {
            let row = VERSION_TABLE
                .iter()
                .find(|row| row.name == name)
                .unwrap_or_else(|| panic!("a row for {name}"));
            let single = std::slice::from_ref(row);
            let (manifest, raw) = raw_for(row, "^0.2.24", true);
            let error = check_version_table(&manifest, None, &raw, single).unwrap_err();
            assert!(
                error.to_string().contains("needs engine api 0.2.26"),
                "{name}: {error}"
            );
            let (manifest, raw) = raw_for(row, "^0.2.26", true);
            check_version_table(&manifest, None, &raw, single).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.24", false);
            check_version_table(&manifest, None, &raw, single).unwrap();
        }
    }

    #[test]
    fn operating_raw_fields_require_the_first_supported_engine() {
        use super::support::raw_for;
        let mut tested = 0;
        for row in VERSION_TABLE
            .iter()
            .filter(|row| row.since_api == "0.2.13" && matches!(row.detect, Detect::Raw { .. }))
        {
            tested += 1;
            let rows = std::slice::from_ref(row);
            let (manifest, raw) = raw_for(row, "^0.2.12", true);
            let error = check_version_table(&manifest, None, &raw, rows).unwrap_err();
            assert!(
                error.to_string().contains("0.2.13"),
                "{}: {error}",
                row.name
            );
            let (manifest, raw) = raw_for(row, "^0.2.13", true);
            check_version_table(&manifest, None, &raw, rows).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.12", false);
            check_version_table(&manifest, None, &raw, rows).unwrap();
        }
        assert_eq!(tested, 6);
    }

    #[test]
    fn paid_work_raw_fields_require_api14_also_when_explicitly_empty() {
        use super::support::raw_for;
        let mut tested = 0;
        for row in VERSION_TABLE
            .iter()
            .filter(|row| row.since_api == "0.2.14" && matches!(row.detect, Detect::Raw { .. }))
        {
            tested += 1;
            let rows = std::slice::from_ref(row);
            let (manifest, raw) = raw_for(row, "^0.2.13", true);
            let error = check_version_table(&manifest, None, &raw, rows).unwrap_err();
            assert!(
                error.to_string().contains("needs engine api 0.2.14"),
                "{}: {error}",
                row.name
            );
            let (manifest, raw) = raw_for(row, "^0.2.14", true);
            check_version_table(&manifest, None, &raw, rows).unwrap();
            let (manifest, raw) = raw_for(row, "^0.2.13", false);
            check_version_table(&manifest, None, &raw, rows).unwrap();
        }
        assert_eq!(tested, 3);
    }

    /// Every VAR and COMBO row names a use that `variants.rs` can list: a name that is not in
    /// that file is a row that can never fire.
    #[test]
    fn every_variant_row_names_a_use_that_the_collector_lists() {
        let collector = include_str!("variants.rs");
        for row in VERSION_TABLE {
            if let Detect::Variant(name) | Detect::PresentationVariant(name) = row.detect {
                assert_eq!(name, row.name, "a row finds the use of its own name");
                assert!(
                    collector.contains(&format!("\"{name}\"")),
                    "`{name}` is not listed by variants.rs"
                );
                assert!(turts_mod_api::RELEASED_ENGINE_APIS.contains(&row.since_api));
            }
        }
    }

    /// With no parsed value yet, a parsed row is skipped and a RAW row still fires. With the
    /// parsed value, the first row of the table order wins.
    #[test]
    fn raw_rows_run_before_the_parsed_value_exists() {
        let text =
            manifest_text_with_export("^0.2", "orders").replace("[\"new/content.ron\"]", "[]");
        let manifest: Manifest = ron::from_str(&text).unwrap();
        let orders = super::raw(
            "exports.orders",
            "0.2.3",
            RawGroup::Manifest,
            &["exports", "orders"],
        );
        let rows = [row(), orders];
        let raw = raw_of(&text, &rows);
        let without = check_version_table(&manifest, None, &raw, &rows).unwrap_err();
        assert_eq!(
            without.to_string(),
            "zeta/manifest.ron: engine_api: `exports.orders` needs engine api 0.2.3; `^0.2` admits 0.2.2"
        );
        let with = check_version_table(&manifest, Some(&ParsedMcContent::default()), &raw, &rows)
            .unwrap_err();
        assert!(with.to_string().contains("`new field`"), "{with}");
    }

    #[test]
    fn sc3_row_since_0_2_1_refuses_caret_0_2() {
        let rows = [row()];
        let error = check(&manifest_text("^0.2"), &rows).unwrap_err();
        assert_eq!(
            error.to_string(),
            "zeta/manifest.ron: engine_api: `new field` needs engine api 0.2.1; `^0.2` admits 0.2.0"
        );
    }

    #[test]
    fn sc3_row_since_0_2_1_accepts_caret_0_2_1() {
        assert!(check(&manifest_text("^0.2.1"), &[row()]).is_ok());
    }
}

/// Documents for the tests of the RAW rows, here and in `unbuilt.rs`: a manifest that lists one
/// file of the group of a row, and a document with the path of the row written in it.
#[cfg(test)]
pub(crate) mod support {
    use super::{Detect, VersionTableRow};
    use crate::raw_presence::{RawDocuments, RawGroup};
    use turts_mod_api::Manifest;

    fn field(group: RawGroup) -> &'static str {
        match group {
            RawGroup::Manifest => "",
            RawGroup::Units => "units",
            RawGroup::Maps => "maps",
            RawGroup::Visuals => "visuals",
            RawGroup::Resources => "resources",
            RawGroup::Nodes => "nodes",
            RawGroup::Production => "production",
            RawGroup::Recipes => "recipes",
            RawGroup::Technologies => "technologies",
            RawGroup::Orders => "orders",
            RawGroup::Interface => "interface",
            RawGroup::Input => "input",
            RawGroup::Assets => "assets",
            RawGroup::Combat => "combat",
            RawGroup::Match => "match",
            RawGroup::VisualEffects => "visual_effects",
            RawGroup::Bots => "bots",
            RawGroup::Utilities => "utilities",
            RawGroup::TerrainMaterials => "terrain_materials",
        }
    }

    /// A document with the path written, each value `None` (`a.b.c` is `(a: (b: (c: None)))`;
    /// the name `*` is a map entry).
    pub(crate) fn doc(path: &[&str]) -> String {
        match path {
            [] => "None".to_string(),
            [first, "*", rest @ ..] => format!("({first}: {{\"k\": {}}})", doc(rest)),
            [first, rest @ ..] => format!("({first}: {})", doc(rest)),
        }
    }

    /// The manifest text at `engine_api`, with `extra` written into `exports`, and the files of
    /// the group of `row` (`with_field` writes the path of the row in the file of the group).
    pub(crate) fn manifest_text(engine_api: &str, group: RawGroup, with_field: &[&str]) -> String {
        let mut lists = String::from(
            "units: [], maps: [], visuals: [], resources: [], nodes: [], production: []",
        );
        if group == RawGroup::Manifest {
            if !with_field.is_empty() {
                lists.push_str(&format!(", {}: []", with_field[1]));
            }
        } else {
            let name = field(group);
            // The group is one of the six required lists, or one that is added.
            let list = format!("{name}: [\"f.ron\"]");
            if lists.contains(&format!("{name}: []")) {
                lists = lists.replace(&format!("{name}: []"), &list);
            } else {
                lists.push_str(&format!(", {list}"));
            }
        }
        format!(
            r#"(id: "zeta", version: "0.1.0", kind: Game, engine_api: "{engine_api}", dependencies: {{}}, exports: ({lists}), context: Shared, capabilities: [], license: "test")"#
        )
    }

    /// The manifest and the raw documents of the group of `row`. `written` writes the path of the
    /// row; false writes an empty document (the control: the field is absent).
    pub(crate) fn raw_for(
        row: &VersionTableRow,
        engine_api: &str,
        written: bool,
    ) -> (Manifest, RawDocuments) {
        let Detect::Raw { group, path } = row.detect else {
            panic!("row {} is not a RAW row", row.name);
        };
        let with: &[&str] = if written { path } else { &[] };
        let text = manifest_text(engine_api, group, with);
        let manifest: Manifest = ron::from_str(&text).unwrap();
        let document = if group == RawGroup::Manifest {
            text.clone()
        } else if written {
            doc(path)
        } else {
            "()".to_string()
        };
        let raw = RawDocuments::read(&manifest, [group], |file| {
            let wanted = if group == RawGroup::Manifest {
                "manifest.ron"
            } else {
                "f.ron"
            };
            (file == wanted).then_some(document.as_bytes())
        })
        .unwrap();
        (manifest, raw)
    }
}
