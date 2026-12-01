//! The sweep of a squad that has nothing to attack (API 0.2.36).
//!
//! A squad rule with a patience (`patience_secs` above 0) is the stall breaker of a profile: its army
//! goes on when the patience is over, even when it sees no enemy, remembers none, and has no enemy
//! start location left to search. Without this step that army got no order, and a match with two
//! such sides had no end. Shipped computer players do the same: a StarCraft or Age of Empires 2
//! computer army that has lost the sight of its enemy walks the map until it finds a building.
//!
//! The sweep reads public facts only: the remembered rows of the enemy, the enemy start locations, and
//! the own positions. It walks to one point at a time, in three tiers: the remembered enemy rows
//! (buildings and units that the slot saw), then the enemy start locations (also the explored ones: an
//! enemy may have moved there), then a lattice that covers the box of those points. The nearest point
//! that the squad has not visited comes first. A point is visited when a unit of the squad comes
//! within `assemble_radius` of it, when the units stand with no order, or when `LEG_SECS` have passed.
//! When every point is visited the list starts again, so the squad never stays with no order. The
//! order, the radii and the step of the lattice are the numbers of the squad rule of the package: the
//! library knows no game. Distance, then the coordinates, break a tie: no identifier is read.
use super::*;

/// The longest time (in seconds of the bot clock) that one leg may last. A point that no unit can
/// reach (water, a cliff) ends here, and the squad goes to the next point.
const LEG_SECS: u64 = 90;
/// The most lattice points. A larger box gets a wider step.
const MAX_LATTICE: usize = 256;
/// The most visited points that one squad keeps; the oldest go first.
const MAX_VISITED: usize = 1024;
/// The smallest arrival radius and the smallest lattice step, in world units.
const MIN_ARRIVE: f32 = 4.0;
const MIN_STEP: f32 = 8.0;

/// What a sweep remembers between two decisions of a squad rule.
#[derive(Debug, Clone, Default)]
pub(super) struct SweepState {
    /// The point that the squad walks to, and the bot tick at which the order was first given.
    goal: Option<(WorldPos, u64)>,
    visited: Vec<WorldPos>,
}

impl SweepState {
    fn visit(&mut self, point: WorldPos) {
        if self.visited.len() >= MAX_VISITED {
            self.visited.remove(0);
        }
        self.visited.push(point);
    }
}

impl StockController {
    /// The point that the squad walks to now, or `None` when the squad has no unit or a query was
    /// not complete (the squad then keeps its older rule).
    pub(super) fn sweep_point(
        &mut self,
        frame: &BotFrame<'_>,
        rule: &turts_mod_api::BotSquadRule,
        anchor: WorldPos,
        units: &[UnitObservation],
        queries: &mut dyn BotQueries,
    ) -> Option<WorldPos> {
        if units.is_empty() {
            return None;
        }
        let now = frame.active_ticks;
        let hz = u64::from(frame.tick_hz).max(1);
        let arrive = rule.assemble_radius.max(MIN_ARRIVE);
        let arrive_squared = arrive * arrive;
        let mut state = self.sweeps.remove(&rule.key).unwrap_or_default();
        if let Some((goal, since)) = state.goal {
            if leg_is_over(units, goal, since, now, hz, arrive_squared) {
                state.visit(goal);
                state.goal = None;
            } else {
                self.sweeps.insert(rule.key.clone(), state);
                return Some(goal);
            }
        }
        let count = units.len() as f32;
        let centre = WorldPos {
            x: units.iter().map(|u| u.position.x).sum::<f32>() / count,
            y: units.iter().map(|u| u.position.y).sum::<f32>() / count,
        };
        let remembered = self.remembered_enemy_points(queries);
        let starts = self.enemy_start_points(queries);
        let step = rule
            .defend_radius
            .max(rule.assemble_radius * 2.0)
            .max(MIN_STEP);
        let lattice = lattice(
            remembered
                .iter()
                .chain(starts.iter())
                .copied()
                .chain([anchor, centre]),
            step,
        );
        let tiers = [remembered, starts, lattice];
        let mut chosen = nearest_unvisited(&tiers, centre, &state.visited, arrive_squared);
        if chosen.is_none() {
            // Every point is visited: start the round again.
            state.visited.clear();
            chosen = nearest_unvisited(&tiers, centre, &state.visited, arrive_squared);
        }
        state.goal = chosen.map(|point| (point, now));
        self.sweeps.insert(rule.key.clone(), state);
        chosen
    }

    /// The last places of the enemy units and buildings that the slot remembers. A neutral unit is
    /// not an enemy of the sweep (the army never marches to the last place of a creature).
    fn remembered_enemy_points(&mut self, queries: &mut dyn BotQueries) -> Vec<WorldPos> {
        let Some(QueryData::RememberedUnits(memory)) = self.collect(
            Query::RememberedUnits(UnitQuery {
                relation: SlotRelation::Enemy,
                content: Vec::new(),
                center: None,
                radius: None,
            }),
            queries,
        ) else {
            return Vec::new();
        };
        memory
            .rows
            .into_iter()
            .filter(|row| row.owner != turts_mod_api::NEUTRAL_OWNER)
            .map(|row| row.position)
            .collect()
    }

    /// All the enemy start locations, explored or not.
    fn enemy_start_points(&mut self, queries: &mut dyn BotQueries) -> Vec<WorldPos> {
        let Some(QueryData::StartLocations(starts)) = self.collect(
            Query::StartLocations(StartLocationQuery {
                relation: SlotRelation::Enemy,
            }),
            queries,
        ) else {
            return Vec::new();
        };
        starts.into_iter().map(|start| start.position).collect()
    }
}

/// True when the squad has done with the point: a unit is near it, the time is up, or every unit
/// stands with no order some time after the order (it arrived, or the order failed).
fn leg_is_over(
    units: &[UnitObservation],
    goal: WorldPos,
    since: u64,
    now: u64,
    hz: u64,
    arrive_squared: f32,
) -> bool {
    let age = now.saturating_sub(since);
    units
        .iter()
        .any(|u| distance(u.position, goal) <= arrive_squared)
        || age >= LEG_SECS * hz
        || (age >= 2 * hz
            && units.iter().all(|u| {
                u.own
                    .as_ref()
                    .is_none_or(|own| own.current_order.is_none() && own.queued_orders == 0)
            }))
}

/// The nearest point of the first tier that has a point with no visited point within the arrival radius.
fn nearest_unvisited(
    tiers: &[Vec<WorldPos>],
    centre: WorldPos,
    visited: &[WorldPos],
    arrive_squared: f32,
) -> Option<WorldPos> {
    tiers.iter().find_map(|tier| {
        tier.iter()
            .filter(|point| {
                !visited
                    .iter()
                    .any(|seen| distance(*seen, **point) <= arrive_squared)
            })
            .min_by(|a, b| {
                distance(centre, **a)
                    .total_cmp(&distance(centre, **b))
                    .then_with(|| a.x.total_cmp(&b.x))
                    .then_with(|| a.y.total_cmp(&b.y))
            })
            .copied()
    })
}

/// The points of a square lattice with this step over the box of `points`, widened by two steps on
/// each side (the public map facts give no map size, and the start locations of a map often lie on
/// one line). Coordinates stay at 0 or above. At most `MAX_LATTICE` points: a larger box gets a
/// wider step. The box has at least one point.
pub(super) fn lattice(points: impl Iterator<Item = WorldPos>, step: f32) -> Vec<WorldPos> {
    let (mut low, mut high) = (
        WorldPos {
            x: f32::MAX,
            y: f32::MAX,
        },
        WorldPos {
            x: f32::MIN,
            y: f32::MIN,
        },
    );
    for point in points.filter(|p| p.x.is_finite() && p.y.is_finite()) {
        low = WorldPos {
            x: low.x.min(point.x),
            y: low.y.min(point.y),
        };
        high = WorldPos {
            x: high.x.max(point.x),
            y: high.y.max(point.y),
        };
    }
    if low.x > high.x {
        return Vec::new();
    }
    let margin = 2.0 * step;
    let (x0, y0) = ((low.x - margin).max(0.0), (low.y - margin).max(0.0));
    let (x1, y1) = (high.x + margin, high.y + margin);
    let mut step = step;
    loop {
        let columns = ((x1 - x0) / step).floor() as usize + 1;
        let rows = ((y1 - y0) / step).floor() as usize + 1;
        if columns * rows <= MAX_LATTICE {
            return (0..rows)
                .flat_map(|row| {
                    (0..columns).map(move |column| WorldPos {
                        x: x0 + column as f32 * step,
                        y: y0 + row as f32 * step,
                    })
                })
                .collect();
        }
        step *= 1.5;
    }
}
