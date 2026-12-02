//! Placement rules and goal conditions (API 0.2.29). Both read only public facts through the
//! bounded queries of the slot, and both ask the engine's own placement check before an order.
use super::*;
use turts_mod_api::{
    BotCondition, BotPlaceAround, BotPlacement, BotToward, MAX_PLACEMENT_CANDIDATES,
};

/// The step between two rings of candidate points, in world units.
const RING_STEP: f32 = 3.0;
const OFFSETS: [(f32, f32); 8] = [
    (1., 0.),
    (0., 1.),
    (-1., 0.),
    (0., -1.),
    (1., 1.),
    (-1., 1.),
    (-1., -1.),
    (1., -1.),
];

/// The squared distance from a point to the nearest enemy start place; the same for every point when the map
/// has none (so that a tie rule that uses it changes nothing).
fn enemy_gap(starts: &[WorldPos], p: &WorldPos) -> f32 {
    starts
        .iter()
        .map(|t| distance(*p, *t))
        .fold(f32::INFINITY, f32::min)
}

/// A resource field that no unit of the covering role stands near: the position of one node.
type Field = WorldPos;

impl StockController {
    /// The nodes of `resources` with something left, in sight or remembered, that no own unit of
    /// `covered_by` stands within `radius` of. `None` while a query waits for budget.
    fn uncovered_fields(
        &mut self,
        frame: &BotFrame<'_>,
        resources: &[String],
        covered_by: &str,
        radius: f32,
        queries: &mut dyn BotQueries,
    ) -> Option<Vec<(Field, f32)>> {
        let content = resources
            .iter()
            .map(|s| ContentId::parse(s).ok())
            .collect::<Option<Vec<_>>>()?;
        let query = NodeQuery {
            resources: content,
            center: None,
            radius: None,
        };
        let Some(QueryData::Nodes(visible)) = self.collect(Query::Nodes(query.clone()), queries)
        else {
            return None;
        };
        let mut nodes = visible
            .iter()
            .filter(|n| n.remaining > 0)
            .map(|n| (n.node, n.position, n.radius))
            .collect::<Vec<_>>();
        let Some(QueryData::RememberedNodes(memory)) =
            self.collect(Query::RememberedNodes(query), queries)
        else {
            return None;
        };
        for row in memory.rows.iter().filter(|n| n.remaining > 0) {
            if !nodes.iter().any(|(id, _, _)| *id == row.node) {
                nodes.push((row.node, row.position, 1.5));
            }
        }
        let covering = self.units(frame, covered_by, queries)?;
        let limit = radius * radius;
        Some(
            nodes
                .into_iter()
                .filter(|(_, position, _)| {
                    covering
                        .iter()
                        .all(|unit| distance(unit.position, *position) > limit)
                })
                .map(|(_, position, size)| (position, size))
                .collect(),
        )
    }

    /// The public enemy start places. `None` while the query waits for budget (the caller asks again at the next
    /// decision).
    fn enemy_starts_or_wait(&mut self, queries: &mut dyn BotQueries) -> Option<Vec<WorldPos>> {
        match self.collect(
            Query::StartLocations(StartLocationQuery {
                relation: SlotRelation::Enemy,
            }),
            queries,
        ) {
            Some(QueryData::StartLocations(starts)) => {
                Some(starts.iter().map(|s| s.position).collect())
            }
            _ => None,
        }
    }

    /// The candidate points of a placement rule, ranked, at most `MAX_PLACEMENT_CANDIDATES`.
    /// `None` while a query waits for budget (the caller asks again at the next decision).
    fn rule_candidates(
        &mut self,
        frame: &BotFrame<'_>,
        actor: &UnitObservation,
        rule: &BotPlacement,
        queries: &mut dyn BotQueries,
    ) -> Option<Vec<WorldPos>> {
        // The enemy start places. A tie that no other rule breaks goes to the point that lies farther from
        // them ("behind" the base), so that two bases that mirror each other choose mirror points. An absolute
        // direction (the smaller x) gave the west base the room behind it and the east base the room in front of
        // it, where its next building stands (QA, 2026-12-01; docs/measurements/slot0.md).
        let enemy_starts = self.enemy_starts_or_wait(queries)?;
        // (centre, radius of the centre, number of rings)
        let mut centres: Vec<(WorldPos, f32, usize)> = Vec::new();
        match &rule.around {
            BotPlaceAround::Actor => centres.push((actor.position, actor.radius, 4)),
            BotPlaceAround::Role { role, reach } => {
                for unit in self.units(frame, role, queries)? {
                    let rings =
                        (((*reach - unit.radius) / RING_STEP).floor().max(1.0) as usize).min(6);
                    centres.push((unit.position, unit.radius, rings));
                }
            }
            BotPlaceAround::Field {
                resources,
                covered_by,
                radius,
            } => {
                let mut fields =
                    self.uncovered_fields(frame, resources, covered_by, *radius, queries)?;
                fields.sort_by(|a, b| {
                    distance(actor.position, a.0)
                        .total_cmp(&distance(actor.position, b.0))
                        .then_with(|| {
                            enemy_gap(&enemy_starts, &b.0)
                                .total_cmp(&enemy_gap(&enemy_starts, &a.0))
                        })
                        .then_with(|| a.0.x.total_cmp(&b.0.x))
                        .then_with(|| a.0.y.total_cmp(&b.0.y))
                });
                for (position, size) in fields.into_iter().take(3) {
                    centres.push((position, size, 2));
                }
            }
        }
        // The point that the ranking leans toward: an enemy start, or the nearest free field.
        let lean: Option<Vec<WorldPos>> = match &rule.toward {
            BotToward::Nothing => None,
            BotToward::Enemy => (!enemy_starts.is_empty()).then(|| enemy_starts.clone()),
            BotToward::Field {
                resources,
                covered_by,
                radius,
            } => {
                let fields =
                    self.uncovered_fields(frame, resources, covered_by, *radius, queries)?;
                if fields.is_empty() {
                    // No free field: the rule has no site (a forward building has no goal).
                    return Some(Vec::new());
                }
                Some(fields.into_iter().map(|(position, _)| position).collect())
            }
        };
        let node_points: Vec<WorldPos> = if rule.avoid_nodes > 0.0 {
            let Some(QueryData::Nodes(nodes)) = self.collect(
                Query::Nodes(NodeQuery {
                    resources: Vec::new(),
                    center: None,
                    radius: None,
                }),
                queries,
            ) else {
                return None;
            };
            nodes.iter().map(|n| n.position).collect()
        } else {
            Vec::new()
        };
        let mut apart: Vec<(Vec<WorldPos>, f32)> = Vec::new();
        for keep in &rule.keep_apart {
            let units = self.units(frame, &keep.role, queries)?;
            apart.push((units.iter().map(|u| u.position).collect(), keep.distance));
        }
        let mut points: Vec<WorldPos> = Vec::new();
        for (centre, size, rings) in centres {
            for ring in 1..=rings {
                for (x, y) in OFFSETS {
                    let d = size + RING_STEP * ring as f32;
                    points.push(WorldPos {
                        x: centre.x + x * d,
                        y: centre.y + y * d,
                    });
                }
            }
        }
        let avoid = rule.avoid_nodes * rule.avoid_nodes;
        points.retain(|p| {
            node_points.iter().all(|n| distance(*p, *n) >= avoid)
                && apart
                    .iter()
                    .all(|(units, gap)| units.iter().all(|u| distance(*p, *u) >= gap * gap))
        });
        let score = |p: &WorldPos| -> f32 {
            match &lean {
                Some(targets) => targets
                    .iter()
                    .map(|t| distance(*p, *t))
                    .fold(f32::INFINITY, f32::min),
                None => distance(actor.position, *p),
            }
        };
        let enemy_gap = |p: &WorldPos| enemy_gap(&enemy_starts, p);
        points.sort_by(|a, b| {
            score(a)
                .total_cmp(&score(b))
                .then_with(|| distance(actor.position, *a).total_cmp(&distance(actor.position, *b)))
                .then_with(|| enemy_gap(b).total_cmp(&enemy_gap(a)))
                .then_with(|| a.x.total_cmp(&b.x))
                .then_with(|| a.y.total_cmp(&b.y))
        });
        points.dedup();
        points.truncate(MAX_PLACEMENT_CANDIDATES);
        Some(points)
    }

    /// The site of a building. The default rule is a ring around the builder, nearest point
    /// first (the behaviour before API 0.2.29); a rule of the recipe binding changes the list of
    /// candidate points. The engine's placement check judges each point.
    pub(super) fn placement(
        &mut self,
        frame: &BotFrame<'_>,
        actor: &UnitObservation,
        recipe: &BotRecipeBinding,
        queries: &mut dyn BotQueries,
    ) -> Option<WorldPos> {
        let production = ContentId::parse(&recipe.recipe).ok()?;
        let key = (actor.unit, recipe.key.clone());
        let candidates: Vec<WorldPos> = if recipe.placement.is_default() {
            let enemy_starts = self.enemy_starts_or_wait(queries)?;
            let mut ring: Vec<(usize, WorldPos)> = (0..32)
                .map(|step| {
                    let (x, y) = OFFSETS[step % 8];
                    let distance = actor.radius + RING_STEP * (step / 8 + 1) as f32;
                    (
                        step / 8,
                        WorldPos {
                            x: actor.position.x + x * distance,
                            y: actor.position.y + y * distance,
                        },
                    )
                })
                .collect();
            // Ring by ring, nearest first, as before. Points that tie (the four on the axes of a ring, then the
            // four diagonals) go to the one farther from the enemy start, not to the one that the list names
            // first (+x), so that two bases that mirror each other choose mirror points. The sort is stable: with
            // no start place the order of the list stays.
            ring.sort_by(|(ra, a), (rb, b)| {
                ra.cmp(rb)
                    .then_with(|| {
                        distance(actor.position, *a).total_cmp(&distance(actor.position, *b))
                    })
                    .then_with(|| {
                        enemy_gap(&enemy_starts, b).total_cmp(&enemy_gap(&enemy_starts, a))
                    })
            });
            ring.into_iter().map(|(_, point)| point).collect()
        } else {
            self.rule_candidates(frame, actor, &recipe.placement, queries)?
        };
        if candidates.is_empty() {
            return None;
        }
        let mut step = self.placement_steps.get(&key).copied().unwrap_or(0) % candidates.len();
        for _ in 0..candidates.len() {
            let point = candidates[step];
            let query = Query::Placement(PlacementQuery {
                actor: actor.unit,
                production: production.clone(),
                point,
            });
            match self.collect(query, queries) {
                Some(QueryData::Placement(Advice::Known(PlacementAdvice::Allowed))) => {
                    self.placement_steps.remove(&key);
                    return Some(point);
                }
                None => {
                    self.placement_steps.insert(key, step);
                    return None;
                }
                _ => {
                    step = (step + 1) % candidates.len();
                    self.placement_steps.insert(key.clone(), step);
                }
            }
        }
        None
    }

    /// True when every condition holds. `false` while a query waits for budget.
    pub(super) fn conditions_hold(
        &mut self,
        frame: &BotFrame<'_>,
        conditions: &[BotCondition],
        queries: &mut dyn BotQueries,
    ) -> bool {
        for condition in conditions {
            let holds = match condition {
                BotCondition::RoleAtLeast { role, count } => frame
                    .role_counts
                    .iter()
                    .any(|r| &r.role == role && r.completed >= *count),
                BotCondition::RoleBelow { role, count } => frame
                    .role_counts
                    .iter()
                    .find(|r| &r.role == role)
                    .is_some_and(|r| r.completed < *count),
                BotCondition::StockAtLeast { resource, amount } => {
                    let Ok(resource) = ContentId::parse(resource) else {
                        return false;
                    };
                    let account = SpendKey {
                        endpoint: SourceEndpoint::SlotBalance(frame.actor.slot),
                        resource,
                    };
                    match self.collect(Query::Accounts(vec![account.clone()]), queries) {
                        Some(QueryData::Accounts(rows)) => rows
                            .iter()
                            .find(|row| row.account == account)
                            .is_some_and(|row| row.on_hand.saturating_sub(row.reserved) >= *amount),
                        _ => false,
                    }
                }
                BotCondition::FieldBelow {
                    resources,
                    near_role,
                    radius,
                    below,
                } => {
                    let Some(units) = self.units(frame, near_role, queries) else {
                        return false;
                    };
                    if units.is_empty() {
                        false
                    } else {
                        let Some(content) = resources
                            .iter()
                            .map(|s| ContentId::parse(s).ok())
                            .collect::<Option<Vec<_>>>()
                        else {
                            return false;
                        };
                        let query = NodeQuery {
                            resources: content,
                            center: None,
                            radius: None,
                        };
                        let Some(QueryData::Nodes(visible)) =
                            self.collect(Query::Nodes(query.clone()), queries)
                        else {
                            return false;
                        };
                        let Some(QueryData::RememberedNodes(memory)) =
                            self.collect(Query::RememberedNodes(query), queries)
                        else {
                            return false;
                        };
                        let limit = radius * radius;
                        let near =
                            |p: WorldPos| units.iter().any(|u| distance(u.position, p) <= limit);
                        let mut total: u64 = visible
                            .iter()
                            .filter(|n| near(n.position))
                            .map(|n| n.remaining)
                            .sum();
                        total += memory
                            .rows
                            .iter()
                            .filter(|n| near(n.position))
                            .filter(|n| !visible.iter().any(|v| v.node == n.node))
                            .map(|n| n.remaining)
                            .sum::<u64>();
                        total < *below
                    }
                }
            };
            if !holds {
                return false;
            }
        }
        true
    }
}
