//! Shared exact predicates. Planning observes no live strata or private revision.
use super::super::TerrainState;
use crate::movement::MovementFrameUnit;
use bevy_ecs::world::World;
use bevy_math::Vec2;
use std::{cell::RefCell, collections::BTreeMap};
use turts_mod_api::ContentId;
use turts_rules::terrain::{
    Ratio,
    geometry::{Budget, Cell, Error, Grid, Point, Surface, Traversal},
};
#[cfg(test)]
#[path = "geometry_memo_tests.rs"]
mod memo_tests;
pub(super) const GEOMETRY_BUDGET: usize = 16_384;
const MAX_QUERY_LEASES: usize = 4096;
pub(super) trait TerrainRead: Surface {
    fn grid(&self) -> Grid;
    /// True only when every cell of the rectangle is known and all have one elevation.
    fn rectangle(&self, minimum: Cell, maximum: Cell, lease: &mut BTreeMap<usize, u64>) -> bool;
    /// The count of the edits of the terrain, when the terrain can change. The answers of
    /// `clear_now` are kept while this number stays the same.
    fn revision(&self) -> Option<u64> {
        None
    }
    /// The store of the answers of `clear_now`, when the caller keeps one.
    fn clear_memo(&self) -> Option<&RefCell<ClearMemo>> {
        None
    }
}

/// The answers of `clear_now`. An answer is a function of the cells of the terrain and the
/// arguments, so a stored answer is the answer that the exact check gives again. A unit that
/// presses on a cliff or a body asks the same questions in each tick.
#[derive(Default)]
pub(super) struct ClearMemo {
    revision: u64,
    answers: BTreeMap<MemoKey, bool>,
}
type MemoKey = (u32, u32, u32, u32, u32, u32, u64, u64);
/// The most answers that the store keeps. A full store starts again.
const MEMO_LIMIT: usize = 1 << 16;
impl ClearMemo {
    /// Drop the answers when the terrain was edited since they were made.
    pub(super) fn sync(&mut self, revision: Option<u64>) {
        let revision = revision.unwrap_or(0);
        if self.revision != revision {
            self.revision = revision;
            self.answers.clear();
        }
    }
}

/// A terrain read with a store for the answers of `clear_now`.
pub(super) struct Memoized<'a, T> {
    pub(super) terrain: &'a T,
    pub(super) memo: &'a RefCell<ClearMemo>,
}
impl<T: TerrainRead> Surface for Memoized<'_, T> {
    fn elevation(&self, cell: Cell) -> Option<i32> {
        self.terrain.elevation(cell)
    }
}
impl<T: TerrainRead> TerrainRead for Memoized<'_, T> {
    fn grid(&self) -> Grid {
        self.terrain.grid()
    }
    fn rectangle(&self, minimum: Cell, maximum: Cell, lease: &mut BTreeMap<usize, u64>) -> bool {
        self.terrain.rectangle(minimum, maximum, lease)
    }
    fn revision(&self) -> Option<u64> {
        self.terrain.revision()
    }
    fn clear_memo(&self) -> Option<&RefCell<ClearMemo>> {
        Some(self.memo)
    }
}
/// The margin of the box of `flat_box`, in cells, beyond the cells that the end disks can
/// touch. It only covers the rounding of the f64 sums (about 1e-14 cells on any map).
const BOX_MARGIN: f64 = 1.0e-6;
/// The largest span, in cells, of the box that `flat_box` accepts. Inside it, the exact
/// check of `clear` stays far below its work budget and its lease limit.
const FLAT_BOX_SPAN: f64 = 32.0;
impl TerrainRead for TerrainState {
    fn grid(&self) -> Grid {
        self.grid
    }
    fn rectangle(&self, minimum: Cell, maximum: Cell, lease: &mut BTreeMap<usize, u64>) -> bool {
        self.rectangle_certificate(minimum, maximum, lease)
    }
    fn revision(&self) -> Option<u64> {
        Some(self.table_revision())
    }
}
pub(super) fn point(point: Vec2) -> Point {
    Point {
        x: f64::from(point.x),
        y: f64::from(point.y),
    }
}
pub(super) fn profile(world: &World, unit: &MovementFrameUnit) -> Option<Traversal> {
    let entry = world
        .get_resource::<crate::UnitTypes>()?
        .get(turts_mod_api::UnitTypeId(unit.unit_type))?;
    let id = ContentId::parse(&entry.content_id).ok()?;
    let catalog = &world
        .get_resource::<crate::bootstrap::InstalledCatalog>()?
        .0;
    let class = catalog
        .units
        .get(&id)?
        .terrain_class
        .as_ref()
        .and_then(|id| catalog.terrain_movement_classes.get(id));
    Some(class.map_or(
        Traversal {
            max_step: 0,
            max_grade: Ratio {
                numerator: 0,
                denominator: 1,
            },
        },
        |class| Traversal {
            max_step: class.max_step,
            max_grade: Ratio {
                numerator: u64::from(class.max_grade.numerator),
                denominator: u64::from(class.max_grade.denominator),
            },
        },
    ))
}
/// Certify the entire segment. A flat chunk rectangle is an exact sufficient certificate;
/// otherwise use the common analytic swept-disk predicate. End support is always checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Certificate {
    Clear,
    Blocked,
    Pending,
}
struct Tracked<'a, T> {
    terrain: &'a T,
    lease: RefCell<&'a mut BTreeMap<usize, u64>>,
}
impl<T: TerrainRead> Surface for Tracked<'_, T> {
    fn elevation(&self, cell: Cell) -> Option<i32> {
        let mut lease = self.lease.borrow_mut();
        if lease.len() > MAX_QUERY_LEASES {
            return None;
        }
        self.terrain.rectangle(cell, cell, &mut lease);
        if lease.len() > MAX_QUERY_LEASES {
            return None;
        }
        self.terrain.elevation(cell)
    }
}
pub(super) fn certify(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
    lease: &mut BTreeMap<usize, u64>,
) -> Certificate {
    certify_with_refusal(terrain, from, to, radius, profile, lease).0
}
/// As `certify`. The flag is true when a `Pending` result is a refusal of the
/// geometry itself (work budget, arithmetic uncertainty, or a partial sweep).
/// Such a refusal is a pure function of the inputs and the permitted terrain.
/// A `Pending` from unknown terrain is not flagged: knowledge can arrive.
/// The last value is the geometry work that the query used.
pub(super) fn certify_with_refusal(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
    lease: &mut BTreeMap<usize, u64>,
) -> (Certificate, bool, usize) {
    let mut budget = Budget::new(GEOMETRY_BUDGET);
    let (result, refusal) =
        certify_budgeted(terrain, from, to, radius, profile, lease, &mut budget);
    // The work is counted in geometry operations, never in time.
    (result, refusal, GEOMETRY_BUDGET - budget.remaining())
}
fn certify_budgeted(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
    lease: &mut BTreeMap<usize, u64>,
    budget: &mut Budget,
) -> (Certificate, bool) {
    if !radius.is_finite() || radius <= 0.0 || !from.is_finite() || !to.is_finite() {
        return (Certificate::Blocked, false);
    }
    let tracked = Tracked {
        terrain,
        lease: RefCell::new(lease),
    };
    let classify = |error| match error {
        Error::Budget | Error::Uncertain => (Certificate::Pending, true),
        Error::Unknown(_) => (Certificate::Pending, false),
        _ => (Certificate::Blocked, false),
    };
    let first = match terrain.grid().disk_support(
        &tracked,
        point(from),
        f64::from(radius),
        profile.max_step,
        budget,
    ) {
        Ok(value) => value,
        Err(error) => return classify(error),
    };
    let last = match terrain.grid().disk_support(
        &tracked,
        point(to),
        f64::from(radius),
        profile.max_step,
        budget,
    ) {
        Ok(value) => value,
        Err(error) => return classify(error),
    };
    let mut minimum = Cell {
        x: u32::MAX,
        y: u32::MAX,
    };
    let mut maximum = Cell { x: 0, y: 0 };
    for cell in first.cells.iter().chain(&last.cells) {
        minimum.x = minimum.x.min(cell.x);
        minimum.y = minimum.y.min(cell.y);
        maximum.x = maximum.x.max(cell.x);
        maximum.y = maximum.y.max(cell.y);
    }
    let area = u64::from(maximum.x - minimum.x + 1) * u64::from(maximum.y - minimum.y + 1);
    if area <= MAX_QUERY_LEASES as u64
        && terrain.rectangle(minimum, maximum, &mut tracked.lease.borrow_mut())
    {
        return (Certificate::Clear, false);
    }
    let result = terrain.grid().sweep(
        &tracked,
        point(from),
        point(to),
        f64::from(radius),
        profile,
        budget,
    );
    match result.result {
        Ok(()) if result.numerator == result.denominator => (Certificate::Clear, false),
        Ok(()) => (Certificate::Pending, true),
        Err(error) => classify(error),
    }
}
pub(super) fn clear(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
    lease: &mut BTreeMap<usize, u64>,
) -> bool {
    certify(terrain, from, to, radius, profile, lease) == Certificate::Clear
}
/// `clear` for a caller that keeps no lease. A step whose box (the cells that both end disks
/// can touch) lies inside the map on one flat rectangle is clear: there the exact check of
/// both end supports passes, and its rectangle certificate is a part of the same flat
/// rectangle. Every other step takes the exact check, so the answer is the same.
pub(super) fn clear_now(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
) -> bool {
    if flat_box(terrain, from, to, radius) {
        return true;
    }
    let key: MemoKey = (
        from.x.to_bits(),
        from.y.to_bits(),
        to.x.to_bits(),
        to.y.to_bits(),
        radius.to_bits(),
        profile.max_step,
        profile.max_grade.numerator,
        profile.max_grade.denominator,
    );
    let memo = terrain.clear_memo();
    if let Some(answer) = memo.and_then(|memo| memo.borrow().answers.get(&key).copied()) {
        return answer;
    }
    let answer = clear(terrain, from, to, radius, profile, &mut BTreeMap::new());
    if let Some(memo) = memo {
        let mut memo = memo.borrow_mut();
        if memo.answers.len() >= MEMO_LIMIT {
            memo.answers.clear();
        }
        memo.answers.insert(key, answer);
    }
    answer
}
fn flat_box(terrain: &impl TerrainRead, from: Vec2, to: Vec2, radius: f32) -> bool {
    let grid = terrain.grid();
    if !(radius.is_finite() && radius > 0.0 && from.is_finite() && to.is_finite())
        || grid.length_scale == 0
        || grid.cell_width == 0
    {
        return false;
    }
    let cell = f64::from(grid.cell_width) / f64::from(grid.length_scale);
    let radius = f64::from(radius);
    let index = |value: f32, side: f64| {
        ((f64::from(value) + side * radius) / cell + side * BOX_MARGIN).floor()
    };
    let (low_x, low_y) = (index(from.x.min(to.x), -1.0), index(from.y.min(to.y), -1.0));
    let (high_x, high_y) = (index(from.x.max(to.x), 1.0), index(from.y.max(to.y), 1.0));
    if low_x < 0.0
        || low_y < 0.0
        || high_x >= f64::from(grid.columns)
        || high_y >= f64::from(grid.rows)
        || high_x - low_x > FLAT_BOX_SPAN
        || high_y - low_y > FLAT_BOX_SPAN
    {
        return false;
    }
    let minimum = Cell {
        x: low_x as u32,
        y: low_y as u32,
    };
    let maximum = Cell {
        x: high_x as u32,
        y: high_y as u32,
    };
    terrain.rectangle(minimum, maximum, &mut BTreeMap::new())
        && terrain
            .elevation(minimum)
            .is_some_and(|level| (grid.floor..=grid.ceiling).contains(&level))
}
pub(super) fn physical_prefix(
    terrain: &impl TerrainRead,
    from: Vec2,
    to: Vec2,
    radius: f32,
    profile: Traversal,
) -> Vec2 {
    let mut low = 0u32;
    let mut high = 1u32 << 20;
    let candidate = |part: u32| {
        let fraction = f64::from(part) / f64::from(1u32 << 20);
        Vec2::new(
            (f64::from(from.x) + (f64::from(to.x) - f64::from(from.x)) * fraction) as f32,
            (f64::from(from.y) + (f64::from(to.y) - f64::from(from.y)) * fraction) as f32,
        )
    };
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if clear_now(terrain, from, candidate(middle), radius, profile) {
            low = middle;
        } else {
            high = middle;
        }
    }
    let point = candidate(low);
    if clear_now(terrain, from, point, radius, profile) {
        point
    } else {
        from
    }
}
