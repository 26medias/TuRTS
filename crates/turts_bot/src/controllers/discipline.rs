//! The stall breaker and the retreat of a squad (API 0.2.29). A squad rule without these fields
//! never reaches this code. Only the health of armed units in sight and of the own squad is read.
use super::*;

/// What a squad rule remembers between two decisions. Times are in active ticks of the bot.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SquadState {
    /// The squad has started an attack (it goes on below `min_units` while patience is on).
    attacking: bool,
    /// The attack was started by the patience, not by the size: the last resort. It does not retreat.
    committed: bool,
    /// When the squad last turned back.
    retreat_since: Option<u64>,
    /// When the squad last ended an attack or a retreat: the patience clock starts here.
    idle_since: u64,
}

impl StockController {
    /// True when the squad may go on to attack (or to walk to its target). False when it waits,
    /// or when this call already ordered a retreat.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn squad_may_act(
        &mut self,
        frame: &BotFrame<'_>,
        rule: &turts_mod_api::BotSquadRule,
        rank: usize,
        units: &[UnitObservation],
        anchor: &UnitObservation,
        min_units: usize,
        queries: &mut dyn BotQueries,
        out: &mut dyn ProposalSink,
    ) -> bool {
        let now = frame.active_ticks;
        let hz = u64::from(frame.tick_hz);
        let mut state = self
            .squad_states
            .get(&rule.key)
            .copied()
            .unwrap_or_default();
        let may = self.squad_decide(
            frame, rule, rank, units, anchor, min_units, now, hz, &mut state, queries, out,
        );
        self.squad_states.insert(rule.key.clone(), state);
        may
    }

    #[allow(clippy::too_many_arguments)]
    fn squad_decide(
        &mut self,
        frame: &BotFrame<'_>,
        rule: &turts_mod_api::BotSquadRule,
        rank: usize,
        units: &[UnitObservation],
        anchor: &UnitObservation,
        min_units: usize,
        now: u64,
        hz: u64,
        state: &mut SquadState,
        queries: &mut dyn BotQueries,
        out: &mut dyn ProposalSink,
    ) -> bool {
        // 1. A retreat in progress: walk home and hold, then start the clock again.
        if let Some(since) = state.retreat_since {
            let hold = rule
                .retreat
                .map_or(0, |retreat| u64::from(retreat.regroup_secs) * hz);
            if now < since.saturating_add(hold) {
                self.order_home(frame, rule, rank, units, anchor, out);
                return false;
            }
            state.retreat_since = None;
            state.attacking = false;
            state.committed = false;
            state.idle_since = now;
        }
        // 2. Is the squad attacking?
        let n = units.len();
        let acting = if rule.patience_secs > 0 {
            let patient = n >= rule.patience_min_units as usize
                && now.saturating_sub(state.idle_since) >= u64::from(rule.patience_secs) * hz;
            if !state.attacking {
                if n >= min_units || patient {
                    state.attacking = true;
                    state.committed = n < min_units;
                }
            } else if n < rule.patience_min_units as usize {
                // Nearly all dead: the attack is over, and the clock starts again.
                state.attacking = false;
                state.committed = false;
                state.idle_since = now;
            }
            state.attacking
        } else {
            n >= min_units
        };
        if !acting {
            return false;
        }
        // 3. Does the squad lose the fight?
        if let Some(retreat) = rule.retreat
            && n > 0
            && !state.committed
        {
            let Some(QueryData::Units(enemies)) = self.collect(
                Query::Units(UnitQuery {
                    relation: SlotRelation::Enemy,
                    content: Vec::new(),
                    center: None,
                    radius: None,
                }),
                queries,
            ) else {
                return true;
            };
            let count = n as f32;
            let centre = WorldPos {
                x: units.iter().map(|u| u.position.x).sum::<f32>() / count,
                y: units.iter().map(|u| u.position.y).sum::<f32>() / count,
            };
            let reach = retreat.enemy_radius * retreat.enemy_radius;
            let strength = |rows: &mut dyn Iterator<Item = &UnitObservation>| -> u64 {
                rows.filter(|u| {
                    !u.site
                        && u.capabilities.contains(&turts_mod_api::Capability::Weapon)
                        && distance(u.position, centre) <= reach
                })
                .map(|u| u.health.map_or(1, |(current, _)| current))
                .sum()
            };
            let own = strength(&mut units.iter());
            let foe = strength(&mut enemies.iter());
            if foe > 0
                && own.saturating_mul(100) < foe.saturating_mul(u64::from(retreat.strength_percent))
            {
                state.retreat_since = Some(now);
                state.attacking = false;
                self.order_home(frame, rule, rank, units, anchor, out);
                return false;
            }
        }
        true
    }

    /// Order the units that are not on their way home to walk to the anchor (the move order).
    fn order_home(
        &mut self,
        frame: &BotFrame<'_>,
        rule: &turts_mod_api::BotSquadRule,
        rank: usize,
        units: &[UnitObservation],
        anchor: &UnitObservation,
        out: &mut dyn ProposalSink,
    ) {
        let Some(order) = self.order(frame, &rule.move_order, BotTarget::Point(anchor.position))
        else {
            return;
        };
        let actors = ranked_sources(
            units
                .iter()
                .filter(|u| {
                    u.own.as_ref().is_some_and(|own| {
                        own.enabled
                            && own.queued_orders == 0
                            && own.current_order.as_ref() != Some(&order)
                    })
                })
                .cloned()
                .collect(),
            frame.limits.affected_units as usize,
        )
        .into_iter()
        .map(|u| u.unit)
        .collect::<Vec<_>>();
        if actors.is_empty() {
            return;
        }
        let _ = out.propose(Proposal {
            source_basis: self.basis.unwrap_or(frame.basis),
            task: TaskKey::new(&self.key, &rule.key, "squad"),
            actors,
            order,
            priority: rule.priority,
            goal_order: rank as u32,
        });
    }
}
