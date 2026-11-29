//! Workers between resources (API 0.2.29): a `Gather` goal with a `workers` target keeps that many
//! units of its role on its resource. It reads only the orders of the own units and the nodes of
//! the slot's own knowledge. A unit identifier never decides: units are ranked by position.
use super::*;
use std::collections::BTreeMap;
use turts_mod_api::{BotGoal, BotGoalAction};

impl StockController {
    pub(super) fn gather_capped(
        &mut self,
        frame: &BotFrame<'_>,
        goal: &BotGoal,
        rank: usize,
        cap: u32,
        queries: &mut dyn BotQueries,
        out: &mut dyn ProposalSink,
    ) {
        let BotGoalAction::Gather {
            role,
            resource,
            order,
            ..
        } = &goal.action
        else {
            return;
        };
        let Some(units) = self.units(frame, role, queries) else {
            return;
        };
        let Ok(mine) = ContentId::parse(resource) else {
            return;
        };
        // The gather goals of this role: each resource once, with its target.
        let mut kinds: Vec<(ContentId, Option<u32>)> = Vec::new();
        for other in frame
            .profile
            .knowledge
            .opening
            .iter()
            .chain(&frame.profile.knowledge.recovery)
        {
            if let BotGoalAction::Gather {
                role: other_role,
                resource: other_resource,
                workers,
                ..
            } = &other.action
                && other_role == role
                && let Ok(content) = ContentId::parse(other_resource)
                && !kinds.iter().any(|(known, _)| *known == content)
            {
                kinds.push((content, *workers));
            }
        }
        // Which resource each known node holds, and the stands of this goal's resource.
        let mut node_resource: BTreeMap<NodeId, ContentId> = BTreeMap::new();
        let mut stands: Vec<(NodeId, WorldPos)> = Vec::new();
        for (content, _) in &kinds {
            let query = NodeQuery {
                resources: vec![content.clone()],
                center: None,
                radius: None,
            };
            let Some(QueryData::Nodes(nodes)) = self.collect(Query::Nodes(query.clone()), queries)
            else {
                return;
            };
            for node in &nodes {
                node_resource.insert(node.node, content.clone());
            }
            if *content == mine {
                stands = nodes
                    .iter()
                    .filter(|n| n.remaining > 0)
                    .map(|n| (n.node, n.position))
                    .collect();
                if stands.is_empty() {
                    let Some(QueryData::RememberedNodes(memory)) =
                        self.collect(Query::RememberedNodes(query), queries)
                    else {
                        return;
                    };
                    stands = memory
                        .rows
                        .iter()
                        .filter(|n| n.remaining > 0)
                        .map(|n| (n.node, n.position))
                        .collect();
                }
            }
        }
        if stands.is_empty() {
            return;
        }
        // The resource that a unit works on: the stand of its current gather order.
        let works_on = |unit: &UnitObservation| -> Option<&ContentId> {
            match unit.own.as_ref()?.current_order.as_ref()?.target {
                BotTarget::Node(node) => node_resource.get(&node),
                _ => None,
            }
        };
        let mut counts: BTreeMap<&ContentId, u32> = BTreeMap::new();
        for unit in &units {
            if let Some(content) = works_on(unit) {
                *counts.entry(content).or_default() += 1;
            }
        }
        let have = counts.get(&mine).copied().unwrap_or(0);
        if have >= cap {
            return;
        }
        let deficit = (cap - have) as usize;
        let nearest = |unit: &UnitObservation| {
            stands
                .iter()
                .map(|(_, at)| distance(unit.position, *at))
                .fold(f32::INFINITY, f32::min)
        };
        let ranked = |mut rows: Vec<UnitObservation>| -> Vec<UnitObservation> {
            rows.sort_by(|a, b| {
                nearest(a)
                    .total_cmp(&nearest(b))
                    .then_with(|| a.position.x.total_cmp(&b.position.x))
                    .then_with(|| a.position.y.total_cmp(&b.position.y))
            });
            // Units at one exact position cannot be told apart by anything public: refuse the group.
            let same = |a: &UnitObservation, b: &UnitObservation| a.position == b.position;
            let keep: Vec<bool> = (0..rows.len())
                .map(|i| {
                    (i == 0 || !same(&rows[i - 1], &rows[i]))
                        && (i + 1 == rows.len() || !same(&rows[i], &rows[i + 1]))
                })
                .collect();
            rows.into_iter()
                .zip(keep)
                .filter_map(|(row, keep)| keep.then_some(row))
                .collect()
        };
        let limit = deficit.min(frame.quota.proposals as usize);
        let mut chosen: Vec<UnitObservation> =
            ranked(units.iter().filter(|u| idle(u)).cloned().collect())
                .into_iter()
                .take(limit)
                .collect();
        if chosen.len() < deficit {
            // Too few idle units: one unit moves from a resource that has a surplus or no target.
            let surplus = |content: &ContentId| {
                kinds.iter().any(|(known, target)| {
                    known == content
                        && target
                            .is_none_or(|target| counts.get(content).copied().unwrap_or(0) > target)
                })
            };
            let donors = ranked(
                units
                    .iter()
                    .filter(|u| {
                        works_on(u).is_some_and(|content| *content != mine && surplus(content))
                    })
                    .filter(|u| {
                        u.own
                            .as_ref()
                            .is_some_and(|own| own.enabled && own.queued_orders == 0)
                    })
                    .cloned()
                    .collect(),
            );
            if let Some(donor) = donors.into_iter().next() {
                chosen.push(donor);
            }
        }
        self.send_gatherers(frame, goal, rank, order, &chosen, &stands, out);
    }
}
