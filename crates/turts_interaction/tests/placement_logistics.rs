//! G7 (API 0.2.28): the client lays belts, arms and drills. The belt drag, the corner, the rotate
//! action and the snap of a drill are rules of the pure core; each test names what makes it red.
#[allow(dead_code)]
mod common;
use common::*;
use glam::vec2;
use turts_interaction::{
    Core, Effect, InputEvent,
    placement::{Input, Lay, Recipe, belt_path},
};
use turts_mod_api::{Behaviour, Binding, Button, EngineOverride, Facing, InputMapDef, TargetKind};
use turts_net_protocol::{OrderTarget, UnitId};
use turts_rules::placement::{Circle, Point};

const BELT: &str = "forge:build_belt";
const ARM: &str = "forge:build_arm";
const DRILL: &str = "forge:build_drill";

fn recipe(lay: Lay, radius: f32) -> Recipe {
    Recipe {
        lay,
        radius,
        gap: 0.0,
        node_clearance: 0.0,
        in_build_area: false,
    }
}

fn world() -> TestWorld {
    let mut world = TestWorld {
        input: InputMapDef {
            actions: vec![],
            engine_overrides: vec![EngineOverride {
                name: "rotate".into(),
                bindings: vec![Binding::Key {
                    code: "KeyR".into(),
                    mods: vec![],
                }],
            }],
        },
        ..TestWorld::default()
    };
    world.orders.push(order(
        "forge:build",
        Behaviour::Construct,
        TargetKind::ContentAtPoint,
    ));
    for (id, recipe) in [
        (BELT, recipe(Lay::Line { pitch: 1.0 }, 0.5)),
        (ARM, recipe(Lay::Facing, 0.4)),
        (DRILL, recipe(Lay::Drill { reach: 1.0 }, 1.2)),
    ] {
        world.placement.recipes.insert(id.into(), recipe);
    }
    world
        .placement
        .constructors
        .insert(1, vec![BELT.into(), ARM.into(), DRILL.into()]);
    world.placement.nodes.push(Circle {
        centre: Point { x: 10.5, y: 16.0 },
        radius: 1.0,
    });
    world
}

fn enter(core: &mut Core, world: &TestWorld, recipe: &str) {
    select_world_point(core, world, UnitId(1), 10);
    core.step(
        &[InputEvent::Placement(Input {
            constructor: 1,
            content: recipe.into(),
        })],
        world,
        &VIEW,
        20,
    );
    assert!(core.placement_state().taking_input);
}

/// The sent placements, with the points rounded to a hundredth (the pointer goes through the
/// camera and back).
fn orders(effects: &[Effect]) -> Vec<(f32, f32, Option<Facing>)> {
    let round = |value: f32| (value * 100.0).round() / 100.0;
    sent(effects)
        .iter()
        .map(|order| match &order.target {
            OrderTarget::ContentAtPoint { point, facing, .. } => {
                (round(point.x), round(point.y), *facing)
            }
            other => panic!("not a placement: {other:?}"),
        })
        .collect()
}

fn drag(core: &mut Core, world: &TestWorld, from: glam::Vec2, to: glam::Vec2) -> Vec<Effect> {
    let down = core.project_world_to_screen(from, &VIEW);
    let up = core.project_world_to_screen(to, &VIEW);
    core.step(
        &[
            InputEvent::PointerMove {
                px: down,
                over_widget: false,
            },
            InputEvent::PointerDown {
                button: Button::Left,
                px: down,
                over_widget: false,
            },
            InputEvent::PointerMove {
                px: up,
                over_widget: false,
            },
        ],
        world,
        &VIEW,
        30,
    );
    core.step(
        &[InputEvent::PointerUp {
            button: Button::Left,
            px: up,
            over_widget: false,
        }],
        world,
        &VIEW,
        40,
    )
}

/// Red when the corner piece keeps the side of the leg before it: the belt would run on past the
/// corner into nothing, and the line would not turn.
#[test]
fn a_belt_path_turns_at_the_corner_and_each_piece_faces_the_next() {
    let path = belt_path(vec2(0.0, 0.0), vec2(3.0, 2.0), 1.0, Facing::PosX);
    let cells: Vec<(f32, f32)> = path.iter().map(|(p, _)| (p.x, p.y)).collect();
    assert_eq!(
        cells,
        vec![(0., 0.), (1., 0.), (2., 0.), (3., 0.), (3., 1.), (3., 2.)]
    );
    let sides: Vec<Facing> = path.iter().map(|(_, f)| *f).collect();
    assert_eq!(
        sides,
        vec![
            Facing::PosX,
            Facing::PosX,
            Facing::PosX,
            Facing::PosY, // the corner: it faces the second leg
            Facing::PosY,
            Facing::PosY,
        ]
    );
    // Backwards, and the long side first when it is the vertical one.
    let back = belt_path(vec2(0.0, 4.0), vec2(-1.0, 0.0), 1.0, Facing::PosX);
    assert_eq!(back.first().unwrap().1, Facing::NegY);
    assert_eq!(back[3].1, Facing::NegY);
    assert_eq!(
        back[4].1,
        Facing::NegX,
        "the corner at (0, 0) faces the second leg"
    );
    assert_eq!(back.last().unwrap().0, vec2(-1.0, 0.0));
    // One cell: the rotate side.
    let one = belt_path(vec2(2.2, 2.0), vec2(2.4, 2.1), 1.0, Facing::NegY);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].1, Facing::NegY);
}

/// Red when a drag sends one order, or sends pieces that do not follow the grid, or no facing.
#[test]
fn a_drag_lays_one_order_for_each_belt_piece_with_its_facing() {
    let world = world();
    let mut core = Core::default();
    enter(&mut core, &world, BELT);
    let effects = drag(&mut core, &world, vec2(16.0, 8.0), vec2(19.0, 10.0));
    let laid = orders(&effects);
    assert_eq!(
        laid,
        vec![
            (16.0, 8.0, Some(Facing::PosX)),
            (17.0, 8.0, Some(Facing::PosX)),
            (18.0, 8.0, Some(Facing::PosX)),
            (19.0, 8.0, Some(Facing::PosY)),
            (19.0, 9.0, Some(Facing::PosY)),
            (19.0, 10.0, Some(Facing::PosY)),
        ]
    );
    assert!(
        !core.placement_state().taking_input,
        "the placement ends after the drag"
    );
}

/// Red when the rotate action does nothing before the click, or the click ignores the side.
#[test]
fn the_rotate_action_turns_an_arm_before_it_is_placed() {
    let world = world();
    let mut core = Core::default();
    enter(&mut core, &world, ARM);
    for _ in 0..3 {
        core.step(
            &[InputEvent::KeyDown {
                code: "KeyR".into(),
                mods: vec![],
            }],
            &world,
            &VIEW,
            25,
        );
    }
    // PosX -> PosY -> NegX -> NegY
    let px = core.project_world_to_screen(vec2(15.0, 8.0), &VIEW);
    let effects = click(&mut core, &world, Button::Left, px, vec![], 40);
    assert_eq!(orders(&effects), vec![(15.0, 8.0, Some(Facing::NegY))]);
}

/// Red when a building without a side also gets one (the order would carry a facing that nothing
/// reads), or when a plain click on a belt piece has none.
#[test]
fn only_a_building_with_a_side_sends_a_facing() {
    let mut world = world();
    world
        .placement
        .recipes
        .insert("forge:build_press".into(), recipe(Lay::Point, 1.2));
    world
        .placement
        .constructors
        .get_mut(&1)
        .unwrap()
        .push("forge:build_press".into());
    let mut core = Core::default();
    enter(&mut core, &world, "forge:build_press");
    let px = core.project_world_to_screen(vec2(30.0, 8.0), &VIEW);
    let effects = click(&mut core, &world, Button::Left, px, vec![], 40);
    assert_eq!(orders(&effects), vec![(30.0, 8.0, None)]);
    let mut core = Core::default();
    enter(&mut core, &world, BELT);
    let px = core.project_world_to_screen(vec2(30.4, 8.2), &VIEW);
    let effects = click(&mut core, &world, Button::Left, px, vec![], 40);
    assert_eq!(
        orders(&effects),
        vec![(30.0, 8.0, Some(Facing::PosX))],
        "a belt piece snaps to the grid"
    );
}

/// Red when the drill ghost stays where the pointer is: the player would need to hit a band of
/// 0.5 units beside the ore. The ghost goes beside the node and a far spot is refused.
#[test]
fn a_drill_ghost_snaps_beside_the_node_and_a_far_spot_is_refused() {
    let world = world();
    let mut core = Core::default();
    enter(&mut core, &world, DRILL);
    let near = core.project_world_to_screen(vec2(14.0, 16.4), &VIEW);
    let effects = core.step(
        &[InputEvent::PointerMove {
            px: near,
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
    let distance = ghost.point.distance(vec2(10.5, 16.0));
    assert!(
        (distance - 2.7).abs() < 0.01,
        "the drill stands at 2.7 from the node, got {distance}"
    );
    assert!(ghost.valid, "{:?}", ghost.reason);
    let far = core.project_world_to_screen(vec2(40.0, 4.0), &VIEW);
    let effects = core.step(
        &[InputEvent::PointerMove {
            px: far,
            over_widget: false,
        }],
        &world,
        &VIEW,
        50,
    );
    let ghost = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Placement(output) => output.ghost.clone(),
            _ => None,
        })
        .unwrap();
    assert!(!ghost.valid);
    assert_eq!(ghost.reason.as_deref(), Some("target_invalid"));
}
