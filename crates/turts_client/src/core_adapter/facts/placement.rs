//! Placement reads only the committed replica and the accepted catalog.

use crate::{content::ClientContent, replica::Replica};
use turts_interaction::placement::{Facts, Lay, Recipe};
use turts_mod_api::{ContentId, Footprint};
use turts_rules::placement::{BuildSource, Circle, Obstacle, ObstacleKind, Point, QueueFill};

pub(in crate::core_adapter) fn build(
    facts: &mut Facts,
    replica: &Replica,
    content: &ClientContent,
) {
    *facts = Facts::default();
    facts.knowledge = replica.knowledge.clone();
    for unit in content.catalog.units.values() {
        let Footprint::Circle { radius } = unit.footprint;
        facts.public_maxima.unit_radius = facts.public_maxima.unit_radius.max(radius);
        facts.public_maxima.static_gap = facts
            .public_maxima
            .static_gap
            .max(unit.placement.map_or(0., |rule| rule.gap));
    }
    for node in content.catalog.nodes.values() {
        facts.public_maxima.node_radius = facts.public_maxima.node_radius.max(node.radius);
    }
    for (id, recipe) in &content.catalog.production {
        let Some(output) = content.catalog.units.get(&recipe.output_unit) else {
            continue;
        };
        let Some(placement) = output.placement else {
            continue;
        };
        let Footprint::Circle { radius } = output.footprint;
        facts.recipes.insert(
            id.to_string(),
            Recipe {
                lay: if output.conveyor.is_some() {
                    Lay::Line {
                        pitch: radius * 2.0,
                    }
                } else if output.inserter.is_some() {
                    Lay::Facing
                } else if let Some(extractor) = &output.extractor {
                    Lay::Drill {
                        reach: extractor.interaction_range,
                    }
                } else {
                    Lay::Point
                },
                radius,
                gap: placement.gap,
                node_clearance: placement.node_clearance,
                in_build_area: placement.in_build_area,
            },
        );
    }
    // API 0.2.31: research changes the build radius that an own unit type gives.
    let own_stats = replica.own_stats(&content.catalog);
    for (id, unit) in &replica.units {
        let Some(definition) = ContentId::parse(&unit.content_id)
            .ok()
            .and_then(|id| content.catalog.units.get(&id))
        else {
            continue;
        };
        let Some((_, position)) = unit.samples.back() else {
            continue;
        };
        let Footprint::Circle { radius } = definition.footprint;
        let footprint = Circle {
            centre: Point {
                x: position.x,
                y: position.y,
            },
            radius,
        };
        let site = replica.is_site(*id);
        if !site {
            if let Some(area) = definition.build_area {
                let area = own_stats
                    .as_ref()
                    .filter(|(slot, _)| *slot == unit.owner_slot)
                    .map_or(area, |(_, table)| {
                        table.apply_f32(
                            turts_mod_api::StatKind::BuildRadius,
                            &unit.content_id,
                            area,
                        )
                    });
                facts
                    .build_sources
                    .entry(unit.owner_slot)
                    .or_default()
                    .push(BuildSource {
                        footprint,
                        build_area: area,
                    });
            }
            if let Some(constructor) = &definition.constructor {
                facts.constructors.insert(
                    *id,
                    constructor
                        .buildings
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                );
                facts.queues.insert(
                    *id,
                    QueueFill {
                        held: replica.construction_queue(*id).len() as u32,
                        capacity: u32::from(constructor.queue_capacity),
                    },
                );
            }
        }
        let mobile = definition.movement.is_some() && !site;
        if !mobile {
            facts.obstacle_content.insert(*id, unit.content_id.clone());
        }
        facts.obstacles.push(Obstacle {
            id: *id,
            footprint,
            kind: if mobile {
                ObstacleKind::Mobile
            } else {
                ObstacleKind::Static {
                    gap: definition.placement.map_or(0.0, |placement| placement.gap),
                }
            },
        });
    }
    // A held construction order takes its spot at once, as the server checks it
    // (`construction::check_placement`): a second building cannot go on a queued spot. The ids
    // count down from the top, where no unit id is.
    let mut held_id = u32::MAX;
    for (_, orders) in replica.construction_queues() {
        for held in orders {
            let Some(output) = ContentId::parse(&held.content)
                .ok()
                .and_then(|recipe| content.catalog.production.get(&recipe))
                .and_then(|recipe| content.catalog.units.get(&recipe.output_unit))
            else {
                continue;
            };
            let Footprint::Circle { radius } = output.footprint;
            facts
                .obstacle_content
                .insert(held_id, output.id.to_string());
            facts.obstacles.push(Obstacle {
                id: held_id,
                footprint: Circle {
                    centre: Point {
                        x: held.point.x,
                        y: held.point.y,
                    },
                    radius,
                },
                kind: ObstacleKind::Static {
                    gap: output.placement.map_or(0.0, |placement| placement.gap),
                },
            });
            held_id -= 1;
        }
    }
    for node in replica.nodes.values().filter(|node| node.remaining > 0) {
        let Some(definition) = ContentId::parse(&node.content_id)
            .ok()
            .and_then(|id| content.catalog.nodes.get(&id))
        else {
            continue;
        };
        facts.nodes.push(Circle {
            centre: Point {
                x: node.pos.x,
                y: node.pos.y,
            },
            radius: definition.radius,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replica::{ReplicaContext, SnapshotOutcome};
    use turts_net_protocol::{
        ConstructionQueue, HeldOrder, Pos, SlotId, Snapshot, UnitId, UnitSnapshot,
    };
    use turts_rules::placement::{Reason, Site, Verdict, View, check};

    /// A held construction order of the own constructor is an obstacle for the client check, with the
    /// footprint and the gap of its building, as the server checks it (`construction::check_placement`).
    /// Red when the client leaves the held spots out: a second building on a queued spot then shows green.
    #[test]
    fn a_held_order_blocks_the_ghost_on_its_spot_and_holds_the_gap_round_it() {
        let catalog = crate::repair_test_catalog::catalog();
        let (recipe, output) = catalog
            .production
            .iter()
            .find_map(|(id, recipe)| {
                let unit = catalog.units.get(&recipe.output_unit)?;
                unit.placement.is_some().then(|| (id.clone(), unit.clone()))
            })
            .expect("a recipe whose building has a placement");
        let Footprint::Circle { radius } = output.footprint;
        let gap = output.placement.map_or(0.0, |placement| placement.gap);
        let content = ClientContent {
            catalog,
            ..Default::default()
        };
        let mut replica = Replica::new(20);
        replica.set_context(ReplicaContext::new(content.clone(), 0));
        let mut snapshot = Snapshot {
            tick: 1,
            units: vec![UnitSnapshot {
                unit_id: UnitId(1),
                content_id: "skirmish:engineer".into(),
                owner_slot: SlotId(0),
                pos: Pos { x: 4.0, y: 4.0 },
                site: false,
                facing: None,
            }],
            ..Default::default()
        };
        snapshot.records.construction_queues = vec![ConstructionQueue {
            constructor: UnitId(1),
            orders: vec![HeldOrder {
                content: recipe.to_string(),
                point: Pos { x: 40.0, y: 40.0 },
            }],
        }];
        assert_eq!(
            replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
            SnapshotOutcome::Applied { replayed: 0 }
        );
        let mut facts = Facts::default();
        build(&mut facts, &replica, &content);
        let held = facts
            .obstacles
            .iter()
            .find(|obstacle| obstacle.footprint.centre == Point { x: 40.0, y: 40.0 })
            .expect("the held order is an obstacle");
        assert_eq!(held.footprint.radius, radius);
        assert_eq!(held.kind, ObstacleKind::Static { gap });
        assert_eq!(
            facts.obstacle_content.get(&held.id),
            Some(&output.id.to_string()),
            "the text at the pointer can name the queued building"
        );
        let verdict = |x: f32| {
            check(
                &Site {
                    footprint: Circle {
                        centre: Point { x, y: 40.0 },
                        radius,
                    },
                    gap,
                    node_clearance: 0.0,
                    in_build_area: false,
                    queue: None,
                },
                &View {
                    map_width: 100.0,
                    map_height: 100.0,
                    build_sources: &[],
                    obstacles: &facts.obstacles,
                    nodes: &[],
                },
                |_| true,
            )
        };
        assert_eq!(
            verdict(40.0),
            Verdict::Refused {
                reason: Reason::SiteBlocked,
                blocker: Some(held.id)
            }
        );
        if gap > 0.0 {
            assert!(matches!(
                verdict(40.0 + 2.0 * radius + gap * 0.5),
                Verdict::Refused {
                    reason: Reason::SiteNearBuilding,
                    ..
                }
            ));
        }
        assert_eq!(verdict(40.0 + 2.0 * radius + gap + 1.0), Verdict::Valid);
        // With no held order the spot is free.
        let mut empty = Replica::new(20);
        empty.set_context(ReplicaContext::new(content.clone(), 0));
        snapshot.records.construction_queues.clear();
        empty.apply_snapshot(&snapshot, bevy::platform::time::Instant::now());
        let mut none = Facts::default();
        build(&mut none, &empty, &content);
        assert!(
            none.obstacles
                .iter()
                .all(|obstacle| obstacle.footprint.centre != Point { x: 40.0, y: 40.0 })
        );
    }
}
