#![cfg(test)]
use super::*;
use std::collections::VecDeque;
use turts_mod_api::{BotGoal, BotKnowledge, BotOrderBinding, BotQuota, BotRole, BotStartWhen};
fn id(s: &str) -> ContentId {
    ContentId::parse(s).unwrap()
}
fn unit(unit: u32, x: f32, y: f32) -> UnitObservation {
    UnitObservation {
        ground_elevation: None,
        unit,
        owner_slot: 0,
        content: id("fixture:worker"),
        position: WorldPos { x, y },
        radius: 0.5,
        capabilities: vec![],
        health: Some((10, 10)),
        site: false,
        own: Some(OwnUnitObservation {
            enabled: true,
            activity: OwnActivity::Idle,
            current_order: None,
            queued_orders: 0,
        }),
    }
}
fn controller() -> StockController {
    StockController {
        seed: 0,
        key: "policy".into(),
        policy: Policy::Economy,
        scans: vec![],
        basis: None,
        placement_steps: Default::default(),
        squad_states: Default::default(),
        sweeps: Default::default(),
    }
}
fn profile() -> BotDef {
    BotDef {
        id: "opponent".into(),
        name: "Opponent".into(),
        decision_ms: 1000,
        start_when: BotStartWhen::MatchRunning,
        variation: Default::default(),
        for_option: None,
        controllers: vec![],
        knowledge: BotKnowledge {
            roles: vec![BotRole {
                key: "workers".into(),
                units: vec!["fixture:worker".into()],
                requires: vec![],
            }],
            orders: vec![BotOrderBinding {
                key: "gather".into(),
                order: "fixture:gather".into(),
                actor_role: "workers".into(),
            }],
            recovery: vec![BotGoal {
                when: vec![],
                key: "harvest".into(),
                priority: 90,
                action: BotGoalAction::Gather {
                    role: "workers".into(),
                    resource: "fixture:ore".into(),
                    order: "gather".into(),
                    workers: None,
                },
            }],
            ..Default::default()
        },
    }
}
fn run(
    policy: &mut StockController,
    profile: &BotDef,
    queries: &mut dyn BotQueries,
) -> Vec<Proposal> {
    run_with_metadata(policy, profile, queries, 1, &[], &[])
}
fn run_with_metadata(
    policy: &mut dyn BotController,
    profile: &BotDef,
    queries: &mut dyn BotQueries,
    basis: BasisId,
    role_counts: &[RoleCount],
    supply: &[SupplyObservation],
) -> Vec<Proposal> {
    run_full(policy, profile, queries, basis, role_counts, supply, &[])
}
fn run_full(
    policy: &mut dyn BotController,
    profile: &BotDef,
    queries: &mut dyn BotQueries,
    basis: BasisId,
    role_counts: &[RoleCount],
    supply: &[SupplyObservation],
    researched: &[ContentId],
) -> Vec<Proposal> {
    run_at(
        policy,
        profile,
        queries,
        basis,
        role_counts,
        supply,
        researched,
        20,
    )
}
#[allow(clippy::too_many_arguments)]
fn run_at(
    policy: &mut dyn BotController,
    profile: &BotDef,
    queries: &mut dyn BotQueries,
    basis: BasisId,
    role_counts: &[RoleCount],
    supply: &[SupplyObservation],
    researched: &[ContentId],
    active_ticks: u64,
) -> Vec<Proposal> {
    let actor = BotActor {
        slot: 0,
        profile: id("fixture:opponent"),
    };
    let batch = ReconcileBatch {
        unapplied: vec![],
        watermark: Watermark {
            completed_tick: 1,
            revision: 1,
        },
        accounts: vec![],
        included: vec![],
        complete: true,
    };
    let frame = BotFrame {
        basis,
        accounting_basis: basis,
        completed_tick: 1,
        scheduler_tick: 1,
        active_ticks,
        actor: &actor,
        tick_hz: 20,
        phase: MatchPhase::Running,
        profile,
        quota: BotQuota {
            queries: 32,
            candidates: 4096,
            rows: 1024,
            proposals: 32,
        },
        limits: Default::default(),
        reconciliation: &batch,
        role_counts,
        supply,
        researched,
    };
    let mut sink = ProposalBuffer::new("policy", 32, 256);
    policy.step(&frame, queries, &mut sink);
    sink.into_proposals()
}
fn page(data: QueryData, state: PageState) -> Result<QueryPage, QueryError> {
    Ok(QueryPage {
        basis: 1,
        completed_tick: 1,
        data,
        state,
        coverage: Coverage::Complete,
        usage: Default::default(),
    })
}
struct Pages(VecDeque<Result<QueryPage, QueryError>>);
impl BotQueries for Pages {
    fn pin_basis(&mut self, _: BasisId) -> Result<(), QueryError> {
        Ok(())
    }
    fn release_basis(&mut self, _: BasisId) -> Result<(), QueryError> {
        Ok(())
    }
    fn query(&mut self, _: Query, _: Option<QueryCursor>, _: u32) -> Result<QueryPage, QueryError> {
        self.0.pop_front().expect("unexpected query")
    }
}
fn node(node: u32, x: f32, y: f32) -> NodeObservation {
    NodeObservation {
        node,
        content: id("fixture:vein"),
        item: id("fixture:ore"),
        position: WorldPos { x, y },
        radius: 1.,
        remaining: 100,
    }
}
#[test]
fn source_selection_uses_physical_position_and_refuses_exact_ties() {
    assert_eq!(
        unique_first(vec![unit(1, 8., 0.), unit(99, 2., 0.)])
            .unwrap()
            .unit,
        99
    );
    assert_eq!(
        unique_first(vec![unit(99, 8., 0.), unit(1, 2., 0.)])
            .unwrap()
            .unit,
        1
    );
    assert!(unique_first(vec![unit(1, 2., 0.), unit(99, 2., 0.)]).is_none());
}
#[test]
fn gathering_refuses_equal_distance_nodes_even_when_ids_are_inverted() {
    for nodes in [
        vec![node(1, -1., 0.), node(99, 1., 0.)],
        vec![node(99, -1., 0.), node(1, 1., 0.)],
    ] {
        let mut q = Pages(VecDeque::from([
            page(
                QueryData::Units(vec![unit(10, 0., 0.)]),
                PageState::Complete,
            ),
            page(QueryData::Nodes(nodes), PageState::Complete),
        ]));
        assert!(run(&mut controller(), &profile(), &mut q).is_empty());
    }
}
#[test]
fn gathering_keeps_existing_orders_and_never_moves_a_working_actor() {
    let mut worker = unit(10, 0., 0.);
    worker.own.as_mut().unwrap().activity = OwnActivity::Gathering;
    let mut q = Pages(VecDeque::from([
        page(QueryData::Units(vec![worker]), PageState::Complete),
        page(
            QueryData::Nodes(vec![node(20, 1., 0.)]),
            PageState::Complete,
        ),
    ]));
    assert!(run(&mut controller(), &profile(), &mut q).is_empty());
}
#[test]
fn incomplete_pages_never_choose_a_prefix_and_resume_on_the_pinned_cursor() {
    let mut policy = controller();
    let query = Query::Units(UnitQuery::own(vec![]));
    let cursor = QueryCursor { basis: 1, token: 7 };
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(1, 8., 0.)]),
            PageState::More(cursor),
        ),
        Err(QueryError::Budget),
    ]));
    assert!(policy.collect(query.clone(), &mut q).is_none());
    assert_eq!(policy.scans.len(), 1);
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![unit(99, 2., 0.)]),
        PageState::Complete,
    )]));
    let Some(QueryData::Units(rows)) = policy.collect(query, &mut q) else {
        panic!("complete scan")
    };
    assert_eq!(unique_first(rows).unwrap().unit, 99);
    assert!(policy.scans[0].complete.is_some());
}
#[test]
fn expired_selection_discards_its_prefix_without_proposing() {
    let mut policy = controller();
    let query = Query::Units(UnitQuery::own(vec![]));
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(1, 8., 0.)]),
            PageState::UnresolvedTie(QueryCursor { basis: 1, token: 7 }),
        ),
        Err(QueryError::Budget),
    ]));
    assert!(policy.collect(query.clone(), &mut q).is_none());
    let mut q = Pages(VecDeque::from([Err(QueryError::ExpiredBasis)]));
    assert!(policy.collect(query, &mut q).is_none());
    assert!(policy.scans.is_empty());
}
#[test]
fn factory_registration_is_profile_independent_and_rejects_unhandled_config() {
    let mut registry = ControllerRegistry::new();
    register_stock(&mut registry).unwrap();
    assert!(registry.contains(&id("engine:economy")));
    let mut instance = BotControllerDef {
        key: "economy".into(),
        factory: "engine:economy".into(),
        config: BotValue::Null,
        quota: Default::default(),
    };
    let factory = StockFactory(Policy::Economy);
    factory.validate(&profile(), &instance).unwrap();
    instance.config = BotValue::Bool(true);
    assert_eq!(
        factory
            .validate(&profile(), &instance)
            .unwrap_err()
            .field_path,
        "config"
    );
}

#[test]
fn completed_queries_remain_cached_while_a_later_selection_is_incomplete() {
    let mut policy = controller();
    let query = Query::Units(UnitQuery::own(vec![]));
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![unit(1, 0., 0.)]),
        PageState::Complete,
    )]));
    assert!(policy.collect(query.clone(), &mut q).is_some());
    let mut no_queries = Pages(VecDeque::new());
    assert!(policy.collect(query, &mut no_queries).is_some());
}

#[test]
fn later_query_resumes_its_old_basis_after_accounting_advances() {
    let mut policy = controller();
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(10, 0., 0.)]),
            PageState::Complete,
        ),
        Err(QueryError::Budget),
    ]));
    assert!(run(&mut policy, &profile(), &mut q).is_empty());
    assert_eq!(policy.basis, Some(1));
    // The completed actor page must not be re-read on the newer account basis.
    let mut q = Pages(VecDeque::from([page(
        QueryData::Nodes(vec![node(20, 1., 0.)]),
        PageState::Complete,
    )]));
    let proposals = run_with_metadata(&mut policy, &profile(), &mut q, 2, &[], &[]);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].source_basis, 1);
    assert!(policy.basis.is_none());
    assert!(policy.scans.is_empty());
}
fn recovery_profile() -> BotDef {
    let mut p = profile();
    p.knowledge.roles.push(BotRole {
        key: "trainers".into(),
        units: vec!["fixture:trainer".into()],
        requires: vec![],
    });
    p.knowledge.orders.push(BotOrderBinding {
        key: "train".into(),
        order: "fixture:produce".into(),
        actor_role: "trainers".into(),
    });
    p.knowledge.recipes.push(BotRecipeBinding {
        placement: Default::default(),
        key: "replacement".into(),
        recipe: "fixture:worker_recipe".into(),
        actor_role: "trainers".into(),
        order: "train".into(),
        kind: BotRecipeKind::Produce,
    });
    p.knowledge.recovery = vec![BotGoal {
        when: vec![],
        key: "restore_worker".into(),
        priority: 100,
        action: BotGoalAction::EnsureUnits {
            role: "workers".into(),
            count: 1,
            recipe: "replacement".into(),
        },
    }];
    p
}
#[test]
fn missing_gatherer_emits_an_ordinary_high_priority_replacement() {
    let mut trainer = unit(40, 2., 3.);
    trainer.content = id("fixture:trainer");
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![trainer]),
        PageState::Complete,
    )]));
    let proposals = run(&mut controller(), &recovery_profile(), &mut q);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].priority, 100);
    assert_eq!(proposals[0].actors, vec![40]);
    assert_eq!(proposals[0].order.content, id("fixture:produce"));
    assert_eq!(
        proposals[0].order.target,
        BotTarget::Content(id("fixture:worker_recipe"))
    );
}
#[test]
fn a_pending_paid_replacement_prevents_duplicate_recovery_proposals() {
    let mut q = Pages(VecDeque::new());
    let counts = [RoleCount {
        role: "workers".into(),
        completed: 0,
        pending: 1,
    }];
    assert!(
        run_with_metadata(
            &mut controller(),
            &recovery_profile(),
            &mut q,
            1,
            &counts,
            &[]
        )
        .is_empty()
    );
}
#[test]
fn pending_supply_provider_prevents_duplicate_construction_and_loss_replans() {
    let mut p = recovery_profile();
    p.knowledge.recovery[0].action = BotGoalAction::EnsureSupply {
        resource: "fixture:beds".into(),
        amount: 4,
        provider_role: "housing".into(),
        recipe: "replacement".into(),
        include_pending: false,
    };
    p.knowledge.recipes[0].kind = BotRecipeKind::Construct;
    let supply = [SupplyObservation {
        resource: id("fixture:beds"),
        provided: 0,
        consumed: 0,
        pending_provided: 0,
        pending_consumed: 0,
    }];
    let counts = [RoleCount {
        role: "housing".into(),
        completed: 0,
        pending: 1,
    }];
    let mut q = Pages(VecDeque::new());
    assert!(run_with_metadata(&mut controller(), &p, &mut q, 1, &counts, &supply).is_empty());
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(40, 2., 3.)]),
            PageState::Complete,
        ),
        // The default ring asks for the enemy start places first (the tie rule of QA lane "slot0", round 2).
        page(QueryData::StartLocations(vec![]), PageState::Complete),
        page(
            QueryData::Placement(Advice::Known(PlacementAdvice::Allowed)),
            PageState::Complete,
        ),
    ]));
    let proposals = run_with_metadata(&mut controller(), &p, &mut q, 1, &[], &supply);
    assert_eq!(proposals.len(), 1);
    assert!(matches!(
        proposals[0].order.target,
        BotTarget::ContentAtPoint { .. }
    ));
}

#[test]
fn actor_quota_never_chooses_one_coincident_source_by_storage_order() {
    for rows in [
        vec![unit(1, 0., 0.), unit(2, 0., 0.), unit(3, 2., 0.)],
        vec![unit(2, 0., 0.), unit(1, 0., 0.), unit(3, 2., 0.)],
    ] {
        let selected = ranked_sources(rows, 1);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].unit, 3);
    }
}
#[test]
fn large_squads_select_within_affected_unit_quota_by_physical_rank() {
    let rows = (0..300).map(|n| unit(300 - n, n as f32, 0.)).collect();
    let selected = ranked_sources(rows, 256);
    assert_eq!(selected.len(), 256);
    assert_eq!(selected.first().unwrap().unit, 300);
    assert_eq!(selected.last().unwrap().unit, 45);
}

fn squad_profile() -> BotDef {
    let mut p = profile();
    p.knowledge.roles.push(BotRole {
        key: "home".into(),
        units: vec!["fixture:home".into()],
        requires: vec![],
    });
    p.knowledge.orders.extend([
        BotOrderBinding {
            key: "attack".into(),
            order: "fixture:attack".into(),
            actor_role: "workers".into(),
        },
        BotOrderBinding {
            key: "move".into(),
            order: "fixture:move".into(),
            actor_role: "workers".into(),
        },
    ]);
    p.knowledge.squads = vec![turts_mod_api::BotSquadRule {
        key: "main".into(),
        role: "workers".into(),
        min_units: 1,
        anchor_role: "home".into(),
        attack_order: "attack".into(),
        move_order: "move".into(),
        defend_radius: 18.0,
        assemble_radius: 8.0,
        target_roles: vec![],
        priority: 50,
        search_starts: false,
        patience_secs: 0,
        patience_min_units: 1,
        retreat: None,
    }];
    p.controllers = vec![BotControllerDef {
        key: "policy".into(),
        factory: "engine:squads".into(),
        config: BotValue::Null,
        quota: turts_mod_api::BotQuota {
            queries: 8,
            candidates: 1024,
            rows: 256,
            proposals: 8,
        },
    }];
    p
}
fn squad_pages(targets: Vec<UnitObservation>) -> Pages {
    let mut home = unit(11, 54., 24.);
    home.content = id("fixture:home");
    Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(10, 50., 28.)]),
            PageState::Complete,
        ),
        page(QueryData::Units(vec![home]), PageState::Complete),
        page(QueryData::Units(targets), PageState::Complete),
    ]))
}
#[test]
fn equidistant_squad_targets_use_geometry_after_id_and_registration_inversion() {
    let p = squad_profile();
    let actor = BotActor {
        slot: 0,
        profile: id("fixture:opponent"),
    };
    for inverted_registry in [false, true] {
        for (lower_id, upper_id) in [(1, 99), (99, 1)] {
            for reverse_page in [false, true] {
                let mut registry = ControllerRegistry::new();
                let mut factories = [("squads", Policy::Squads), ("economy", Policy::Economy)];
                if inverted_registry {
                    factories.reverse();
                }
                for (name, policy) in factories {
                    registry
                        .register(
                            id(&format!("engine:{name}")),
                            std::sync::Arc::new(StockFactory(policy)),
                        )
                        .unwrap();
                }
                let mut controllers = registry
                    .activate(
                        &actor,
                        &p,
                        42,
                        turts_mod_api::BotQuota {
                            queries: 32,
                            candidates: 4096,
                            rows: 1024,
                            proposals: 32,
                        },
                    )
                    .unwrap();
                let mut lower = unit(lower_id, 14., 20.);
                lower.owner_slot = 1;
                lower.own = None;
                let mut upper = unit(upper_id, 14., 28.);
                upper.owner_slot = 1;
                upper.own = None;
                let mut rows = vec![lower, upper];
                if reverse_page {
                    rows.reverse();
                }
                let proposals = run_with_metadata(
                    controllers[0].controller.as_mut(),
                    &p,
                    &mut squad_pages(rows),
                    1,
                    &[],
                    &[],
                );
                assert_eq!(
                    proposals.len(),
                    1,
                    "a distinct equal-distance target must not freeze the squad"
                );
                assert_eq!(proposals[0].order.target, BotTarget::Unit(lower_id));
            }
        }
    }
}
/// The proposals of the squad rule for these target rows (the home is at 54, 24; the army at 50, 28).
fn squad_targets(rows: Vec<UnitObservation>) -> Vec<Proposal> {
    squad_targets_with_memory(rows, vec![])
}

fn squad_targets_with_memory(
    rows: Vec<UnitObservation>,
    remembered: Vec<turts_mod_api::RememberedUnit>,
) -> Vec<Proposal> {
    let p = squad_profile();
    let actor = BotActor {
        slot: 0,
        profile: id("fixture:opponent"),
    };
    let mut registry = ControllerRegistry::new();
    registry
        .register(
            id("engine:squads"),
            std::sync::Arc::new(StockFactory(Policy::Squads)),
        )
        .unwrap();
    let mut controllers = registry
        .activate(
            &actor,
            &p,
            42,
            turts_mod_api::BotQuota {
                queries: 32,
                candidates: 4096,
                rows: 1024,
                proposals: 32,
            },
        )
        .unwrap();
    run_with_metadata(
        controllers[0].controller.as_mut(),
        &p,
        &mut {
            let mut pages = squad_pages(rows);
            pages.0.push_back(page(
                QueryData::RememberedUnits(RememberedRows {
                    rows: remembered,
                    retention_truncated: false,
                }),
                PageState::Complete,
            ));
            pages
        },
        1,
        &[],
        &[],
    )
}

fn neutral_unit(id: u32, x: f32, y: f32) -> UnitObservation {
    let mut row = unit(id, x, y);
    row.owner_slot = turts_mod_api::NEUTRAL_OWNER;
    row.own = None;
    row
}

/// API 0.2.27 (G10): a neutral unit is an enemy of low priority. Red when the rank puts the near
/// neutral unit before the far unit of a slot, when a far neutral unit draws the army away from its
/// base, or when a neutral unit inside the defend radius is not a target at all.
#[test]
fn a_neutral_unit_is_a_target_of_low_priority_inside_the_defend_radius_only() {
    // A wolf at 4.5 m from the home and an enemy of slot 1 at 40 m: the slot unit comes first.
    let mut enemy = unit(5, 14., 20.);
    enemy.owner_slot = 1;
    enemy.own = None;
    let proposals = squad_targets(vec![neutral_unit(6, 56., 26.), enemy]);
    assert_eq!(proposals.len(), 1);
    assert_eq!(
        proposals[0].order.target,
        BotTarget::Unit(5),
        "a slot unit ranks before a neutral one"
    );
    // Only a wolf inside the defend radius (18 m): the army defends against it.
    let proposals = squad_targets(vec![neutral_unit(6, 56., 26.)]);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].order.target, BotTarget::Unit(6));
    // Only a wolf far away (outside the defend radius): the army stays home.
    assert!(squad_targets(vec![neutral_unit(6, 14., 20.)]).is_empty());
    // A remembered neutral unit never draws the army out of the base.
    let remembered = turts_mod_api::RememberedUnit {
        unit: 6,
        content: id("fixture:unit"),
        owner: turts_mod_api::NEUTRAL_OWNER,
        position: WorldPos { x: 14., y: 20. },
        facing: None,
        site: false,
        last_seen_tick: 1,
        ground_elevation: None,
    };
    assert!(squad_targets_with_memory(vec![], vec![remembered]).is_empty());
}

#[test]
fn complete_physical_target_ties_remain_refused_with_inverted_ids() {
    for ids in [[1, 99], [99, 1]] {
        let rows = ids
            .into_iter()
            .map(|id| {
                let mut target = unit(id, 14., 20.);
                target.owner_slot = 1;
                target.own = None;
                target
            })
            .collect();
        let mut controller = controller();
        controller.policy = Policy::Squads;
        assert!(run(&mut controller, &squad_profile(), &mut squad_pages(rows)).is_empty());
    }
}

#[test]
fn squad_scouts_complete_remembered_pages_as_points_and_never_reuses_stale_ids() {
    fn memory(unit: u32, x: f32) -> turts_mod_api::RememberedUnit {
        turts_mod_api::RememberedUnit {
            ground_elevation: None,
            unit,
            content: id("fixture:enemy"),
            owner: 1,
            position: WorldPos { x, y: 24.0 },
            facing: None,
            site: false,
            last_seen_tick: 1,
        }
    }
    for invert in [false, true] {
        let mut controller = controller();
        controller.policy = Policy::Squads;
        let mut queries = squad_pages(vec![]);
        let first = if invert {
            memory(99, 60.0)
        } else {
            memory(1, 60.0)
        };
        let second = if invert {
            memory(1, 70.0)
        } else {
            memory(99, 70.0)
        };
        queries.0.extend([
            page(
                QueryData::RememberedUnits(RememberedRows {
                    rows: vec![first],
                    retention_truncated: true,
                }),
                PageState::More(QueryCursor { basis: 1, token: 1 }),
            ),
            page(
                QueryData::RememberedUnits(RememberedRows {
                    rows: vec![second],
                    retention_truncated: true,
                }),
                PageState::Complete,
            ),
        ]);
        let proposals = run(&mut controller, &squad_profile(), &mut queries);
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].order.content, id("fixture:move"));
        assert_eq!(
            proposals[0].order.target,
            BotTarget::Point(WorldPos { x: 60.0, y: 24.0 })
        );
    }
    let mut controller = controller();
    controller.policy = Policy::Squads;
    let mut queries = squad_pages(vec![]);
    queries.0.extend([
        page(
            QueryData::RememberedUnits(RememberedRows {
                rows: vec![memory(1, 60.0)],
                retention_truncated: false,
            }),
            PageState::More(QueryCursor { basis: 1, token: 1 }),
        ),
        Err(QueryError::Budget),
    ]);
    assert!(
        run(&mut controller, &squad_profile(), &mut queries).is_empty(),
        "an incomplete memory prefix cannot choose a scout destination"
    );
}

fn start(slot: u8, x: f32, y: f32, explored: bool) -> StartLocationObservation {
    StartLocationObservation {
        slot,
        position: WorldPos { x, y },
        explored,
    }
}
fn search_profile(search_starts: bool) -> BotDef {
    let mut p = squad_profile();
    p.knowledge.squads[0].search_starts = search_starts;
    p
}
/// Pages for a squad that sees and remembers no enemy, then the start locations.
fn search_pages(starts: Vec<StartLocationObservation>) -> Pages {
    let mut pages = squad_pages(vec![]);
    pages.0.extend([
        page(
            QueryData::RememberedUnits(RememberedRows {
                rows: vec![],
                retention_truncated: false,
            }),
            PageState::Complete,
        ),
        page(QueryData::StartLocations(starts), PageState::Complete),
    ]);
    pages
}

/// Red when `unexplored_start` is missing: the squad then stays home and no order is proposed.
#[test]
fn a_ready_squad_with_no_enemy_walks_to_the_nearest_unexplored_enemy_start() {
    // The anchor is at (54, 24). The explored start at (60, 24) is the nearest of all.
    let starts = vec![
        start(1, 120., 24., false),
        start(1, 60., 24., true),
        start(1, 90., 24., false),
    ];
    for reverse in [false, true] {
        let mut rows = starts.clone();
        if reverse {
            rows.reverse();
        }
        let mut controller = controller();
        controller.policy = Policy::Squads;
        let proposals = run(
            &mut controller,
            &search_profile(true),
            &mut search_pages(rows),
        );
        assert_eq!(proposals.len(), 1, "reverse={reverse}");
        assert_eq!(proposals[0].order.content, id("fixture:move"));
        assert_eq!(
            proposals[0].order.target,
            BotTarget::Point(WorldPos { x: 90., y: 24. })
        );
    }
}

/// Red when the rule field is ignored: a profile without `search_starts` must not move.
#[test]
fn a_squad_rule_without_search_starts_does_not_read_start_locations() {
    let mut controller = controller();
    controller.policy = Policy::Squads;
    let mut pages = squad_pages(vec![]);
    pages.0.push_back(page(
        QueryData::RememberedUnits(RememberedRows {
            rows: vec![],
            retention_truncated: false,
        }),
        PageState::Complete,
    ));
    // No start-location page is queued: a query for one would panic with "unexpected query".
    assert!(run(&mut controller, &search_profile(false), &mut pages).is_empty());
}

/// When every enemy start is explored and nothing is seen, the squad does not walk again.
#[test]
fn a_squad_with_every_enemy_start_explored_proposes_nothing() {
    let mut controller = controller();
    controller.policy = Policy::Squads;
    let rows = vec![start(1, 90., 24., true), start(1, 120., 24., true)];
    assert!(
        run(
            &mut controller,
            &search_profile(true),
            &mut search_pages(rows)
        )
        .is_empty()
    );
}

/// A seen enemy keeps the attack order of today. No start-location query is made.
#[test]
fn a_seen_enemy_is_attacked_before_any_start_is_searched() {
    let mut enemy = unit(77, 70., 24.);
    enemy.owner_slot = 1;
    enemy.own = None;
    let mut controller = controller();
    controller.policy = Policy::Squads;
    let proposals = run(
        &mut controller,
        &search_profile(true),
        &mut squad_pages(vec![enemy]),
    );
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].order.content, id("fixture:attack"));
    assert_eq!(proposals[0].order.target, BotTarget::Unit(77));
}

/// Two starts at one distance: the coordinates decide, never the slot number.
#[test]
fn equidistant_unexplored_starts_are_ranked_by_coordinates_not_slot() {
    for slots in [(1, 0), (0, 1)] {
        let rows = vec![
            start(slots.0, 54., 4., false),
            start(slots.1, 54., 44., false),
        ];
        let mut controller = controller();
        controller.policy = Policy::Squads;
        let proposals = run(
            &mut controller,
            &search_profile(true),
            &mut search_pages(rows),
        );
        assert_eq!(
            proposals[0].order.target,
            BotTarget::Point(WorldPos { x: 54., y: 4. })
        );
    }
}

/// A page that is not complete cannot pick a destination.
#[test]
fn an_incomplete_start_location_page_selects_nothing() {
    let mut controller = controller();
    controller.policy = Policy::Squads;
    let mut pages = squad_pages(vec![]);
    pages.0.extend([
        page(
            QueryData::RememberedUnits(RememberedRows {
                rows: vec![],
                retention_truncated: false,
            }),
            PageState::Complete,
        ),
        page(
            QueryData::StartLocations(vec![start(1, 90., 24., false)]),
            PageState::More(QueryCursor { basis: 1, token: 1 }),
        ),
        Err(QueryError::Budget),
    ]);
    assert!(run(&mut controller, &search_profile(true), &mut pages).is_empty());
}

// --- Seeded variation (API 0.2.23, BotDef::variation) ---------------------------------------

fn seeded(seed: u64) -> StockController {
    let mut controller = controller();
    controller.seed = seed;
    controller
}
fn squad_controller(seed: u64) -> StockController {
    let mut controller = seeded(seed);
    controller.policy = Policy::Squads;
    controller
}
fn tied_targets() -> Vec<UnitObservation> {
    [1, 99, 7]
        .into_iter()
        .map(|id| {
            let mut target = unit(id, 14., 20.);
            target.owner_slot = 1;
            target.own = None;
            target
        })
        .collect()
}
fn actor() -> BotActor {
    BotActor {
        slot: 0,
        profile: id("fixture:opponent"),
    }
}
fn frame_for<'a>(
    profile: &'a BotDef,
    actor: &'a BotActor,
    batch: &'a ReconcileBatch,
) -> BotFrame<'a> {
    BotFrame {
        basis: 1,
        accounting_basis: 1,
        completed_tick: 1,
        scheduler_tick: 1,
        active_ticks: 20,
        actor,
        tick_hz: 20,
        phase: MatchPhase::Running,
        profile,
        quota: BotQuota {
            queries: 32,
            candidates: 4096,
            rows: 1024,
            proposals: 32,
        },
        limits: Default::default(),
        reconciliation: batch,
        role_counts: &[],
        supply: &[],
        researched: &[],
    }
}
fn empty_batch() -> ReconcileBatch {
    ReconcileBatch {
        unapplied: vec![],
        watermark: Watermark {
            completed_tick: 1,
            revision: 1,
        },
        accounts: vec![],
        included: vec![],
        complete: true,
    }
}

/// With no variation in the profile, the seed changes nothing: the army size is the authored one
/// and no controller waits. Red when the default profile reads the seed (every recorded match
/// would change).
#[test]
fn a_profile_with_no_variation_ignores_the_seed() {
    let profile = squad_profile();
    let (actor, batch) = (actor(), empty_batch());
    let frame = frame_for(&profile, &actor, &batch);
    let rule = &profile.knowledge.squads[0];
    for seed in 0..32 {
        let controller = seeded(seed);
        assert_eq!(
            controller.squad_min_units(&frame, rule),
            rule.min_units as usize
        );
        assert_eq!(controller.start_delay_ticks(&frame), 0);
        assert_eq!(controller.tie_pick(&frame, "x", 3), None);
    }
}

/// The army size stays in its bounds, is never 0, is the same for the same seed, and differs for
/// different seeds. Red when the seed is not read, when the bound is wrong, or when the draw is
/// not a function of the seed.
#[test]
fn the_squad_size_varies_inside_its_bounds_and_repeats_for_a_seed() {
    let mut profile = squad_profile();
    profile.knowledge.squads[0].min_units = 16;
    profile.variation.squad_size_percent = 25;
    let (actor, batch) = (actor(), empty_batch());
    let frame = frame_for(&profile, &actor, &batch);
    let rule = &profile.knowledge.squads[0];
    let sizes: Vec<usize> = (0..64)
        .map(|seed| seeded(seed).squad_min_units(&frame, rule))
        .collect();
    assert!(
        sizes.iter().all(|size| (12..=20).contains(size)),
        "{sizes:?}"
    );
    assert!(
        sizes
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= 4,
        "{sizes:?}"
    );
    let again: Vec<usize> = (0..64)
        .map(|seed| seeded(seed).squad_min_units(&frame, rule))
        .collect();
    assert_eq!(sizes, again);
    // A squad of 1 never becomes 0.
    let mut profile = squad_profile();
    profile.variation.squad_size_percent = 50;
    let frame = frame_for(&profile, &actor, &batch);
    assert!(
        (0..64).all(|seed| seeded(seed).squad_min_units(&frame, &profile.knowledge.squads[0]) >= 1)
    );
}

/// The start delay stays below the limit of the profile and is a function of the seed. Red when
/// the delay is not bounded by `start_delay_ms`.
#[test]
fn the_start_delay_is_bounded_and_repeats_for_a_seed() {
    let mut profile = profile();
    profile.variation.start_delay_ms = 5_000;
    let (actor, batch) = (actor(), empty_batch());
    let frame = frame_for(&profile, &actor, &batch);
    let delays: Vec<u64> = (0..64)
        .map(|seed| seeded(seed).start_delay_ticks(&frame))
        .collect();
    assert!(
        delays.iter().all(|delay| *delay <= 100),
        "5 s at 20 ticks: {delays:?}"
    );
    assert!(
        delays
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= 8,
        "{delays:?}"
    );
    assert_eq!(
        delays,
        (0..64)
            .map(|seed| seeded(seed).start_delay_ticks(&frame))
            .collect::<Vec<_>>()
    );
}

/// A controller that has not waited long enough proposes nothing, and proposes after the wait.
/// Red when the delay is drawn but not applied in `step`.
#[test]
fn a_controller_waits_for_its_seeded_start_delay() {
    let mut delayed = profile();
    delayed.variation.start_delay_ms = 60_000;
    let seed = (0..64)
        .find(|seed| {
            let (actor, batch) = (actor(), empty_batch());
            seeded(*seed).start_delay_ticks(&frame_for(&delayed, &actor, &batch)) > 20
        })
        .expect("a seed with a wait of more than one second");
    let queries = || {
        Pages(VecDeque::from([
            page(
                QueryData::Units(vec![unit(10, 0., 0.)]),
                PageState::Complete,
            ),
            page(QueryData::Nodes(vec![node(1, 1., 0.)]), PageState::Complete),
        ]))
    };
    // The helper `run` gives the controller 20 active ticks.
    assert!(run(&mut seeded(seed), &delayed, &mut queries()).is_empty());
    assert!(!run(&mut seeded(seed), &profile(), &mut queries()).is_empty());
}

/// Equal targets: refused by default, chosen by the seed when the profile says so; each target is
/// chosen by some seed and the same seed always gives the same one. Red when the tie is still
/// refused with `choose_ties`, or when the identifier of the unit picks the target.
#[test]
fn equal_squad_targets_are_chosen_by_the_seed_only_when_the_profile_asks() {
    let plain = squad_profile();
    assert!(
        run(
            &mut squad_controller(1),
            &plain,
            &mut squad_pages(tied_targets())
        )
        .is_empty()
    );
    let mut chosen = squad_profile();
    chosen.variation.choose_ties = true;
    let attacked = |seed| {
        let proposals = run(
            &mut squad_controller(seed),
            &chosen,
            &mut squad_pages(tied_targets()),
        );
        assert_eq!(proposals.len(), 1, "seed {seed}");
        match &proposals[0].order.target {
            BotTarget::Unit(unit) => *unit,
            other => panic!("not an attack: {other:?}"),
        }
    };
    let picks: std::collections::BTreeSet<u32> = (0..64).map(attacked).collect();
    assert_eq!(
        picks,
        [1, 7, 99].into_iter().collect(),
        "each equal target is chosen by some seed"
    );
    assert_eq!(
        (0..64).map(attacked).collect::<Vec<_>>(),
        (0..64).map(attacked).collect::<Vec<_>>()
    );
}

/// The same for the nodes of a gather goal.
#[test]
fn equal_distance_nodes_are_chosen_by_the_seed_only_when_the_profile_asks() {
    let queries = || {
        Pages(VecDeque::from([
            page(
                QueryData::Units(vec![unit(10, 0., 0.)]),
                PageState::Complete,
            ),
            page(
                QueryData::Nodes(vec![node(1, -1., 0.), node(99, 1., 0.)]),
                PageState::Complete,
            ),
        ]))
    };
    let mut chosen = profile();
    chosen.variation.choose_ties = true;
    let picks: std::collections::BTreeSet<_> = (0..64)
        .flat_map(|seed| run(&mut seeded(seed), &chosen, &mut queries()))
        .map(|proposal| format!("{:?}", proposal.order.target))
        .collect();
    assert_eq!(
        picks.len(),
        2,
        "both nodes are chosen by some seed: {picks:?}"
    );
    assert!(run(&mut seeded(3), &profile(), &mut queries()).is_empty());
}

fn remembered(node: u32, x: f32, y: f32, remaining: u64) -> turts_mod_api::RememberedNode {
    turts_mod_api::RememberedNode {
        node,
        content: id("fixture:vein"),
        position: WorldPos { x, y },
        remaining,
        last_seen_tick: 7,
    }
}
fn memory(rows: Vec<turts_mod_api::RememberedNode>) -> Result<QueryPage, QueryError> {
    page(
        QueryData::RememberedNodes(RememberedRows {
            rows,
            retention_truncated: false,
        }),
        PageState::Complete,
    )
}
/// No stand in sight holds anything: the idle worker takes the nearest remembered stand that was
/// last seen with something in it. Red without the memory: no proposal at all.
#[test]
fn gathering_goes_to_the_nearest_remembered_stand_when_none_in_sight_has_anything() {
    let mut empty = node(20, 1., 0.);
    empty.remaining = 0;
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(10, 0., 0.)]),
            PageState::Complete,
        ),
        page(QueryData::Nodes(vec![empty]), PageState::Complete),
        memory(vec![
            remembered(30, 50., 0., 70),
            remembered(31, 10., 0., 0),
            remembered(32, 20., 0., 5),
        ]),
    ]));
    let proposals = run(&mut controller(), &profile(), &mut q);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].actors, vec![10]);
    assert_eq!(proposals[0].order.target, BotTarget::Node(32));
}
/// A stand in sight with something left wins over a nearer memory, and the memory is not even
/// asked for (the fake has no third page: a query for it panics).
#[test]
fn gathering_does_not_read_the_memory_while_a_stand_in_sight_has_something() {
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(10, 0., 0.)]),
            PageState::Complete,
        ),
        page(
            QueryData::Nodes(vec![node(20, 30., 0.)]),
            PageState::Complete,
        ),
    ]));
    let proposals = run(&mut controller(), &profile(), &mut q);
    assert_eq!(proposals[0].order.target, BotTarget::Node(20));
}
/// A memory of an empty stand sends nobody.
#[test]
fn gathering_ignores_remembered_stands_that_were_empty_when_last_seen() {
    let mut q = Pages(VecDeque::from([
        page(
            QueryData::Units(vec![unit(10, 0., 0.)]),
            PageState::Complete,
        ),
        page(QueryData::Nodes(vec![]), PageState::Complete),
        memory(vec![remembered(31, 10., 0., 0)]),
    ]));
    assert!(run(&mut controller(), &profile(), &mut q).is_empty());
}

/// A profile with one research station role and the goal Research (API 0.2.29).
fn research_profile() -> BotDef {
    let mut p = profile();
    p.knowledge.roles.push(BotRole {
        key: "labs".into(),
        units: vec!["fixture:lab".into()],
        requires: vec![],
    });
    p.knowledge.orders.push(BotOrderBinding {
        key: "research".into(),
        order: "fixture:order_research".into(),
        actor_role: "labs".into(),
    });
    p.knowledge.recipes.push(BotRecipeBinding {
        placement: Default::default(),
        key: "upgrade".into(),
        recipe: "fixture:sharper".into(),
        actor_role: "labs".into(),
        order: "research".into(),
        kind: BotRecipeKind::Research,
    });
    p.knowledge.recovery = vec![BotGoal {
        when: vec![],
        key: "get_upgrade".into(),
        priority: 80,
        action: BotGoalAction::Research {
            recipe: "upgrade".into(),
        },
    }];
    p
}
fn lab(unit_id: u32, activity: OwnActivity) -> UnitObservation {
    let mut row = unit(unit_id, 4., 4.);
    row.content = id("fixture:lab");
    row.own.as_mut().unwrap().activity = activity;
    row
}
/// Red when the goal Research proposes nothing (for example when `build` has no Research arm).
#[test]
fn an_idle_station_gets_an_ordinary_content_order_for_the_technology() {
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![lab(11, OwnActivity::Idle)]),
        PageState::Complete,
    )]));
    let proposals = run(&mut controller(), &research_profile(), &mut q);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].actors, vec![11]);
    assert_eq!(proposals[0].order.content, id("fixture:order_research"));
    assert_eq!(
        proposals[0].order.target,
        BotTarget::Content(id("fixture:sharper"))
    );
    assert_eq!(proposals[0].priority, 80);
}
/// Red when the controller asks again for a technology that the slot has already: the engine
/// would refuse it with `already_researched` at every decision.
#[test]
fn a_researched_technology_is_not_ordered_again() {
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![lab(11, OwnActivity::Idle)]),
        PageState::Complete,
    )]));
    let done = [id("fixture:sharper")];
    let proposals = run_full(
        &mut controller(),
        &research_profile(),
        &mut q,
        1,
        &[],
        &[],
        &done,
    );
    assert!(proposals.is_empty());
}
/// A station that works (a running research job) is not idle: no second order for it.
#[test]
fn a_working_station_is_left_alone() {
    let mut q = Pages(VecDeque::from([page(
        QueryData::Units(vec![lab(11, OwnActivity::Working)]),
        PageState::Complete,
    )]));
    assert!(run(&mut controller(), &research_profile(), &mut q).is_empty());
}

// ---- API 0.2.29: placement rules and goal conditions ----

/// A fake host that answers each query from a small table, so that the order of the queries of
/// a controller does not matter. A placement query is answered by `allow`.
struct Table {
    units: Vec<UnitObservation>,
    nodes: Vec<NodeObservation>,
    starts: Vec<StartLocationObservation>,
    accounts: Vec<AccountObservation>,
    remembered: Vec<turts_mod_api::RememberedUnit>,
    allow: Box<dyn Fn(WorldPos) -> bool>,
    asked: Vec<WorldPos>,
}
impl Table {
    fn new() -> Self {
        Self {
            units: vec![],
            nodes: vec![],
            starts: vec![],
            accounts: vec![],
            remembered: vec![],
            allow: Box::new(|_| true),
            asked: vec![],
        }
    }
}
impl BotQueries for Table {
    fn pin_basis(&mut self, _: BasisId) -> Result<(), QueryError> {
        Ok(())
    }
    fn release_basis(&mut self, _: BasisId) -> Result<(), QueryError> {
        Ok(())
    }
    fn query(&mut self, q: Query, _: Option<QueryCursor>, _: u32) -> Result<QueryPage, QueryError> {
        let data = match q {
            Query::Units(filter) => QueryData::Units(
                self.units
                    .iter()
                    .filter(|u| {
                        (filter.relation == SlotRelation::Enemy) == (u.owner_slot == 1)
                            && (filter.content.is_empty() || filter.content.contains(&u.content))
                    })
                    .cloned()
                    .collect(),
            ),
            Query::Nodes(filter) => QueryData::Nodes(
                self.nodes
                    .iter()
                    .filter(|n| filter.resources.is_empty() || filter.resources.contains(&n.item))
                    .cloned()
                    .collect(),
            ),
            Query::RememberedUnits(_) => QueryData::RememberedUnits(RememberedRows {
                rows: self.remembered.clone(),
                retention_truncated: false,
            }),
            Query::RememberedNodes(_) => QueryData::RememberedNodes(RememberedRows {
                rows: vec![],
                retention_truncated: false,
            }),
            Query::StartLocations(_) => QueryData::StartLocations(self.starts.clone()),
            Query::Accounts(keys) => QueryData::Accounts(
                self.accounts
                    .iter()
                    .filter(|a| keys.contains(&a.account))
                    .cloned()
                    .collect(),
            ),
            Query::Placement(request) => {
                self.asked.push(request.point);
                QueryData::Placement(Advice::Known(if (self.allow)(request.point) {
                    PlacementAdvice::Allowed
                } else {
                    PlacementAdvice::Blocked
                }))
            }
            other => panic!("unexpected query {other:?}"),
        };
        page(data, PageState::Complete)
    }
}
fn at(content: &str, unit_id: u32, x: f32, y: f32) -> UnitObservation {
    let mut row = unit(unit_id, x, y);
    row.content = id(content);
    row
}
fn near(point: WorldPos, x: f32, y: f32, within: f32) -> bool {
    (point.x - x).hypot(point.y - y) <= within
}
/// A profile whose one recovery goal builds a `site` with the given rule and conditions.
fn site_profile(
    placement: turts_mod_api::BotPlacement,
    when: Vec<turts_mod_api::BotCondition>,
) -> BotDef {
    let mut p = profile();
    for (key, unit) in [
        ("home", "fixture:hq"),
        ("builders", "fixture:hq"),
        ("pylons", "fixture:pylon"),
        ("defenses", "fixture:tower"),
    ] {
        p.knowledge.roles.push(BotRole {
            key: key.into(),
            units: vec![unit.into()],
            requires: vec![],
        });
    }
    p.knowledge.orders.push(BotOrderBinding {
        key: "build".into(),
        order: "fixture:order_construct".into(),
        actor_role: "builders".into(),
    });
    p.knowledge.recipes.push(BotRecipeBinding {
        key: "site".into(),
        recipe: "fixture:build_tower".into(),
        actor_role: "builders".into(),
        order: "build".into(),
        kind: BotRecipeKind::Construct,
        placement,
    });
    p.knowledge.recovery = vec![BotGoal {
        when,
        key: "site_goal".into(),
        priority: 50,
        action: BotGoalAction::EnsureUnits {
            role: "defenses".into(),
            count: 1,
            recipe: "site".into(),
        },
    }];
    p
}
fn placed(proposals: &[Proposal]) -> WorldPos {
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    let BotTarget::ContentAtPoint { point, .. } = &proposals[0].order.target else {
        panic!("not a placement: {:?}", proposals[0]);
    };
    *point
}

/// Red when `around: Role` is ignored: the default ring around the builder holds no allowed point,
/// because only the area of the pylon allows one.
#[test]
fn a_site_rule_builds_inside_the_reach_of_a_unit_of_a_role() {
    let mut table = Table::new();
    table.units = vec![
        at("fixture:hq", 1, 10., 10.),
        at("fixture:pylon", 2, 40., 40.),
    ];
    table.allow = Box::new(|p| near(p, 40., 40., 8.0));
    let rule = turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Role {
            role: "pylons".into(),
            reach: 8.0,
        },
        ..Default::default()
    };
    let proposals = run(&mut controller(), &site_profile(rule, vec![]), &mut table);
    assert!(near(placed(&proposals), 40., 40., 8.0));
    // The control: the default rule asks only around the builder and finds no site.
    let mut table = Table::new();
    table.units = vec![
        at("fixture:hq", 1, 10., 10.),
        at("fixture:pylon", 2, 40., 40.),
    ];
    table.allow = Box::new(|p| near(p, 40., 40., 8.0));
    let default_rule = turts_mod_api::BotPlacement::default();
    assert!(
        run(
            &mut controller(),
            &site_profile(default_rule, vec![]),
            &mut table
        )
        .is_empty()
    );
}

/// Red when `toward: Enemy` or `keep_apart` does nothing: the first allowed point would be the
/// one nearest to the builder, on the far side of the enemy, or on top of the other tower.
#[test]
fn a_defence_site_faces_the_enemy_start_and_keeps_apart_from_its_own_kind() {
    let mut table = Table::new();
    table.units = vec![
        at("fixture:hq", 1, 50., 50.),
        at("fixture:tower", 3, 41., 50.),
    ];
    table.starts = vec![StartLocationObservation {
        slot: 1,
        position: WorldPos { x: 0., y: 50. },
        explored: false,
    }];
    let rule = turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Role {
            role: "home".into(),
            reach: 12.0,
        },
        toward: turts_mod_api::BotToward::Enemy,
        keep_apart: vec![turts_mod_api::BotKeepApart {
            role: "defenses".into(),
            distance: 5.0,
        }],
        ..Default::default()
    };
    let mut profile = site_profile(rule, vec![]);
    profile.knowledge.recovery[0].action = BotGoalAction::EnsureUnits {
        role: "defenses".into(),
        count: 2,
        recipe: "site".into(),
    };
    // One tower stands; the count is 1 of 2 (the host gives the counts).
    let counts = [RoleCount {
        role: "defenses".into(),
        completed: 1,
        pending: 0,
    }];
    let proposals = run_with_metadata(&mut controller(), &profile, &mut table, 1, &counts, &[]);
    let point = placed(&proposals);
    assert!(
        point.x < 50.,
        "the site faces the enemy start in the west: {point:?}"
    );
    assert!(
        (point.x - 41.).hypot(point.y - 50.) >= 5.0,
        "the site keeps 5 units from the tower: {point:?}"
    );
}

/// QA lane "slot0" (2026-12-01). A rule with `toward: Nothing` ties many ring points (the same distance from
/// the builder). The tie was ranked by the smaller x, so it chose the west side on every map: behind the base of
/// the west start place and in front of the base (toward the enemy, into the next building) of the east start
/// place. On the mirror map "front" the east computer lost its first power plant and farm sites for that.
/// Red when a tie is ranked by an absolute direction: the east base does not choose the mirror image of the point
/// of the west base.
#[test]
fn a_tied_site_is_the_same_for_two_bases_that_mirror_each_other() {
    let rule = || turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Role {
            role: "home".into(),
            reach: 12.0,
        },
        ..Default::default()
    };
    let site = |home_x: f32, enemy_x: f32| {
        let mut table = Table::new();
        table.units = vec![at("fixture:hq", 1, home_x, 96.)];
        table.starts = vec![StartLocationObservation {
            slot: 1,
            position: WorldPos { x: enemy_x, y: 96. },
            explored: false,
        }];
        let proposals = run(&mut controller(), &site_profile(rule(), vec![]), &mut table);
        placed(&proposals)
    };
    let west = site(32., 224.);
    let east = site(224., 32.);
    assert_eq!(
        (east.x, east.y),
        (256. - west.x, west.y),
        "the east base must choose the mirror image of {west:?}, not {east:?}"
    );
    // The choice is behind the base: farther from the enemy start than the builder.
    assert!(west.x < 32., "the tie goes away from the enemy: {west:?}");
}

/// QA lane "slot0", round 2. A recipe with no placement rule (the default) asked the ring points in the fixed
/// order +x, +y, -x, -y: the first free point of the west base was in front of it, that of the east base behind it.
/// Red when the default ring keeps the order of the list: the east base does not choose the mirror image.
#[test]
fn the_default_ring_gives_the_mirror_point_in_two_mirror_bases() {
    let site = |home_x: f32, enemy_x: f32| {
        let mut table = Table::new();
        table.units = vec![at("fixture:hq", 1, home_x, 96.)];
        table.starts = vec![StartLocationObservation {
            slot: 1,
            position: WorldPos { x: enemy_x, y: 96. },
            explored: false,
        }];
        let profile = site_profile(turts_mod_api::BotPlacement::default(), vec![]);
        placed(&run(&mut controller(), &profile, &mut table))
    };
    let west = site(32., 224.);
    let east = site(224., 32.);
    assert_eq!(
        (east.x, east.y),
        (256. - west.x, west.y),
        "the east base must choose the mirror image of {west:?}, not {east:?}"
    );
    assert!(west.x < 32., "the tie goes away from the enemy: {west:?}");
}

/// QA lane "slot0", round 2. `around: Field` keeps the three nearest free fields. Four fields at one distance
/// tied by the smaller x, so the west base dropped the field toward the enemy and the east base dropped the
/// field behind it. Red when the tie keeps the order of coordinates: the east base picks no mirror image.
#[test]
fn a_tied_free_field_is_the_same_for_two_bases_that_mirror_each_other() {
    let site = |home_x: f32, enemy_x: f32| {
        let mut table = Table::new();
        table.units = vec![at("fixture:hq", 1, home_x, 96.)];
        // Four fields, all 30 from the base: behind it, in front of it, and to each side.
        let sign = if enemy_x > home_x { 1. } else { -1. };
        table.nodes = vec![
            node(1, home_x - 30. * sign, 96.),
            node(2, home_x + 30. * sign, 96.),
            node(3, home_x, 66.),
            node(4, home_x, 126.),
        ];
        table.starts = vec![StartLocationObservation {
            slot: 1,
            position: WorldPos { x: enemy_x, y: 96. },
            explored: false,
        }];
        let rule = turts_mod_api::BotPlacement {
            around: turts_mod_api::BotPlaceAround::Field {
                resources: vec!["fixture:ore".into()],
                covered_by: "home".into(),
                radius: 15.0,
            },
            ..Default::default()
        };
        placed(&run(
            &mut controller(),
            &site_profile(rule, vec![]),
            &mut table,
        ))
    };
    let west = site(32., 224.);
    let east = site(224., 32.);
    assert_eq!(
        (east.x, east.y),
        (256. - west.x, west.y),
        "the east base must choose the mirror image of {west:?}, not {east:?}"
    );
}

/// A map with no start location has no enemy to turn away from: the tie keeps the order of coordinates
/// (smaller x, then smaller y), as before. Not a red test for the repair: it pins the fallback.
#[test]
fn a_tied_site_with_no_enemy_start_keeps_the_order_of_coordinates() {
    let mut table = Table::new();
    table.units = vec![at("fixture:hq", 1, 224., 96.)];
    let rule = turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Role {
            role: "home".into(),
            reach: 12.0,
        },
        ..Default::default()
    };
    let point = placed(&run(
        &mut controller(),
        &site_profile(rule, vec![]),
        &mut table,
    ));
    assert!(point.x < 224., "the smaller x wins the tie: {point:?}");
}

/// Red when `avoid_nodes` is ignored: the ring point nearest to the builder lies on the node.
#[test]
fn a_site_rule_keeps_away_from_resource_nodes() {
    let mut table = Table::new();
    table.units = vec![at("fixture:hq", 1, 50., 50.)];
    table.nodes = vec![node(7, 53.5, 50.)];
    let rule = turts_mod_api::BotPlacement {
        avoid_nodes: 4.0,
        ..Default::default()
    };
    let proposals = run(&mut controller(), &site_profile(rule, vec![]), &mut table);
    let point = placed(&proposals);
    assert!((point.x - 53.5).hypot(point.y - 50.) >= 4.0, "{point:?}");
}

/// A second base goes near a field that no own unit of the covering role stands near.
/// Red when `around: Field` takes the covered field (the node at (12, 12)) or no field.
#[test]
fn an_expansion_site_lies_at_the_nearest_field_that_no_base_covers() {
    let mut table = Table::new();
    table.units = vec![at("fixture:hq", 1, 10., 10.)];
    table.nodes = vec![node(7, 12., 12.), node(8, 60., 60.), node(9, 30., 10.)];
    let rule = turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Field {
            resources: vec!["fixture:ore".into()],
            covered_by: "home".into(),
            radius: 15.0,
        },
        ..Default::default()
    };
    let proposals = run(&mut controller(), &site_profile(rule, vec![]), &mut table);
    // The node at (30, 10) is 20 from the base: uncovered and the nearest of the free fields.
    assert!(near(placed(&proposals), 30., 10., 8.), "{proposals:?}");
}

/// A forward building leans toward the next free field. Red when `toward: Field` ranks by the
/// builder alone.
#[test]
fn a_forward_site_leans_toward_the_free_field() {
    let mut table = Table::new();
    table.units = vec![
        at("fixture:hq", 1, 10., 10.),
        at("fixture:pylon", 2, 10., 20.),
    ];
    table.nodes = vec![node(8, 60., 20.)];
    table.allow = Box::new(|p| near(p, 10., 20., 9.));
    let rule = turts_mod_api::BotPlacement {
        around: turts_mod_api::BotPlaceAround::Role {
            role: "pylons".into(),
            reach: 9.0,
        },
        toward: turts_mod_api::BotToward::Field {
            resources: vec!["fixture:ore".into()],
            covered_by: "home".into(),
            radius: 15.0,
        },
        ..Default::default()
    };
    let proposals = run(
        &mut controller(),
        &site_profile(rule.clone(), vec![]),
        &mut table,
    );
    let point = placed(&proposals);
    assert!(
        point.x > 14.0,
        "the pylon steps toward the field in the east: {point:?}"
    );
    // With every field covered the rule has no site.
    let mut table = Table::new();
    table.units = vec![
        at("fixture:hq", 1, 10., 10.),
        at("fixture:pylon", 2, 10., 20.),
    ];
    table.nodes = vec![node(8, 14., 14.)];
    assert!(run(&mut controller(), &site_profile(rule, vec![]), &mut table).is_empty());
}

/// Conditions: the goal acts only when all of them hold. Red when `when` is ignored.
#[test]
fn a_goal_acts_only_when_every_condition_holds() {
    use turts_mod_api::BotCondition::*;
    let account = |amount: u64| AccountObservation {
        account: SpendKey {
            endpoint: SourceEndpoint::SlotBalance(0),
            resource: id("fixture:credits"),
        },
        on_hand: amount,
        reserved: 0,
    };
    let counts = |workers: u32| {
        [RoleCount {
            role: "workers".into(),
            completed: workers,
            pending: 0,
        }]
    };
    let ask = |when: Vec<turts_mod_api::BotCondition>, workers: u32, credits: u64| {
        let mut table = Table::new();
        table.units = vec![
            at("fixture:hq", 1, 10., 10.),
            at("fixture:worker", 5, 11., 11.),
        ];
        table.nodes = vec![node(7, 14., 10.)];
        table.accounts = vec![account(credits)];
        let profile = site_profile(Default::default(), when);
        !run_with_metadata(
            &mut controller(),
            &profile,
            &mut table,
            1,
            &counts(workers),
            &[],
        )
        .is_empty()
    };
    let workers_at_least_3 = RoleAtLeast {
        role: "workers".into(),
        count: 3,
    };
    assert!(!ask(vec![workers_at_least_3.clone()], 2, 500));
    assert!(ask(vec![workers_at_least_3.clone()], 3, 500));
    let below = RoleBelow {
        role: "workers".into(),
        count: 3,
    };
    assert!(ask(vec![below.clone()], 2, 500));
    assert!(!ask(vec![below], 3, 500));
    let stock = StockAtLeast {
        resource: "fixture:credits".into(),
        amount: 200,
    };
    assert!(!ask(vec![stock.clone()], 3, 199));
    assert!(ask(vec![stock.clone()], 3, 200));
    assert!(
        !ask(vec![workers_at_least_3.clone(), stock.clone()], 3, 100),
        "all must hold"
    );
    // The node at (14, 10) holds 100: the home field is dry below 150, not below 100.
    let dry = |below| FieldBelow {
        resources: vec!["fixture:ore".into()],
        near_role: "home".into(),
        radius: 10.0,
        below,
    };
    assert!(ask(vec![dry(150)], 0, 0));
    assert!(!ask(vec![dry(100)], 0, 0));
}

// ---- API 0.2.29: workers between resources, supply with the work in progress ----

fn node_of(item: &str, node_id: u32, x: f32, y: f32) -> NodeObservation {
    let mut row = node(node_id, x, y);
    row.item = id(item);
    row
}
fn worker_on(unit_id: u32, x: f32, y: f32, node_id: Option<u32>) -> UnitObservation {
    let mut row = at("fixture:worker", unit_id, x, y);
    if let Some(node_id) = node_id {
        let own = row.own.as_mut().unwrap();
        own.activity = OwnActivity::Gathering;
        own.current_order = Some(BotOrder {
            content: id("fixture:gather"),
            target: BotTarget::Node(node_id),
            queue: BotQueueMode::Replace,
            group: 0,
        });
    }
    row
}
/// A profile with two gather goals for one role: crystal with a target, ore without.
fn two_resource_profile(crystal_workers: u32, ore_workers: Option<u32>) -> BotDef {
    let mut p = profile();
    p.knowledge.recovery = vec![
        BotGoal {
            when: vec![],
            key: "crystal".into(),
            priority: 95,
            action: BotGoalAction::Gather {
                role: "workers".into(),
                resource: "fixture:crystal".into(),
                order: "gather".into(),
                workers: Some(crystal_workers),
            },
        },
        BotGoal {
            when: vec![],
            key: "ore".into(),
            priority: 90,
            action: BotGoalAction::Gather {
                role: "workers".into(),
                resource: "fixture:ore".into(),
                order: "gather".into(),
                workers: ore_workers,
            },
        },
    ];
    p
}
fn gather_table(workers: Vec<UnitObservation>) -> Table {
    let mut table = Table::new();
    table.units = workers;
    table.nodes = vec![
        node_of("fixture:ore", 1, 30., 0.),
        node_of("fixture:crystal", 2, 0., 30.),
    ];
    table
}
fn targets_of(proposals: &[Proposal], goal: &str) -> Vec<(u32, BotTarget)> {
    proposals
        .iter()
        .filter(|p| p.task.goal == goal)
        .map(|p| (p.actors[0], p.order.target.clone()))
        .collect()
}

/// Red when the target is ignored: all four idle workers would go to the crystal.
#[test]
fn a_worker_target_sends_only_that_many_idle_units_to_its_resource() {
    let mut table = gather_table(vec![
        worker_on(10, 2., 1., None),
        worker_on(11, 4., 2., None),
        worker_on(12, 6., 3., None),
        worker_on(13, 8., 4., None),
    ]);
    let proposals = run(
        &mut controller(),
        &two_resource_profile(2, None),
        &mut table,
    );
    let crystal = targets_of(&proposals, "crystal");
    assert_eq!(crystal.len(), 2, "{proposals:?}");
    assert!(
        crystal
            .iter()
            .all(|(_, target)| *target == BotTarget::Node(2))
    );
    // The ordinary goal (no target) still sends every idle unit to its stand.
    assert_eq!(targets_of(&proposals, "ore").len(), 4);
}

/// Units that already work on the resource count: one of two is there, so one more goes.
#[test]
fn a_worker_target_counts_the_units_that_already_work_on_the_resource() {
    let mut table = gather_table(vec![
        worker_on(10, 2., 1., Some(2)),
        worker_on(11, 4., 2., None),
        worker_on(12, 6., 3., None),
    ]);
    let proposals = run(
        &mut controller(),
        &two_resource_profile(2, None),
        &mut table,
    );
    assert_eq!(targets_of(&proposals, "crystal").len(), 1, "{proposals:?}");
    let mut table = gather_table(vec![
        worker_on(10, 2., 1., Some(2)),
        worker_on(11, 4., 2., Some(2)),
        worker_on(12, 6., 3., None),
    ]);
    let proposals = run(
        &mut controller(),
        &two_resource_profile(2, None),
        &mut table,
    );
    assert!(
        targets_of(&proposals, "crystal").is_empty(),
        "{proposals:?}"
    );
}

/// With no idle unit, one unit leaves a resource that has no target or a surplus; a resource at its
/// own target gives none. Red when no unit moves, or when a unit leaves a resource at its target.
#[test]
fn a_worker_target_takes_one_unit_from_a_resource_that_has_a_surplus() {
    let busy = || {
        vec![
            worker_on(10, 20., 1., Some(1)),
            worker_on(11, 24., 2., Some(1)),
            worker_on(12, 28., 3., Some(1)),
        ]
    };
    let mut table = gather_table(busy());
    let proposals = run(
        &mut controller(),
        &two_resource_profile(1, None),
        &mut table,
    );
    let crystal = targets_of(&proposals, "crystal");
    assert_eq!(crystal.len(), 1, "one unit moves at a time: {proposals:?}");
    assert_eq!(crystal[0].1, BotTarget::Node(2));
    // The ore goal asks for all three on ore: no surplus, no donor.
    let mut table = gather_table(busy());
    let proposals = run(
        &mut controller(),
        &two_resource_profile(1, Some(3)),
        &mut table,
    );
    assert!(
        targets_of(&proposals, "crystal").is_empty(),
        "{proposals:?}"
    );
}

/// Supply with the work in progress. Headroom 10 - 6 = 4 is enough for `amount: 4`, but three
/// units in production take 3 of it. Red when `include_pending` is ignored.
#[test]
fn a_provider_is_ordered_before_the_units_in_production_use_up_the_headroom() {
    let make = |include_pending: bool| {
        let mut p = recovery_profile();
        p.knowledge.recovery[0].action = BotGoalAction::EnsureSupply {
            resource: "fixture:beds".into(),
            amount: 4,
            provider_role: "housing".into(),
            recipe: "replacement".into(),
            include_pending,
        };
        p.knowledge.recipes[0].kind = BotRecipeKind::Construct;
        p
    };
    let supply = [SupplyObservation {
        resource: id("fixture:beds"),
        provided: 10,
        consumed: 6,
        pending_provided: 0,
        pending_consumed: 3,
    }];
    let ask = |include_pending: bool| {
        let mut table = Table::new();
        table.units = vec![at("fixture:trainer", 7, 4., 4.)];
        let mut p = make(include_pending);
        p.knowledge.roles.push(BotRole {
            key: "housing".into(),
            units: vec!["fixture:house".into()],
            requires: vec![],
        });
        !run_with_metadata(&mut controller(), &p, &mut table, 1, &[], &supply).is_empty()
    };
    assert!(!ask(false), "the old rule sees headroom 4");
    assert!(ask(true), "the work in progress leaves headroom 1");
}

// ---- API 0.2.29: counter rules ----

fn counter_profile(per: u32, add: u32, max_add: u32) -> BotDef {
    let mut p = profile();
    for (key, unit) in [
        ("trainers", "fixture:trainer"),
        ("riders", "fixture:rider"),
        ("lancers", "fixture:lancer"),
    ] {
        p.knowledge.roles.push(BotRole {
            key: key.into(),
            units: vec![unit.into()],
            requires: vec![],
        });
    }
    p.knowledge.orders.push(BotOrderBinding {
        key: "train".into(),
        order: "fixture:produce".into(),
        actor_role: "trainers".into(),
    });
    p.knowledge.recipes.push(BotRecipeBinding {
        placement: Default::default(),
        key: "lancer".into(),
        recipe: "fixture:train_lancer".into(),
        actor_role: "trainers".into(),
        order: "train".into(),
        kind: BotRecipeKind::Produce,
    });
    p.knowledge.production = vec![turts_mod_api::BotProductionTarget {
        key: "lancer_target".into(),
        role: "lancers".into(),
        count: 1,
        recipe: "lancer".into(),
        priority: 40,
    }];
    p.knowledge.counters = vec![turts_mod_api::BotCounter {
        key: "vs_riders".into(),
        seen_roles: vec!["riders".into()],
        per,
        target: "lancer_target".into(),
        add,
        max_add,
    }];
    p
}
fn production_controller() -> StockController {
    let mut c = controller();
    c.policy = Policy::Production;
    c
}
fn enemy(content: &str, unit_id: u32, x: f32, y: f32) -> UnitObservation {
    let mut row = at(content, unit_id, x, y);
    row.owner_slot = 1;
    row.own = None;
    row
}

/// The target grows with the riders that the slot sees: 1 lancer is wanted, and each 2 riders add 1.
/// Four lancers stand, so the count 1 + 2 = 3 would not order a fifth, but 1 + 3 (six riders) is
/// not reached either: the controller orders when the count is above the lancers that exist.
/// Red when the counters are ignored (the count stays 1).
#[test]
fn seen_enemy_units_raise_the_production_target_by_the_table() {
    let ask = |riders: u32, lancers: u32, max_add: u32| {
        let mut table = Table::new();
        table.units = vec![at("fixture:trainer", 1, 5., 5.)];
        for n in 0..riders {
            table
                .units
                .push(enemy("fixture:rider", 100 + n, 40. + n as f32, 40.));
        }
        let counts = [RoleCount {
            role: "lancers".into(),
            completed: lancers,
            pending: 0,
        }];
        !run_with_metadata(
            &mut production_controller(),
            &counter_profile(2, 1, max_add),
            &mut table,
            1,
            &counts,
            &[],
        )
        .is_empty()
    };
    // No rider seen: 1 lancer is enough.
    assert!(!ask(0, 1, 5));
    assert!(ask(0, 0, 5));
    // Four riders: target 1 + 4/2 = 3.
    assert!(ask(4, 2, 5));
    assert!(!ask(4, 3, 5));
    // Eleven riders: 1 + min(5, 11/2) = 6, and the cap max_add holds at 6 (not 6.5).
    assert!(ask(11, 5, 5));
    assert!(!ask(11, 6, 5));
    assert!(ask(11, 1, 1));
    assert!(!ask(11, 2, 1));
}

/// A remembered unit counts once, and a unit that is both in sight and in the memory counts once.
/// Red when the memory is not read, or when a unit is counted twice.
#[test]
fn remembered_units_count_once_with_the_visible_ones() {
    let remembered_row = |unit_id: u32| turts_mod_api::RememberedUnit {
        unit: unit_id,
        content: id("fixture:rider"),
        owner: 1,
        position: WorldPos { x: 60., y: 60. },
        facing: None,
        site: false,
        last_seen_tick: 3,
        ground_elevation: None,
    };
    let mut table = Table::new();
    table.units = vec![
        at("fixture:trainer", 1, 5., 5.),
        enemy("fixture:rider", 100, 40., 40.),
    ];
    // Unit 100 is in sight and in the memory (once); 101 and 102 only in the memory.
    table.remembered = vec![
        remembered_row(100),
        remembered_row(101),
        remembered_row(102),
    ];
    let mut host = table;
    let counts = [RoleCount {
        role: "lancers".into(),
        completed: 3,
        pending: 0,
    }];
    // Three riders in all: target 1 + 3 = 4 (per 1), three lancers stand: one more is ordered.
    let proposals = run_with_metadata(
        &mut production_controller(),
        &counter_profile(1, 1, 9),
        &mut host,
        1,
        &counts,
        &[],
    );
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    let counts = [RoleCount {
        role: "lancers".into(),
        completed: 4,
        pending: 0,
    }];
    let mut table = Table::new();
    table.units = vec![
        at("fixture:trainer", 1, 5., 5.),
        enemy("fixture:rider", 100, 40., 40.),
    ];
    table.remembered = vec![
        remembered_row(100),
        remembered_row(101),
        remembered_row(102),
    ];
    let mut host = table;
    assert!(
        run_with_metadata(
            &mut production_controller(),
            &counter_profile(1, 1, 9),
            &mut host,
            1,
            &counts,
            &[]
        )
        .is_empty(),
        "three riders (not four) give 4 lancers"
    );
}

// ---- API 0.2.29: the stall breaker and the retreat ----

fn discipline_profile(patience_secs: u32, retreat: Option<turts_mod_api::BotRetreat>) -> BotDef {
    let mut p = profile();
    for (key, unit) in [("army", "fixture:fighter"), ("home", "fixture:hq")] {
        p.knowledge.roles.push(BotRole {
            key: key.into(),
            units: vec![unit.into()],
            requires: vec![],
        });
    }
    p.knowledge.orders.push(BotOrderBinding {
        key: "attack".into(),
        order: "fixture:attack".into(),
        actor_role: "army".into(),
    });
    p.knowledge.orders.push(BotOrderBinding {
        key: "move".into(),
        order: "fixture:move".into(),
        actor_role: "army".into(),
    });
    p.knowledge.recovery = vec![];
    p.knowledge.squads = vec![turts_mod_api::BotSquadRule {
        key: "main".into(),
        role: "army".into(),
        min_units: 4,
        anchor_role: "home".into(),
        attack_order: "attack".into(),
        move_order: "move".into(),
        defend_radius: 18.0,
        assemble_radius: 8.0,
        target_roles: vec![],
        priority: 50,
        search_starts: false,
        patience_secs,
        patience_min_units: 2,
        retreat,
    }];
    p
}
fn fighter(unit_id: u32, x: f32, y: f32, health: u64) -> UnitObservation {
    let mut row = at("fixture:fighter", unit_id, x, y);
    row.capabilities = vec![turts_mod_api::Capability::Weapon];
    row.health = Some((health, 100));
    row
}
fn armed_enemy(unit_id: u32, x: f32, y: f32, health: u64) -> UnitObservation {
    let mut row = enemy("fixture:grunt", unit_id, x, y);
    row.capabilities = vec![turts_mod_api::Capability::Weapon];
    row.health = Some((health, 100));
    row
}
fn discipline_table(own: Vec<UnitObservation>, foes: Vec<UnitObservation>) -> Table {
    let mut table = Table::new();
    table.units = vec![at("fixture:hq", 1, 5., 5.)];
    table.units.extend(own);
    table.units.extend(foes);
    table
}
fn discipline_controller() -> StockController {
    let mut c = controller();
    c.policy = Policy::Squads;
    c
}
fn discipline_step(
    c: &mut StockController,
    p: &BotDef,
    table: &mut Table,
    active_ticks: u64,
) -> Vec<Proposal> {
    run_at(c, p, table, 1, &[], &[], &[], active_ticks)
}

/// Two fighters wait below the 4 that the rule wants. Without a patience they wait for ever; with
/// 60 seconds (1,200 ticks at 20 each second) they attack after the time, and not before.
/// Red when the patience is ignored (they never go) or counted from the wrong start (they go at once).
#[test]
fn a_patient_squad_attacks_with_what_it_has_after_its_time() {
    let table = || {
        discipline_table(
            vec![fighter(10, 20., 20., 100), fighter(11, 21., 20., 100)],
            vec![armed_enemy(50, 60., 60., 100)],
        )
    };
    // The control: no patience, the squad waits below its size at any time.
    let mut c = discipline_controller();
    for ticks in [100, 1_300, 100_000] {
        assert!(
            discipline_step(&mut c, &discipline_profile(0, None), &mut table(), ticks).is_empty()
        );
    }
    // With patience: quiet before the time, an attack after it.
    let profile = discipline_profile(60, None);
    let mut c = discipline_controller();
    assert!(discipline_step(&mut c, &profile, &mut table(), 100).is_empty());
    assert!(discipline_step(&mut c, &profile, &mut table(), 1_100).is_empty());
    let proposals = discipline_step(&mut c, &profile, &mut table(), 1_300);
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0].order.content, id("fixture:attack"));
    assert_eq!(proposals[0].actors.len(), 2);
    // One fighter is fewer than patience_min_units (2): it does not go alone.
    let mut one = discipline_table(
        vec![fighter(10, 20., 20., 100)],
        vec![armed_enemy(50, 60., 60., 100)],
    );
    let mut c = discipline_controller();
    assert!(discipline_step(&mut c, &profile, &mut one, 5_000).is_empty());
}

/// Three weak fighters (30 health in all) meet three healthy enemies (300): they turn back to the
/// anchor with the move order, and stay out until the regroup time has passed. A strong squad
/// (500 against 300) fights on. Red when the retreat is ignored or the strength reads the wrong side.
#[test]
fn a_squad_that_loses_the_fight_turns_back_and_does_not_return_at_once() {
    let retreat = turts_mod_api::BotRetreat {
        enemy_radius: 20.0,
        strength_percent: 60,
        regroup_secs: 30,
    };
    let profile = discipline_profile(0, Some(retreat));
    let weak = || {
        discipline_table(
            vec![
                fighter(10, 40., 40., 10),
                fighter(11, 41., 40., 10),
                fighter(12, 42., 40., 10),
                fighter(13, 43., 40., 10),
            ],
            vec![
                armed_enemy(50, 50., 40., 100),
                armed_enemy(51, 51., 40., 100),
                armed_enemy(52, 52., 40., 100),
            ],
        )
    };
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &profile, &mut weak(), 100);
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0].order.content, id("fixture:move"));
    assert_eq!(
        proposals[0].order.target,
        BotTarget::Point(WorldPos { x: 5., y: 5. })
    );
    // 10 seconds later (200 ticks): still in the regroup time (30 seconds), no attack order.
    let later = discipline_step(&mut c, &profile, &mut weak(), 300);
    assert!(
        later.iter().all(|p| p.order.content == id("fixture:move")),
        "{later:?}"
    );
    // After the regroup time the squad (still 4 units, ready) attacks again if it sees a target.
    let mut healthy = discipline_table(
        vec![
            fighter(10, 6., 6., 100),
            fighter(11, 7., 6., 100),
            fighter(12, 8., 6., 100),
            fighter(13, 9., 6., 100),
        ],
        vec![armed_enemy(50, 60., 60., 100)],
    );
    let after = discipline_step(&mut c, &profile, &mut healthy, 100 + 30 * 20 + 20);
    assert!(
        after
            .iter()
            .any(|p| p.order.content == id("fixture:attack")),
        "{after:?}"
    );
    // A strong squad fights on: 4 x 100 against 3 x 100.
    let mut strong = discipline_table(
        vec![
            fighter(10, 40., 40., 100),
            fighter(11, 41., 40., 100),
            fighter(12, 42., 40., 100),
            fighter(13, 43., 40., 100),
        ],
        vec![
            armed_enemy(50, 50., 40., 100),
            armed_enemy(51, 51., 40., 100),
            armed_enemy(52, 52., 40., 100),
        ],
    );
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &profile, &mut strong, 100);
    assert_eq!(proposals[0].order.content, id("fixture:attack"));
}

/// The attack that the patience started is the last resort: it does not turn back. Red when the
/// retreat also stops a patient attack (the stall breaker would then be undone).
#[test]
fn a_patient_attack_does_not_retreat() {
    let retreat = turts_mod_api::BotRetreat {
        enemy_radius: 20.0,
        strength_percent: 60,
        regroup_secs: 30,
    };
    let profile = discipline_profile(60, Some(retreat));
    let table = || {
        discipline_table(
            vec![fighter(10, 40., 40., 10), fighter(11, 41., 40., 10)],
            vec![
                armed_enemy(50, 50., 40., 100),
                armed_enemy(51, 51., 40., 100),
            ],
        )
    };
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &profile, &mut table(), 1_300);
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0].order.content, id("fixture:attack"));
    // The same weak squad, launched by size (4 units against 2 stronger ones), does retreat.
    let mut four = discipline_table(
        vec![
            fighter(10, 40., 40., 10),
            fighter(11, 41., 40., 10),
            fighter(12, 42., 40., 10),
            fighter(13, 43., 40., 10),
        ],
        vec![
            armed_enemy(50, 50., 40., 100),
            armed_enemy(51, 51., 40., 100),
        ],
    );
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &profile, &mut four, 100);
    assert_eq!(proposals[0].order.content, id("fixture:move"));
}

// ---- API 0.2.36: the ties and the sweep of a squad that has a patience ----

fn memory_at(unit: u32, x: f32, y: f32) -> turts_mod_api::RememberedUnit {
    turts_mod_api::RememberedUnit {
        unit,
        content: id("fixture:grunt"),
        owner: 1,
        position: WorldPos { x, y },
        facing: None,
        site: false,
        last_seen_tick: 7,
        ground_elevation: None,
    }
}
/// Four fighters (the size of the rule) at these places, and the home at (5, 5).
fn sweep_table(army: &[(f32, f32)]) -> Table {
    discipline_table(
        army.iter()
            .enumerate()
            .map(|(index, (x, y))| fighter(10 + index as u32, *x, *y, 100))
            .collect(),
        vec![],
    )
}
fn sweep_profile(patience_secs: u32, search_starts: bool) -> BotDef {
    let mut p = discipline_profile(patience_secs, None);
    p.knowledge.squads[0].search_starts = search_starts;
    p
}
fn four_at(x: f32, y: f32) -> Vec<(f32, f32)> {
    (0..4).map(|index| (x + index as f32, y)).collect()
}
/// The destination of the one move order of a step.
fn point_of(proposals: &[Proposal]) -> WorldPos {
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0].order.content, id("fixture:move"));
    let BotTarget::Point(point) = proposals[0].order.target else {
        panic!("a move order has a point: {proposals:?}");
    };
    point
}

/// The field case of 2026-11-30 (two supply trucks on one spot): two remembered rows at one point
/// have an equal rank. The squad took no row and no order for ever. Red when a tie gives no
/// destination: the proposal list is empty. The two rows stand on one point, so the identifiers
/// (1 and 99, in both page orders) cannot change the destination.
#[test]
fn two_remembered_rows_on_one_point_still_give_the_squad_a_destination() {
    for patience in [0, 60] {
        for ids in [[1, 99], [99, 1]] {
            let mut table = sweep_table(&four_at(6., 5.));
            table.remembered = ids.map(|id| memory_at(id, 60., 24.)).to_vec();
            let mut c = discipline_controller();
            let proposals =
                discipline_step(&mut c, &sweep_profile(patience, false), &mut table, 100);
            assert_eq!(
                point_of(&proposals),
                WorldPos { x: 60., y: 24. },
                "patience {patience}"
            );
        }
    }
}

/// Two seen enemies on one point: a squad with no patience refuses (the profile did not let the
/// seed choose), as before. A squad with a patience goes on: the seed chooses. Red when the patient
/// squad gets no order (it would wait for ever), or when the plain squad starts to choose.
#[test]
fn a_patient_squad_chooses_between_equal_visible_targets_and_a_plain_squad_still_refuses() {
    let table = || {
        discipline_table(
            four_at(6., 5.)
                .iter()
                .enumerate()
                .map(|(i, (x, y))| fighter(10 + i as u32, *x, *y, 100))
                .collect(),
            vec![
                armed_enemy(50, 60., 60., 100),
                armed_enemy(51, 60., 60., 100),
            ],
        )
    };
    let mut c = discipline_controller();
    assert!(discipline_step(&mut c, &sweep_profile(0, false), &mut table(), 100).is_empty());
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &sweep_profile(60, false), &mut table(), 100);
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0].order.content, id("fixture:attack"));
    let chosen = proposals[0].order.target.clone();
    assert!(chosen == BotTarget::Unit(50) || chosen == BotTarget::Unit(51));
    // The same seed chooses the same way again.
    let mut c = discipline_controller();
    let again = discipline_step(&mut c, &sweep_profile(60, false), &mut table(), 100);
    assert_eq!(again[0].order.target, chosen);
}

/// The hole behind the field case: the patience is over, nothing is seen, nothing is remembered,
/// and every enemy start is explored. The squad got no order for ever. Red when it gets none. A
/// squad with no patience keeps its old rule (it proposes nothing).
#[test]
fn a_patient_squad_with_nothing_to_attack_and_every_start_explored_still_walks() {
    let starts = || {
        let mut table = sweep_table(&four_at(6., 5.));
        table.starts = vec![start(1, 150., 40., true), start(1, 100., 40., true)];
        table
    };
    let mut c = discipline_controller();
    let proposals = discipline_step(&mut c, &sweep_profile(60, true), &mut starts(), 100);
    assert_eq!(
        point_of(&proposals),
        WorldPos { x: 100., y: 40. },
        "the nearest start first"
    );
    let mut c = discipline_controller();
    assert!(
        discipline_step(&mut c, &sweep_profile(0, true), &mut starts(), 100).is_empty(),
        "a rule with no patience does not sweep"
    );
}

/// A fake host whose remembered rows follow the content filter of the query, as the server's do.
struct Memory(Table);
impl BotQueries for Memory {
    fn pin_basis(&mut self, basis: BasisId) -> Result<(), QueryError> {
        self.0.pin_basis(basis)
    }
    fn release_basis(&mut self, basis: BasisId) -> Result<(), QueryError> {
        self.0.release_basis(basis)
    }
    fn query(
        &mut self,
        q: Query,
        c: Option<QueryCursor>,
        limit: u32,
    ) -> Result<QueryPage, QueryError> {
        if let Query::RememberedUnits(filter) = &q {
            let rows = self
                .0
                .remembered
                .iter()
                .filter(|row| filter.content.is_empty() || filter.content.contains(&row.content))
                .cloned()
                .collect();
            return page(
                QueryData::RememberedUnits(RememberedRows {
                    rows,
                    retention_truncated: false,
                }),
                PageState::Complete,
            );
        }
        self.0.query(q, c, limit)
    }
}
/// A squad rule that only targets `fixture:rare` units (so a remembered grunt is not a target).
fn picky_sweep_profile() -> BotDef {
    let mut p = sweep_profile(60, true);
    p.knowledge.roles.push(BotRole {
        key: "rare".into(),
        units: vec!["fixture:rare".into()],
        requires: vec![],
    });
    p.knowledge.squads[0].target_roles = vec!["rare".into()];
    p
}

/// The sweep never ends and never repeats a point before the round is over: the remembered
/// buildings first, then the starts (the explored ones too), then the lattice. Each step the squad
/// stands at the last goal. Red when a step has no order, when a point comes twice in a round, or
/// when the order of the tiers changes.
#[test]
fn the_sweep_visits_remembered_buildings_then_the_starts_then_a_lattice_and_never_stops() {
    let profile = picky_sweep_profile();
    let mut c = discipline_controller();
    let mut at = (6., 5.);
    let mut goals: Vec<WorldPos> = Vec::new();
    for step in 0..200u64 {
        let mut table = sweep_table(&four_at(at.0, at.1));
        table.remembered = vec![memory_at(1, 200., 100.)];
        table.starts = vec![start(1, 100., 40., true), start(1, 150., 40., true)];
        let proposals = run_at(
            &mut c,
            &profile,
            &mut Memory(table),
            1,
            &[],
            &[],
            &[],
            100 + 40 * step,
        );
        let goal = point_of(&proposals);
        assert!(goal.x >= 0. && goal.y >= 0., "{goal:?}");
        goals.push(goal);
        at = (goal.x, goal.y);
    }
    assert_eq!(
        goals[0],
        WorldPos { x: 200., y: 100. },
        "the remembered building first"
    );
    assert_eq!(
        goals[1],
        WorldPos { x: 150., y: 40. },
        "then the nearest start"
    );
    assert_eq!(
        goals[2],
        WorldPos { x: 100., y: 40. },
        "then the next start"
    );
    // Then the lattice: every point is a new one (no two are within the arrival radius, 8).
    for (index, goal) in goals.iter().enumerate().take(40).skip(1) {
        for earlier in &goals[..index] {
            assert!(
                distance(*earlier, *goal) > 64.,
                "point {index} {goal:?} repeats an earlier point {earlier:?}"
            );
        }
    }
}

/// A point that no unit reaches does not hold the squad: the units stand with no order, and after
/// two seconds the squad goes to the next point. Before that it keeps its point. Red when the squad
/// keeps a lost point for ever, or when it changes the point at once.
#[test]
fn the_sweep_leaves_a_point_that_the_units_cannot_reach() {
    let profile = sweep_profile(60, true);
    let mut c = discipline_controller();
    let table = || {
        let mut table = sweep_table(&four_at(6., 5.));
        table.starts = vec![start(1, 100., 40., true), start(1, 150., 40., true)];
        table
    };
    let first = point_of(&discipline_step(&mut c, &profile, &mut table(), 100));
    assert_eq!(first, WorldPos { x: 100., y: 40. });
    let soon = point_of(&discipline_step(&mut c, &profile, &mut table(), 110));
    assert_eq!(soon, first, "half a second later the squad keeps its point");
    let later = point_of(&discipline_step(&mut c, &profile, &mut table(), 145));
    assert_ne!(
        later, first,
        "the units stand with no order: the point is lost"
    );
}

/// The lattice stays on the map, is bounded, and has a point for any box. Red when it is empty,
/// when it has a negative coordinate, or when a huge box gives more than 256 points.
#[test]
fn the_lattice_is_bounded_and_stays_on_the_map() {
    use super::sweep::lattice;
    let huge = lattice(
        [WorldPos { x: 0., y: 0. }, WorldPos { x: 5000., y: 5000. }].into_iter(),
        10.,
    );
    assert!(!huge.is_empty() && huge.len() <= 256, "{}", huge.len());
    assert!(huge.iter().all(|p| p.x >= 0. && p.y >= 0.));
    let one = lattice([WorldPos { x: 50., y: 60. }].into_iter(), 20.);
    assert!(one.len() > 1 && one.iter().all(|p| p.x >= 0. && p.y >= 0.));
    assert!(lattice(std::iter::empty(), 10.).is_empty());
}
