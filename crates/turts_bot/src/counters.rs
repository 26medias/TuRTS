//! Counter rules (API 0.2.29): the production targets that grow with the enemy unit types that the
//! slot has seen. The controller and the host verifier call the same function on the same kind of
//! facts, so the cap that the coordinator enforces follows the count that the controller asks for.
use std::collections::{BTreeMap, BTreeSet};
use turts_mod_api::{BotKnowledge, BotProductionTarget, ContentId};

/// How many distinct enemy units of each content type the slot has seen: in its sight now, or
/// remembered from its own earlier sight. A unit counts once.
pub type SeenCounts = BTreeMap<ContentId, u64>;

/// The unit types that the `seen_roles` of the counter rules of `target_key` list.
pub fn counted_contents(knowledge: &BotKnowledge, target_key: &str) -> Vec<ContentId> {
    let mut contents = BTreeSet::new();
    for counter in knowledge.counters.iter().filter(|c| c.target == target_key) {
        for role in knowledge
            .roles
            .iter()
            .filter(|role| counter.seen_roles.contains(&role.key))
        {
            for unit in &role.units {
                if let Ok(content) = ContentId::parse(unit) {
                    contents.insert(content);
                }
            }
        }
    }
    contents.into_iter().collect()
}

/// The count of a production target after its counter rules (never below the authored count, and
/// it saturates instead of overflowing).
pub fn effective_target_count(
    knowledge: &BotKnowledge,
    target: &BotProductionTarget,
    seen: &SeenCounts,
) -> u32 {
    let mut count = u64::from(target.count);
    for counter in knowledge.counters.iter().filter(|c| c.target == target.key) {
        let mut contents = BTreeSet::new();
        for role in knowledge
            .roles
            .iter()
            .filter(|role| counter.seen_roles.contains(&role.key))
        {
            for unit in &role.units {
                if let Ok(content) = ContentId::parse(unit) {
                    contents.insert(content);
                }
            }
        }
        let total: u64 = contents
            .iter()
            .map(|c| seen.get(c).copied().unwrap_or(0))
            .sum();
        let steps = total / u64::from(counter.per.max(1));
        count = count.saturating_add(
            steps
                .saturating_mul(u64::from(counter.add))
                .min(u64::from(counter.max_add)),
        );
    }
    u32::try_from(count).unwrap_or(u32::MAX)
}
