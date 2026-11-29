//! The whole-match view that a script reads (design S4, 6, 14.4). It reads the completed world of
//! the tick before (`CompletedWorld`): a pure function of the committed state. A script sees every
//! unit of every slot (no fog). The view answers with the error texts that the mock host of
//! `turts_script` uses: `over_budget`, `unknown_slot`, `unknown_resource`, `unknown_unit`,
//! `unknown_node`, and `unknown_area` for an area id that is not registered.

use std::cell::OnceCell;
use std::collections::HashMap;

use bevy::ecs::world::World;
use turts_mod_api::{ContentCatalog, ContentId, SLOT_COUNT};
use turts_script::{
    AreaRef, Controller, CountAnswer, GameHost, NodeInfo, Outcome, QueryError, SlotInfo,
    UnitFilter, UnitInfo, UnitPage,
};
use turts_sim::{
    MatchConfig, Slots, Tick, WorldView,
    gameops::{AreaShape, triggers::GameAreas},
    outcome::MatchOutcomes,
};

use crate::orders::ServerCatalog;

/// The units of the view by owner and by type, as places in `WorldView::units` (ascending, so a
/// list is in unit id order). A query with an owner or a type looks only at its own list.
struct Index {
    by_owner: Vec<Vec<u32>>,
    by_type: HashMap<String, Vec<u32>>,
}

/// The place of an owner in the lists of `Index::by_owner`: the slots, then the neutral owner.
fn owner_list(owner: u8) -> Option<usize> {
    if owner == turts_mod_api::NEUTRAL_OWNER {
        Some(usize::from(SLOT_COUNT))
    } else if owner < SLOT_COUNT {
        Some(usize::from(owner))
    } else {
        None
    }
}

pub(crate) struct GameView<'w> {
    view: &'w WorldView,
    world: &'w World,
    catalog: &'w ContentCatalog,
    index: OnceCell<Index>,
}

impl<'w> GameView<'w> {
    pub(crate) fn new(world: &'w World) -> Self {
        GameView {
            view: &world.resource::<turts_sim::CompletedWorld>().0,
            world,
            catalog: &world.resource::<ServerCatalog>().0,
            index: OnceCell::new(),
        }
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            // The last list is the neutral owner (API 0.2.27): the filter `owner: 255` finds its units.
            let mut by_owner = vec![Vec::new(); usize::from(SLOT_COUNT) + 1];
            let mut by_type: HashMap<String, Vec<u32>> = HashMap::new();
            for (at, unit) in self.view.units.iter().enumerate() {
                if let Some(list) = owner_list(unit.owner_slot).and_then(|at| by_owner.get_mut(at))
                {
                    list.push(at as u32);
                }
                by_type
                    .entry(unit.content_id.clone())
                    .or_default()
                    .push(at as u32);
            }
            Index { by_owner, by_type }
        })
    }

    fn shape(&self, filter: &UnitFilter) -> Result<Option<AreaShape>, QueryError> {
        Ok(match &filter.area {
            None => None,
            Some(AreaRef::Shape(shape)) => Some(crate::script_convert::shape(*shape)),
            Some(AreaRef::Id(id)) => Some(
                self.world
                    .resource::<GameAreas>()
                    .shape(id)
                    .ok_or(QueryError::Unknown("unknown_area"))?,
            ),
        })
    }

    /// The places of the candidates of a filter: the shortest list that the owner or the type
    /// gives, or every unit. An owner that is not a slot, or a type that no unit has, gives no
    /// candidate.
    fn candidates(&self, filter: &UnitFilter) -> Candidates<'_> {
        let none: &[u32] = &[];
        let by_owner = (filter.owner >= 0).then(|| {
            u8::try_from(filter.owner)
                .ok()
                .and_then(owner_list)
                .and_then(|slot| self.index().by_owner.get(slot))
                .map_or(none, Vec::as_slice)
        });
        let by_type = (!filter.r#type.is_empty()).then(|| {
            self.index()
                .by_type
                .get(&filter.r#type)
                .map_or(none, Vec::as_slice)
        });
        match (by_owner, by_type) {
            (Some(owner), Some(kind)) => Candidates::List(if owner.len() <= kind.len() {
                owner
            } else {
                kind
            }),
            (Some(list), None) | (None, Some(list)) => Candidates::List(list),
            (None, None) => Candidates::All(self.view.units.len() as u32),
        }
    }

    fn matches(&self, filter: &UnitFilter, shape: Option<AreaShape>, at: u32) -> bool {
        let unit = &self.view.units[at as usize];
        (filter.owner < 0 || i64::from(unit.owner_slot) == filter.owner)
            && (filter.r#type.is_empty() || unit.content_id == filter.r#type)
            && shape.is_none_or(|shape| shape.contains(unit.pos))
    }

    fn health(&self, unit: u32) -> i64 {
        self.view
            .m3
            .raw_healths
            .iter()
            .find(|row| row.unit == unit)
            .map_or(-1, |row| i64::try_from(row.current).unwrap_or(i64::MAX))
    }

    fn info(&self, at: u32) -> UnitInfo {
        let unit = &self.view.units[at as usize];
        UnitInfo {
            id: i64::from(unit.unit_id),
            r#type: unit.content_id.clone(),
            owner: i64::from(unit.owner_slot),
            position: [f64::from(unit.pos.x), f64::from(unit.pos.y)],
            health: self.health(unit.unit_id),
        }
    }
}

enum Candidates<'a> {
    All(u32),
    List(&'a [u32]),
}

impl Candidates<'_> {
    fn len(&self) -> u32 {
        match self {
            Candidates::All(count) => *count,
            Candidates::List(list) => list.len() as u32,
        }
    }

    fn at(&self, position: u32) -> u32 {
        match self {
            Candidates::All(_) => position,
            Candidates::List(list) => list[position as usize],
        }
    }
}

impl GameHost for GameView<'_> {
    fn tick(&self) -> i64 {
        i64::from(self.world.resource::<Tick>().0)
    }

    fn seconds(&self) -> f64 {
        let hz = self.world.resource::<turts_sim::SimClock>().tick_hz.max(1);
        f64::from(self.world.resource::<Tick>().0) / f64::from(hz)
    }

    fn slots(&self) -> Vec<SlotInfo> {
        let slots = self.world.resource::<Slots>();
        let config = self.world.resource::<MatchConfig>();
        let outcomes = self.world.get_resource::<MatchOutcomes>();
        (0..SLOT_COUNT)
            .map(|slot| SlotInfo {
                slot: i64::from(slot),
                team: i64::from(config.teams.get(usize::from(slot)).copied().unwrap_or(slot)),
                outcome: outcomes
                    .and_then(|state| state.slots.get(usize::from(slot)).copied().flatten())
                    .map_or(Outcome::Undecided, |result| match result.outcome {
                        turts_sim::outcome::Outcome::Victory => Outcome::Victory,
                        turts_sim::outcome::Outcome::Defeat => Outcome::Defeat,
                        turts_sim::outcome::Outcome::Draw => Outcome::Draw,
                    }),
                controller: match slots.owner_of(turts_sim::SlotId(slot)) {
                    None => Controller::Empty,
                    // The host gives a computer slot the id `u64::MAX - slot` (`actors.rs`).
                    Some(owner) if owner == u64::MAX - u64::from(slot) => Controller::Computer,
                    Some(_) => Controller::Human,
                },
                options: self
                    .world
                    .get_resource::<turts_sim::MatchOptions>()
                    .map_or_else(Vec::new, |options| {
                        options
                            .pairs(slot)
                            .into_iter()
                            .map(|(key, choice)| (key.to_owned(), choice.to_owned()))
                            .collect()
                    }),
            })
            .collect()
    }

    fn balance(&self, slot: i64, resource: &str) -> Result<i64, QueryError> {
        let slot = u8::try_from(slot)
            .ok()
            .filter(|slot| *slot < SLOT_COUNT)
            .ok_or(QueryError::Unknown("unknown_slot"))?;
        let id = ContentId::parse(resource)
            .ok()
            .filter(|id| self.catalog.resources.contains_key(id))
            .ok_or(QueryError::Unknown("unknown_resource"))?;
        // What the slot can spend: the amount on hand minus the amount that waiting work holds.
        Ok(self
            .view
            .economy
            .balances
            .iter()
            .find(|row| row.slot == slot && row.resource == id)
            .map_or(0, |row| {
                i64::try_from(row.on_hand.saturating_sub(row.reserved)).unwrap_or(i64::MAX)
            }))
    }

    fn count_units(
        &self,
        filter: &UnitFilter,
        max_examined: u32,
    ) -> Result<CountAnswer, QueryError> {
        let shape = self.shape(filter)?;
        let candidates = self.candidates(filter);
        if candidates.len() > max_examined {
            return Err(QueryError::OverBudget);
        }
        let count = (0..candidates.len())
            .filter(|position| self.matches(filter, shape, candidates.at(*position)))
            .count();
        Ok(CountAnswer {
            count: count as i64,
            examined: candidates.len(),
        })
    }

    fn units(
        &self,
        filter: &UnitFilter,
        page: u32,
        max_rows: usize,
        max_examined: u32,
    ) -> Result<UnitPage, QueryError> {
        let shape = self.shape(filter)?;
        let candidates = self.candidates(filter);
        let skip = u64::from(page) * turts_script::PAGE_ROWS as u64;
        let mut rows = Vec::new();
        let mut skipped = 0u64;
        let mut examined = 0u32;
        for position in 0..candidates.len() {
            if examined >= max_examined {
                return Err(QueryError::OverBudget);
            }
            examined += 1;
            let at = candidates.at(position);
            if !self.matches(filter, shape, at) {
                continue;
            }
            if skipped < skip {
                skipped += 1;
                continue;
            }
            rows.push(self.info(at));
            if rows.len() >= max_rows {
                break;
            }
        }
        Ok(UnitPage { rows, examined })
    }

    fn unit(&self, id: i64) -> Result<UnitInfo, QueryError> {
        let id = u32::try_from(id).map_err(|_| QueryError::Unknown("unknown_unit"))?;
        let at = self
            .view
            .units
            .binary_search_by_key(&id, |row| row.unit_id)
            .map_err(|_| QueryError::Unknown("unknown_unit"))?;
        Ok(self.info(at as u32))
    }

    fn node(&self, id: i64) -> Result<NodeInfo, QueryError> {
        let id = u32::try_from(id).map_err(|_| QueryError::Unknown("unknown_node"))?;
        let node = self
            .view
            .nodes
            .iter()
            .find(|node| node.id.0 == id)
            .ok_or(QueryError::Unknown("unknown_node"))?;
        Ok(NodeInfo {
            id: i64::from(node.id.0),
            r#type: node.content_id.to_string(),
            position: [f64::from(node.pos.x), f64::from(node.pos.y)],
            remaining: i64::try_from(node.remaining).unwrap_or(i64::MAX),
        })
    }
}
