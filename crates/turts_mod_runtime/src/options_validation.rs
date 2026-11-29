//! The checks of the lobby options, the start sets and the neutral owner of `match.ron` (API 0.2.27,
//! G1 and G10). It is a child module of `mp1_validation`, so it uses the same `Pack` and its errors.

use std::collections::BTreeSet;

use turts_mod_api::{
    MAX_LOBBY_OPTIONS, MAX_OPTION_CHOICES, MAX_OPTION_COMBINATIONS, MAX_OPTION_TEXT, MatchDef,
    ModError, NEUTRAL_OWNER, SLOT_COUNT,
};

use super::Pack;

impl Pack {
    /// The option and start-set rules of one match file.
    pub(super) fn match_options(&self, file: &str, definition: &MatchDef) -> Result<(), ModError> {
        self.options_list(file, definition)?;
        self.start_sets(file, definition)?;
        self.neutral_units(file, definition)?;
        Ok(())
    }

    fn options_list(&self, file: &str, definition: &MatchDef) -> Result<(), ModError> {
        if definition.options.len() > MAX_LOBBY_OPTIONS {
            return Err(self.fail(
                file,
                "options",
                format!(
                    "at most {MAX_LOBBY_OPTIONS} options, found {}",
                    definition.options.len()
                ),
            ));
        }
        let mut keys = BTreeSet::new();
        for (index, option) in definition.options.iter().enumerate() {
            let at = |field: &str| format!("options[{index}].{field}");
            self.option_text(file, &at("key"), &option.key)?;
            self.option_text(file, &at("label"), &option.label)?;
            if !keys.insert(option.key.as_str()) {
                return Err(self.fail(
                    file,
                    &at("key"),
                    format!("duplicate option key `{}`", option.key),
                ));
            }
            if option.choices.is_empty() || option.choices.len() > MAX_OPTION_CHOICES {
                return Err(self.fail(
                    file,
                    &at("choices"),
                    format!(
                        "an option needs 1 to {MAX_OPTION_CHOICES} choices, found {}",
                        option.choices.len()
                    ),
                ));
            }
            let mut choice_keys = BTreeSet::new();
            for (choice_index, choice) in option.choices.iter().enumerate() {
                let path = format!("options[{index}].choices[{choice_index}]");
                self.option_text(file, &format!("{path}.key"), &choice.key)?;
                self.option_text(file, &format!("{path}.label"), &choice.label)?;
                if !choice_keys.insert(choice.key.as_str()) {
                    return Err(self.fail(
                        file,
                        &format!("{path}.key"),
                        format!("duplicate choice key `{}`", choice.key),
                    ));
                }
            }
            if !choice_keys.contains(option.default.as_str()) {
                let allowed = option
                    .choices
                    .iter()
                    .map(|choice| choice.key.clone())
                    .collect();
                return Err(self.unknown(file, &at("default"), "choice", &option.default, allowed));
            }
            if option.distinct && option.choices.len() < usize::from(SLOT_COUNT) {
                return Err(self.fail(
                    file,
                    &at("distinct"),
                    format!(
                        "a distinct option needs at least {SLOT_COUNT} choices (one for each slot), found {}",
                        option.choices.len()
                    ),
                ));
            }
        }
        if definition.combinations_per_slot() > MAX_OPTION_COMBINATIONS {
            return Err(self.fail(
                file,
                "options",
                format!(
                    "the choices of all options make {} combinations for one slot; the most is {MAX_OPTION_COMBINATIONS}",
                    definition.combinations_per_slot()
                ),
            ));
        }
        Ok(())
    }

    /// A bot profile `for_option` must name a declared option and one of its choices.
    pub(super) fn bot_options(&self) -> Result<(), ModError> {
        for (file, bot) in &self.bots {
            let Some(test) = &bot.for_option else {
                continue;
            };
            self.declared_option(file, "for_option", &test.option, &test.is)?;
        }
        Ok(())
    }

    fn option_text(&self, file: &str, path: &str, text: &str) -> Result<(), ModError> {
        if text.trim().is_empty() || text.chars().count() > MAX_OPTION_TEXT {
            return Err(self.fail(
                file,
                path,
                format!("must have 1 to {MAX_OPTION_TEXT} characters"),
            ));
        }
        Ok(())
    }

    fn start_sets(&self, file: &str, definition: &MatchDef) -> Result<(), ModError> {
        for (index, set) in definition.start_sets.iter().enumerate() {
            let at = |field: &str| format!("start_sets[{index}].{field}");
            if set.slot >= SLOT_COUNT {
                return Err(self.fail(
                    file,
                    &at("slot"),
                    format!("slot must be below {SLOT_COUNT}, got {}", set.slot),
                ));
            }
            self.option_test(
                file,
                &at("when"),
                definition,
                &set.when.option,
                &set.when.is,
            )?;
            for (placement_index, placement) in set.placements.iter().enumerate() {
                if placement.owner_slot != set.slot {
                    return Err(self.fail(
                        file,
                        &format!("start_sets[{index}].placements[{placement_index}].owner_slot"),
                        format!(
                            "a start set of slot {} places only units of that slot, got {}",
                            set.slot, placement.owner_slot
                        ),
                    ));
                }
            }
            for (belt_index, belt) in set.belts.iter().enumerate() {
                if belt.owner_slot != set.slot {
                    return Err(self.fail(
                        file,
                        &format!("start_sets[{index}].belts[{belt_index}].owner_slot"),
                        format!(
                            "a start set of slot {} places only belts of that slot, got {}",
                            set.slot, belt.owner_slot
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// An option key and a choice key must name a declared option and one of its choices.
    pub(super) fn option_test(
        &self,
        file: &str,
        path: &str,
        definition: &MatchDef,
        option: &str,
        choice: &str,
    ) -> Result<(), ModError> {
        let Some(index) = definition.option_index(option) else {
            let allowed = definition.options.iter().map(|o| o.key.clone()).collect();
            return Err(self.unknown(file, &format!("{path}.option"), "option", option, allowed));
        };
        if definition.find_choice(option, choice).is_none() {
            let allowed = definition.options[index]
                .choices
                .iter()
                .map(|c| c.key.clone())
                .collect();
            return Err(self.unknown(file, &format!("{path}.is"), "choice", choice, allowed));
        }
        Ok(())
    }

    /// The same check for the interface and the hints: the package match file declares the option.
    pub(super) fn declared_option(
        &self,
        file: &str,
        path: &str,
        option: &str,
        choice: &str,
    ) -> Result<(), ModError> {
        let Some((_, definition)) = self.matches.first() else {
            return Err(self.fail(
                file,
                path,
                "the package has no match file, so it declares no lobby option",
            ));
        };
        self.option_test(file, path, definition, option, choice)
    }

    /// What a unit of the neutral owner can be. A neutral unit has no economy: no balance, no
    /// supply, no queue and no work. It can walk, fight and be killed, and nothing else.
    fn neutral_unit_shape(
        &self,
        file: &str,
        at: &str,
        stance: turts_mod_api::NeutralStance,
        unit: &turts_mod_api::UnitDef,
    ) -> Result<(), ModError> {
        let refused = [
            ("producer", unit.producer.is_some()),
            ("gatherer", unit.gatherer.is_some()),
            ("drop_off", unit.drop_off.is_some()),
            ("inventory", unit.inventory.is_some()),
            ("output_inventory", unit.output_inventory.is_some()),
            ("extractor", unit.extractor.is_some()),
            ("conveyor", unit.conveyor.is_some()),
            ("inserter", unit.inserter.is_some()),
            ("machine", unit.machine.is_some()),
            ("research", unit.research.is_some()),
            ("constructor", unit.constructor.is_some()),
            ("repairer", unit.repairer.is_some()),
            ("placement", unit.placement.is_some()),
            ("income", unit.income.is_some()),
            ("provides", !unit.provides.is_empty()),
            ("consumes", !unit.consumes.is_empty()),
            ("terrain_tools", !unit.terrain_tools.is_empty()),
            ("terrain_cargo", unit.terrain_cargo.is_some()),
            ("terrain_foundation", unit.terrain_foundation.is_some()),
            ("spawn_order", unit.spawn_order.is_some()),
        ];
        if let Some((name, _)) = refused.iter().find(|(_, written)| *written) {
            return Err(self.fail(
                file,
                &format!("{at}.unit"),
                format!(
                    "a neutral unit has no economy: `{}` cannot have `{name}`",
                    unit.id
                ),
            ));
        }
        if unit.health.is_none() {
            return Err(self.fail(
                file,
                &format!("{at}.unit"),
                format!(
                    "a neutral unit must be attackable: `{}` needs `health`",
                    unit.id
                ),
            ));
        }
        if stance == turts_mod_api::NeutralStance::Hostile
            && (unit.weapon.is_none() || unit.acquire.is_none())
        {
            return Err(self.fail(
                file,
                &format!("{at}.stance"),
                format!(
                    "a hostile neutral unit needs `weapon` and `acquire` (its range and its leash): `{}` lacks one",
                    unit.id
                ),
            ));
        }
        Ok(())
    }

    fn neutral_units(&self, file: &str, definition: &MatchDef) -> Result<(), ModError> {
        let locals = self.unit_locals();
        let mut seen = BTreeSet::new();
        for (index, entry) in definition.neutral.units.iter().enumerate() {
            let at = format!("neutral.units[{index}]");
            self.lookup(file, &format!("{at}.unit"), "unit", &entry.unit, &locals)?;
            if !seen.insert(entry.unit.as_str()) {
                return Err(self.fail(
                    file,
                    &format!("{at}.unit"),
                    format!("duplicate neutral unit `{}`", entry.unit),
                ));
            }
            let local = entry.unit.rsplit(':').next().unwrap_or(&entry.unit);
            if let Some(unit) = self.unit(local) {
                self.neutral_unit_shape(file, &at, entry.stance, unit)?;
            }
        }
        // A map placement for the neutral owner must be a neutral unit type, and a neutral unit
        // type must be placed for the neutral owner (a slot cannot own it).
        for (map_file, map) in &self.maps {
            for (index, placement) in map.placements.iter().enumerate() {
                let listed = seen.contains(placement.unit.as_str());
                let path = format!("placements[{index}].owner_slot");
                if placement.owner_slot == NEUTRAL_OWNER && !listed {
                    return Err(self.fail(
                        map_file,
                        &path,
                        format!(
                            "`{}` is not a neutral unit; list it in `neutral.units` of the match file",
                            placement.unit
                        ),
                    ));
                }
                if placement.owner_slot != NEUTRAL_OWNER && listed {
                    return Err(self.fail(
                        map_file,
                        &path,
                        format!(
                            "`{}` is a neutral unit; write `owner_slot: {NEUTRAL_OWNER}`",
                            placement.unit
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}
