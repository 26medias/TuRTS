//! Squad target ranks use public geometry and content. Identifiers never choose a target.
use super::*;

impl StockController {
    pub(super) fn squads(
        &mut self,
        frame: &BotFrame<'_>,
        queries: &mut dyn BotQueries,
        out: &mut dyn ProposalSink,
    ) {
        for (rank, rule) in frame.profile.knowledge.squads.clone().iter().enumerate() {
            let Some(units) = self.units(frame, &rule.role, queries) else {
                continue;
            };
            let min_units = self.squad_min_units(frame, rule);
            // A rule with a patience or a retreat has its own state machine (`discipline.rs`).
            let disciplined = rule.patience_secs > 0 || rule.retreat.is_some();
            if !disciplined && units.len() < min_units {
                continue;
            }
            let Some(anchors) = self.units(frame, &rule.anchor_role, queries) else {
                continue;
            };
            let Some(anchor) = unique_first(anchors) else {
                continue;
            };
            if disciplined
                && !self.squad_may_act(frame, rule, rank, &units, &anchor, min_units, queries, out)
            {
                continue;
            }
            if units.is_empty() {
                continue;
            }
            let target_content: Vec<ContentId> = rule
                .target_roles
                .iter()
                .flat_map(|name| {
                    frame
                        .profile
                        .knowledge
                        .roles
                        .iter()
                        .filter(move |r| &r.key == name)
                        .flat_map(|r| r.units.iter())
                })
                .filter_map(|s| ContentId::parse(s).ok())
                .collect();
            let Some(QueryData::Units(mut targets)) = self.collect(
                Query::Units(UnitQuery {
                    relation: SlotRelation::Enemy,
                    content: target_content.clone(),
                    center: None,
                    radius: None,
                }),
                queries,
            ) else {
                continue;
            };
            targets.retain(|u| !u.site);
            // API 0.2.27 (G10): a neutral unit is an enemy of low priority. It is a target only when it
            // stands inside the defend radius of the anchor (a camp that threatens the base), and
            // every unit of a slot ranks before it.
            let defend = rule.defend_radius * rule.defend_radius;
            targets.retain(|u| {
                u.owner_slot != turts_mod_api::NEUTRAL_OWNER
                    || distance(anchor.position, u.position) <= defend
            });
            targets.sort_by(|a, b| target_rank(a, b, anchor.position, rule.defend_radius));
            // Equal ranks are refused, unless the profile lets the seed choose among them.
            let tied = targets.first().map_or(0, |first| {
                targets
                    .iter()
                    .take_while(|next| {
                        target_rank(first, next, anchor.position, rule.defend_radius)
                            == std::cmp::Ordering::Equal
                    })
                    .count()
            });
            // A squad with a patience never refuses to choose: a tie that the profile does not let the
            // seed break would leave it with no order for ever (API 0.2.36). The seed breaks it.
            let purpose = format!("target/{}", rule.key);
            let pick = self.tie_pick(frame, &purpose, tied).or_else(|| {
                (rule.patience_secs > 0).then(|| self.draw(frame, &purpose, tied as u64) as usize)
            });
            let Some(pick) = pick else {
                continue;
            };
            let target = targets.get(pick);
            let remembered = if target.is_none() {
                match self.collect(
                    Query::RememberedUnits(UnitQuery {
                        relation: SlotRelation::Enemy,
                        content: target_content,
                        center: None,
                        radius: None,
                    }),
                    queries,
                ) {
                    Some(QueryData::RememberedUnits(mut memory)) => {
                        // The army never marches to the last place of a neutral unit.
                        memory
                            .rows
                            .retain(|row| !row.site && row.owner != turts_mod_api::NEUTRAL_OWNER);
                        // The rank ends with the distance and both coordinates, so two rows with an equal
                        // rank stand at the same point (two trucks that stop on one spot are the case).
                        // Any of them gives the same destination: a tie is never "no target", and no
                        // identifier is read. The nearest row, then the lowest coordinates, win.
                        memory
                            .rows
                            .iter()
                            .min_by(|a, b| memory_rank(a, b, anchor.position))
                            .map(|row| row.position)
                    }
                    _ => None,
                }
            } else {
                None
            };
            // Industry practice (StarCraft, Age of Empires 2): a computer player that sees no
            // enemy walks to the map start locations that a person also knows, one by one.
            let remembered = if target.is_none() && remembered.is_none() && rule.search_starts {
                self.unexplored_start(anchor.position, queries)
            } else {
                remembered
            };
            // API 0.2.36: a squad with a patience that has no target and no start left to search
            // sweeps the map (`sweep.rs`). It never waits for ever with no order.
            let remembered = if target.is_none() && remembered.is_none() && rule.patience_secs > 0 {
                self.sweep_point(frame, rule, anchor.position, &units, queries)
            } else {
                remembered
            };
            let (binding, target) = match (target, remembered) {
                (Some(target), _) => (&rule.attack_order, BotTarget::Unit(target.unit)),
                (None, Some(point)) => (&rule.move_order, BotTarget::Point(point)),
                (None, None)
                    if units.iter().any(|u| {
                        distance(u.position, anchor.position)
                            > rule.assemble_radius * rule.assemble_radius
                    }) =>
                {
                    (&rule.move_order, BotTarget::Point(anchor.position))
                }
                (None, None) => continue,
            };
            if let Some(order) = self.order(frame, binding, target) {
                let _ = out.propose(Proposal {
                    source_basis: self.basis.unwrap_or(frame.basis),
                    task: TaskKey::new(&self.key, &rule.key, "squad"),
                    actors: ranked_sources(
                        units
                            .into_iter()
                            .filter(|u| {
                                u.own.as_ref().is_some_and(|own| {
                                    own.enabled
                                        && own.queued_orders == 0
                                        && own.current_order.as_ref() != Some(&order)
                                })
                            })
                            .collect(),
                        frame.limits.affected_units as usize,
                    )
                    .into_iter()
                    .map(|u| u.unit)
                    .collect(),
                    order,
                    priority: rule.priority,
                    goal_order: rank as u32,
                });
            }
        }
    }
}
impl StockController {
    /// The army size that starts the attack of a rule: `min_units`, changed by a seeded share of
    /// up to `variation.squad_size_percent` percent, and never below 1.
    pub(super) fn squad_min_units(
        &self,
        frame: &BotFrame<'_>,
        rule: &turts_mod_api::BotSquadRule,
    ) -> usize {
        let percent = u64::from(
            frame
                .profile
                .variation
                .squad_size_percent
                .min(MAX_VARIATION_PERCENT),
        );
        if percent == 0 {
            return rule.min_units as usize;
        }
        let factor =
            100 - percent + self.draw(frame, &format!("size/{}", rule.key), 2 * percent + 1);
        ((u64::from(rule.min_units) * factor + 50) / 100).max(1) as usize
    }

    /// The nearest enemy start location (to the anchor) that this slot has not explored.
    /// Distance, then coordinates, decide. A slot number or unit identifier never does.
    fn unexplored_start(
        &mut self,
        anchor: WorldPos,
        queries: &mut dyn BotQueries,
    ) -> Option<WorldPos> {
        let Some(QueryData::StartLocations(mut starts)) = self.collect(
            Query::StartLocations(StartLocationQuery {
                relation: SlotRelation::Enemy,
            }),
            queries,
        ) else {
            return None;
        };
        starts.retain(|start| !start.explored);
        starts.sort_by(|a, b| {
            distance(anchor, a.position)
                .total_cmp(&distance(anchor, b.position))
                .then_with(|| a.position.x.total_cmp(&b.position.x))
                .then_with(|| a.position.y.total_cmp(&b.position.y))
        });
        starts.first().map(|start| start.position)
    }
}
fn target_rank(
    a: &UnitObservation,
    b: &UnitObservation,
    anchor: WorldPos,
    defend_radius: f32,
) -> std::cmp::Ordering {
    let da = distance(anchor, a.position);
    let db = distance(anchor, b.position);
    let radius = defend_radius * defend_radius;
    fn coordinate(a: f32, b: f32) -> std::cmp::Ordering {
        if a == b {
            std::cmp::Ordering::Equal
        } else {
            a.total_cmp(&b)
        }
    }
    (a.owner_slot == turts_mod_api::NEUTRAL_OWNER)
        .cmp(&(b.owner_slot == turts_mod_api::NEUTRAL_OWNER))
        .then_with(|| (da > radius).cmp(&(db > radius)))
        .then_with(|| da.total_cmp(&db))
        .then_with(|| coordinate(a.position.x, b.position.x))
        .then_with(|| coordinate(a.position.y, b.position.y))
        .then_with(|| a.content.cmp(&b.content))
}

fn memory_rank(
    a: &turts_mod_api::RememberedUnit,
    b: &turts_mod_api::RememberedUnit,
    anchor: WorldPos,
) -> std::cmp::Ordering {
    let coordinate = |a: f32, b: f32| {
        if a == b {
            std::cmp::Ordering::Equal
        } else {
            a.total_cmp(&b)
        }
    };
    distance(anchor, a.position)
        .total_cmp(&distance(anchor, b.position))
        .then_with(|| coordinate(a.position.x, b.position.x))
        .then_with(|| coordinate(a.position.y, b.position.y))
        .then_with(|| a.content.cmp(&b.content))
        .then_with(|| b.last_seen_tick.cmp(&a.last_seen_tick))
}
