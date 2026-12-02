//! Input repairs of the lane input2: an order is never dropped without a word, an armed order takes
//! the minimap click, a box drag works in each direction, Escape opens the menu only as it is
//! bound, and a mobile unit under the pointer wins over a building. Each test names the defect that
//! turns it red.
#[allow(dead_code)]
mod common;

use common::{OTHER, OWN, TestWorld, VIEW, click, ids, sent, unit};
use glam::{Vec2, vec2};
use std::collections::BTreeMap;
use turts_interaction::{Core, Effect, InputEvent, UnitView, WorldView, camera::CameraOptions};
use turts_mod_api::{Binding, Button, Capability, EngineOverride, Shape};
use turts_net_protocol::{OrderTarget, UnitId};

fn notice_keys(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Notice { text_key, .. } => Some(text_key.clone()),
            _ => None,
        })
        .collect()
}

fn select_drones(core: &mut Core, world: &TestWorld) {
    let a = core.project_world_to_screen(vec2(-2.0, -2.0), &VIEW);
    let b = core.project_world_to_screen(vec2(8.0, 2.0), &VIEW);
    drag(core, world, a, b, 5);
}

fn drag(core: &mut Core, world: &TestWorld, from: Vec2, to: Vec2, now_ms: u64) {
    core.step(
        &[
            InputEvent::PointerMove {
                px: from,
                over_widget: false,
            },
            InputEvent::PointerDown {
                button: Button::Left,
                px: from,
                over_widget: false,
            },
            InputEvent::PointerMove {
                px: to,
                over_widget: false,
            },
            InputEvent::PointerUp {
                button: Button::Left,
                px: to,
                over_widget: false,
            },
        ],
        world,
        &VIEW,
        now_ms,
    );
}

fn arm(core: &mut Core, world: &TestWorld, action: &str) {
    core.step(
        &[InputEvent::UiAction {
            name: action.into(),
        }],
        world,
        &VIEW,
        10,
    );
}

/// Red when a click on the ground with an armed order that needs a unit (the attack order of
/// `forge` and `hvm`) sends nothing, shows nothing and drops the order (the QA defect: "no new seq").
#[test]
fn a_ground_click_for_a_unit_order_shows_a_notice_and_keeps_the_order_armed() {
    let world = TestWorld::default();
    let mut core = Core::default();
    select_drones(&mut core, &world);
    assert_eq!(ids(&core), vec![UnitId(1), UnitId(2)]);
    arm(&mut core, &world, "key_order_attack");
    assert_eq!(core.pending_order_id(), Some("forge:order_attack"));
    // A point of the ground with no unit on it.
    let ground = core.project_world_to_screen(vec2(30.0, 30.0), &VIEW);
    let effects = click(&mut core, &world, Button::Left, ground, vec![], 20);
    assert!(sent(&effects).is_empty());
    assert_eq!(notice_keys(&effects), vec!["target_invalid".to_owned()]);
    assert_eq!(
        core.pending_order_id(),
        Some("forge:order_attack"),
        "still armed"
    );
    // The next click on the enemy unit sends the order.
    let enemy = core.project_world_to_screen(vec2(12.0, 0.0), &VIEW);
    let effects = click(&mut core, &world, Button::Left, enemy, vec![], 30);
    let orders = sent(&effects);
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].target, OrderTarget::Unit(UnitId(4)));
    assert_eq!(core.pending_order_id(), None);
}

/// Red when the minimap click moves the camera and drops the armed order (the QA defect).
#[test]
fn an_armed_order_and_a_left_click_on_the_minimap_give_the_order_at_that_map_point() {
    let world = TestWorld {
        map_size: Some(vec2(64.0, 64.0)),
        ..Default::default()
    };
    let mut core = Core::default();
    select_drones(&mut core, &world);
    let camera = core.camera_state();
    arm(&mut core, &world, "key_order_attack");
    // The enemy trooper stands at (12, 0): local (12/64, 0).
    let effects = core.step(
        &[InputEvent::Minimap {
            button: Button::Left,
            local: [12.0 / 64.0, 0.0],
        }],
        &world,
        &VIEW,
        20,
    );
    let orders = sent(&effects);
    assert_eq!(orders.len(), 1, "{effects:?}");
    assert_eq!(orders[0].target, OrderTarget::Unit(UnitId(4)));
    assert_eq!(core.camera_state(), camera, "the camera stays");
    assert_eq!(core.pending_order_id(), None);
    // A move order takes a point of the ground.
    arm(&mut core, &world, "key_order_move");
    let effects = core.step(
        &[InputEvent::Minimap {
            button: Button::Left,
            local: [0.5, 0.5],
        }],
        &world,
        &VIEW,
        30,
    );
    let orders = sent(&effects);
    assert_eq!(orders.len(), 1);
    assert!(
        matches!(orders[0].target, OrderTarget::Point(p) if (p.x - 32.0).abs() < 1e-3 && (p.y - 32.0).abs() < 1e-3)
    );
    assert_eq!(core.camera_state(), camera);
}

/// An armed unit order and a minimap click at the ground: a notice, still armed, camera stays.
#[test]
fn an_armed_unit_order_on_empty_minimap_ground_shows_a_notice() {
    let world = TestWorld::default();
    let mut core = Core::default();
    select_drones(&mut core, &world);
    let camera = core.camera_state();
    arm(&mut core, &world, "key_order_attack");
    let effects = core.step(
        &[InputEvent::Minimap {
            button: Button::Left,
            local: [0.9, 0.9],
        }],
        &world,
        &VIEW,
        20,
    );
    assert!(sent(&effects).is_empty());
    assert_eq!(notice_keys(&effects), vec!["target_invalid".to_owned()]);
    assert_eq!(core.pending_order_id(), Some("forge:order_attack"));
    assert_eq!(core.camera_state(), camera);
}

/// Without an armed order a left click on the minimap still moves the camera (no regression).
#[test]
fn a_minimap_click_without_an_armed_order_still_moves_the_camera() {
    let world = TestWorld::default();
    let mut core = Core::default();
    let effects = core.step(
        &[InputEvent::Minimap {
            button: Button::Left,
            local: [0.25, 0.75],
        }],
        &world,
        &VIEW,
        20,
    );
    assert!(effects.iter().any(|e| matches!(e, Effect::CameraChanged)));
    assert_eq!(core.camera_state().look_at, vec2(16.0, 48.0));
}

/// Red when a box drag that starts at the right or at the bottom selects nothing.
#[test]
fn a_box_drag_selects_in_each_direction() {
    let world = TestWorld::default();
    let around = |a: Vec2, b: Vec2, core: &Core| {
        (
            core.project_world_to_screen(a, &VIEW),
            core.project_world_to_screen(b, &VIEW),
        )
    };
    for (name, from, to) in [
        (
            "left to right, top to bottom",
            vec2(-2.0, -2.0),
            vec2(8.0, 2.0),
        ),
        (
            "right to left, bottom to top",
            vec2(8.0, 2.0),
            vec2(-2.0, -2.0),
        ),
        (
            "right to left, top to bottom",
            vec2(8.0, -2.0),
            vec2(-2.0, 2.0),
        ),
        (
            "left to right, bottom to top",
            vec2(-2.0, 2.0),
            vec2(8.0, -2.0),
        ),
    ] {
        let mut core = Core::default();
        let (a, b) = around(from, to, &core);
        drag(&mut core, &world, a, b, 5);
        assert_eq!(ids(&core), vec![UnitId(1), UnitId(2)], "{name}");
    }
}

fn bound_menu_world(menu: Vec<Binding>) -> TestWorld {
    let mut world = TestWorld::default();
    world.input.engine_overrides = vec![EngineOverride {
        name: "menu".into(),
        bindings: menu,
    }];
    world
}

fn escape(core: &mut Core, world: &TestWorld) -> Vec<Effect> {
    core.step(
        &[
            InputEvent::KeyDown {
                code: "Escape".into(),
                mods: vec![],
            },
            InputEvent::KeyUp {
                code: "Escape".into(),
            },
        ],
        world,
        &VIEW,
        50,
    )
}

fn opens_menu(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::ShellAction { action } if action == "menu"))
}

/// Red when Escape with nothing to cancel opens the menu although the package binds `menu` to F10
/// only (the key bound to `cancel` alone must do nothing).
#[test]
fn escape_opens_the_menu_only_when_the_menu_is_bound_to_it() {
    let f10 = vec![Binding::Key {
        code: "F10".into(),
        mods: vec![],
    }];
    let world = bound_menu_world(f10);
    let mut core = Core::default();
    assert!(!opens_menu(&escape(&mut core, &world)), "menu is F10 only");
    // The engine default binds the menu to Escape as well: it opens.
    let world = TestWorld::default();
    let mut core = Core::default();
    assert!(opens_menu(&escape(&mut core, &world)), "default binding");
}

/// Escape cancels an armed order first and does not open the menu (no regression).
#[test]
fn escape_cancels_an_armed_order_before_it_can_open_the_menu() {
    let world = TestWorld::default();
    let mut core = Core::default();
    select_drones(&mut core, &world);
    arm(&mut core, &world, "key_order_attack");
    let effects = escape(&mut core, &world);
    assert!(!opens_menu(&effects));
    assert_eq!(core.pending_order_id(), None);
    assert_eq!(core.selected_units().len(), 2, "the selection stays");
}

/// A `WorldView` with the body shapes of the client: a tall box for a building, a capsule for a
/// unit. The pick then follows the ray, as it does in the client.
struct Shaped {
    inner: TestWorld,
    box_shape: Shape,
    capsule: Shape,
}

impl WorldView for Shaped {
    fn units(&self) -> &[UnitView] {
        self.inner.units()
    }
    fn nodes(&self) -> &[turts_interaction::NodeView] {
        self.inner.nodes()
    }
    fn unit_pick_shape(&self, unit: &UnitView) -> Option<(&Shape, f32)> {
        let shape = if unit.capabilities.contains(&Capability::Movement) {
            &self.capsule
        } else {
            &self.box_shape
        };
        Some((shape, 0.0))
    }
    fn own_slot(&self) -> turts_net_protocol::SlotId {
        self.inner.own_slot()
    }
    fn orders(&self) -> &[turts_mod_api::OrderDef] {
        self.inner.orders()
    }
    fn order_rules(&self) -> &turts_mod_api::OrderRulesDef {
        self.inner.order_rules()
    }
    fn input_map(&self) -> &turts_mod_api::InputMapDef {
        self.inner.input_map()
    }
    fn selection_priority(&self) -> &[String] {
        self.inner.selection_priority()
    }
    fn can_gather(&self, unit: &UnitView, node: &turts_interaction::NodeView) -> bool {
        self.inner.can_gather(unit, node)
    }
    fn can_weapon_target(&self, unit: &UnitView, target: &UnitView) -> bool {
        self.inner.can_weapon_target(unit, target)
    }
    fn interaction_settings(&self) -> turts_interaction::InteractionSettings {
        self.inner.interaction_settings()
    }
    fn camera_options(&self) -> CameraOptions {
        self.inner.camera_options()
    }
    fn map_size(&self) -> Option<Vec2> {
        self.inner.map_size()
    }
    fn runtime_binding_overrides(&self) -> &BTreeMap<String, Vec<Binding>> {
        self.inner.runtime_binding_overrides()
    }
}

fn click_on(core: &mut Core, world: &dyn WorldView, px: Vec2, now_ms: u64) {
    core.step(
        &[
            InputEvent::PointerDown {
                button: Button::Left,
                px,
                over_widget: false,
            },
            InputEvent::PointerUp {
                button: Button::Left,
                px,
                over_widget: false,
            },
        ],
        world,
        &VIEW,
        now_ms,
    );
}

fn building_in_front_of_infantry() -> Shaped {
    let inner = TestWorld {
        units: vec![
            // The building stands nearer to the camera; the infantry stands behind it.
            unit(10, "forge:drill", OWN, vec2(0.0, 0.0), &[]),
            unit(
                11,
                "forge:drone",
                OWN,
                vec2(0.0, -3.0),
                &[Capability::Movement, Capability::Weapon],
            ),
            unit(
                12,
                "muster:trooper",
                OTHER,
                vec2(20.0, 0.0),
                &[Capability::Movement],
            ),
        ],
        ..Default::default()
    };
    Shaped {
        inner,
        box_shape: Shape::Cuboid {
            x: 6.0,
            y: 6.0,
            z: 8.0,
        },
        capsule: Shape::Capsule {
            radius: 0.4,
            height: 1.6,
        },
    }
}

/// Red when a click on an infantry unit that the box of a building covers selects the building
/// (the QA defect: "three times of three").
#[test]
fn a_click_on_a_unit_behind_a_building_selects_the_unit() {
    let world = building_in_front_of_infantry();
    let mut core = Core::default();
    let infantry = core.project_world_to_screen(vec2(0.0, -3.0), &VIEW) + vec2(0.0, -10.0);
    click_on(&mut core, &world, infantry, 20);
    assert_eq!(ids(&core), vec![UnitId(11)]);
    // The pixel of the building body that no unit covers still selects the building.
    let wall = core.project_world_to_screen(vec2(0.0, 2.0), &VIEW) + vec2(0.0, -20.0);
    click_on(&mut core, &world, wall, 900);
    assert_eq!(ids(&core), vec![UnitId(10)]);
}

/// Red when a box that starts on the world and ends over a widget (the HUD bar) selects nothing (the QA
/// defect "a drag selects nothing"; reproduced in the browser with a drag that ends over the bottom bar).
#[test]
fn a_box_that_ends_over_a_widget_still_selects() {
    let world = TestWorld::default();
    let mut core = Core::default();
    let from = core.project_world_to_screen(vec2(-2.0, -2.0), &VIEW);
    let to = core.project_world_to_screen(vec2(8.0, 2.0), &VIEW);
    core.step(
        &[
            InputEvent::PointerDown {
                button: Button::Left,
                px: to,
                over_widget: false,
            },
            InputEvent::PointerMove {
                px: from,
                over_widget: true,
            },
            InputEvent::PointerUp {
                button: Button::Left,
                px: from,
                over_widget: true,
            },
        ],
        &world,
        &VIEW,
        5,
    );
    assert_eq!(ids(&core), vec![UnitId(1), UnitId(2)]);
    // A click (no drag) that ends over a widget does nothing, as before.
    let mut core = Core::default();
    let px = core.project_world_to_screen(vec2(0.0, 0.0), &VIEW);
    core.step(
        &[
            InputEvent::PointerDown {
                button: Button::Left,
                px,
                over_widget: false,
            },
            InputEvent::PointerUp {
                button: Button::Left,
                px,
                over_widget: true,
            },
        ],
        &world,
        &VIEW,
        5,
    );
    assert!(ids(&core).is_empty());
}

/// Red when the hotkey of an order that no selected unit can give arms the cursor and drops the click
/// with no word (trucks and the attack key).
#[test]
fn an_order_that_no_selected_unit_can_give_is_not_armed_and_says_so() {
    let world = TestWorld::default();
    let mut core = Core::default();
    // The drill (unit 3) is selected; the attack order lists only drones and gatherers.
    let px = core.project_world_to_screen(vec2(0.0, 6.0), &VIEW);
    click_on(&mut core, &world, px, 5);
    assert_eq!(ids(&core), vec![UnitId(3)]);
    let effects = core.step(
        &[InputEvent::UiAction {
            name: "key_order_attack".into(),
        }],
        &world,
        &VIEW,
        10,
    );
    assert_eq!(
        notice_keys(&effects),
        vec!["no_applicable_order".to_owned()]
    );
    // T-79, rule 3: the notice names the order that the player asked for. Red when it does not:
    // the client then shows "<unit>: <reason>" with no order name.
    let asked = world
        .orders
        .iter()
        .find(|order| order.hotkey == "key_order_attack")
        .map(|order| order.id.clone());
    assert!(asked.is_some());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Notice { order, .. } if *order == asked)),
        "{effects:?}"
    );
    assert_eq!(core.pending_order_id(), None);
}
