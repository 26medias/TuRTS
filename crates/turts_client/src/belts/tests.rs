use super::*;

const KIND: BeltKind = BeltKind {
    pitch: 1.0,
    slots_per_piece: 4,
    slots_per_second: 4,
    top: 0.25,
};
const HZ: u16 = 20;

fn kind_of(kind: &str) -> Option<BeltKind> {
    (kind == "t:belt").then_some(KIND)
}

/// A test belt: the pieces and their slots.
#[derive(Default)]
struct Belt {
    pieces: Vec<(u32, u8, Vec2, Facing)>,
    slots: Vec<Vec<Option<String>>>,
}

impl Belt {
    fn piece(mut self, id: u32, owner: u8, x: f32, y: f32, facing: Facing) -> Self {
        self.pieces.push((id, owner, Vec2::new(x, y), facing));
        self.slots.push(vec![None; 4]);
        self
    }
    /// `count` pieces along +x from (0, 0), with the ids 1, 2, 3...
    fn straight(count: u32) -> Self {
        (0..count).fold(Self::default(), |belt, index| {
            belt.piece(index + 1, 0, index as f32, 0.0, Facing::PosX)
        })
    }
    fn put(&mut self, slot: usize, item: &str) {
        self.slots[slot / 4][slot % 4] = Some(item.into());
    }
    fn take(&mut self, slot: usize) {
        self.slots[slot / 4][slot % 4] = None;
    }
    /// One step of the simulation on a belt whose pieces are one line in the order of `pieces`
    /// (`turts_sim::economy::conveyor::step_line`): from the downstream end, each item goes to the next
    /// slot when that slot is free. The last slot never moves.
    fn step(&mut self) {
        let count = self.slots.len() * 4;
        for slot in (0..count - 1).rev() {
            if self.slots[(slot + 1) / 4][(slot + 1) % 4].is_none()
                && let Some(item) = self.slots[slot / 4][slot % 4].take()
            {
                self.slots[(slot + 1) / 4][(slot + 1) % 4] = Some(item);
            }
        }
    }
    fn pieces(&self) -> Vec<Piece<'_>> {
        self.pieces
            .iter()
            .zip(&self.slots)
            .map(|(&(id, owner, at, facing), slots)| Piece {
                id,
                kind: "t:belt",
                owner,
                at,
                facing: Some(facing),
                slots,
            })
            .collect()
    }
    fn chains(&self) -> Vec<Vec<u32>> {
        let mut chains: Vec<Vec<u32>> = build_chains(&self.pieces(), &kind_of)
            .iter()
            .map(|chain| chain.path.iter().map(|piece| piece.id).collect())
            .collect();
        chains.sort();
        chains
    }
}

fn shown(items: &mut BeltItems, belt: &Belt, tick: u32) {
    items.ingest(tick, HZ, &belt.pieces(), &kind_of);
    items.refresh_poses();
}

fn item(slot: u32, kind: u16, lag: f32) -> Item {
    Item { slot, kind, lag }
}

fn lags(old: &[Item], new: &[Item], max_move: u32) -> Vec<f32> {
    let mut new = new.to_vec();
    carry_lag(old, &mut new, max_move);
    new.iter().map(|item| item.lag).collect()
}

/// Red when a corner breaks the chain (an item would jump at each corner) or when the corner piece does
/// not know the direction that the items come from.
#[test]
fn a_run_with_a_corner_is_one_chain() {
    let belt =
        Belt::straight(2)
            .piece(3, 0, 2.0, 0.0, Facing::PosY)
            .piece(4, 0, 2.0, 1.0, Facing::PosY);
    assert_eq!(belt.chains(), [[1, 2, 3, 4]]);
    let chain = &build_chains(&belt.pieces(), &kind_of)[0];
    assert_eq!((chain.path[1].from, chain.path[1].dir), (Vec2::X, Vec2::X));
    assert_eq!((chain.path[2].from, chain.path[2].dir), (Vec2::X, Vec2::Y));
    assert_eq!((chain.path[3].from, chain.path[3].dir), (Vec2::Y, Vec2::Y));
}

/// The join rule of the simulation: the same owner, one piece before each piece, no piece against
/// another. Each case is red when its rule is removed.
#[test]
fn only_pieces_that_follow_each_other_for_one_owner_join() {
    // Two owners.
    let belt = Belt::straight(2).piece(3, 1, 2.0, 0.0, Facing::PosX);
    assert_eq!(belt.chains(), [vec![1, 2], vec![3]]);
    // Two pieces face the piece 12: the piece with the same facing is before it, also when the piece
    // from the side has the lower unit id.
    let belt = Belt::default()
        .piece(10, 0, 1.0, -1.0, Facing::PosY)
        .piece(11, 0, 0.0, 0.0, Facing::PosX)
        .piece(12, 0, 1.0, 0.0, Facing::PosX);
    assert_eq!(belt.chains(), [vec![10], vec![11, 12]]);
    // Two pieces that face each other.
    let belt =
        Belt::default()
            .piece(1, 0, 0.0, 0.0, Facing::PosX)
            .piece(2, 0, 1.0, 0.0, Facing::NegX);
    assert_eq!(belt.chains(), [vec![1], vec![2]]);
    // A gap of one piece.
    let belt =
        Belt::default()
            .piece(1, 0, 0.0, 0.0, Facing::PosX)
            .piece(2, 0, 2.0, 0.0, Facing::PosX);
    assert_eq!(belt.chains(), [vec![1], vec![2]]);
    // A ring has each piece one time and starts at its lowest unit id.
    let belt = Belt::default()
        .piece(7, 0, 0.0, 0.0, Facing::PosX)
        .piece(5, 0, 1.0, 0.0, Facing::PosY)
        .piece(6, 0, 1.0, 1.0, Facing::NegX)
        .piece(8, 0, 0.0, 1.0, Facing::NegY);
    assert_eq!(belt.chains(), [[5, 6, 8, 7]]);
}

/// The four slots of a piece are four separate places along it, and an item at rest is exactly there.
#[test]
fn an_item_at_rest_is_at_the_centre_of_its_slot() {
    let mut belt = Belt::straight(2);
    for slot in [0, 3, 4, 7] {
        belt.put(slot, "t:ore");
    }
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 1);
    let places: Vec<(u32, f32, f32)> = items
        .poses()
        .iter()
        .map(|pose| (pose.piece, pose.at.x, pose.at.y))
        .collect();
    assert_eq!(
        places,
        [
            (1, -0.375, 0.0),
            (1, 0.375, 0.0),
            (2, 0.625, 0.0),
            (2, 1.375, 0.0)
        ]
    );
    assert!(items.poses().iter().all(|pose| pose.top == 0.25));
    assert!(
        items
            .poses()
            .iter()
            .all(|pose| (pose.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6),
        "an item looks along the belt"
    );
    assert_eq!(items.types(), ["t:ore"]);
}

/// The path of a corner piece starts at the middle of its entry edge and ends at the middle of its exit
/// edge, so the path of the chain has no step. Red when a corner piece has the straight path.
#[test]
fn the_path_has_no_step_at_a_corner() {
    let belt =
        Belt::straight(1)
            .piece(2, 0, 1.0, 0.0, Facing::PosY)
            .piece(3, 0, 1.0, 1.0, Facing::PosY);
    let chain = &build_chains(&belt.pieces(), &kind_of)[0];
    // Slot positions -0.5 and 11.5 are the two ends of the chain; 3.5 and 7.5 are the edges of the corner.
    let at = |position: f32| chain.place(position).1;
    assert!(at(3.5 - 1e-3).distance(Vec2::new(0.5, 0.0)) < 1e-3);
    assert!(at(3.5 + 1e-3).distance(Vec2::new(0.5, 0.0)) < 1e-3);
    assert!(at(7.5 - 1e-3).distance(Vec2::new(1.0, 0.5)) < 1e-3);
    assert!(at(7.5 + 1e-3).distance(Vec2::new(1.0, 0.5)) < 1e-3);
    let mut before = at(-0.5);
    for step in 1..=1200 {
        let here = at(-0.5 + step as f32 * 0.01);
        assert!(
            before.distance(here) < 0.0026,
            "step {step}: {before} to {here}"
        );
        before = here;
    }
    // The middle of the corner is on the quarter circle about the inner corner of the piece.
    assert!((at(5.5).distance(Vec2::new(0.5, 0.5)) - 0.5).abs() < 1e-5);
    let (_, _, direction) = chain.place(5.5);
    assert!(direction.distance(Vec2::new(1.0, 1.0).normalize()) < 1e-5);
}

/// The matching of two states. Each case names the wrong result that it guards against.
#[test]
fn the_items_of_two_states_match_in_order() {
    // A belt that moves: each item went one slot.
    assert_eq!(
        lags(
            &[item(3, 0, 0.0), item(4, 0, 0.0)],
            &[item(4, 0, 0.0), item(5, 0, 0.0)],
            1
        ),
        [1.0, 1.0]
    );
    // A full belt that does not move: no item moves. (Not: each item came from the slot before it.)
    assert_eq!(
        lags(
            &[item(7, 0, 0.0), item(8, 0, 0.0), item(9, 0, 0.0)],
            &[item(7, 0, 0.0), item(8, 0, 0.0), item(9, 0, 0.0)],
            1
        ),
        [0.0, 0.0, 0.0]
    );
    // A belt that moves while an arm takes the item of slot 5: the items behind it went on. (Not: the
    // row stood still and its last item went away.)
    assert_eq!(
        lags(
            &[
                item(3, 0, 0.0),
                item(4, 0, 0.0),
                item(5, 0, 0.0),
                item(6, 0, 0.0)
            ],
            &[item(4, 0, 0.0), item(5, 0, 0.0), item(7, 0, 0.0)],
            1
        ),
        [1.0, 1.0, 1.0]
    );
    // An arm takes the item of slot 7 from a belt that does not move: the others stay.
    assert_eq!(
        lags(
            &[item(5, 0, 0.3), item(7, 0, 0.0), item(9, 0, 0.0)],
            &[item(5, 0, 0.0), item(9, 0, 0.0)],
            1
        ),
        [0.3, 0.0]
    );
    // An arm takes the item nearest to the exit of its piece (`turts_sim::economy::inserter`). So here the
    // item of slot 9 went away and the item of slot 8 went to slot 9. (Not: the item of slot 8 went away.)
    assert_eq!(
        lags(
            &[item(7, 0, 0.0), item(8, 0, 0.0), item(9, 0, 0.0)],
            &[item(7, 0, 0.0), item(9, 0, 0.0)],
            1
        ),
        [0.0, 1.0]
    );
    // An item that an arm put two slots ahead of a moving item is new. (Not: the old item went two slots.)
    assert_eq!(
        lags(&[item(5, 0, 0.0)], &[item(6, 0, 0.0), item(7, 0, 0.0)], 1),
        [1.0, 0.0]
    );
    // An arm puts an item on slot 4, which the item ahead left in the same step. That item is drawn on
    // slot 4 still, so the new item starts one slot behind it. (Not: two items at one place.)
    assert_eq!(
        lags(&[item(4, 0, 0.0)], &[item(4, 0, 0.0), item(5, 0, 0.0)], 1),
        [1.0, 1.0]
    );
    // The item ahead left two slots free: the new item is on its slot at once.
    assert_eq!(
        lags(&[item(6, 0, 0.0)], &[item(4, 0, 0.0), item(7, 0, 0.0)], 1),
        [0.0, 1.0]
    );
    // An item of another type is another item.
    assert_eq!(lags(&[item(5, 0, 0.0)], &[item(6, 1, 0.0)], 1), [0.0]);
    // The lag that is left adds to the new travel, up to the cap.
    assert_eq!(lags(&[item(5, 0, 0.4)], &[item(6, 0, 0.0)], 1), [1.4]);
    assert_eq!(lags(&[item(5, 0, 2.9)], &[item(6, 0, 0.0)], 1), [3.0]);
}

/// The main result of T-71: an item goes along the belt at the speed of the belt and never jumps at a
/// tick. The belt of the test steps one slot each 5 ticks (4 slots in a second at 20 Hz), the frames come
/// at 60 Hz. Red when the item is drawn on its slot (a jump of 0.25 at each step), and when the item
/// goes faster than the belt and then waits.
#[test]
fn a_moving_item_goes_at_the_speed_of_the_belt_with_no_jump() {
    let mut belt = Belt::straight(3);
    belt.put(0, "t:ore");
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 0);
    let frame = 1.0 / 60.0;
    let mut xs = vec![items.poses()[0].at.x];
    for frame_index in 1..=180u32 {
        // Three frames for each tick.
        if frame_index % 3 == 0 {
            let tick = frame_index / 3;
            if tick % 5 == 0 {
                belt.step();
            }
            items.advance(frame);
            shown(&mut items, &belt, tick);
        } else {
            items.advance(frame);
            items.refresh_poses();
        }
        xs.push(items.poses()[0].at.x);
    }
    // 4 slots of 0.25 in a second.
    let speed = 1.0;
    let steps: Vec<f32> = xs.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let longest = steps.iter().copied().fold(0.0, f32::max);
    assert!(
        longest <= speed * frame * 1.01,
        "the longest step of a frame is {longest}"
    );
    assert!(
        steps.iter().all(|&step| step >= -1e-6),
        "an item never goes back"
    );
    // The belt steps 12 times in 3 seconds. The last slot never moves, so the item goes 11 slots, and it
    // is there one step time after its last step.
    let travel = xs[xs.len() - 1] - xs[0];
    assert!((travel - 2.75).abs() < 1e-4, "the travel is {travel}");
    // After the first step the item moves in each frame: it does not go and wait.
    let still = steps[15..]
        .iter()
        .filter(|&&step| step < speed * frame * 0.5)
        .count();
    assert!(still <= 2, "{still} frames with no motion");
}

/// A belt whose end is blocked fills from the end: each item stops exactly on its slot, the items stay
/// in their order and do not go through each other. Then nothing moves and the view writes no new poses.
/// Each new item comes on slot 0 in the step in which the item before it leaves that slot: red when the
/// new item is drawn on its slot at once (two items at one place).
#[test]
fn a_blocked_belt_queues_slot_by_slot() {
    let mut belt = Belt::straight(2);
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 0);
    let frame = 1.0 / 60.0;
    for tick in 1..=200u32 {
        if tick % 5 == 0 {
            belt.step();
            if tick <= 20 {
                belt.put(0, "t:ore");
            }
        }
        for _ in 0..2 {
            items.advance(frame);
            items.refresh_poses();
            let xs: Vec<f32> = items.poses().iter().map(|pose| pose.at.x).collect();
            assert!(
                xs.windows(2).all(|pair| pair[1] - pair[0] > 0.2),
                "tick {tick}: the items keep their order and their distance: {xs:?}"
            );
        }
        items.advance(frame);
        shown(&mut items, &belt, tick);
    }
    let xs: Vec<f32> = items.poses().iter().map(|pose| pose.at.x).collect();
    assert_eq!(xs, [0.625, 0.875, 1.125, 1.375], "the last four slots");
    let version = items.version();
    items.advance(frame);
    items.refresh_poses();
    assert_eq!(
        items.version(),
        version,
        "a belt at rest gives no new poses"
    );
}

/// An item that leaves the belt goes away at once, and the items behind it go on with no jump.
#[test]
fn a_taken_item_goes_away_and_the_others_go_on() {
    let mut belt = Belt::straight(3);
    for slot in [2, 3, 4, 5] {
        belt.put(slot, "t:ore");
    }
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 0);
    let frame = 1.0 / 60.0;
    belt.step();
    belt.take(5);
    items.advance(frame);
    let before: Vec<f32> = items.poses().iter().map(|pose| pose.at.x).collect();
    shown(&mut items, &belt, 1);
    let after: Vec<f32> = items.poses().iter().map(|pose| pose.at.x).collect();
    // The item that was on slot 4 went to slot 5 and was taken there. The three others are where they were.
    assert_eq!(after, [before[0], before[1], before[3]]);
}

/// After a long gap between two states the view shows the new state at once: no item slides over the map.
#[test]
fn a_long_gap_shows_the_new_state_at_once() {
    let mut belt = Belt::straight(3);
    belt.put(0, "t:ore");
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 10);
    belt.take(0);
    belt.put(7, "t:ore");
    shown(&mut items, &belt, 200);
    assert_eq!(items.poses()[0].at.x, 1.375);
    // The same for a state that is older than the one before it (a new match).
    belt.take(7);
    belt.put(8, "t:ore");
    shown(&mut items, &belt, 3);
    assert_eq!(items.poses()[0].at.x, 1.625);
}

/// `clear` starts a new view: the draw system makes its entities again (`epoch`).
#[test]
fn clear_forgets_the_items_and_starts_a_new_epoch() {
    let mut belt = Belt::straight(1);
    belt.put(1, "t:ore");
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 1);
    let (version, epoch) = (items.version(), items.epoch());
    items.clear();
    assert!(items.poses().is_empty() && items.types().is_empty());
    assert!(items.version() > version && items.epoch() > epoch);
    let epoch = items.epoch();
    items.clear();
    assert_eq!(
        items.epoch(),
        epoch,
        "a view with nothing in it stays as it is"
    );
}

/// Not a check: prints the time of one ingest and of one frame for a large belt count. Run with
/// `cargo test -p turts_client --release belts::tests::cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn cost_of_2000_pieces() {
    let mut belt = Belt::default();
    for row in 0..20u32 {
        for column in 0..100u32 {
            belt = belt.piece(
                row * 100 + column + 1,
                0,
                column as f32,
                row as f32 * 2.0,
                Facing::PosX,
            );
        }
    }
    for slot in (0..8000).step_by(2) {
        belt.put(slot, "t:ore");
    }
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 0);
    let start = std::time::Instant::now();
    for tick in 1..=100u32 {
        if tick % 5 == 0 {
            for row in 0..20 {
                let line = &mut belt.slots[row * 100..(row + 1) * 100];
                for slot in (0..399).rev() {
                    if line[(slot + 1) / 4][(slot + 1) % 4].is_none()
                        && let Some(item) = line[slot / 4][slot % 4].take()
                    {
                        line[(slot + 1) / 4][(slot + 1) % 4] = Some(item);
                    }
                }
            }
        }
        items.ingest(tick, HZ, &belt.pieces(), &kind_of);
    }
    let ingest = start.elapsed() / 100;
    let start = std::time::Instant::now();
    for _ in 0..100 {
        items.advance(1.0 / 6000.0);
        items.refresh_poses();
    }
    let frame = start.elapsed() / 100;
    println!(
        "2000 pieces, {} items: one ingest {ingest:?}, one frame {frame:?}",
        items.poses().len()
    );
}

/// A catalog with one belt type: the unit `skirmish:worker` with `conveyor`, and a shape 0.4 high.
fn belt_content() -> (crate::content::ClientContent, &'static str) {
    const ID: &str = "skirmish:worker";
    let mut content = crate::content::ClientContent {
        catalog: crate::repair_test_catalog::catalog(),
        ..Default::default()
    };
    let unit = content
        .catalog
        .units
        .get_mut(&turts_mod_api::ContentId::parse(ID).unwrap())
        .expect("the test catalog has the worker");
    unit.conveyor = Some(turts_mod_api::ResolvedConveyor {
        slots_per_piece: 4,
        slots_per_second: 8,
        accepts: Vec::new(),
    });
    content.shapes.insert(
        ID.into(),
        turts_mod_api::Shape::Cuboid {
            x: 1.0,
            y: 1.0,
            z: 0.4,
        },
    );
    (content, ID)
}

/// Condition (a) of T-72: with no `belt` block, and with a block that has no `carry_height`, the
/// items ride on the top of the shape as before API 0.2.40. Red when the absent value gives another
/// height, and when a given `carry_height` is not used.
#[test]
fn the_items_ride_at_the_carry_height_or_on_the_top_of_the_shape() {
    let (content, id) = belt_content();
    let top = |looks: Option<&BeltLooks>| belt_kind(&content, looks, id).unwrap().top;
    assert_eq!(top(None), 0.4);
    let mut looks = BeltLooks::new();
    assert_eq!(top(Some(&looks)), 0.4);
    looks.insert(
        id.into(),
        turts_mod_api::BeltLookDef {
            carry_height: None,
            surface: None,
        },
    );
    assert_eq!(top(Some(&looks)), 0.4);
    looks.get_mut(id).unwrap().carry_height = Some(0.3);
    assert_eq!(top(Some(&looks)), 0.3);
    looks.get_mut(id).unwrap().carry_height = Some(0.0);
    assert_eq!(top(Some(&looks)), 0.0);
    // The look of another unit type does not count.
    let other = BeltLooks::from([(
        "skirmish:other".to_owned(),
        turts_mod_api::BeltLookDef {
            carry_height: Some(0.9),
            surface: None,
        },
    )]);
    assert_eq!(top(Some(&other)), 0.4);
}

/// The turn of a piece, seen along its direction on the screen: an entry direction that goes to the
/// left side of the piece comes in over the right edge. Red when the two sides are exchanged.
#[test]
fn a_piece_knows_the_side_that_the_items_come_from() {
    assert_eq!(Turn::of(Vec2::X, Vec2::X), Turn::Straight);
    // The play camera shows +y of the map towards the viewer. So with travel +y the left side is +x:
    // items that go along +x come from the right.
    assert_eq!(Turn::of(Vec2::X, Vec2::Y), Turn::FromRight);
    assert_eq!(Turn::of(Vec2::NEG_X, Vec2::Y), Turn::FromLeft);
    assert_eq!(Turn::of(Vec2::Y, Vec2::X), Turn::FromLeft);
    assert_eq!(Turn::of(Vec2::NEG_Y, Vec2::X), Turn::FromRight);
    assert_eq!(Turn::of(Vec2::Y, Vec2::NEG_X), Turn::FromRight);
}

/// The view gives the pieces of the chains for the drawing of the belt, and `layout` goes up only
/// when a piece changes. Red when the corner piece is given as a straight piece, and when each state
/// with the same pieces gives a new layout (the surfaces would be placed again in each tick).
#[test]
fn the_view_gives_each_piece_with_its_turn() {
    let mut belt =
        Belt::straight(2)
            .piece(3, 0, 2.0, 0.0, Facing::PosY)
            .piece(4, 0, 2.0, 1.0, Facing::PosY);
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 1);
    let pieces: Vec<(u32, Turn, Vec2)> = items
        .pieces()
        .iter()
        .map(|piece| (piece.id, piece.turn, piece.dir))
        .collect();
    assert_eq!(
        pieces,
        [
            (1, Turn::Straight, Vec2::X),
            (2, Turn::Straight, Vec2::X),
            (3, Turn::FromRight, Vec2::Y),
            (4, Turn::Straight, Vec2::Y),
        ]
    );
    let layout = items.layout();
    belt.put(0, "t:ore");
    shown(&mut items, &belt, 2);
    assert_eq!(
        items.layout(),
        layout,
        "an item is not a change of the belt"
    );
    let longer = belt.piece(5, 0, 2.0, 2.0, Facing::PosY);
    shown(&mut items, &longer, 3);
    assert!(items.layout() > layout);
    assert_eq!(items.pieces().len(), 5);
    let layout = items.layout();
    items.clear();
    assert!(items.pieces().is_empty());
    assert!(items.layout() > layout);
}

/// An item in the hand of an arm is one more pose, after the items of the belts, and it goes away
/// with the hand. Red when the carried items are not drawn, and when they stay after the drop.
#[test]
fn an_item_in_the_hand_of_an_arm_is_one_more_pose() {
    let mut belt = Belt::straight(1);
    belt.put(0, "t:ore");
    let mut items = BeltItems::default();
    shown(&mut items, &belt, 1);
    assert_eq!(items.poses().len(), 1);
    let plate = items.type_index("t:plate");
    assert_eq!(items.type_index("t:ore"), 0, "a known type keeps its index");
    assert_eq!(items.types()[usize::from(plate)], "t:plate");
    let carried = ItemPose {
        item: plate,
        piece: 9,
        at: Vec2::new(0.5, 1.0),
        yaw: 0.0,
        top: 0.7,
    };
    let version = items.version();
    items.set_carried(vec![carried]);
    items.refresh_poses();
    assert_eq!(items.poses().len(), 2);
    assert_eq!(items.poses()[1], carried);
    assert!(items.version() > version);
    let version = items.version();
    items.set_carried(vec![carried]);
    items.refresh_poses();
    assert_eq!(items.version(), version, "the same hand is no change");
    items.set_carried(Vec::new());
    items.refresh_poses();
    assert_eq!(items.poses().len(), 1);
}

/// The entity of an arm with a model turns with the hand; the body of an arm with no model keeps its
/// facing (only its boom turns). Red when `render::sync_units` turns each arm, or no arm.
#[test]
fn sync_units_turns_only_the_model_of_an_arm() {
    use crate::render::{PresentedUnit, SlotMaterials, facing_rotation, sync_units};
    use turts_net_protocol::Facing;

    const PLAIN: &str = "skirmish:worker";
    const MODEL: &str = "skirmish:engineer";
    let shape = turts_mod_api::Shape::Cuboid {
        x: 0.5,
        y: 0.5,
        z: 0.7,
    };
    let content = crate::content::ClientContent {
        catalog: crate::repair_test_catalog::catalog(),
        shapes: std::collections::HashMap::from([
            (PLAIN.to_string(), shape.clone()),
            (MODEL.to_string(), shape),
        ]),
        ..crate::content::ClientContent::default()
    };
    let mut presentation = crate::acquire::PresentationContent::default();
    presentation.model_visuals.insert(
        MODEL.to_string(),
        ron::from_str(r#"(asset: "skirmish:arm_glb")"#).expect("a model definition"),
    );
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_resource::<SlotMaterials>()
        .init_resource::<crate::present::Presented>()
        .init_resource::<crate::ingest::ReplicaState>()
        .init_resource::<arms::Arms>()
        .insert_resource(crate::join::AcquiredPackages(crate::acquire::Acquired {
            lockfile_hash: String::new(),
            verified_root_mod: None,
            visuals: content.shapes.clone(),
            map_size: (64.0, 64.0),
            unit_names: std::collections::HashMap::new(),
            content,
            presentation,
        }))
        .add_systems(Update, sync_units);
    let material = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    app.world_mut()
        .resource_mut::<SlotMaterials>()
        .0
        .push(material);
    let units = [(1, PLAIN, 4.0), (2, MODEL, 8.0)];
    app.world_mut()
        .resource_mut::<crate::present::Presented>()
        .units = units
        .iter()
        .map(|&(unit_id, content_id, x)| crate::present::PresentedUnit {
            unit_id,
            content_id: content_id.to_string(),
            pos: turts_net_protocol::Pos { x, y: 3.0 },
            lo_tick: 1,
            hi_tick: 2,
            fraction: 0.0,
        })
        .collect();
    {
        let mut state = app
            .world_mut()
            .resource_mut::<crate::ingest::ReplicaState>();
        let replica = state
            .replica
            .get_or_insert_with(|| crate::replica::Replica::new(20));
        for &(id, content_id, _) in &units {
            replica.units.insert(
                id,
                crate::replica::UnitReplica {
                    content_id: content_id.to_string(),
                    owner_slot: 0,
                    facing: Some(Facing::PosX),
                    samples: Default::default(),
                },
            );
        }
    }
    // Both arms are at their source: the hand is behind them, a half turn from the facing.
    let facts = units.map(|(unit, _, x)| arms::ArmFacts {
        unit,
        at: Vec2::new(x, 3.0),
        dir: Vec2::X,
        reach: 1.0,
        phase: arms::ArmPhase::AtSource,
        elapsed: 0,
        swing_ticks: 5,
        return_ticks: 5,
        body_top: 0.7,
        source_top: 0.2,
        destination_top: 0.2,
        held: None,
    });
    app.world_mut()
        .resource_mut::<arms::Arms>()
        .update(&facts, 0.0, 20);
    // The first update makes the entities, the second one places them.
    app.update();
    app.update();
    let mut query = app.world_mut().query::<(&PresentedUnit, &Transform)>();
    let mut shown: Vec<(u32, Quat)> = query
        .iter(app.world())
        .map(|(unit, transform)| (unit.0, transform.rotation))
        .collect();
    shown.sort_by_key(|(id, _)| *id);
    let facing = facing_rotation(Facing::PosX);
    assert_eq!(shown.len(), 2);
    assert!(
        shown[0].1.abs_diff_eq(facing, 1.0e-5),
        "the body of the arm with no model keeps its facing: {:?}",
        shown[0].1
    );
    let turned = facing * Quat::from_rotation_y(std::f32::consts::PI);
    assert!(
        shown[1].1.abs_diff_eq(turned, 1.0e-5),
        "the model of the arm turns to its hand: {:?}",
        shown[1].1
    );
}
