//! API 0.2.37: ramps. A map can mark terrain rectangles as ramps (`ground.ramps`). The client draws such a
//! rectangle as a slope between the cells just outside it, and puts units, markers and decoration on
//! the slope. This is presentation only: the cells keep their elevation, and the simulation does not
//! read the ramps. Shipped RTS games do the same: the pathing grid has steps, the mesh and the units
//! have a smooth slope (StarCraft II ramps, Age of Empires II hill sides).
use super::store::SurfaceView;
use bevy::math::{Quat, Vec2, Vec3};
use turts_mod_api::{TerrainCell, TerrainRect};
use turts_rules::terrain::geometry::{Budget, Cell, Error, Face, Point3, Ray, RayHit};

/// The direction of the slope of a ramp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// One row (or column) of a ramp: the slope between the two cells outside the rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slope {
    pub axis: Axis,
    /// The world coordinate (X or Z, by `axis`) where the slope starts and where it ends.
    pub start: f32,
    pub end: f32,
    /// The surface height at `start` and at `end`.
    pub from: f32,
    pub to: f32,
}
impl Slope {
    /// The coordinate of the plan point (`x`, `z`) along the axis of the slope.
    pub fn along(&self, x: f32, z: f32) -> f32 {
        match self.axis {
            Axis::X => x,
            Axis::Y => z,
        }
    }
    /// The surface height at the coordinate `along` the axis.
    pub fn height(&self, along: f32) -> f32 {
        let t = ((along - self.start) / (self.end - self.start)).clamp(0., 1.);
        self.from + (self.to - self.from) * t
    }
    /// The rise over the run of the slope, as the gradient (d height / d x, d height / d z) of the plan.
    pub fn gradient(&self) -> Vec2 {
        let grade = (self.to - self.from) / (self.end - self.start);
        match self.axis {
            Axis::X => Vec2::new(grade, 0.),
            Axis::Y => Vec2::new(0., grade),
        }
    }
}

/// The time in which a body that is drawn on a ramp settles into the tilt of the slope (95 percent of the
/// way). A body that crosses the edge of a ramp turns over about this time and does not snap.
pub const TILT_SETTLE_SECS: f32 = 0.15;

/// The gradient that a drawn body shows after `dt` seconds, when it showed `current` and the slope under it asks
/// for `target`: an exponential approach, so that it settles (95 percent) in [`TILT_SETTLE_SECS`] at any frame
/// rate. A `dt` that is not a finite number above 0 changes nothing.
pub fn settle_gradient(current: Vec2, target: Vec2, dt: f32) -> Vec2 {
    if !(dt.is_finite() && dt > 0.) {
        return current;
    }
    // exp(-3) is 5 percent: three time constants make the settle time.
    let rate = 3. / TILT_SETTLE_SECS;
    let next = current + (target - current) * (1. - (-rate * dt).exp());
    if (target - next).length() < 1e-4 {
        target
    } else {
        next
    }
}

/// The normal of the plane with the gradient `g` (d height / d x, d height / d z), in scene axes.
pub fn gradient_normal(g: Vec2) -> Vec3 {
    Vec3::new(-g.x, 1., -g.y).normalize()
}

/// The turn (pitch and roll, no yaw of its own) that lays a body that stands on the plane with the gradient
/// `g`: it turns up (0, 1, 0) to the normal of the plane. It is the identity for a gradient of zero.
pub fn gradient_tilt(g: Vec2) -> Quat {
    if g == Vec2::ZERO {
        Quat::IDENTITY
    } else {
        Quat::from_rotation_arc(Vec3::Y, gradient_normal(g))
    }
}

fn contains(rect: TerrainRect, cell: TerrainCell) -> bool {
    cell.x >= rect.min.x && cell.x < rect.max.x && cell.y >= rect.min.y && cell.y < rect.max.y
}

impl SurfaceView {
    /// The ramp rectangle that holds `cell`.
    pub fn ramp_of(&self, cell: TerrainCell) -> Option<TerrainRect> {
        self.layout
            .ramps
            .iter()
            .copied()
            .find(|rect| contains(*rect, cell))
    }

    /// The axis of a ramp: the one whose two outer sides differ more in elevation (X on a tie). `None`
    /// when a side is outside the grid or has an unknown cell, or when neither axis has a difference.
    fn ramp_axis(&self, rect: TerrainRect) -> Option<Axis> {
        let layout = &self.layout;
        let sum =
            |mut cells: std::ops::Range<u32>, at: &dyn Fn(u32) -> TerrainCell| -> Option<i64> {
                cells.try_fold(0i64, |sum, i| Some(sum + i64::from(self.elevation(at(i))?)))
            };
        let (columns, rows) = (layout.grid.columns, layout.grid.rows);
        let along_x = (rect.min.x > 0 && rect.max.x < columns)
            .then(|| {
                let rows = rect.min.y..rect.max.y;
                let west = sum(rows.clone(), &|y| TerrainCell {
                    x: rect.min.x - 1,
                    y,
                })?;
                let east = sum(rows, &|y| TerrainCell { x: rect.max.x, y })?;
                Some((west - east).abs())
            })
            .flatten();
        let along_y = (rect.min.y > 0 && rect.max.y < rows)
            .then(|| {
                let columns = rect.min.x..rect.max.x;
                let north = sum(columns.clone(), &|x| TerrainCell {
                    x,
                    y: rect.min.y - 1,
                })?;
                let south = sum(columns, &|x| TerrainCell { x, y: rect.max.y })?;
                Some((north - south).abs())
            })
            .flatten();
        match (along_x, along_y) {
            (Some(x), Some(y)) if y > x => Some(Axis::Y),
            (Some(x), _) if x > 0 => Some(Axis::X),
            (None, Some(y)) | (Some(0), Some(y)) if y > 0 => Some(Axis::Y),
            _ => None,
        }
    }

    /// The slope of the ramp row that holds `cell`, or `None` when the cell is on no ramp, or when its
    /// row no longer fits the slope (an edit changed a cell of the row, so that it lies outside the two
    /// elevations or breaks the climb): that row is drawn as steps again.
    pub fn slope(&self, cell: TerrainCell) -> Option<Slope> {
        let rect = self.ramp_of(cell)?;
        let axis = self.ramp_axis(rect)?;
        let width = self.layout.cell_width();
        let height = |elevation: i32| self.layout.elevation_height(elevation);
        // The cells of this row, in the order of the climb, and the two cells outside.
        let (before, after, row): (TerrainCell, TerrainCell, Vec<TerrainCell>) = match axis {
            Axis::X => (
                TerrainCell {
                    x: rect.min.x - 1,
                    y: cell.y,
                },
                TerrainCell {
                    x: rect.max.x,
                    y: cell.y,
                },
                (rect.min.x..rect.max.x)
                    .map(|x| TerrainCell { x, y: cell.y })
                    .collect(),
            ),
            Axis::Y => (
                TerrainCell {
                    x: cell.x,
                    y: rect.min.y - 1,
                },
                TerrainCell {
                    x: cell.x,
                    y: rect.max.y,
                },
                (rect.min.y..rect.max.y)
                    .map(|y| TerrainCell { x: cell.x, y })
                    .collect(),
            ),
        };
        let (a, b) = (self.elevation(before)?, self.elevation(after)?);
        if a == b {
            return None;
        }
        let (low, high) = (a.min(b), a.max(b));
        let mut last = a;
        for cell in row {
            let e = self.elevation(cell)?;
            let climbs = if b > a { e >= last } else { e <= last };
            if e < low || e > high || !climbs {
                return None;
            }
            last = e;
        }
        let (start, end) = match axis {
            Axis::X => (rect.min.x as f32 * width, rect.max.x as f32 * width),
            Axis::Y => (rect.min.y as f32 * width, rect.max.y as f32 * width),
        };
        Some(Slope {
            axis,
            start,
            end,
            from: height(a),
            to: height(b),
        })
    }

    /// The surface height of a cell at the world point (`x`, `z`) of the plan: the slope on a ramp row,
    /// the height of the cell elsewhere. `None` when the point is outside the grid or the cell is unknown.
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let width = self.layout.cell_width();
        if !(x >= 0. && z >= 0.) {
            return None;
        }
        let cell = TerrainCell {
            x: (x / width) as u32,
            y: (z / width) as u32,
        };
        let elevation = self.elevation(cell)?;
        match self.slope(cell) {
            Some(slope) => Some(slope.height(slope.along(x, z))),
            None => Some(self.layout.elevation_height(elevation)),
        }
    }

    /// The gradient (d height / d x, d height / d z) of the ramp row that holds the plan point (`x`, `z`); zero
    /// where the point is on no ramp or the row is drawn as steps. Presentation only.
    pub fn ramp_gradient_at(&self, x: f32, z: f32) -> Vec2 {
        if self.layout.ramps.is_empty() || !(x >= 0. && z >= 0.) {
            return Vec2::ZERO;
        }
        let width = self.layout.cell_width();
        let cell = TerrainCell {
            x: (x / width) as u32,
            y: (z / width) as u32,
        };
        if self.ramp_of(cell).is_none() {
            return Vec2::ZERO;
        }
        self.slope(cell)
            .map_or(Vec2::ZERO, |slope| slope.gradient())
    }

    /// The gradient under a body of footprint radius `radius` at (`x`, `z`): the mean of the ramp gradient at its
    /// centre and at four points on its footprint. A body that stands half on a ramp shows about half of the
    /// tilt, so the tilt grows over the width of the body as it comes onto the ramp.
    pub fn footprint_gradient(&self, x: f32, z: f32, radius: f32) -> Vec2 {
        if self.layout.ramps.is_empty() {
            return Vec2::ZERO;
        }
        let r = if radius.is_finite() {
            radius.max(0.)
        } else {
            0.
        };
        let sum = [(0., 0.), (r, 0.), (-r, 0.), (0., r), (0., -r)]
            .into_iter()
            .map(|(dx, dz)| self.ramp_gradient_at(x + dx, z + dz))
            .fold(Vec2::ZERO, |sum, g| sum + g);
        sum / 5.
    }

    /// The four corner heights of a cell, in the order of the mesh: (x0, z0), (x0, z1), (x1, z1),
    /// (x1, z0). The four are equal on a flat cell.
    pub fn corner_heights(&self, cell: TerrainCell) -> Option<[f32; 4]> {
        let width = self.layout.cell_width();
        let flat = self.layout.elevation_height(self.elevation(cell)?);
        let Some(slope) = self.slope(cell) else {
            return Some([flat; 4]);
        };
        let (x0, x1) = (cell.x as f32 * width, (cell.x + 1) as f32 * width);
        let (z0, z1) = (cell.y as f32 * width, (cell.y + 1) as f32 * width);
        Some(match slope.axis {
            Axis::X => {
                let (a, b) = (slope.height(x0), slope.height(x1));
                [a, a, b, b]
            }
            Axis::Y => {
                let (a, b) = (slope.height(z0), slope.height(z1));
                [a, b, b, a]
            }
        })
    }
}

/// The ray parameters (enter, leave) in which the ray is over the plan rectangle of `rect` (cell units of `width`
/// metres) and between the heights `heights` (the floor and the ceiling of the grid, so that a ray that goes straight
/// down has an end). `None` when it never is, or when the ray looks behind its origin only.
fn plan_interval(
    ray: &Ray,
    rect: TerrainRect,
    width: f64,
    heights: (f64, f64),
) -> Option<(f64, f64)> {
    let (mut enter, mut leave) = (0.0_f64, f64::INFINITY);
    for (origin, direction, low, high) in [
        (ray.origin.z, ray.direction.z, heights.0, heights.1),
        (
            ray.origin.x,
            ray.direction.x,
            f64::from(rect.min.x) * width,
            f64::from(rect.max.x) * width,
        ),
        (
            ray.origin.y,
            ray.direction.y,
            f64::from(rect.min.y) * width,
            f64::from(rect.max.y) * width,
        ),
    ] {
        if direction.abs() < 1e-12 {
            if origin < low || origin > high {
                return None;
            }
            continue;
        }
        let (a, b) = ((low - origin) / direction, (high - origin) / direction);
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    (enter < leave).then_some((enter, leave))
}

/// The point where the ray first goes below the drawn surface inside `range` (the plan rectangle of a
/// ramp), found by marching along the ray and then by halving the last step. `None` when the ray stays above
/// the surface in the range.
fn cross_ramp(view: &SurfaceView, ray: &Ray, range: (f64, f64)) -> Option<f64> {
    let height = |t: f64| -> Option<f64> {
        let x = ray.origin.x + ray.direction.x * t;
        let y = ray.origin.y + ray.direction.y * t;
        let z = ray.origin.z + ray.direction.z * t;
        let surface = f64::from(view.height_at(x as f32, y as f32)?);
        Some(z - surface)
    };
    // A step of an eighth of a cell, along the plan, so that a thin slope cannot be jumped over.
    let plan = ray.direction.x.hypot(ray.direction.y);
    let step = if plan > 1e-12 {
        (f64::from(view.layout.cell_width()) / 8.) / plan
    } else {
        (range.1 - range.0).max(1e-3)
    };
    let (mut previous, mut at) = (range.0, range.0);
    if height(range.0)? <= 0. {
        return Some(range.0);
    }
    while at < range.1 {
        at = (at + step).min(range.1);
        let now = height(at)?;
        if now <= 0. {
            let (mut low, mut high) = (previous, at);
            for _ in 0..24 {
                let middle = (low + high) / 2.;
                if height(middle).is_some_and(|d| d > 0.) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            return Some(high);
        }
        previous = at;
    }
    None
}

/// API 0.2.38: the first hit of a ray on the surface that the client draws. The exact ray test of the rules
/// crate (`Grid::ray_hit`) sees every cell as a flat top, so over a ramp it hits the step of the cell and not
/// the slope, and a click on a ramp can be off by less than one step of height. Over the plan rectangle of
/// each ramp this test follows the slope (`SurfaceView::height_at`); everywhere else the flat test decides, so
/// a map with no ramp gets the answer of the rules crate unchanged. A hit on the slope has the cell, the
/// elevation of the cell (the rule value), the face `Top` and the height of the slope.
pub(crate) fn ray_hit_drawn(
    view: &SurfaceView,
    ray: Ray,
    budget: &mut Budget,
) -> Result<Option<RayHit>, Error> {
    let mut flat = view.layout.grid.ray_hit(view, ray, budget)?;
    if view.layout.ramps.is_empty() {
        return Ok(flat);
    }
    let width = f64::from(view.layout.cell_width());
    let grid = &view.layout.grid;
    let heights = (
        f64::from(view.layout.elevation_height(grid.floor)),
        f64::from(view.layout.elevation_height(grid.ceiling)),
    );
    let ranges: Vec<(f64, f64)> = view
        .layout
        .ramps
        .iter()
        .filter_map(|rect| plan_interval(&ray, *rect, width, heights))
        .collect();
    let mut offset = 0.0_f64;
    for _ in 0..=ranges.len() {
        let limit = flat.map_or(f64::INFINITY, |hit| hit.parameter);
        // The nearest crossing of a ramp that the ray reaches before the flat hit (or that holds the flat hit).
        let mut best: Option<f64> = None;
        let mut holding: Option<(f64, f64)> = None;
        for range in ranges
            .iter()
            .copied()
            .filter(|r| r.1 > offset && r.0 <= limit)
        {
            let range = (range.0.max(offset), range.1);
            match cross_ramp(view, &ray, range) {
                Some(t) => best = Some(best.map_or(t, |b: f64| b.min(t))),
                None if range.0 <= limit && limit <= range.1 => holding = Some(range),
                None => {}
            }
        }
        if let Some(t) = best {
            let x = ray.origin.x + ray.direction.x * t;
            let y = ray.origin.y + ray.direction.y * t;
            let width_m = width;
            let cell = Cell {
                x: (x / width_m).max(0.) as u32,
                y: (y / width_m).max(0.) as u32,
            };
            let elevation = view
                .elevation(TerrainCell {
                    x: cell.x,
                    y: cell.y,
                })
                .or(flat.map(|hit| hit.elevation));
            let top = view.height_at(x as f32, y as f32).map(f64::from);
            if let (Some(elevation), Some(top)) = (elevation, top) {
                return Ok(Some(RayHit {
                    cell,
                    face: Face::Top,
                    parameter: t,
                    position: Point3 {
                        x,
                        y,
                        z: ray.origin.z + ray.direction.z * t,
                    },
                    elevation,
                    top_height: top,
                }));
            }
        }
        // The flat hit is inside a ramp that the ray crosses above the slope: it is the box of a step that
        // is not drawn. Look again from the end of that ramp.
        let Some((_, leave)) = holding else {
            return Ok(flat);
        };
        offset = leave + 1e-6;
        let next = Ray {
            origin: Point3 {
                x: ray.origin.x + ray.direction.x * offset,
                y: ray.origin.y + ray.direction.y * offset,
                z: ray.origin.z + ray.direction.z * offset,
            },
            direction: ray.direction,
        };
        flat = match view.layout.grid.ray_hit(view, next, budget) {
            Ok(hit) => hit.map(|hit| RayHit {
                parameter: hit.parameter + offset,
                ..hit
            }),
            Err(_) => return Ok(flat),
        };
    }
    Ok(flat)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::store::{
        Layout, PermittedTerrain,
        tests::{Public, basis, row},
    };
    use turts_mod_api::{
        ContentId, TerrainCell, TerrainDef, TerrainGenerationDef, TerrainHeightRect, TerrainRect,
    };
    use turts_net_protocol::{TerrainDelta, TerrainSnapshot};

    fn rect(x0: u32, y0: u32, x1: u32, y1: u32) -> TerrainRect {
        TerrainRect {
            min: TerrainCell { x: x0, y: y0 },
            max: TerrainCell { x: x1, y: y1 },
        }
    }

    /// 8 by 6 cells of 2 m with steps of 1 m: a plateau of 2 steps on the columns 0 to 2, a landing of one
    /// step on the columns 3 and 4 of the rows 1 to 3, and the low ground elsewhere. With `ramp` the landing
    /// is marked as a ramp.
    pub(crate) fn relief(ramp: bool) -> PermittedTerrain {
        relief_with(ramp, vec![])
    }

    pub(crate) fn relief_with(
        ramp: bool,
        anchors: Vec<turts_net_protocol::TerrainGroundAnchor>,
    ) -> PermittedTerrain {
        let layout = Layout::new(
            ContentId::parse("test:map").unwrap(),
            &TerrainDef {
                length_scale: 1000,
                cell_width: 2000,
                elevation_step: 1000,
                columns: 8,
                rows: 6,
                chunk_width: 4,
                initial_elevation: 0,
                initial_heights: vec![
                    TerrainHeightRect {
                        cells: rect(0, 0, 3, 6),
                        elevation: 2,
                    },
                    TerrainHeightRect {
                        cells: rect(3, 1, 5, 4),
                        elevation: 1,
                    },
                ],
                floor: -4,
                ceiling: 6,
                generation: TerrainGenerationDef::Version1 { bands: vec![] },
            },
        )
        .unwrap();
        let layout = if ramp {
            layout.with_ramps([rect(3, 1, 5, 4)])
        } else {
            layout
        };
        PermittedTerrain::stage_snapshot(
            std::sync::Arc::new(layout),
            &basis(1),
            &["test:soil".into()],
            &TerrainSnapshot {
                materials: vec!["test:soil".into()],
                anchors,
                ..Default::default()
            },
            &Public,
            None,
        )
        .unwrap()
    }

    /// Red when the slope is not applied (the height stays 1 m on the whole landing), when it climbs the
    /// wrong way, or when a point beside the ramp rows takes the slope.
    #[test]
    fn a_ramp_is_a_slope_between_the_cells_outside_it() {
        let terrain = relief(true);
        let at = |x: f32, z: f32| terrain.geometry.height_at(x, z).unwrap();
        // The landing is the columns 3 and 4: x from 6 m to 10 m. The plateau (2 m) is west of it, the low
        // ground (0 m) is east of it.
        assert_eq!(at(2.0, 5.0), 2.0);
        assert_eq!(at(6.0, 5.0), 2.0);
        assert_eq!(at(8.0, 5.0), 1.0);
        assert!((at(7.0, 5.0) - 1.5).abs() < 1e-6);
        assert!((at(9.5, 5.0) - 0.25).abs() < 1e-6);
        assert_eq!(at(12.0, 5.0), 0.0);
        // Row 0 is not in the ramp: the low ground is flat there.
        assert_eq!(at(8.0, 1.0), 0.0);
        // The same terrain with no ramp is the step of the cell.
        let steps = relief(false);
        assert_eq!(steps.geometry.height_at(7.0, 5.0), Some(1.0));
    }

    /// Red when an edit that breaks the climb of a row (a cell higher than the plateau) still draws the slope.
    #[test]
    fn an_edited_row_goes_back_to_steps() {
        let mut terrain = relief(true);
        let patch = terrain
            .stage_delta(
                &basis(2),
                &TerrainDelta {
                    surfaces: vec![row(4, 2, 4, 2)],
                    ..Default::default()
                },
                &Public,
            )
            .unwrap();
        terrain.commit(patch);
        // Row 2 has a cell of 4 steps, above both sides: that row is steps (the cell of the landing is 1 m).
        assert_eq!(terrain.geometry.height_at(7.0, 5.0), Some(1.0));
        assert_eq!(terrain.geometry.height_at(9.0, 5.0), Some(4.0));
        // Row 1 (z from 2 m to 4 m) still has its slope.
        assert!((terrain.geometry.height_at(7.0, 3.0).unwrap() - 1.5).abs() < 1e-6);
    }

    /// A body on a ramp stands on the slope, also when its record of contact still holds the step that
    /// it has just left (the record is made at the tick of the server, the body is drawn between two ticks),
    /// and far from a ramp it keeps the step of its record. Red when the body jumps a step at the edge of the
    /// ramp (the test has the record of the plateau while the body is already on the ramp), or when the body
    /// of a cell that the player does not see now leaves its record.
    #[test]
    fn a_body_near_a_ramp_follows_the_slope_and_far_from_it_the_record() {
        use crate::terrain::render::live_height_at;
        use turts_net_protocol::{TerrainGroundAnchor, UnitId};
        let anchor = |unit: u32, elevation: i32| TerrainGroundAnchor {
            unit: UnitId(unit),
            elevation,
            observed_tick: 1,
            current: true,
        };
        // Unit 1 has the record of the plateau (2), unit 2 of the landing (1), unit 3 of the low ground (0).
        let terrain = relief_with(true, vec![anchor(1, 2), anchor(2, 1), anchor(3, 0)]);
        let at = |unit, x, z| live_height_at(Some(&terrain), unit, x, z).unwrap();
        // On the plateau side of the ramp, at x = 7 m the slope is 1.5 m: no jump from the record of 2 m.
        assert!((at(1, 7.0, 5.0) - 1.5).abs() < 1e-6);
        // The body has left the ramp (x = 10.5 m, the cell just east of it) and the record still says 1 m.
        assert!((at(2, 10.5, 5.0) - 0.0).abs() < 1e-6);
        // Far from the ramp the record decides: the plateau, and the low ground.
        assert_eq!(at(1, 1.0, 11.0), 2.0);
        assert_eq!(at(3, 14.0, 5.0), 0.0);
        // A body with no record does not touch the ground at all.
        assert_eq!(live_height_at(Some(&terrain), 9, 7.0, 5.0), None);
        // With no ramp in the layout the record is the height, as before.
        let plain = relief_with(false, vec![anchor(1, 2)]);
        assert_eq!(live_height_at(Some(&plain), 1, 7.0, 5.0), Some(2.0));
    }

    /// Red when the gradient of a ramp row is not the rise over the run (the plateau side is 2 m at x = 6 m, the low
    /// side is 0 m at x = 10 m: -0.5), when a point that is on no ramp shows a gradient, or when a body at the
    /// edge of the ramp shows the full tilt at once (it must show a part of it).
    #[test]
    fn the_gradient_under_a_body_follows_the_ramp_row_and_grows_over_its_width() {
        use bevy::math::Vec2;
        let terrain = relief(true);
        let view = &terrain.geometry;
        assert_eq!(view.ramp_gradient_at(8.0, 5.0), Vec2::new(-0.5, 0.));
        assert_eq!(view.ramp_gradient_at(2.0, 5.0), Vec2::ZERO);
        assert_eq!(view.ramp_gradient_at(12.0, 5.0), Vec2::ZERO);
        // Row 0 (z from 0 to 2 m) is not in the ramp.
        assert_eq!(view.ramp_gradient_at(8.0, 1.0), Vec2::ZERO);
        // A body of 0.5 m in the middle of the ramp shows the whole slope.
        assert_eq!(view.footprint_gradient(8.0, 5.0, 0.5), Vec2::new(-0.5, 0.));
        // A body on the plateau edge (x = 6 m): all the points but the west one are on the ramp (4 of 5).
        let edge = view.footprint_gradient(6.0, 5.0, 0.5);
        assert!((edge.x + 0.4).abs() < 1e-6, "{edge:?}");
        // The same body one metre further to the west is wholly on the plateau: no tilt.
        assert_eq!(view.footprint_gradient(5.0, 5.0, 0.5), Vec2::ZERO);
        // With no ramp there is no gradient.
        assert_eq!(
            relief(false).geometry.footprint_gradient(8.0, 5.0, 0.5),
            Vec2::ZERO
        );
    }

    fn rules_ray(origin: [f64; 3], direction: [f64; 3]) -> super::Ray {
        super::Ray {
            origin: super::Point3 {
                x: origin[0],
                y: origin[1],
                z: origin[2],
            },
            direction: super::Point3 {
                x: direction[0],
                y: direction[1],
                z: direction[2],
            },
        }
    }

    /// The cursor ray and the pick see the slope that is drawn. Red when the hit stays on the flat step of the cell
    /// (a ray down on the ramp at x = 7 m hits the step at 1.0 m, the slope is at 1.5 m; at x = 9.5 m the step is
    /// 1.0 m and the slope 0.25 m), when a slanted ray misses the slope, when a ray that goes over the slope but
    /// through the box of the step is stopped by the box, or when a map with no ramp does not get the answer of
    /// the rules crate.
    #[test]
    fn a_ray_hits_the_slope_that_is_drawn_and_the_flat_rule_where_there_is_no_ramp() {
        use super::{Budget, ray_hit_drawn};
        let terrain = relief(true);
        let view = &terrain.geometry;
        let hit = |ray| {
            ray_hit_drawn(view, ray, &mut Budget::new(1 << 22))
                .unwrap()
                .unwrap()
        };
        let flat = |ray| {
            view.layout
                .grid
                .ray_hit(view.as_ref(), ray, &mut Budget::new(1 << 22))
                .unwrap()
                .unwrap()
        };
        // Straight down onto the ramp.
        let down = rules_ray([7.0, 5.0, 10.0], [0., 0., -1.]);
        assert_eq!(flat(down).position.z, 1.0, "the rules crate sees the step");
        let on_slope = hit(down);
        assert!((on_slope.position.z - 1.5).abs() < 1e-3, "{on_slope:?}");
        assert!((on_slope.parameter - 8.5).abs() < 1e-3, "{on_slope:?}");
        assert_eq!(on_slope.cell, super::Cell { x: 3, y: 2 });
        assert_eq!(on_slope.elevation, 1, "the rule elevation of the cell");
        // A slanted ray (like the camera ray) onto the low end of the slope.
        let slanted = hit(rules_ray([4.5, 5.0, 5.25], [1., 0., -1.]));
        assert!((slanted.position.x - 9.5).abs() < 1e-3, "{slanted:?}");
        assert!((slanted.position.z - 0.25).abs() < 1e-3, "{slanted:?}");
        // Over the slope and through the box of the step of the cell (1 m): the step is not drawn.
        let grazing = hit(rules_ray([8.0, 5.0, 1.15], [1., 0., -0.15]));
        assert!(grazing.position.z.abs() < 1e-3, "{grazing:?}");
        assert!(
            (grazing.position.x - (8.0 + 1.15 / 0.15)).abs() < 1e-2,
            "{grazing:?}"
        );
        // A ray beside the ramp (row 0 is not a ramp) is the answer of the rules crate.
        let beside = rules_ray([7.0, 1.0, 10.0], [0., 0., -1.]);
        assert_eq!(hit(beside), flat(beside));
        // With no ramp in the layout every ray gets the answer of the rules crate.
        let steps = relief(false);
        let sv = &steps.geometry;
        for ray in [down, rules_ray([4.5, 5.0, 5.25], [1., 0., -1.])] {
            assert_eq!(
                ray_hit_drawn(sv, ray, &mut Budget::new(1 << 22)).unwrap(),
                sv.layout
                    .grid
                    .ray_hit(sv.as_ref(), ray, &mut Budget::new(1 << 22))
                    .unwrap()
            );
        }
    }

    /// Red when a body is turned the wrong way (the front must dip on the way down: the normal of the plane that
    /// falls to the east leans to the east), when a flat gradient turns the body, or when the settle takes
    /// more than the time that the guide names.
    #[test]
    fn the_tilt_lays_the_body_on_the_plane_and_settles_in_the_settle_time() {
        use super::{TILT_SETTLE_SECS, gradient_normal, gradient_tilt, settle_gradient};
        use bevy::math::{Quat, Vec2, Vec3};
        // A plane that falls to the east (+x) by 0.5 per metre: the normal leans to +x.
        let n = gradient_normal(Vec2::new(-0.5, 0.));
        assert!(n.x > 0.4 && n.y > 0.8 && n.z == 0., "{n:?}");
        // The turn maps up to that normal, and a zero gradient keeps the body upright.
        let up = gradient_tilt(Vec2::new(-0.5, 0.)) * Vec3::Y;
        assert!((up - n).length() < 1e-5, "{up:?}");
        assert_eq!(gradient_tilt(Vec2::ZERO), Quat::IDENTITY);
        // The settle: 95 percent after the settle time (60 frames per second and 20 frames per second).
        for fps in [60., 20.] {
            let mut g = Vec2::ZERO;
            let frames = (TILT_SETTLE_SECS * fps).ceil() as usize;
            for _ in 0..frames {
                g = settle_gradient(g, Vec2::new(-0.5, 0.), 1. / fps);
            }
            assert!(g.x < -0.5 * 0.94, "{fps} fps: {g:?}");
            assert!(g.x > -0.5, "{fps} fps: it does not pass the target: {g:?}");
        }
        // One frame never reaches the target: no snap (60 frames per second).
        let one = settle_gradient(Vec2::ZERO, Vec2::new(-0.5, 0.), 1. / 60.);
        assert!(one.x > -0.25 && one.x < -0.05, "{one:?}");
        // A bad step changes nothing.
        assert_eq!(settle_gradient(Vec2::X, Vec2::ZERO, f32::NAN), Vec2::X);
        assert_eq!(settle_gradient(Vec2::X, Vec2::ZERO, 0.), Vec2::X);
    }

    /// The four corner heights of a ramp cell follow the slope; a flat cell has four equal corners.
    #[test]
    fn the_corners_of_a_ramp_cell_follow_the_slope() {
        let terrain = relief(true);
        let corners = |x, y| {
            terrain
                .geometry
                .corner_heights(TerrainCell { x, y })
                .unwrap()
        };
        // Cell (4, 2): x from 8 m (height 1) to 10 m (height 0), at both z.
        assert_eq!(corners(4, 2), [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(corners(3, 2), [2.0, 2.0, 1.0, 1.0]);
        assert_eq!(corners(0, 0), [2.0; 4]);
        assert_eq!(corners(6, 0), [0.0; 4]);
    }
}
