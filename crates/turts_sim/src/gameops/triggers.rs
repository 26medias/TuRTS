//! Timers and areas. The engine counts ticks and tests unit positions in Rust, so a script is
//! called for an event and never for each unit in each tick (spec 5.1, design section 6).

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;

use super::{AreaShape, GameOpRefusal, MAX_AREAS, MAX_ID_CHARS, MAX_TIMERS};
use crate::world::{Owner, Position, Tick, UnitId, UnitType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TimerState {
    /// The timer fires in the `Collect` step of this tick.
    due: u64,
    /// A repeating timer fires again after this many ticks.
    period: Option<u32>,
}

/// The timers of the match, by id.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct GameTimers {
    timers: BTreeMap<String, TimerState>,
}

impl GameTimers {
    pub fn len(&self) -> usize {
        self.timers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.timers.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.timers.contains_key(id)
    }

    /// Set a timer that fires `ticks` ticks after `now`. A timer with the same id is replaced.
    pub(crate) fn set(
        &mut self,
        now: u32,
        id: &str,
        ticks: u32,
        repeat: bool,
    ) -> Result<(), GameOpRefusal> {
        check_id(id)?;
        if ticks == 0 {
            return Err(GameOpRefusal::AmountOutOfRange);
        }
        if !self.timers.contains_key(id) && self.timers.len() >= MAX_TIMERS {
            return Err(GameOpRefusal::TooManyTimers);
        }
        self.timers.insert(
            id.to_owned(),
            TimerState {
                due: u64::from(now) + u64::from(ticks),
                period: repeat.then_some(ticks),
            },
        );
        Ok(())
    }

    pub(crate) fn cancel(&mut self, id: &str) -> Result<(), GameOpRefusal> {
        self.timers
            .remove(id)
            .map(|_| ())
            .ok_or(GameOpRefusal::UnknownTimer)
    }

    /// The ids of the timers that fire in `tick`, in id order. A repeating timer is armed
    /// again. A timer that fires once is removed.
    fn fire(&mut self, tick: u32) -> Vec<String> {
        let now = u64::from(tick);
        let mut fired = Vec::new();
        let mut finished = Vec::new();
        for (id, timer) in &mut self.timers {
            if timer.due > now {
                continue;
            }
            fired.push(id.clone());
            match timer.period {
                Some(period) => timer.due = now + u64::from(period),
                None => finished.push(id.clone()),
            }
        }
        for id in finished {
            self.timers.remove(&id);
        }
        fired
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AreaState {
    shape: AreaShape,
    /// The units inside, with the type and owner that they had when they entered.
    inside: BTreeMap<u32, (String, u8)>,
}

/// The areas of the match, by id.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct GameAreas {
    areas: BTreeMap<String, AreaState>,
}

impl GameAreas {
    pub fn len(&self) -> usize {
        self.areas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.areas.contains_key(id)
    }

    /// The shape of a registered area. A host uses it to turn an area id in a query into a shape.
    pub fn shape(&self, id: &str) -> Option<AreaShape> {
        self.areas.get(id).map(|area| area.shape)
    }

    /// Register an area. An area with the same id is replaced and starts with no unit inside.
    pub(crate) fn register(&mut self, id: &str, shape: AreaShape) -> Result<(), GameOpRefusal> {
        check_id(id)?;
        if !shape.is_valid() {
            return Err(GameOpRefusal::BadShape);
        }
        if !self.areas.contains_key(id) && self.areas.len() >= MAX_AREAS {
            return Err(GameOpRefusal::TooManyAreas);
        }
        self.areas.insert(
            id.to_owned(),
            AreaState {
                shape,
                inside: BTreeMap::new(),
            },
        );
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: &str) -> Result<(), GameOpRefusal> {
        self.areas
            .remove(id)
            .map(|_| ())
            .ok_or(GameOpRefusal::UnknownArea)
    }
}

fn check_id(id: &str) -> Result<(), GameOpRefusal> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return Err(GameOpRefusal::BadId);
    }
    Ok(())
}

/// One unit that entered or left an area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaFire {
    pub area: String,
    pub unit: u32,
    pub unit_type: String,
    pub owner: u8,
}

/// What the timers and areas did in this tick. `publish_completed_tick` reads it.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct TriggerFires {
    pub timers: Vec<String>,
    pub entered: Vec<AreaFire>,
    pub left: Vec<AreaFire>,
}

/// The `Collect` step before publication: fire the timers, test the areas against the final
/// positions of the tick, and drop the messages that ran out. Its cost is bounded by
/// `MAX_AREAS` times the number of units, in Rust.
pub(crate) fn run_triggers(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let mut fires = TriggerFires::default();
    if !world.resource::<GameTimers>().is_empty() {
        fires.timers = world.resource_mut::<GameTimers>().fire(tick);
    }
    if !world.resource::<GameAreas>().is_empty() {
        let mut query = world.query::<(&UnitId, &UnitType, &Owner, &Position)>();
        let mut units: Vec<(u32, bevy_math::Vec2, u32, u8)> = query
            .iter(world)
            .map(|(id, kind, owner, position)| (id.0, position.0, kind.0.0, owner.0.0))
            .collect();
        units.sort_unstable_by_key(|unit| unit.0);
        let names: Vec<String> = world
            .resource::<crate::registry::UnitTypes>()
            .entries()
            .iter()
            .map(|entry| entry.content_id.clone())
            .collect();
        let content =
            |type_id: u32| -> String { names.get(type_id as usize).cloned().unwrap_or_default() };
        let mut areas = std::mem::take(&mut world.resource_mut::<GameAreas>().areas);
        for (id, area) in &mut areas {
            let now_inside: BTreeSet<u32> = units
                .iter()
                .filter(|(_, position, ..)| area.shape.contains(*position))
                .map(|unit| unit.0)
                .collect();
            for unit in &now_inside {
                if !area.inside.contains_key(unit) {
                    let Ok(at) = units.binary_search_by_key(unit, |row| row.0) else {
                        continue;
                    };
                    let row = &units[at];
                    let unit_type = content(row.2);
                    area.inside.insert(*unit, (unit_type.clone(), row.3));
                    fires.entered.push(AreaFire {
                        area: id.clone(),
                        unit: *unit,
                        unit_type,
                        owner: row.3,
                    });
                }
            }
            let gone: Vec<u32> = area
                .inside
                .keys()
                .filter(|unit| !now_inside.contains(unit))
                .copied()
                .collect();
            for unit in gone {
                if let Some((unit_type, owner)) = area.inside.remove(&unit) {
                    fires.left.push(AreaFire {
                        area: id.clone(),
                        unit,
                        unit_type,
                        owner,
                    });
                }
            }
        }
        world.resource_mut::<GameAreas>().areas = areas;
    }
    world
        .resource_mut::<super::notices::Notices>()
        .expire(u64::from(tick));
    world.insert_resource(fires);
}
