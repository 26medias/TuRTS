//! The items on the belts (T-71; belt decision 7 of 2026-12-02).
//!
//! The server sends the contents of each belt piece that this client is permitted to see, as slots
//! (`BeltPieceRecord`). On the server an item goes from one slot to the next in one tick. This module shows
//! each item as its own object and moves it at the speed of the belt between two slots, so that no item
//! jumps at a tick.
//!
//! 1. `build_chains`: the pieces of one type and one owner that follow each other make one chain. This is
//!    the join rule of the simulation (`turts_sim::economy::conveyor::plan_join`), applied to the
//!    positions and the facings that the client has. A chain decides only how an item moves between two
//!    ticks. The place of an item at rest comes from the record alone.
//! 2. `BeltItems::ingest`: for each chain, `carry_lag` matches the items of the new tick with the items
//!    of the tick before. A matched item that went `n` slots gets `n` slots of lag: it is drawn where it
//!    was.
//! 3. `BeltItems::advance`: the lag goes down at the speed of the belt. An item at rest has no lag and is
//!    exactly on its slot.
//! 4. `BeltItems::refresh_poses`: slot less lag is a place on the path of the chain. The path of a piece is
//!    straight, or a quarter circle when the piece before it has another facing.
//!
//! Limit: a moving item is drawn one step of the belt behind the record (the client does not predict a
//! step).
//!
//! T-72 (API 0.2.40) adds the belt itself and the arms. `BeltItems::pieces` gives each piece of each
//! chain with its turn, for the drawing of the bed and of the moving surface (`surface`). `arms` turns
//! each arm with the stage of its record; an item in the hand of an arm is one more pose of
//! `BeltItems::poses`.

use std::collections::{BTreeMap, HashMap};

use bevy::prelude::*;
use turts_mod_api::Shape;
use turts_net_protocol::Facing;

use crate::ingest::ReplicaState;

pub(crate) mod arms;
pub(crate) mod draw;
pub(crate) mod surface;

/// The look of an item with no visual (API 0.2.39): a small box.
pub const DEFAULT_ITEM_SHAPE: Shape = Shape::Cuboid {
    x: 0.18,
    y: 0.18,
    z: 0.12,
};

/// Above this number of slots in one ingest the view does not track an item: it shows the new state at
/// once (a long gap between two states, or a belt that the view cannot follow).
const MAX_TRACKED_MOVE: u32 = 8;
/// The lag that stays as a buffer against late ticks, in ticks of belt travel. Above it the item catches up.
const BUFFER_TICKS: f32 = 2.0;

/// What the view needs from the definition of a belt unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeltKind {
    /// The distance between the centres of two pieces that follow each other: two times the radius of
    /// the footprint.
    pub pitch: f32,
    pub slots_per_piece: u8,
    pub slots_per_second: u64,
    /// The height of the top of the belt above the ground under it.
    pub top: f32,
}

/// How a piece joins the piece before it, seen along its direction of travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Turn {
    Straight,
    /// The items come in over the left edge of the piece and leave over its front edge.
    FromLeft,
    /// The items come in over the right edge of the piece and leave over its front edge.
    FromRight,
}

impl Turn {
    pub const ALL: [Turn; 3] = [Turn::Straight, Turn::FromLeft, Turn::FromRight];

    /// The turn of a piece that the items enter along `from` and leave along `dir`.
    fn of(from: Vec2, dir: Vec2) -> Self {
        // The part of `from` that goes to the left side of `dir`. The play camera shows +y of the map
        // towards the viewer, so the left of `dir` on the screen is (dir.y, -dir.x).
        let to_the_left = from.dot(Vec2::new(dir.y, -dir.x));
        if to_the_left > 0.5 {
            Turn::FromRight
        } else if to_the_left < -0.5 {
            Turn::FromLeft
        } else {
            Turn::Straight
        }
    }
}

/// One piece of a chain, for the drawing of the belt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeltPiece {
    pub id: u32,
    pub at: Vec2,
    /// The direction of travel at the exit of the piece.
    pub dir: Vec2,
    pub turn: Turn,
}

/// One belt piece of the replica.
#[derive(Debug, Clone, Copy)]
pub struct Piece<'a> {
    pub id: u32,
    /// The content id of the unit.
    pub kind: &'a str,
    pub owner: u8,
    pub at: Vec2,
    pub facing: Option<Facing>,
    pub slots: &'a [Option<String>],
}

/// Where one item is drawn in this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemPose {
    /// The index of the item type in [`BeltItems::types`].
    pub item: u16,
    /// The piece under the item, for the height of the ground.
    pub piece: u32,
    /// The point on the map.
    pub at: Vec2,
    /// The turn about the vertical axis in radians: 0 looks along +y (as `render::facing_rotation`).
    pub yaw: f32,
    /// The height of the top of the belt above the ground.
    pub top: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Item {
    /// The slot in the chain: 0 is the first slot of the first piece.
    slot: u32,
    kind: u16,
    /// How far behind its slot the item is drawn, in slots.
    lag: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PiecePath {
    id: u32,
    at: Vec2,
    /// The direction of travel at the exit of the piece.
    dir: Vec2,
    /// The direction of travel at the entry: the direction of the piece before it.
    from: Vec2,
}

#[derive(Debug, Clone, PartialEq)]
struct Chain {
    kind: BeltKind,
    /// Upstream first.
    path: Vec<PiecePath>,
    /// Ascending by slot.
    items: Vec<Item>,
}

/// The items on the belts that this client sees, and where each one is drawn.
#[derive(Resource, Debug, Default)]
pub struct BeltItems {
    types: Vec<String>,
    type_index: HashMap<String, u16>,
    chains: Vec<Chain>,
    tick: Option<u32>,
    tick_hz: u16,
    poses: Vec<ItemPose>,
    /// Goes up when `poses` changes.
    version: u64,
    /// Goes up when the view starts again: the indices of `types` are new.
    epoch: u64,
    stale: bool,
    /// Each piece of each chain, in the order of the chains.
    pieces: Vec<BeltPiece>,
    /// Goes up when `pieces` changes.
    layout: u64,
    /// The items that are not on a belt in this frame: an item in the hand of an arm.
    carried: Vec<ItemPose>,
}

fn facing_vector(facing: Option<Facing>) -> Vec2 {
    // A piece with no facing has the default pose of `render::facing_rotation`.
    match facing.unwrap_or(Facing::PosY) {
        Facing::PosX => Vec2::X,
        Facing::NegX => Vec2::NEG_X,
        Facing::PosY => Vec2::Y,
        Facing::NegY => Vec2::NEG_Y,
    }
}

/// The chains of `pieces`, with no items. The order of the result depends only on the unit ids.
fn build_chains(pieces: &[Piece], kind_of: &dyn Fn(&str) -> Option<BeltKind>) -> Vec<Chain> {
    let mut groups: BTreeMap<(&str, u8), Vec<usize>> = BTreeMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        groups
            .entry((piece.kind, piece.owner))
            .or_default()
            .push(index);
    }
    let mut chains = Vec::new();
    for ((kind, _), mut members) in groups {
        let Some(kind) = kind_of(kind).filter(|kind| kind.pitch > 0.0 && kind.slots_per_piece > 0)
        else {
            continue;
        };
        members.retain(|&index| pieces[index].slots.len() == usize::from(kind.slots_per_piece));
        members.sort_unstable_by_key(|&index| pieces[index].id);
        let cell = |at: Vec2| {
            (
                (at.x / kind.pitch).floor() as i32,
                (at.y / kind.pitch).floor() as i32,
            )
        };
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (member, &index) in members.iter().enumerate() {
            grid.entry(cell(pieces[index].at)).or_default().push(member);
        }
        // The piece at `point`: the rule `near` of the simulation, half a pitch.
        let piece_at = |point: Vec2| {
            let (x, y) = cell(point);
            (x - 1..=x + 1)
                .flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)))
                .filter_map(|key| grid.get(&key))
                .flatten()
                .copied()
                .map(|member| (pieces[members[member]].at.distance_squared(point), member))
                .filter(|(distance, _)| *distance <= kind.pitch * kind.pitch * 0.25)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map(|(_, member)| member)
        };
        let dir = |member: usize| facing_vector(pieces[members[member]].facing);
        let mut next: Vec<Option<usize>> = (0..members.len())
            .map(|member| {
                let at = pieces[members[member]].at;
                piece_at(at + dir(member) * kind.pitch)
                    .filter(|&ahead| ahead != member && dir(ahead) != -dir(member))
            })
            .collect();
        // One piece before each piece: a piece with the same facing first, then the lowest unit id.
        let mut before: Vec<Option<usize>> = vec![None; members.len()];
        for (member, ahead) in next.iter().enumerate() {
            let Some(ahead) = *ahead else { continue };
            let straight = |candidate: usize| dir(candidate) == dir(ahead);
            if before[ahead].is_none_or(|held| straight(member) && !straight(held)) {
                before[ahead] = Some(member);
            }
        }
        for (member, ahead) in next.iter_mut().enumerate() {
            if ahead.is_some_and(|ahead| before[ahead] != Some(member)) {
                *ahead = None;
            }
        }
        // A chain starts at a piece with no piece before it. What is left is a ring: it starts at its
        // lowest unit id.
        let mut used = vec![false; members.len()];
        let heads = (0..members.len())
            .filter(|&member| before[member].is_none())
            .chain(0..members.len());
        for head in heads {
            if used[head] {
                continue;
            }
            let mut path = Vec::new();
            let mut from = dir(head);
            let mut at = Some(head);
            while let Some(member) = at.filter(|&member| !used[member]) {
                used[member] = true;
                let piece = &pieces[members[member]];
                path.push(PiecePath {
                    id: piece.id,
                    at: piece.at,
                    dir: dir(member),
                    from,
                });
                from = dir(member);
                at = next[member];
            }
            chains.push(Chain {
                kind,
                path,
                items: Vec::new(),
            });
        }
    }
    chains
}

/// Give each item of `new` the lag of the item of `old` that it was, plus the slots that it went. Both
/// lists are ascending by slot. Items on a belt keep their order, go only downstream, and go at most
/// `max_move` slots between the two states. Of the matchings that obey this, the function takes the one
/// with the most items, then the one with the most travel: on a belt that moves, the item that an arm
/// took goes away, not the last item of the row.
///
/// An item with no match is new on the belt (an arm put it there). It gets the lag that keeps it one slot
/// behind the item ahead of it as drawn: that item can be drawn on the slot of the new item still.
fn carry_lag(old: &[Item], new: &mut [Item], max_move: u32) {
    if old.is_empty() || new.is_empty() {
        return;
    }
    // The states of one new item: went 0..=max_move slots, or (the last state) is new on the belt.
    let stride = max_move as usize + 2;
    let fresh = stride - 1;
    let source = |item: &Item, moved: usize| -> Option<&Item> {
        let slot = item.slot.checked_sub(moved as u32)?;
        old.binary_search_by_key(&slot, |old| old.slot)
            .ok()
            .map(|index| &old[index])
            .filter(|old| old.kind == item.kind)
    };
    const NEVER: i64 = i64::MIN;
    let mut score = vec![NEVER; new.len() * stride];
    let mut came_from = vec![0u8; new.len() * stride];
    for index in 0..new.len() {
        for state in 0..stride {
            let gain = if state == fresh {
                0
            } else if source(&new[index], state).is_some() {
                (1i64 << 32) + state as i64
            } else {
                continue;
            };
            let best = if index == 0 {
                Some((0, 0))
            } else {
                (0..stride)
                    .filter(|&earlier| {
                        // The order stays: the source of the item upstream is upstream of this source.
                        earlier == fresh
                            || state == fresh
                            || new[index - 1].slot + (state as u32)
                                < new[index].slot + earlier as u32
                    })
                    .filter_map(|earlier| {
                        let value = score[(index - 1) * stride + earlier];
                        (value != NEVER).then_some((value, earlier))
                    })
                    .max()
            };
            if let Some((value, earlier)) = best {
                score[index * stride + state] = value + gain;
                came_from[index * stride + state] = earlier as u8;
            }
        }
    }
    let last = (new.len() - 1) * stride;
    let mut state = (0..stride)
        .max_by_key(|&state| score[last + state])
        .unwrap_or(fresh);
    let cap = (2 * max_move + 1) as f32;
    // The slot and the lag of the item ahead (downstream) of the item in work.
    let mut ahead: Option<(u32, f32)> = None;
    for index in (0..new.len()).rev() {
        let item = new[index];
        new[index].lag = match source(&item, state).filter(|_| state != fresh) {
            Some(old) => (old.lag + state as f32).min(cap),
            None => ahead.map_or(0.0, |(slot, lag)| {
                (lag - (slot - item.slot - 1) as f32).max(0.0)
            }),
        };
        ahead = Some((item.slot, new[index].lag));
        state = usize::from(came_from[index * stride + state]);
    }
}

impl Chain {
    /// The point and the direction of travel at `position`, in slots from the centre of slot 0.
    fn place(&self, position: f32) -> (usize, Vec2, Vec2) {
        let pieces = ((position + 0.5) / f32::from(self.kind.slots_per_piece)).max(0.0);
        let index = (pieces as usize).min(self.path.len() - 1);
        let fraction = (pieces - index as f32).min(1.0);
        let piece = &self.path[index];
        let half = self.kind.pitch * 0.5;
        if piece.from == piece.dir {
            return (
                index,
                piece.at + piece.dir * ((fraction - 0.5) * self.kind.pitch),
                piece.dir,
            );
        }
        // A corner: a quarter circle from the middle of the entry edge to the middle of the exit edge.
        let centre = piece.at + (piece.dir - piece.from) * half;
        let (sin, cos) = (fraction * std::f32::consts::FRAC_PI_2).sin_cos();
        (
            index,
            centre + (piece.from * sin - piece.dir * cos) * half,
            piece.from * cos + piece.dir * sin,
        )
    }
}

impl BeltItems {
    /// The content id of each item type that the view has shown; `ItemPose::item` is an index into it.
    pub fn types(&self) -> &[String] {
        &self.types
    }
    pub fn poses(&self) -> &[ItemPose] {
        &self.poses
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    /// Each belt piece that the view follows, with its turn.
    pub fn pieces(&self) -> &[BeltPiece] {
        &self.pieces
    }
    /// Goes up when [`BeltItems::pieces`] changes.
    pub fn layout(&self) -> u64 {
        self.layout
    }

    /// The index of the item type `id` in [`BeltItems::types`]. A new type gets the next index.
    pub fn type_index(&mut self, id: &str) -> u16 {
        if let Some(&kind) = self.type_index.get(id) {
            return kind;
        }
        let kind = self.types.len() as u16;
        self.types.push(id.to_owned());
        self.type_index.insert(id.to_owned(), kind);
        kind
    }

    /// The items that are in the hand of an arm in this frame.
    pub fn set_carried(&mut self, carried: Vec<ItemPose>) {
        if self.carried != carried {
            self.carried = carried;
            self.stale = true;
        }
    }

    /// Forget all: there is no replica.
    pub fn clear(&mut self) {
        if self.tick.is_none() && self.chains.is_empty() && self.carried.is_empty() {
            return;
        }
        *self = Self {
            version: self.version + 1,
            epoch: self.epoch + 1,
            layout: self.layout + 1,
            ..Self::default()
        };
    }

    /// Take the belt records of `tick`.
    pub fn ingest(
        &mut self,
        tick: u32,
        tick_hz: u16,
        pieces: &[Piece],
        kind_of: &dyn Fn(&str) -> Option<BeltKind>,
    ) {
        let elapsed = self.tick.and_then(|old| tick.checked_sub(old));
        self.tick = Some(tick);
        self.tick_hz = tick_hz.max(1);
        let mut old_items: HashMap<u32, Vec<(u32, Item)>> = HashMap::new();
        for chain in &self.chains {
            let per_piece = u32::from(chain.kind.slots_per_piece);
            for item in &chain.items {
                old_items
                    .entry(chain.path[(item.slot / per_piece) as usize].id)
                    .or_default()
                    .push((item.slot % per_piece, *item));
            }
        }
        let slots: HashMap<u32, &[Option<String>]> =
            pieces.iter().map(|piece| (piece.id, piece.slots)).collect();
        let mut chains = build_chains(pieces, kind_of);
        for chain in &mut chains {
            let per_piece = u32::from(chain.kind.slots_per_piece);
            let mut old = Vec::new();
            for (index, piece) in chain.path.iter().enumerate() {
                let first = index as u32 * per_piece;
                for (slot, item) in slots[&piece.id].iter().enumerate() {
                    let Some(item) = item else { continue };
                    let kind = self.type_index(item);
                    chain.items.push(Item {
                        slot: first + slot as u32,
                        kind,
                        lag: 0.0,
                    });
                }
                for (slot, item) in old_items.get(&piece.id).into_iter().flatten() {
                    old.push(Item {
                        slot: first + slot,
                        ..*item
                    });
                }
            }
            let max_move = elapsed.map(|ticks| {
                (u64::from(ticks) * chain.kind.slots_per_second).div_ceil(u64::from(self.tick_hz))
            });
            if let Some(max_move) = max_move.filter(|&slots| slots <= u64::from(MAX_TRACKED_MOVE)) {
                carry_lag(&old, &mut chain.items, max_move as u32);
            }
        }
        let pieces: Vec<BeltPiece> = chains
            .iter()
            .flat_map(|chain| &chain.path)
            .map(|piece| BeltPiece {
                id: piece.id,
                at: piece.at,
                dir: piece.dir,
                turn: Turn::of(piece.from, piece.dir),
            })
            .collect();
        if self.pieces != pieces {
            self.pieces = pieces;
            self.layout += 1;
        }
        self.chains = chains;
        self.stale = true;
    }

    /// `seconds` of the frame clock went by: each item goes on at the speed of its belt.
    pub fn advance(&mut self, seconds: f32) {
        if seconds <= 0.0 {
            return;
        }
        let tick_secs = 1.0 / f32::from(self.tick_hz.max(1));
        for chain in &mut self.chains {
            let speed = chain.kind.slots_per_second as f32;
            // The most slots of one tick, plus the buffer. An item with more lag is late: it catches up.
            let usual = (speed * tick_secs).ceil().max(1.0) + speed * tick_secs * BUFFER_TICKS;
            for item in chain.items.iter_mut().filter(|item| item.lag > 0.0) {
                let late = (item.lag - usual).max(0.0);
                item.lag = (item.lag - speed * seconds * (1.0 + late)).max(0.0);
                self.stale = true;
            }
        }
    }

    /// Write `poses` again when an item is at another place than in the frame before.
    pub fn refresh_poses(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        self.version += 1;
        self.poses.clear();
        for chain in &self.chains {
            for item in &chain.items {
                let position = item.slot as f32 - item.lag;
                // A new item behind the first slot is not on the belt yet: it comes in over the edge.
                if position < -0.5 {
                    continue;
                }
                let (index, at, dir) = chain.place(position);
                self.poses.push(ItemPose {
                    item: item.kind,
                    piece: chain.path[index].id,
                    at,
                    yaw: dir.x.atan2(dir.y),
                    top: chain.kind.top,
                });
            }
        }
        self.poses.extend_from_slice(&self.carried);
    }
}

/// The looks of the belt pieces of the packages (API 0.2.40), by the content id of the unit.
type BeltLooks = BTreeMap<String, turts_mod_api::BeltLookDef>;

/// The height of the top of the shape of `kind` above the ground.
fn shape_top(content: &crate::content::ClientContent, kind: &str) -> f32 {
    content
        .shapes
        .get(kind)
        .map_or(0.0, |shape| 2.0 * crate::render::mesh_lift(shape))
}

/// The belt facts of the unit type `kind`, or `None` when it is not a belt. The items ride at the
/// `carry_height` of the look of the belt; with no such value they ride on the top of its shape.
fn belt_kind(
    content: &crate::content::ClientContent,
    looks: Option<&BeltLooks>,
    kind: &str,
) -> Option<BeltKind> {
    let unit = content
        .catalog
        .units
        .get(&turts_mod_api::ContentId::parse(kind).ok()?)?;
    let conveyor = unit.conveyor.as_ref()?;
    let turts_mod_api::Footprint::Circle { radius } = unit.footprint;
    Some(BeltKind {
        pitch: radius * 2.0,
        slots_per_piece: conveyor.slots_per_piece,
        slots_per_second: conveyor.slots_per_second,
        top: looks
            .and_then(|looks| looks.get(kind))
            .and_then(|look| look.carry_height)
            .unwrap_or_else(|| shape_top(content, kind)),
    })
}

/// The facts of each arm of the replica that has a record (the arms of the own slot), for
/// `arms::Arms::update`.
fn arm_facts(
    replica: &crate::replica::Replica,
    content: &crate::content::ClientContent,
    looks: Option<&BeltLooks>,
    items: &mut BeltItems,
) -> Vec<arms::ArmFacts> {
    use turts_net_protocol::InserterStage;
    let ticks = |ms: u64| arms::duration_ticks(ms, replica.tick_hz);
    replica
        .inserters
        .iter()
        .filter_map(|record| {
            let unit = replica.units.get(&record.unit.0)?;
            let &(_, pos) = unit.samples.back()?;
            let inserter = content
                .catalog
                .units
                .get(&turts_mod_api::ContentId::parse(&unit.content_id).ok()?)?
                .inserter
                .as_ref()?;
            // An item at an end rides on the belt there, or goes half way into another building.
            let body_top = shape_top(content, &unit.content_id);
            let rest = 0.5 * body_top;
            let end_top = |end: Option<turts_net_protocol::UnitId>| {
                end.and_then(|id| replica.units.get(&id.0))
                    .map_or(rest, |end| {
                        belt_kind(content, looks, &end.content_id).map_or_else(
                            || 0.5 * shape_top(content, &end.content_id),
                            |kind| kind.top,
                        )
                    })
            };
            let held = replica
                .economy
                .inventories
                .iter()
                .filter(|inventory| inventory.unit == record.unit)
                .flat_map(|inventory| &inventory.items)
                .find(|item| item.on_hand > 0)
                .map(|item| items.type_index(&item.resource));
            Some(arms::ArmFacts {
                unit: record.unit.0,
                at: Vec2::new(pos.x, pos.y),
                dir: facing_vector(unit.facing),
                reach: inserter.reach,
                phase: match record.stage {
                    InserterStage::AtSource(_) => arms::ArmPhase::AtSource,
                    InserterStage::ToDestination => arms::ArmPhase::ToDestination,
                    InserterStage::AtDestination(_) => arms::ArmPhase::AtDestination,
                    InserterStage::Returning => arms::ArmPhase::Returning,
                },
                elapsed: record.elapsed,
                swing_ticks: ticks(inserter.swing_ms),
                return_ticks: ticks(inserter.return_ms),
                body_top,
                source_top: end_top(record.source),
                destination_top: end_top(record.destination),
                held,
            })
        })
        .collect()
}

/// `Update`, after `update_presented`: follow the belt records of the replica. It runs with and with no window,
/// so the debug state has the item count in both.
pub fn update_belt_items(
    state: Res<ReplicaState>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    time: Res<Time>,
    mut items: ResMut<BeltItems>,
    mut arm_view: ResMut<arms::Arms>,
) {
    let (Some(replica), Some(content)) = (state.replica.as_ref(), state.content.as_ref()) else {
        items.clear();
        arm_view.clear();
        return;
    };
    let Some(tick) = replica.last_applied_tick else {
        items.clear();
        arm_view.clear();
        return;
    };
    let looks = acquired
        .as_deref()
        .map(|acquired| &acquired.0.presentation.belt_looks);
    items.advance(time.delta_secs());
    if items.tick != Some(tick) {
        let pieces: Vec<Piece> = replica
            .belts
            .iter()
            .filter_map(|record| {
                let unit = replica.units.get(&record.piece.0)?;
                let &(_, pos) = unit.samples.back()?;
                Some(Piece {
                    id: record.piece.0,
                    kind: &unit.content_id,
                    owner: unit.owner_slot,
                    at: Vec2::new(pos.x, pos.y),
                    facing: unit.facing,
                    slots: &record.slots,
                })
            })
            .collect();
        items.ingest(tick, replica.tick_hz, &pieces, &|kind| {
            belt_kind(content, looks, kind)
        });
    }
    let facts = arm_facts(replica, content, looks, &mut items);
    arm_view.update(&facts, time.delta_secs(), replica.tick_hz);
    items.set_carried(arm_view.carried());
    items.refresh_poses();
}

#[cfg(test)]
mod tests;
