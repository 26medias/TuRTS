//! Tests of the answer store of `clear_now` and of the box of `flat_box` (lane terrain 2).
use super::*;
use std::cell::Cell as Counter;

/// A 12 x 12 map of 1 m cells with a wall of height 3 that a test can move.
struct Wall {
    grid: Grid,
    column: Counter<u32>,
    revision: Counter<u64>,
}
impl Surface for Wall {
    fn elevation(&self, cell: Cell) -> Option<i32> {
        (cell.x < 12 && cell.y < 12).then_some(if cell.x == self.column.get() { 3 } else { 0 })
    }
}
impl TerrainRead for Wall {
    fn grid(&self) -> Grid {
        self.grid
    }
    fn rectangle(&self, min: Cell, max: Cell, _: &mut BTreeMap<usize, u64>) -> bool {
        (min.y..=max.y)
            .all(|y| (min.x..=max.x).all(|x| self.elevation(Cell { x, y }) == self.elevation(min)))
    }
    fn revision(&self) -> Option<u64> {
        Some(self.revision.get())
    }
}
fn wall(column: u32) -> Wall {
    Wall {
        grid: Grid {
            columns: 12,
            rows: 12,
            length_scale: 1000,
            cell_width: 1000,
            elevation_step: 250,
            floor: -8,
            ceiling: 8,
        },
        column: Counter::new(column),
        revision: Counter::new(1),
    }
}
fn steps() -> Vec<(Vec2, Vec2)> {
    // Steps along the rows, with start poses on both sides of columns 5 and 7.
    (0..40)
        .map(|index| {
            let y = 2.5 + 0.2 * (index % 8) as f32;
            let x = 3.0 + 0.25 * index as f32;
            (Vec2::new(x, y), Vec2::new(x + 0.4, y))
        })
        .collect()
}
fn walker() -> Traversal {
    Traversal {
        max_step: 1,
        max_grade: Ratio {
            numerator: 1,
            denominator: 2,
        },
    }
}
fn answers(terrain: &impl TerrainRead) -> Vec<bool> {
    steps()
        .into_iter()
        .map(|(from, to)| clear_now(terrain, from, to, 0.4, walker()))
        .collect()
}

/// The store gives the answer of the exact check, at the first call and at the next, and it
/// gives the new answer after the terrain was edited. Red when the store is not emptied for a
/// new revision (the second part of the test), or when its key leaves out a part of the question.
#[test]
fn the_store_gives_the_exact_answers_and_follows_the_terrain() {
    let terrain = wall(5);
    let memo = RefCell::new(ClearMemo::default());
    memo.borrow_mut().sync(terrain.revision());
    let stored = Memoized {
        terrain: &terrain,
        memo: &memo,
    };
    let exact = answers(&terrain);
    assert!(exact.iter().any(|clear| *clear) && exact.iter().any(|clear| !*clear));
    assert_eq!(answers(&stored), exact, "the first call");
    assert!(!memo.borrow().answers.is_empty(), "the store holds answers");
    assert_eq!(answers(&stored), exact, "the call that reads the store");
    // The wall moves two cells east, and the revision of the terrain counts the edit.
    terrain.column.set(7);
    terrain.revision.set(2);
    memo.borrow_mut().sync(terrain.revision());
    let moved = answers(&terrain);
    assert_ne!(moved, exact, "the edit changes some answers");
    assert_eq!(answers(&stored), moved, "after the edit");
}

/// A store that is full starts again, and the answers stay exact.
#[test]
fn a_full_store_starts_again() {
    let terrain = wall(5);
    let memo = RefCell::new(ClearMemo::default());
    let stored = Memoized {
        terrain: &terrain,
        memo: &memo,
    };
    for index in 0..MEMO_LIMIT as u32 + 10 {
        memo.borrow_mut()
            .answers
            .insert((index, 0, 0, 0, 0, 0, 0, 0), true);
    }
    assert!(memo.borrow().answers.len() > MEMO_LIMIT);
    assert_eq!(answers(&stored), answers(&terrain));
    assert!(memo.borrow().answers.len() <= MEMO_LIMIT);
}

/// A map with steps of 1, 2 and 3 on a grid of 1 m cells: the exact check is the oracle.
struct Steps {
    grid: Grid,
}
impl Surface for Steps {
    fn elevation(&self, cell: Cell) -> Option<i32> {
        (cell.x < 12 && cell.y < 12).then_some(match (cell.x / 3, cell.y / 4) {
            (1, _) | (_, 1) => 1,
            (2, 2) => 3,
            (3, _) => 2,
            _ => 0,
        })
    }
}
impl TerrainRead for Steps {
    fn grid(&self) -> Grid {
        self.grid
    }
    fn rectangle(&self, min: Cell, max: Cell, _: &mut BTreeMap<usize, u64>) -> bool {
        (min.y..=max.y)
            .all(|y| (min.x..=max.x).all(|x| self.elevation(Cell { x, y }) == self.elevation(min)))
    }
}

/// The box of `flat_box` holds the cells that the end disks can touch and no cell more than
/// the rounding margin. A step that it calls clear must be clear for the exact check, also
/// when a disk ends exactly at the edge of a cell. Red when the box is smaller than the disk
/// (a step across a cliff is called clear), and the test sees that the fast path is used.
#[test]
fn the_flat_box_never_calls_clear_a_step_that_the_exact_check_refuses() {
    let terrain = Steps { grid: wall(0).grid };
    let (mut fast, mut cases) = (0, 0);
    let mut random = 12345u64;
    let mut next = move || {
        random = random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (random >> 40) as f32 / (1u64 << 24) as f32
    };
    for index in 0..6000 {
        let radius = [0.25f32, 0.4, 0.5, 0.75, 1.0][index % 5];
        // Half of the poses put a disk edge exactly on a cell line.
        let snap = |value: f32, side: f32| {
            if index % 2 == 0 {
                (value * 11.0).round() + side * radius
            } else {
                1.0 + value * 10.0
            }
        };
        let from = Vec2::new(snap(next(), 1.0), snap(next(), -1.0));
        let step = Vec2::new(next() - 0.5, next() - 0.5);
        let to = from + step;
        cases += 1;
        if flat_box(&terrain, from, to, radius) {
            fast += 1;
            assert!(
                clear(&terrain, from, to, radius, walker(), &mut BTreeMap::new()),
                "a step that the box calls clear is refused: {from:?} -> {to:?} r {radius}"
            );
        }
    }
    assert!(
        fast > cases / 10,
        "the fast path is used in {fast} of {cases}"
    );
    assert!(fast < cases, "some steps must take the exact check");
}
