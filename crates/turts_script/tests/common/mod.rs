//! A mock host with a small world, and helpers that the tests of this crate share.
#![allow(dead_code)]

use std::cell::Cell;

use turts_script::{
    AreaRef, Controller, CountAnswer, Event, GameHost, Limits, NodeInfo, Outcome, QueryError,
    ScriptRuntime, SlotInfo, SourceFile, UnitFilter, UnitInfo, UnitPage,
};

pub fn file(path: &str, text: &str) -> SourceFile {
    SourceFile {
        path: path.to_string(),
        text: text.to_string(),
    }
}

pub fn runtime(text: &str) -> ScriptRuntime {
    runtime_with(text, Limits::default())
}

pub fn runtime_with(text: &str, limits: Limits) -> ScriptRuntime {
    ScriptRuntime::new(&[file("scripts/main.rn", text)], 7, limits)
        .unwrap_or_else(|e| panic!("{e}"))
}

/// A world of `units` units: unit i has owner i % 2, type "pack:a" or "pack:b", and stands at
/// (i, 2 * i). Slot 0 has 100 credits, slot 1 has 50.
pub struct MockHost {
    pub units: i64,
    pub tick: i64,
    /// How many candidates the last query looked at.
    pub examined: Cell<u32>,
}

impl MockHost {
    pub fn new(units: i64) -> Self {
        MockHost {
            units,
            tick: 40,
            examined: Cell::new(0),
        }
    }

    fn info(&self, id: i64) -> UnitInfo {
        UnitInfo {
            id,
            r#type: if id % 3 == 0 {
                "pack:a".into()
            } else {
                "pack:b".into()
            },
            owner: id % 2,
            position: [id as f64, 2.0 * id as f64],
            health: 100,
        }
    }

    fn matches(&self, filter: &UnitFilter, unit: &UnitInfo) -> bool {
        (filter.owner < 0 || filter.owner == unit.owner)
            && (filter.r#type.is_empty() || filter.r#type == unit.r#type)
            && match &filter.area {
                None => true,
                Some(AreaRef::Id(_)) => true,
                Some(AreaRef::Shape(shape)) => match shape {
                    turts_script::AreaShape::Circle { x, y, radius } => {
                        (unit.position[0] - x).hypot(unit.position[1] - y) <= *radius
                    }
                    turts_script::AreaShape::Rect {
                        min_x,
                        min_y,
                        max_x,
                        max_y,
                    } => {
                        unit.position[0] >= *min_x
                            && unit.position[0] <= *max_x
                            && unit.position[1] >= *min_y
                            && unit.position[1] <= *max_y
                    }
                },
            }
    }
}

impl GameHost for MockHost {
    fn tick(&self) -> i64 {
        self.tick
    }

    fn seconds(&self) -> f64 {
        self.tick as f64 / 20.0
    }

    fn slots(&self) -> Vec<SlotInfo> {
        vec![
            SlotInfo {
                slot: 0,
                team: 0,
                outcome: Outcome::Undecided,
                controller: Controller::Human,
                options: vec![("faction".into(), "humans".into())],
            },
            SlotInfo {
                slot: 1,
                team: 1,
                outcome: Outcome::Undecided,
                controller: Controller::Computer,
                options: vec![("faction".into(), "machines".into())],
            },
        ]
    }

    fn balance(&self, slot: i64, resource: &str) -> Result<i64, QueryError> {
        match (slot, resource) {
            (0, "pack:credits") => Ok(100),
            (1, "pack:credits") => Ok(50),
            (0 | 1, _) => Err(QueryError::Unknown("unknown_resource")),
            _ => Err(QueryError::Unknown("unknown_slot")),
        }
    }

    fn count_units(
        &self,
        filter: &UnitFilter,
        max_examined: u32,
    ) -> Result<CountAnswer, QueryError> {
        if self.units as u64 > u64::from(max_examined) {
            return Err(QueryError::OverBudget);
        }
        let count = (0..self.units)
            .filter(|id| self.matches(filter, &self.info(*id)))
            .count();
        self.examined.set(self.units as u32);
        Ok(CountAnswer {
            count: count as i64,
            examined: self.units as u32,
        })
    }

    fn units(
        &self,
        filter: &UnitFilter,
        page: u32,
        max_rows: usize,
        max_examined: u32,
    ) -> Result<UnitPage, QueryError> {
        let mut rows = Vec::new();
        let mut examined = 0u32;
        let mut skipped = 0usize;
        let skip = page as usize * turts_script::PAGE_ROWS;
        for id in 0..self.units {
            if examined >= max_examined {
                return Err(QueryError::OverBudget);
            }
            examined += 1;
            let unit = self.info(id);
            if !self.matches(filter, &unit) {
                continue;
            }
            if skipped < skip {
                skipped += 1;
                continue;
            }
            rows.push(unit);
            if rows.len() >= max_rows {
                break;
            }
        }
        self.examined.set(examined);
        Ok(UnitPage { rows, examined })
    }

    fn unit(&self, id: i64) -> Result<UnitInfo, QueryError> {
        if (0..self.units).contains(&id) {
            Ok(self.info(id))
        } else {
            Err(QueryError::Unknown("unknown_unit"))
        }
    }

    fn node(&self, id: i64) -> Result<NodeInfo, QueryError> {
        if id == 7 {
            Ok(NodeInfo {
                id,
                r#type: "pack:ore".into(),
                position: [3.0, 4.0],
                remaining: 250,
            })
        } else {
            Err(QueryError::Unknown("unknown_node"))
        }
    }
}

pub fn timer(id: &str) -> Event {
    Event::Timer { id: id.to_string() }
}

/// The least instruction budget (no per-event part) with which `on_events` of `text` passes for
/// `events` timer events. Found by binary search: a measure of the instructions that the call uses.
pub fn instructions_used(text: &str, events: usize) -> u64 {
    let batch: Vec<Event> = (0..events).map(|_| timer("a")).collect();
    instructions_for(text, &batch)
}

/// The same for a given batch.
pub fn instructions_for(text: &str, batch: &[Event]) -> u64 {
    let host = MockHost::new(1_000);
    let passes = |base: u64| {
        let limits = Limits {
            instructions_base: base,
            instructions_per_event: 0,
            ..Limits::default()
        };
        let mut runtime = runtime_with(text, limits);
        runtime.init(&host).unwrap();
        runtime.on_events(&host, batch).is_ok()
    };
    let (mut low, mut high) = (1u64, 1u64 << 24);
    assert!(
        passes(high),
        "the script does not pass with {high} instructions"
    );
    while low < high {
        let mid = (low + high) / 2;
        if passes(mid) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}
