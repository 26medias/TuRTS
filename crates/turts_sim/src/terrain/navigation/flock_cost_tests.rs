//! Tests of the cost repairs of the flock (lane terrain 2): the class grid that fields share,
//! the goal that a field keeps, and the packed frontier.
use super::*;

/// A small deterministic generator, so the tests need no outside crate.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
}

fn grid_of(columns: u32, rows: u32, cell_width: u32) -> Grid {
    Grid {
        columns,
        rows,
        length_scale: 1000,
        cell_width,
        elevation_step: 250,
        floor: -8,
        ceiling: 8,
    }
}
fn profile(max_step: u32) -> Traversal {
    Traversal {
        max_step,
        max_grade: Ratio {
            numerator: 1,
            denominator: 2,
        },
    }
}
/// Blocks of 3 x 3 cells with a random height of 0 to 3, and a few cells not known.
fn heights(seed: u64, grid: Grid) -> Vec<Option<i32>> {
    let mut random = Lcg(seed);
    let blocks: Vec<i32> = (0..64).map(|_| (random.next() % 4) as i32).collect();
    (0..grid.rows)
        .flat_map(|y| (0..grid.columns).map(move |x| (x, y)))
        .map(|(x, y)| {
            if random.next().is_multiple_of(40) {
                None
            } else {
                Some(blocks[((y / 3) * 8 + x / 3) as usize % 64])
            }
        })
        .collect()
}

/// The scan as it was before the class grid: each node looks at every cell of the passage
/// window, and an edge is tested when it is asked for.
struct Reference {
    passable: Vec<bool>,
    tight: Vec<bool>,
    passage: Vec<bool>,
    edges: Vec<u8>,
}
fn reference(
    heights: &[Option<i32>],
    grid: Grid,
    radius: f32,
    widest: f32,
    profile: Traversal,
) -> Reference {
    let (cell_columns, cell_rows) = (grid.columns, grid.rows);
    let (columns, rows) = (2 * cell_columns + 1, 2 * cell_rows + 1);
    let cell = grid.cell_width as f32 / grid.length_scale as f32 / 2.0;
    let height = |x: i64, y: i64| -> Option<i32> {
        (x >= 0 && y >= 0 && x < i64::from(cell_columns) && y < i64::from(cell_rows))
            .then(|| heights[(y * i64::from(cell_columns) + x) as usize])
            .flatten()
    };
    let nodes = (columns * rows) as usize;
    let index = |x: u32, y: u32| (y * columns + x) as usize;
    let mut levels: Vec<Option<i32>> = vec![None; nodes];
    for y in 0..rows {
        for x in 0..columns {
            let mut level: Option<i32> = None;
            let mut whole = true;
            for cy in touched(y) {
                for cx in touched(x) {
                    match (height(cx, cy), level) {
                        (None, _) => whole = false,
                        (Some(height), None) => level = Some(height),
                        (Some(height), Some(low)) => {
                            whole &= height.abs_diff(low) <= profile.max_step;
                            level = Some(low.min(height));
                        }
                    }
                }
            }
            levels[index(x, y)] = level.filter(|_| whole);
        }
    }
    let steps = |from: usize, to: usize| match (levels[from], levels[to]) {
        (Some(a), Some(b)) => a.abs_diff(b) <= profile.max_step,
        _ => false,
    };
    let terrain_cell = 2.0 * cell;
    let reach = (4.0 * widest / terrain_cell).ceil() as i64 + 1;
    let (mut passable, mut tight, mut passage) =
        (vec![false; nodes], vec![false; nodes], vec![false; nodes]);
    for y in 0..rows {
        for x in 0..columns {
            let node = index(x, y);
            let here = Vec2::new(x as f32 * cell, y as f32 * cell);
            let mut clearance = f32::MAX;
            if let Some(level) = levels[node] {
                let (cx, cy) = (touched(x)[1], touched(y)[1]);
                for ny in cy - reach..=cy + reach {
                    for nx in cx - reach..=cx + reach {
                        if height(nx, ny)
                            .is_some_and(|height| height.abs_diff(level) <= profile.max_step)
                        {
                            continue;
                        }
                        let low = Vec2::new(nx as f32 * terrain_cell, ny as f32 * terrain_cell);
                        let nearest = here.clamp(low, low + Vec2::splat(terrain_cell));
                        clearance = clearance.min(here.distance(nearest));
                    }
                }
            } else {
                clearance = 0.0;
            }
            passable[node] = clearance >= radius;
            tight[node] = clearance < radius + 2.0 * CLEARANCE;
            let run = |dx: i64, dy: i64| -> i64 {
                let mut free = 0;
                for step in 1..=2 * reach {
                    let (nx, ny) = (i64::from(x) + dx * step, i64::from(y) + dy * step);
                    let inside =
                        nx >= 0 && ny >= 0 && nx < i64::from(columns) && ny < i64::from(rows);
                    if !inside || !steps(node, index(nx as u32, ny as u32)) {
                        break;
                    }
                    free += 1;
                }
                free
            };
            let width = (run(1, 0) + run(-1, 0)).min(run(0, 1) + run(0, -1));
            passage[node] = (width as f32) * cell < 4.0 * widest;
        }
    }
    let edge = |from: usize, to: usize, x: u32, y: u32, dx: i64, dy: i64| -> bool {
        if !passable[from] || !passable[to] || !steps(from, to) {
            return false;
        }
        if dx != 0 && dy != 0 {
            let side_a = index((i64::from(x) + dx) as u32, y);
            let side_b = index(x, (i64::from(y) + dy) as u32);
            return passable[side_a] && passable[side_b];
        }
        true
    };
    let mut edges = vec![0u8; nodes];
    for y in 0..rows {
        for x in 0..columns {
            for (bit, &(dx, dy)) in NEIGHBOUR_CELLS.iter().enumerate() {
                let (nx, ny) = (i64::from(x) + dx, i64::from(y) + dy);
                if nx < 0 || ny < 0 || nx >= i64::from(columns) || ny >= i64::from(rows) {
                    continue;
                }
                if edge(index(x, y), index(nx as u32, ny as u32), x, y, dx, dy) {
                    edges[index(x, y)] |= 1 << bit;
                }
            }
        }
    }
    Reference {
        passable,
        tight,
        passage,
        edges,
    }
}

/// The class grid reads only the cells that can change a test, and it keeps the edges in
/// one byte for each node. It must give what the full scan gave. Red when the window of the
/// clearance is too small (a cliff just beyond it changes a node), or when an edge bit is wrong.
#[test]
fn the_class_grid_equals_the_full_scan_on_random_relief() {
    let mut compared = 0;
    for cell_width in [2000, 1000] {
        let grid = grid_of(24, 16, cell_width);
        for seed in 0..6 {
            let heights = heights(seed, grid);
            for (radius, widest) in [(0.4, 2.3), (0.95, 2.3), (1.2, 2.3), (2.0, 2.3), (2.3, 2.3)] {
                for step in [0, 1] {
                    let built = ClassGrid::scan(
                        BTreeMap::new(),
                        &heights,
                        grid,
                        radius,
                        widest,
                        profile(step),
                    );
                    let expected = reference(&heights, grid, radius, widest, profile(step));
                    let label =
                        format!("cell {cell_width} seed {seed} radius {radius} step {step}");
                    assert_eq!(built.passable, expected.passable, "passable: {label}");
                    assert_eq!(built.tight, expected.tight, "tight: {label}");
                    assert_eq!(built.passage, expected.passage, "passage: {label}");
                    assert_eq!(built.edges, expected.edges, "edges: {label}");
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 120);
}

/// A field that shares a grid with other fields may use only the rows that it paid for, as
/// when it scanned them itself. Red when a query reads a row that the field did not scan:
/// a unit then holds a passage that the old field did not know yet, and a replay differs.
#[test]
fn a_field_knows_only_the_rows_that_it_has_paid_for() {
    let grid = grid_of(12, 8, 2000);
    let open = vec![Some(0); 12 * 8];
    let class = ClassGrid::scan(BTreeMap::new(), &open, grid, 0.95, 2.3, profile(1));
    let goal = Vec2::new(20.0, 10.0);
    let key = (0, class_key(0.95, profile(1)), goal_key(goal));
    let mut field = Field::new(key, Arc::new(class), grid, 0.95, 2.3, profile(1), goal);
    let point = Vec2::new(6.0, 6.0);
    assert!(!field.passable_at(point), "no row is known at the start");
    // Credit for the rows up to the row of the point, no more.
    let (_, row) = field.cell_of(point).unwrap();
    let credit = field.columns as usize * (row as usize + 1);
    assert_eq!(field.build(credit), credit);
    assert!(field.passable_at(point), "the row is paid for");
    assert!(
        !field.passable_at(Vec2::new(6.0, 14.0)),
        "a row below it is not"
    );
}

/// The field of a unit follows a goal that drifts, so a chase takes one field for each terrain
/// cell and not one for each tick. Red when the kept goal is not kept (a field for each tick),
/// or when it is kept for ever (a unit that is sent far away keeps the old field).
#[test]
fn a_field_goal_is_kept_inside_the_drift_and_left_outside_it() {
    let (kept, drift) = (Vec2::new(10.0, 10.0), 2.0);
    assert_eq!(kept_goal(None, kept, drift), kept);
    assert_eq!(kept_goal(Some(kept), kept, drift), kept);
    let near = Vec2::new(11.5, 10.0);
    assert_eq!(kept_goal(Some(kept), near, drift), kept);
    let far = Vec2::new(12.5, 10.0);
    assert_eq!(kept_goal(Some(kept), far, drift), far);
    // A map with no drift (no terrain cell width) never keeps a field for another goal.
    assert_eq!(kept_goal(Some(kept), near, 0.0), near);
}

/// The frontier holds a cost and a node in one number. It must come out in the order of the
/// pair (cost, node), as the pair did, or the fields change.
#[test]
fn the_packed_frontier_orders_like_the_pair() {
    let mut random = Lcg(7);
    let mut pairs: Vec<(u32, u32)> = (0..500)
        .map(|_| (random.next() % 300, random.next() % 100_000))
        .collect();
    let mut packed: Vec<u64> = pairs
        .iter()
        .map(|&(cost, node)| pack(cost, node as usize))
        .collect();
    pairs.sort();
    packed.sort();
    let unpacked: Vec<(u32, u32)> = packed
        .iter()
        .map(|&entry| ((entry >> 32) as u32, entry as u32))
        .collect();
    assert_eq!(pairs, unpacked);
}
