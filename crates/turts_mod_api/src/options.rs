//! Lobby options, start sets and neutral units (API 0.2.27, design: Humans against Machines, G1 and G10).
//!
//! A package declares options in `match.ron`. Each player picks one choice of each option for the
//! own slot before the match starts. A start set is what a slot gets when it has a choice (units, balances,
//! belt lines). StarCraft (the race), Age of Empires 2 (the civilisation) and Warcraft 3 (the race) do the same:
//! the lobby picks the faction and the faction decides the start. The engine gives the capability;
//! the package decides what each choice means.

use serde::{Deserialize, Serialize};

use crate::schema::{
    BalanceAmount, BeltLinePlacement, ContentRef, MapDef, MatchDef, Placement, SlotEconomyInit,
};

/// The most options that one package declares.
pub const MAX_LOBBY_OPTIONS: usize = 4;

/// The most choices of one option.
pub const MAX_OPTION_CHOICES: usize = 8;

/// The most combinations of choices that one slot can make (the product of the choice counts of
/// all options). The packer checks the map and the start sets for each combination of the slots,
/// so this number bounds the cost of the check.
pub const MAX_OPTION_COMBINATIONS: usize = 8;

/// The most characters of the key of an option or a choice, and of a label.
pub const MAX_OPTION_TEXT: usize = 40;

/// The owner of a unit that no slot owns (API 0.2.27, G10). A map placement that writes
/// `owner_slot: 255` puts a neutral unit.
pub const NEUTRAL_OWNER: u8 = u8::MAX;

/// One thing that a player picks in the lobby, for the own slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LobbyOptionDef {
    /// The name that scripts, bot profiles, start sets and the interface use, for example `faction`.
    pub key: String,
    /// The text of the lobby.
    pub label: String,
    pub choices: Vec<OptionChoiceDef>,
    /// The key of the choice that a new seat has.
    pub default: String,
    /// When true, two slots cannot hold the same choice (no mirror match). A seat that joins gets
    /// the lowest choice that no other seat holds.
    #[serde(default)]
    pub distinct: bool,
}

/// One choice of an option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionChoiceDef {
    pub key: String,
    pub label: String,
}

/// A test on the option of a slot: the option `option` of the slot has the choice `is`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionTest {
    pub option: String,
    pub is: String,
}

/// What one slot gets when it holds one choice: the units, the start balances and the belt lines
/// that the map would otherwise place for it. Each placement must be owned by `slot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartSetDef {
    pub slot: u8,
    pub when: OptionTest,
    #[serde(default)]
    pub placements: Vec<Placement>,
    #[serde(default)]
    pub balances: Vec<BalanceAmount>,
    #[serde(default)]
    pub belts: Vec<BeltLinePlacement>,
}

/// The choices of every slot: for each slot, the index of the chosen choice of each option, in the
/// order of `MatchDef::options`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlotOptions {
    rows: Vec<Vec<u8>>,
}

impl SlotOptions {
    /// The default choices of every slot (with `distinct` options, the lowest unused choice).
    pub fn defaults(definition: &MatchDef, slot_count: u8) -> Self {
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for _ in 0..slot_count {
            let mut row = Vec::with_capacity(definition.options.len());
            for (index, option) in definition.options.iter().enumerate() {
                let default = option
                    .choices
                    .iter()
                    .position(|choice| choice.key == option.default)
                    .unwrap_or(0) as u8;
                let taken = |choice: u8| rows.iter().any(|other| other.get(index) == Some(&choice));
                let pick = if option.distinct && taken(default) {
                    (0..option.choices.len() as u8)
                        .find(|choice| !taken(*choice))
                        .unwrap_or(default)
                } else {
                    default
                };
                row.push(pick);
            }
            rows.push(row);
        }
        Self { rows }
    }

    /// Choices from rows (one for each slot). The caller has checked the ranges.
    pub fn from_rows(rows: Vec<Vec<u8>>) -> Self {
        Self { rows }
    }

    pub fn rows(&self) -> &[Vec<u8>] {
        &self.rows
    }

    /// The choice index of option `option` of `slot`.
    pub fn choice(&self, slot: u8, option: usize) -> Option<u8> {
        self.rows
            .get(usize::from(slot))
            .and_then(|row| row.get(option))
            .copied()
    }

    /// Set the choice of one option of one slot. `false` when the slot or option does not exist.
    pub fn set(&mut self, slot: u8, option: usize, choice: u8) -> bool {
        match self
            .rows
            .get_mut(usize::from(slot))
            .and_then(|row| row.get_mut(option))
        {
            Some(entry) => {
                *entry = choice;
                true
            }
            None => false,
        }
    }
}

impl MatchDef {
    /// The index of the option with this key.
    pub fn option_index(&self, key: &str) -> Option<usize> {
        self.options.iter().position(|option| option.key == key)
    }

    /// The indexes of the option and of the choice for a key and a choice key.
    pub fn find_choice(&self, option: &str, choice: &str) -> Option<(usize, u8)> {
        let index = self.option_index(option)?;
        let choice = self.options[index]
            .choices
            .iter()
            .position(|candidate| candidate.key == choice)?;
        Some((index, choice as u8))
    }

    /// True when `slot` holds the choice that `test` names. An unknown option or choice is false.
    pub fn slot_has(&self, options: &SlotOptions, slot: u8, test: &OptionTest) -> bool {
        self.find_choice(&test.option, &test.is)
            .is_some_and(|(index, choice)| options.choice(slot, index) == Some(choice))
    }

    /// The key of the choice of a slot for an option key.
    pub fn choice_key(&self, options: &SlotOptions, slot: u8, option: &str) -> Option<&str> {
        let index = self.option_index(option)?;
        let choice = options.choice(slot, index)?;
        self.options[index]
            .choices
            .get(usize::from(choice))
            .map(|choice| choice.key.as_str())
    }

    /// The most choice combinations that one slot can make (the product of the choice counts).
    pub fn combinations_per_slot(&self) -> usize {
        self.options
            .iter()
            .map(|option| option.choices.len().max(1))
            .product()
    }

    /// True when two slots of `options` hold one choice of a `distinct` option.
    pub fn breaks_distinct(&self, options: &SlotOptions) -> bool {
        self.options.iter().enumerate().any(|(index, option)| {
            option.distinct
                && options.rows.iter().enumerate().any(|(a, row)| {
                    options.rows[a + 1..]
                        .iter()
                        .any(|other| other.get(index) == row.get(index))
                })
        })
    }

    /// Every legal choice of all slots (for the check of the packer). A package with no options
    /// has exactly one: the empty one.
    pub fn all_slot_options(&self, slot_count: u8) -> Vec<SlotOptions> {
        let per_slot = self.combinations_per_slot();
        let mut one_slot: Vec<Vec<u8>> = Vec::new();
        for mut code in 0..per_slot {
            let mut row = Vec::with_capacity(self.options.len());
            for option in &self.options {
                let count = option.choices.len().max(1);
                row.push((code % count) as u8);
                code /= count;
            }
            one_slot.push(row);
        }
        let mut all = vec![Vec::<Vec<u8>>::new()];
        for _ in 0..slot_count {
            let mut next = Vec::with_capacity(all.len() * one_slot.len());
            for head in &all {
                for row in &one_slot {
                    let mut rows = head.clone();
                    rows.push(row.clone());
                    next.push(rows);
                }
            }
            all = next;
        }
        all.into_iter()
            .map(SlotOptions::from_rows)
            .filter(|options| !self.breaks_distinct(options))
            .collect()
    }

    /// The map with the start sets of the chosen options added: the placements, the balances and
    /// the belt lines of each start set whose `when` holds for its slot, in the order of the
    /// package file (never in the order of unit ids). A package with no start set gets its map back
    /// unchanged. The result is a plain map: the loader has no other rule for options.
    pub fn resolve_map(&self, map: &MapDef, options: &SlotOptions) -> MapDef {
        let mut resolved = map.clone();
        for set in &self.start_sets {
            if !self.slot_has(options, set.slot, &set.when) {
                continue;
            }
            resolved.placements.extend(set.placements.iter().cloned());
            resolved.belts.extend(set.belts.iter().cloned());
            if set.balances.is_empty() {
                continue;
            }
            match resolved
                .slot_economy
                .iter_mut()
                .find(|entry| entry.slot == set.slot)
            {
                Some(entry) => entry.balances.extend(set.balances.iter().cloned()),
                None => resolved.slot_economy.push(SlotEconomyInit {
                    slot: set.slot,
                    balances: set.balances.clone(),
                }),
            }
        }
        resolved
    }
}

/// How a neutral unit behaves (API 0.2.27, G10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum NeutralStance {
    /// It attacks every slot unit that it can acquire, and goes back to its place.
    Hostile,
    /// It never starts a fight. A slot can still attack it.
    Passive,
}

/// The behaviour of one neutral unit type. The range and the leash of a hostile unit are the
/// `acquire` of the unit type, as for the unit of a slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeutralUnitDef {
    pub unit: ContentRef,
    pub stance: NeutralStance,
}
/// The neutral owner of a match: the unit types that it can own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeutralDef {
    pub units: Vec<NeutralUnitDef>,
}

impl NeutralDef {
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{MapDef, MatchDef};

    fn definition(distinct: bool) -> MatchDef {
        ron::from_str(&format!(
            r#"(
                options: [(key: "faction", label: "Faction", default: "a", distinct: {distinct},
                    choices: [(key: "a", label: "A"), (key: "b", label: "B")])],
                start_sets: [
                    (slot: 0, when: (option: "faction", is: "a"), placements: [
                        (unit: "p:u", owner_slot: 0, pos: (x: 1.0, y: 1.0), contents: [])],
                        balances: [(balance: "p:gold", amount: 5)]),
                    (slot: 0, when: (option: "faction", is: "b"), placements: [
                        (unit: "p:v", owner_slot: 0, pos: (x: 2.0, y: 2.0), contents: [])]),
                    (slot: 1, when: (option: "faction", is: "b"), placements: [
                        (unit: "p:v", owner_slot: 1, pos: (x: 9.0, y: 9.0), contents: [])]),
                ],
            )"#
        ))
        .unwrap()
    }

    fn map() -> MapDef {
        ron::from_str(
            r#"(id: "m", size: (x: 20.0, y: 20.0), placements: [
                (unit: "p:hq", owner_slot: 0, pos: (x: 5.0, y: 5.0), contents: [])],
                nodes: [], slot_economy: [(slot: 1, balances: [(balance: "p:gold", amount: 1)])])"#,
        )
        .unwrap()
    }

    fn units(map: &MapDef) -> Vec<(&str, u8)> {
        map.placements
            .iter()
            .map(|p| (p.unit.as_str(), p.owner_slot))
            .collect()
    }

    /// Red when `resolve_map` adds the start set of the wrong choice or of the wrong slot.
    #[test]
    fn a_resolved_map_holds_only_the_start_sets_of_the_chosen_options() {
        let definition = definition(false);
        let chosen = SlotOptions::from_rows(vec![vec![1], vec![0]]);
        let resolved = definition.resolve_map(&map(), &chosen);
        // Slot 0 picked b (unit v), slot 1 picked a (no start set for a at slot 1).
        assert_eq!(units(&resolved), vec![("p:hq", 0), ("p:v", 0)]);
        let chosen = SlotOptions::from_rows(vec![vec![0], vec![1]]);
        let resolved = definition.resolve_map(&map(), &chosen);
        assert_eq!(units(&resolved), vec![("p:hq", 0), ("p:u", 0), ("p:v", 1)]);
    }

    /// Red when the balances of a start set replace the balances of the map or are lost.
    #[test]
    fn the_balances_of_a_start_set_join_the_slot_economy() {
        let definition = definition(false);
        let resolved =
            definition.resolve_map(&map(), &SlotOptions::from_rows(vec![vec![0], vec![0]]));
        let slot0 = resolved
            .slot_economy
            .iter()
            .find(|e| e.slot == 0)
            .expect("a new row for slot 0");
        assert_eq!(slot0.balances[0].amount, 5);
        let slot1 = resolved.slot_economy.iter().find(|e| e.slot == 1).unwrap();
        assert_eq!(slot1.balances[0].amount, 1, "the map row of slot 1 stays");
    }

    /// Red when a package with no start set gets another map: no existing package may change.
    #[test]
    fn a_match_with_no_start_set_gives_the_map_back_unchanged() {
        let definition = MatchDef::default();
        let original = map();
        assert_eq!(
            definition.resolve_map(&original, &SlotOptions::default()),
            original
        );
    }

    /// Red when `distinct` does not keep two slots apart in the defaults or in the combinations.
    #[test]
    fn a_distinct_option_never_gives_two_slots_one_choice() {
        let free = definition(false);
        assert_eq!(SlotOptions::defaults(&free, 2).rows(), &[vec![0], vec![0]]);
        assert_eq!(free.all_slot_options(2).len(), 4);
        let distinct = definition(true);
        assert_eq!(
            SlotOptions::defaults(&distinct, 2).rows(),
            &[vec![0], vec![1]]
        );
        let all = distinct.all_slot_options(2);
        assert_eq!(all.len(), 2, "only (a, b) and (b, a)");
        assert!(all.iter().all(|options| !distinct.breaks_distinct(options)));
    }

    #[test]
    fn a_test_names_a_choice_by_key_and_an_unknown_key_is_false() {
        let definition = definition(false);
        let options = SlotOptions::from_rows(vec![vec![1], vec![0]]);
        let test = |option: &str, is: &str| OptionTest {
            option: option.into(),
            is: is.into(),
        };
        assert!(definition.slot_has(&options, 0, &test("faction", "b")));
        assert!(!definition.slot_has(&options, 1, &test("faction", "b")));
        assert!(!definition.slot_has(&options, 0, &test("faction", "c")));
        assert!(!definition.slot_has(&options, 0, &test("colour", "b")));
        assert_eq!(definition.choice_key(&options, 0, "faction"), Some("b"));
    }
}
