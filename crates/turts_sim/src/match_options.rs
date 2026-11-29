//! The lobby choices of the match (API 0.2.27, G1). The loader gives the world the start that the
//! choices pick (`MatchDef::resolve_map`); this resource keeps the choices for the systems that read
//! them (the script `slots()` call, the server welcome, the bot choice). It never changes after the match
//! starts: a slot keeps its options for the whole match, like its owner (D25).

use bevy_ecs::prelude::Resource;
use turts_mod_api::{MatchDef, SlotOptions};

/// One declared option: its key and the keys of its choices, in the order of `match.ron`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionKeys {
    pub key: String,
    pub choices: Vec<String>,
}

/// The declared options and the choice of every slot.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchOptions {
    pub declared: Vec<OptionKeys>,
    pub slots: SlotOptions,
}

impl MatchOptions {
    pub fn new(definition: &MatchDef, slots: SlotOptions) -> Self {
        Self {
            declared: definition
                .options
                .iter()
                .map(|option| OptionKeys {
                    key: option.key.clone(),
                    choices: option.choices.iter().map(|c| c.key.clone()).collect(),
                })
                .collect(),
            slots,
        }
    }

    /// The key of the choice that `slot` holds for the option `option`.
    pub fn choice_key(&self, slot: u8, option: &str) -> Option<&str> {
        let index = self.declared.iter().position(|entry| entry.key == option)?;
        let choice = self.slots.choice(slot, index)?;
        self.declared[index]
            .choices
            .get(usize::from(choice))
            .map(String::as_str)
    }

    /// The (option key, choice key) pairs of a slot, in the order of the declaration.
    pub fn pairs(&self, slot: u8) -> Vec<(&str, &str)> {
        self.declared
            .iter()
            .filter_map(|entry| {
                self.choice_key(slot, &entry.key)
                    .map(|choice| (entry.key.as_str(), choice))
            })
            .collect()
    }
}
