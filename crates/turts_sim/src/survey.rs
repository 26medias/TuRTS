//! Ground survey (API 0.2.28, G9).
//!
//! A unit with `vision.survey` that stands still for `duration_ms` reveals the buried columns within
//! `radius` of itself to the slot that owns it. The engine keeps what each slot found apart from the
//! geology: the columns are private server state (`TerrainState`), and a slot sees only the layers
//! of its own surveyed cells, and only of materials that declare a `survey_marker`. A layer is
//! anchored to the datum, never to the surface: `bottom` and `top` are the elevation steps of
//! the interval, and a dug cell shows only what is left below the natural top of its column.
//!
//! Industry practice: Civilization (a geologist or prospector reveals the ore under a tile to the
//! owner only) and Stellaris (a survey ship) both reveal a hidden resource to one player.
//! The system runs in `SimSet::Utilities`, after the terrain edits of the tick.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use bevy_ecs::{prelude::Resource, world::World};
use bevy_math::Vec2;
use turts_mod_api::ContentId;
use turts_rules::terrain::geometry::Cell;

use crate::{
    Owner, Position, SimClock, Tick, UnitId, UnitType, bootstrap::InstalledCatalog,
    registry::UnitTypes, terrain::TerrainState,
};

/// A unit that moves farther than this has left the spot where it was scanning.
const STILL: f32 = 0.01;

/// One layer of a surveyed deposit: the elevation steps `[bottom, top)` of one material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurveyLayer {
    pub material: ContentId,
    pub bottom: i32,
    pub top: i32,
}

/// A surveyed cell that holds at least one layer of a material with a marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurveyDeposit {
    pub cell: (u32, u32),
    pub layers: Vec<SurveyLayer>,
}

/// What one slot knows about the buried ground, and which of its units are scanning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurveyOwnerView {
    pub surveyed: Vec<(u32, u32)>,
    pub deposits: Vec<SurveyDeposit>,
    pub working: Vec<u32>,
}

/// The view of one slot and the tick at which it last changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlotSurvey {
    pub changed_tick: u32,
    pub view: SurveyOwnerView,
}

/// Every slot that has surveyed or is scanning. A slot with nothing is not in the map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurveySnapshot {
    pub slots: BTreeMap<u8, SlotSurvey>,
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    anchor: Vec2,
    ticks: u32,
    done: bool,
}

#[derive(Resource, Debug, Default)]
pub struct SurveyState {
    /// The unit types that survey, read once from the installed catalog (it never changes).
    types: Option<BTreeMap<turts_mod_api::UnitTypeId, turts_mod_api::SurveyDef>>,
    clocks: BTreeMap<u32, Clock>,
    known: BTreeMap<u8, BTreeSet<(u32, u32)>>,
    working: BTreeMap<u8, BTreeSet<u32>>,
    snapshot: Arc<SurveySnapshot>,
}

impl SurveyState {
    /// Some slot is scanning or has surveyed something. An idle state hashes as nothing.
    pub fn has_state(&self) -> bool {
        !self.clocks.is_empty()
            || !self.known.is_empty()
            || !self.working.is_empty()
            || !self.snapshot.slots.is_empty()
    }
}

/// The snapshot that `world_view` publishes. `None` while no slot has anything.
pub(crate) fn shared_snapshot(world: &World) -> Option<Arc<SurveySnapshot>> {
    world
        .get_resource::<SurveyState>()
        .filter(|state| !state.snapshot.slots.is_empty())
        .map(|state| Arc::clone(&state.snapshot))
}

fn ticks_for(duration_ms: u64, tick_hz: u16) -> u32 {
    let ticks = (duration_ms * u64::from(tick_hz)).div_ceil(1000).max(1);
    u32::try_from(ticks).unwrap_or(u32::MAX)
}

/// Mark every cell whose centre is within `radius` of `at` as surveyed. True when one is new.
fn reveal(terrain: &TerrainState, known: &mut BTreeSet<(u32, u32)>, at: Vec2, radius: f32) -> bool {
    let width = terrain.grid.cell_width as f32 / terrain.grid.length_scale as f32;
    if width <= 0.0 {
        return false;
    }
    let low = |value: f32, limit: u32| ((value / width).floor().max(0.0) as u32).min(limit - 1);
    let (x0, x1) = (
        low(at.x - radius, terrain.grid.columns),
        low(at.x + radius, terrain.grid.columns),
    );
    let (y0, y1) = (
        low(at.y - radius, terrain.grid.rows),
        low(at.y + radius, terrain.grid.rows),
    );
    let mut fresh = false;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let centre = Vec2::new((x as f32 + 0.5) * width, (y as f32 + 0.5) * width);
            if centre.distance(at) <= radius {
                fresh |= known.insert((x, y));
            }
        }
    }
    fresh
}

/// The layers of one surveyed cell: the natural intervals below the natural top of the column, of
/// the materials that declare a marker.
fn deposit(
    terrain: &TerrainState,
    catalog: &InstalledCatalog,
    cell: (u32, u32),
) -> Option<SurveyDeposit> {
    let column = terrain.columns.get(terrain.index(Cell {
        x: cell.0,
        y: cell.1,
    })?)?;
    let mut layers = Vec::new();
    for interval in column.natural_intervals() {
        let top = interval.top.min(column.natural_top());
        if interval.bottom >= top {
            continue;
        }
        let material = terrain.material(interval.material)?;
        if catalog
            .0
            .terrain_materials
            .get(material)
            .is_some_and(|row| row.survey_marker.is_some())
        {
            layers.push(SurveyLayer {
                material: material.clone(),
                bottom: interval.bottom,
                top,
            });
        }
    }
    (!layers.is_empty()).then_some(SurveyDeposit { cell, layers })
}

fn owner_view(
    terrain: &TerrainState,
    catalog: &InstalledCatalog,
    known: &BTreeSet<(u32, u32)>,
    working: &BTreeSet<u32>,
) -> SurveyOwnerView {
    SurveyOwnerView {
        surveyed: known.iter().copied().collect(),
        deposits: known
            .iter()
            .filter_map(|cell| deposit(terrain, catalog, *cell))
            .collect(),
        working: working.iter().copied().collect(),
    }
}

/// Step every surveying unit by one tick, then rebuild the view of each slot that changed.
pub(crate) fn run_survey(world: &mut World) {
    if !world.contains_resource::<TerrainState>() || !world.contains_resource::<InstalledCatalog>()
    {
        return;
    }
    let tick = world.resource::<Tick>().0;
    let hz = world.resource::<SimClock>().tick_hz;
    if world
        .get_resource::<SurveyState>()
        .is_none_or(|state| state.types.is_none())
    {
        let found: BTreeMap<_, _> = {
            let catalog = world.resource::<InstalledCatalog>();
            let types = world.resource::<UnitTypes>();
            catalog
                .0
                .units
                .iter()
                .filter_map(|(id, unit)| {
                    let survey = unit.vision?.survey?;
                    Some((types.find(&id.to_string())?, survey))
                })
                .collect()
        };
        let mut state = world.remove_resource::<SurveyState>().unwrap_or_default();
        state.types = Some(found);
        world.insert_resource(state);
    }
    if world
        .resource::<SurveyState>()
        .types
        .as_ref()
        .is_some_and(BTreeMap::is_empty)
    {
        return;
    }
    let mut surveyors: Vec<(u32, u8, Vec2, turts_mod_api::SurveyDef)> = Vec::new();
    {
        let state = world.resource::<SurveyState>();
        let known_types = state.types.as_ref().expect("read above");
        let sites = world.get_resource::<crate::economy::construction::ConstructionState>();
        let Some(mut query) = world.try_query::<(&UnitId, &UnitType, &Owner, &Position)>() else {
            return;
        };
        for (id, kind, owner, position) in query.iter(world) {
            let Some(survey) = known_types.get(&kind.0).copied() else {
                continue;
            };
            if sites.is_some_and(|state| state.sites.contains_key(&id.0)) {
                continue;
            }
            // A neutral unit has no player to show the view to (API 0.2.27 with 0.2.28): it
            // never surveys, so the engine keeps no view for the neutral owner.
            if crate::neutral::is_neutral_owner(owner.0.0) {
                continue;
            }
            surveyors.push((id.0, owner.0.0, position.0, survey));
        }
    }
    let mut state = world.remove_resource::<SurveyState>().unwrap_or_default();
    surveyors.sort_by_key(|row| row.0);
    if surveyors.is_empty() && state.clocks.is_empty() && state.snapshot.slots.is_empty() {
        world.insert_resource(state);
        return;
    }
    state
        .clocks
        .retain(|id, _| surveyors.iter().any(|row| row.0 == *id));
    let mut dirty: BTreeSet<u8> = BTreeSet::new();
    let mut working: BTreeMap<u8, BTreeSet<u32>> = BTreeMap::new();
    {
        let terrain = world.resource::<TerrainState>();
        for (id, slot, at, survey) in &surveyors {
            let clock = state.clocks.entry(*id).or_insert(Clock {
                anchor: *at,
                ticks: 0,
                done: false,
            });
            if clock.anchor.distance(*at) > STILL {
                *clock = Clock {
                    anchor: *at,
                    ticks: 0,
                    done: false,
                };
            } else if !clock.done {
                clock.ticks = clock.ticks.saturating_add(1);
                if clock.ticks >= ticks_for(survey.duration_ms, hz) {
                    clock.done = true;
                    if reveal(
                        terrain,
                        state.known.entry(*slot).or_default(),
                        *at,
                        survey.radius,
                    ) {
                        dirty.insert(*slot);
                    }
                }
            }
            if !clock.done && clock.ticks > 0 {
                working.entry(*slot).or_default().insert(*id);
            }
        }
        // A dug or filled cell of a known area changes what the slot sees below it.
        if !terrain.changed_cells().is_empty() {
            for (slot, known) in &state.known {
                if terrain
                    .changed_cells()
                    .iter()
                    .any(|cell| known.contains(&(cell.x, cell.y)))
                {
                    dirty.insert(*slot);
                }
            }
        }
    }
    for slot in state
        .known
        .keys()
        .chain(working.keys())
        .copied()
        .collect::<Vec<_>>()
    {
        if state.working.get(&slot) != working.get(&slot) {
            dirty.insert(slot);
        }
    }
    state.working = working;
    if !dirty.is_empty() {
        let terrain = world.resource::<TerrainState>();
        let catalog = world.resource::<InstalledCatalog>();
        let mut next = (*state.snapshot).clone();
        for slot in dirty {
            let no_cells = BTreeSet::new();
            let no_units = BTreeSet::new();
            let view = owner_view(
                terrain,
                catalog,
                state.known.get(&slot).unwrap_or(&no_cells),
                state.working.get(&slot).unwrap_or(&no_units),
            );
            let old = next.slots.get(&slot).map(|row| &row.view);
            if old != Some(&view) {
                if view == SurveyOwnerView::default() {
                    next.slots.remove(&slot);
                } else {
                    next.slots.insert(
                        slot,
                        SlotSurvey {
                            changed_tick: tick,
                            view,
                        },
                    );
                }
            }
        }
        if next != *state.snapshot {
            state.snapshot = Arc::new(next);
        }
    }
    world.insert_resource(state);
}

/// The view of one slot, from the completed world of a tick. It is the only read path that the
/// server and the bot host use: another slot's rows are not reachable through it.
pub fn owner_survey(view: &crate::WorldView, slot: u8) -> Option<&SlotSurvey> {
    view.surveys.as_ref()?.slots.get(&slot)
}
