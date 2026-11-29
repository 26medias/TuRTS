//! Counter rules (API 0.2.29): what the slot has seen of the enemy raises a production target.
use super::*;

impl StockController {
    /// The enemy units of `contents` that the slot sees now or remembers, one count for each
    /// distinct unit. `None` while a query waits for budget.
    fn seen_counts(
        &mut self,
        contents: Vec<ContentId>,
        queries: &mut dyn BotQueries,
    ) -> Option<SeenCounts> {
        let filter = UnitQuery {
            relation: SlotRelation::Enemy,
            content: contents,
            center: None,
            radius: None,
        };
        let Some(QueryData::Units(visible)) = self.collect(Query::Units(filter.clone()), queries)
        else {
            return None;
        };
        let Some(QueryData::RememberedUnits(memory)) =
            self.collect(Query::RememberedUnits(filter), queries)
        else {
            return None;
        };
        let mut seen = SeenCounts::new();
        let mut counted = std::collections::BTreeSet::new();
        for row in visible.iter().filter(|u| !u.site) {
            if counted.insert(row.unit) {
                *seen.entry(row.content.clone()).or_default() += 1;
            }
        }
        for row in memory.rows.iter().filter(|u| !u.site) {
            if counted.insert(row.unit) {
                *seen.entry(row.content.clone()).or_default() += 1;
            }
        }
        Some(seen)
    }

    /// The count that a production target asks for now: its authored count, and what its counter
    /// rules add for the enemy units that the slot has seen. With no rule for the target it
    /// reads nothing. When a query waits for budget it asks for the authored count only.
    pub(super) fn target_count(
        &mut self,
        frame: &BotFrame<'_>,
        target: &turts_mod_api::BotProductionTarget,
        queries: &mut dyn BotQueries,
    ) -> u32 {
        let knowledge = &frame.profile.knowledge;
        let contents = counted_contents(knowledge, &target.key);
        if contents.is_empty() {
            return target.count;
        }
        match self.seen_counts(contents, queries) {
            Some(seen) => effective_target_count(knowledge, target, &seen),
            None => target.count,
        }
    }
}
