mod common;
use common::*;
use glam::vec2;
use turts_interaction::{
    Core, Effect, InputEvent,
    placement::{Input, Recipe},
};
use turts_mod_api::{Behaviour, Button, TargetKind};
use turts_net_protocol::{OrderTarget, UnitId};
use turts_rules::placement::{BuildSource, Circle, Obstacle, ObstacleKind, Point, QueueFill};

fn world() -> TestWorld {
    let mut world = TestWorld::default();
    world.orders.push(order(
        "forge:build",
        Behaviour::Construct,
        TargetKind::ContentAtPoint,
    ));
    world.placement.recipes.insert(
        "forge:tower_recipe".into(),
        Recipe {
            lay: Default::default(),
            radius: 1.0,
            gap: 1.0,
            node_clearance: 1.0,
            in_build_area: true,
        },
    );
    world
        .placement
        .constructors
        .insert(1, vec!["forge:tower_recipe".into()]);
    world.placement.build_sources.insert(
        0,
        vec![BuildSource {
            footprint: Circle {
                centre: Point { x: 0.0, y: 0.0 },
                radius: 1.0,
            },
            build_area: 20.0,
        }],
    );
    world.placement.queues.insert(
        1,
        QueueFill {
            held: 0,
            capacity: 2,
        },
    );
    world.placement.obstacles.push(Obstacle {
        id: 1,
        footprint: Circle {
            centre: Point { x: 0.0, y: 0.0 },
            radius: 1.0,
        },
        kind: ObstacleKind::Static { gap: 1.0 },
    });
    world
}

fn enter(core: &mut Core, world: &TestWorld) {
    select_world_point(core, world, UnitId(1), 10);
    core.step(
        &[InputEvent::Placement(Input {
            constructor: 1,
            content: "forge:tower_recipe".into(),
        })],
        world,
        &VIEW,
        20,
    );
    assert!(core.placement_state().taking_input);
}

#[test]
fn preview_and_placement_use_the_same_point_and_do_not_change_selection() {
    let world = world();
    let mut core = Core::default();
    enter(&mut core, &world);
    let before = core.selected_units().to_vec();
    let px = core.project_world_to_screen(vec2(8.0, 8.0), &VIEW);
    let effects = core.step(
        &[InputEvent::PointerMove {
            px,
            over_widget: false,
        }],
        &world,
        &VIEW,
        30,
    );
    let preview = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Placement(output) => output.ghost.as_ref(),
            _ => None,
        })
        .unwrap();
    assert!(preview.valid);
    let point = preview.point;
    let effects = click(&mut core, &world, Button::Left, px, vec![], 40);
    let orders = sent(&effects);
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].units, vec![UnitId(1)]);
    let OrderTarget::ContentAtPoint {
        content,
        point: sent_point,
        ..
    } = &orders[0].target
    else {
        panic!("construction lost its target");
    };
    assert_eq!(content, "forge:tower_recipe");
    assert!((sent_point.x - point.x).abs() < 0.001 && (sent_point.y - point.y).abs() < 0.001);
    assert_eq!(core.selected_units(), before);
    assert!(!core.placement_state().taking_input);
}

/// T-79, rules 1 and 3: the notice of a refused click names the order of the placement and the
/// building that is in the way. Red when the notice loses one of them: the client then shows no
/// order name, or a text with `{name}` that it cannot fill.
#[test]
fn blocked_placement_stays_armed_and_right_click_cancels_without_an_order() {
    let mut world = world();
    world
        .placement
        .obstacle_content
        .insert(1, "forge:tower".into());
    let mut core = Core::default();
    enter(&mut core, &world);
    let before = core.selected_units().to_vec();
    let blocked = core.project_world_to_screen(vec2(1.1, 1.1), &VIEW);
    let effects = click(&mut core, &world, Button::Left, blocked, vec![], 40);
    assert!(sent(&effects).is_empty());
    assert!(core.placement_state().taking_input);
    assert!(
        effects.contains(&Effect::Notice {
            text_key: "site_blocked".into(),
            units: vec![UnitId(1)],
            order: Some("forge:build".into()),
            blocker: Some("forge:tower".into()),
        }),
        "{effects:?}"
    );
    let effects = click(&mut core, &world, Button::Right, blocked, vec![], 60);
    assert!(sent(&effects).is_empty());
    assert!(!core.placement_state().taking_input);
    assert_eq!(core.selected_units(), before);
}

#[test]
fn losing_focus_or_the_constructor_cancels_placement() {
    for focus_lost in [true, false] {
        let mut world = world();
        let mut core = Core::default();
        enter(&mut core, &world);
        let events = if focus_lost {
            vec![InputEvent::FocusLost]
        } else {
            world.placement.constructors.clear();
            vec![]
        };
        let effects = core.step(&events, &world, &VIEW, 40);
        assert!(sent(&effects).is_empty());
        assert!(!core.placement_state().taking_input);
        assert!(
            effects.iter().any(
                |effect| matches!(effect, Effect::Placement(output) if output.ghost.is_none())
            )
        );
    }
}

#[test]
fn preview_stays_unknown_for_unobserved_public_clearance_region() {
    use std::sync::Arc;
    use turts_mod_api::{
        ContentId, KnowledgeBasis, KnowledgeSnapshot, ObservationPhase, VisibilityGrid, WorldPos,
    };
    use turts_rules::visibility_advice::PublicPlacementMaxima;
    for static_gap in [false, true] {
        let mut verdicts = Vec::new();
        for hidden_present in [false, true] {
            let mut world = world();
            let recipe = world
                .placement
                .recipes
                .get_mut("forge:tower_recipe")
                .unwrap();
            recipe.node_clearance = if static_gap { 1. } else { 5. };
            world.placement.public_maxima = PublicPlacementMaxima {
                unit_radius: 1.,
                static_gap: if static_gap { 6. } else { 1. },
                node_radius: 1.,
            };
            let mut observed = vec![255; 32];
            // The candidate footprint is observed. A possible blocker centre outside it is not.
            let hidden_cell = 2 * 16 + 3;
            observed[hidden_cell / 8] &= !(1 << (hidden_cell % 8));
            world.placement.knowledge = Some(Arc::new(KnowledgeSnapshot {
                basis: KnowledgeBasis {
                    match_id: 1,
                    map: ContentId::parse("fixture:field").unwrap(),
                    tick: 1,
                    phase: ObservationPhase::Completed,
                },
                viewer: 0,
                grid: VisibilityGrid {
                    size: WorldPos { x: 64., y: 64. },
                    cell_size: 4.,
                    columns: 16,
                    rows: 16,
                },
                observed,
                explored: vec![255; 32],
                remembered_units: vec![],
                remembered_nodes: vec![],
                retention_truncated: false,
            }));
            if hidden_present {
                let footprint = Circle {
                    centre: Point { x: 12., y: 8. },
                    radius: 1.,
                };
                if static_gap {
                    world.placement.obstacles.push(Obstacle {
                        id: 999,
                        footprint,
                        kind: ObstacleKind::Static { gap: 6. },
                    });
                } else {
                    world.placement.nodes.push(footprint);
                }
            }
            let mut core = Core::default();
            enter(&mut core, &world);
            let px = core.project_world_to_screen(vec2(8., 8.), &VIEW);
            let effects = core.step(
                &[InputEvent::PointerMove {
                    px,
                    over_widget: false,
                }],
                &world,
                &VIEW,
                30,
            );
            let ghost = effects
                .iter()
                .find_map(|effect| match effect {
                    Effect::Placement(output) => output.ghost.clone(),
                    _ => None,
                })
                .unwrap();
            assert!(!ghost.valid);
            assert_eq!(ghost.reason.as_deref(), Some("placement_unknown"));
            verdicts.push(ghost);
        }
        assert_eq!(verdicts[0], verdicts[1]);
    }
}

/// The ghost gives the drawing what it needs: the gap of the recipe and the ring of each build
/// area of the own slot (the footprint radius plus `build_area`, as the check reads it). Red when
/// the ghost has no rings: the client would have nothing to draw.
#[test]
fn the_ghost_carries_the_gap_and_the_build_area_rings() {
    let world = world();
    let mut core = Core::default();
    enter(&mut core, &world);
    let px = core.project_world_to_screen(vec2(8.0, 8.0), &VIEW);
    let effects = core.step(
        &[InputEvent::PointerMove {
            px,
            over_widget: false,
        }],
        &world,
        &VIEW,
        30,
    );
    let ghost = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Placement(output) => output.ghost.as_ref(),
            _ => None,
        })
        .unwrap();
    assert_eq!(ghost.gap, 1.0);
    assert_eq!(ghost.areas, vec![(vec2(0.0, 0.0), 21.0)]);
}

/// The map of the legal ground and the ghost run one rule. For every cell of the map that lies on the
/// screen, the class of the cell is the cause that the ghost gives at the centre of the cell, and a
/// cell is clear only where the ghost is valid. The map has each class. Red when the map leaves out
/// a check of the rule (for example the gap) or reads the sight in another way than the ghost does.
#[test]
fn the_map_of_the_legal_ground_agrees_with_the_ghost_in_every_cell() {
    use std::sync::Arc;
    use turts_interaction::placement::{ground, ground_map};
    use turts_mod_api::{
        ContentId, KnowledgeBasis, KnowledgeSnapshot, ObservationPhase, VisibilityGrid, WorldPos,
    };
    let mut world = world();
    world.placement.nodes.push(Circle {
        centre: Point { x: 9.0, y: 5.0 },
        radius: 1.0,
    });
    // A second building, with ground under it (a cell inside it is blocked).
    world.placement.obstacles.push(Obstacle {
        id: 2,
        footprint: Circle {
            centre: Point { x: 12.0, y: 12.0 },
            radius: 2.0,
        },
        kind: ObstacleKind::Static { gap: 1.0 },
    });
    // The sight: the cells with a column of 8 or more (x from 32) are not observed.
    let mut observed = vec![0u8; 32];
    for cell in 0..256usize {
        if cell % 16 < 8 {
            observed[cell / 8] |= 1 << (cell % 8);
        }
    }
    world.placement.knowledge = Some(Arc::new(KnowledgeSnapshot {
        basis: KnowledgeBasis {
            match_id: 1,
            map: ContentId::parse("fixture:field").unwrap(),
            tick: 1,
            phase: ObservationPhase::Completed,
        },
        viewer: 0,
        grid: VisibilityGrid {
            size: WorldPos { x: 64., y: 64. },
            cell_size: 4.,
            columns: 16,
            rows: 16,
        },
        observed,
        explored: vec![255; 32],
        remembered_units: vec![],
        remembered_nodes: vec![],
        retention_truncated: false,
    }));
    world.placement.public_maxima = turts_rules::visibility_advice::PublicPlacementMaxima {
        unit_radius: 1.,
        static_gap: 1.,
        node_radius: 1.,
    };
    let map = ground_map(
        &world.placement,
        "forge:tower_recipe",
        0,
        vec2(64.0, 64.0),
        4096,
    )
    .expect("a map for a known recipe");
    assert_eq!((map.columns, map.rows), (64, 64));
    let mut seen = std::collections::BTreeSet::new();
    for class in &map.classes {
        seen.insert(*class);
    }
    for class in [
        ground::FREE,
        ground::UNSEEN,
        ground::OUT_OF_AREA,
        ground::BLOCKED,
        ground::NEAR_BUILDING,
        ground::NEAR_RESOURCE,
        ground::OTHER,
    ] {
        assert!(
            seen.contains(&class),
            "the map has no cell of class {class}: {seen:?}"
        );
    }
    let mut core = Core::default();
    enter(&mut core, &world);
    let mut compared = 0;
    for row in 0..22u32 {
        for column in 0..22u32 {
            let point = vec2(
                (column as f32 + 0.5) * map.cell,
                (row as f32 + 0.5) * map.cell,
            );
            let px = core.project_world_to_screen(point, &VIEW);
            let effects = core.step(
                &[InputEvent::PointerMove {
                    px,
                    over_widget: false,
                }],
                &world,
                &VIEW,
                30,
            );
            let Some(ghost) = effects.iter().find_map(|effect| match effect {
                Effect::Placement(output) => output.ghost.as_ref(),
                _ => None,
            }) else {
                continue;
            };
            if (ghost.point - point).length() > 0.05 {
                continue;
            }
            let class = map.classes[(row * map.columns + column) as usize];
            assert_eq!(
                ghost.valid,
                class == ground::FREE,
                "the cell ({column},{row}) at {point:?}: ghost {:?}, class {class}",
                ghost.reason
            );
            if let Some(reason) = &ghost.reason {
                assert_eq!(ground::class(reason), class, "{point:?}: {reason}");
            }
            compared += 1;
        }
    }
    assert!(compared > 60, "only {compared} cells were on the screen");
}

/// The ghost names the building that is in the way: the id of the lowest building in the gap, and the
/// content of the building that it overlaps. The text at the pointer reads it. Red when the cause
/// carries no name.
#[test]
fn the_ghost_names_the_building_that_blocks_or_holds_it() {
    let mut world = world();
    world
        .placement
        .obstacle_content
        .insert(1, "forge:barracks".into());
    let mut core = Core::default();
    enter(&mut core, &world);
    let ghost_at = |core: &mut Core, point: glam::Vec2| {
        let px = core.project_world_to_screen(point, &VIEW);
        let effects = core.step(
            &[InputEvent::PointerMove {
                px,
                over_widget: false,
            }],
            &world,
            &VIEW,
            30,
        );
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Placement(output) => output.ghost.clone(),
                _ => None,
            })
            .unwrap()
    };
    let blocked = ghost_at(&mut core, vec2(1.1, 1.1));
    assert_eq!(blocked.reason.as_deref(), Some("site_blocked"));
    assert_eq!(blocked.blocker.as_deref(), Some("forge:barracks"));
    let near = ghost_at(&mut core, vec2(2.2, 1.5));
    assert_eq!(near.reason.as_deref(), Some("site_near_building"));
    assert_eq!(near.blocker.as_deref(), Some("forge:barracks"));
    let free = ghost_at(&mut core, vec2(8.0, 8.0));
    assert!(free.valid);
    assert_eq!(free.blocker, None);
}

/// The cost of the map on a field the size of `hvm` (256 x 192 metres, 4 metre sight cells, 60 buildings, 14
/// fields): it is printed (run with `--nocapture`) and bounded loosely, so that a change that makes the map a
/// hundred times slower goes red. The map is made at most four times a second and only when the facts change.
#[test]
fn the_map_of_a_large_field_is_made_in_a_few_milliseconds() {
    use std::sync::Arc;
    use turts_interaction::placement::ground_map;
    use turts_mod_api::{
        ContentId, KnowledgeBasis, KnowledgeSnapshot, ObservationPhase, VisibilityGrid, WorldPos,
    };
    let mut world = world();
    world.placement.obstacles.clear();
    world.placement.build_sources.clear();
    world
        .placement
        .recipes
        .get_mut("forge:tower_recipe")
        .unwrap()
        .in_build_area = false;
    for index in 0..60u32 {
        world.placement.obstacles.push(Obstacle {
            id: index + 1,
            footprint: Circle {
                centre: Point {
                    x: 10.0 + (index % 12) as f32 * 20.0,
                    y: 10.0 + (index / 12) as f32 * 36.0,
                },
                radius: 4.5,
            },
            kind: ObstacleKind::Static { gap: 5.0 },
        });
    }
    for index in 0..14u32 {
        world.placement.nodes.push(Circle {
            centre: Point {
                x: 20.0 + index as f32 * 17.0,
                y: 60.0 + (index % 3) as f32 * 40.0,
            },
            radius: 3.0,
        });
    }
    // Two thirds of the cells are observed.
    let columns = 64usize;
    let rows = 48usize;
    let mut observed = vec![0u8; (columns * rows).div_ceil(8)];
    for cell in 0..columns * rows {
        if cell % columns < columns * 2 / 3 {
            observed[cell / 8] |= 1 << (cell % 8);
        }
    }
    world.placement.knowledge = Some(Arc::new(KnowledgeSnapshot {
        basis: KnowledgeBasis {
            match_id: 1,
            map: ContentId::parse("fixture:field").unwrap(),
            tick: 1,
            phase: ObservationPhase::Completed,
        },
        viewer: 0,
        grid: VisibilityGrid {
            size: WorldPos { x: 256., y: 192. },
            cell_size: 4.,
            columns: columns as u32,
            rows: rows as u32,
        },
        observed,
        explored: vec![255; (columns * rows).div_ceil(8)],
        remembered_units: vec![],
        remembered_nodes: vec![],
        retention_truncated: false,
    }));
    world.placement.public_maxima = turts_rules::visibility_advice::PublicPlacementMaxima {
        unit_radius: 8.0,
        static_gap: 5.0,
        node_radius: 3.0,
    };
    let started = std::time::Instant::now();
    let map = ground_map(
        &world.placement,
        "forge:tower_recipe",
        0,
        vec2(256.0, 192.0),
        65_536,
    )
    .expect("a map");
    let elapsed = started.elapsed();
    println!(
        "ground_map: {} x {} cells in {:.2} ms",
        map.columns,
        map.rows,
        elapsed.as_secs_f64() * 1000.0
    );
    assert_eq!((map.columns, map.rows), (256, 192));
    assert!(elapsed.as_millis() < 1500, "{elapsed:?}");
}

/// API 0.2.37: on a map with terrain the map of the legal ground asks the terrain check first, in the
/// order of the ghost: the cause of the terrain (a height step, ground not seen) comes before the cause of
/// the shared rule, and a footprint over a height step has its own class. Red when the class of a step is
/// the generic one, when a building in the way hides the step, or when a map with no terrain changes.
#[test]
fn the_map_of_the_legal_ground_puts_a_height_step_in_its_own_class() {
    use turts_interaction::placement::{ground, ground_map, ground_map_on};
    let mut world = world();
    world.placement.public_maxima = turts_rules::visibility_advice::PublicPlacementMaxima {
        unit_radius: 1.,
        static_gap: 1.,
        node_radius: 1.,
    };
    // A building in the build area, and a step at x from 8 m to 10 m that also covers the building gap.
    world.placement.obstacles.push(Obstacle {
        id: 2,
        footprint: Circle {
            centre: Point { x: 9.0, y: 4.0 },
            radius: 1.0,
        },
        kind: ObstacleKind::Static { gap: 1.0 },
    });
    let check = |point: glam::Vec2, radius: f32| -> Result<f32, &'static str> {
        assert_eq!(radius, 1.0, "the radius of the recipe");
        if (8.0..10.0).contains(&point.x) {
            Err("placement_nonflat")
        } else if (14.0..16.0).contains(&point.x) {
            Err("placement_unknown")
        } else {
            Ok(0.0)
        }
    };
    let map = ground_map_on(
        &world.placement,
        "forge:tower_recipe",
        0,
        vec2(32.0, 32.0),
        1024,
        Some(&check),
    )
    .unwrap();
    let at = |x: f32, y: f32| {
        map.classes[(y / map.cell) as usize * map.columns as usize + (x / map.cell) as usize]
    };
    assert_eq!(at(8.5, 12.0), ground::NONFLAT);
    assert_eq!(
        at(9.5, 4.0),
        ground::NONFLAT,
        "the step comes before the building in the way"
    );
    assert_eq!(
        at(14.5, 6.0),
        ground::UNSEEN,
        "ground not seen is the class of the fog"
    );
    assert_eq!(at(12.0, 8.0), ground::FREE);
    // With no terrain, the same cells have the cause of the shared rule, and the step is no cause.
    let plain = ground_map(
        &world.placement,
        "forge:tower_recipe",
        0,
        vec2(32.0, 32.0),
        1024,
    )
    .unwrap();
    let at_plain = |x: f32, y: f32| {
        plain.classes
            [(y / plain.cell) as usize * plain.columns as usize + (x / plain.cell) as usize]
    };
    assert_eq!(at_plain(8.5, 12.0), ground::FREE);
    assert_eq!(at_plain(9.5, 4.0), ground::BLOCKED);
    assert_eq!(ground::class("placement_nonflat"), ground::NONFLAT);
}
