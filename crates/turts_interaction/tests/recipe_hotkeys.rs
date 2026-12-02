//! API 0.2.4, row O8: the key of a production recipe. The primary selected own unit starts the
//! recipe: the placement mode for a constructor, a train order for a producer.

mod common;
use common::*;
use turts_interaction::{Core, Effect, InputEvent, placement::Recipe};
use turts_mod_api::{ActionDef, Behaviour, Binding, TargetKind};
use turts_net_protocol::{OrderTarget, UnitId};

fn world() -> TestWorld {
    let mut world = TestWorld::default();
    world.orders.push(order(
        "forge:build",
        Behaviour::Construct,
        TargetKind::ContentAtPoint,
    ));
    let mut train = order("forge:order_train", Behaviour::Produce, TargetKind::Content);
    train.units = vec!["forge:drill".into()];
    world.orders.push(train);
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
    // Unit 1 builds; unit 3 trains.
    world
        .placement
        .constructors
        .insert(1, vec!["forge:tower_recipe".into()]);
    world
        .producible
        .push((UnitId(3), "forge:train_drone".into()));
    for (action, code, recipe) in [
        ("key_build_tower", "KeyT", "forge:tower_recipe"),
        ("key_train_drone", "KeyV", "forge:train_drone"),
    ] {
        world.input.actions.push(ActionDef {
            name: action.into(),
            default: vec![Binding::Key {
                code: code.into(),
                mods: vec![],
            }],
        });
        world.recipe_hotkeys.insert(recipe.into(), action.into());
    }
    world
}

fn press(core: &mut Core, world: &TestWorld, code: &str, now_ms: u64) -> Vec<Effect> {
    core.step(
        &[InputEvent::KeyDown {
            code: code.into(),
            mods: vec![],
        }],
        world,
        &VIEW,
        now_ms,
    )
}

/// Red when the core ignores `WorldView::recipe_hotkeys`: the key does nothing.
#[test]
fn the_key_of_a_building_recipe_starts_placement_for_the_selected_constructor() {
    let world = world();
    let mut core = Core::default();
    select_world_point(&mut core, &world, UnitId(1), 10);
    let effects = press(&mut core, &world, "KeyT", 50);
    assert!(core.placement_state().taking_input, "{effects:?}");
    assert!(sent(&effects).is_empty(), "placement sends nothing yet");
}

#[test]
fn the_key_of_a_unit_recipe_sends_the_train_order_for_the_selected_producer() {
    let world = world();
    let mut core = Core::default();
    select_world_point(&mut core, &world, UnitId(3), 10);
    let effects = press(&mut core, &world, "KeyV", 50);
    let orders = sent(&effects);
    assert_eq!(orders.len(), 1, "{effects:?}");
    assert_eq!(orders[0].order, "forge:order_train");
    assert_eq!(orders[0].units, vec![UnitId(3)]);
    assert_eq!(
        orders[0].target,
        OrderTarget::Content("forge:train_drone".into())
    );
}

/// A key for a recipe that the selected unit does not have does nothing: no order, no placement.
#[test]
fn a_recipe_key_does_nothing_when_the_selection_cannot_use_the_recipe() {
    let world = world();
    let mut core = Core::default();
    // Unit 2 is a drone: no recipe. The producer key and the builder key both do nothing.
    select_world_point(&mut core, &world, UnitId(2), 10);
    for (index, code) in ["KeyT", "KeyV"].into_iter().enumerate() {
        let effects = press(&mut core, &world, code, 50 + index as u64 * 20);
        assert!(sent(&effects).is_empty(), "{code}: {effects:?}");
        assert!(!core.placement_state().taking_input, "{code}");
    }
    // And with nothing selected.
    let mut core = Core::default();
    let effects = press(&mut core, &world, "KeyV", 50);
    assert!(sent(&effects).is_empty());
}

/// T-79, rule 5: the key and the tile agree. A recipe that the build menu shows as not available
/// starts no placement and sends no order; the core gives the refusal with the unit and the recipe.
/// Red when the key ignores `WorldView::recipe_blocked`: the placement starts, or the order goes out.
#[test]
fn the_key_of_a_recipe_that_is_not_available_starts_nothing_and_gives_the_refusal() {
    let mut world = world();
    world.blocked_recipes = vec![
        (UnitId(1), "forge:tower_recipe".into()),
        (UnitId(3), "forge:train_drone".into()),
    ];
    for (unit, code, recipe) in [
        (UnitId(1), "KeyT", "forge:tower_recipe"),
        (UnitId(3), "KeyV", "forge:train_drone"),
    ] {
        let mut core = Core::default();
        select_world_point(&mut core, &world, unit, 10);
        let effects = press(&mut core, &world, code, 50);
        assert!(!core.placement_state().taking_input, "{code}: {effects:?}");
        assert!(sent(&effects).is_empty(), "{code}: {effects:?}");
        assert!(
            effects.contains(&Effect::RecipeRefused {
                unit,
                recipe: recipe.into(),
            }),
            "{code}: {effects:?}"
        );
    }
    // The same keys work again when the recipes are available.
    world.blocked_recipes.clear();
    let mut core = Core::default();
    select_world_point(&mut core, &world, UnitId(1), 10);
    let effects = press(&mut core, &world, "KeyT", 50);
    assert!(core.placement_state().taking_input, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::RecipeRefused { .. })),
        "{effects:?}"
    );
}

/// T-79, N4: a click on a tile that the build menu shows as not available gives the same refusal as
/// the key of the recipe, and starts nothing. The tile names its unit, so no selection is needed.
/// Red when the core drops the click (a dim tile is silent), or when it does not ask
/// `WorldView::recipe_blocked` (a click on an available tile gives a refusal).
#[test]
fn a_click_on_a_tile_that_is_not_available_gives_the_refusal_of_its_key() {
    let mut world = world();
    world.blocked_recipes = vec![(UnitId(1), "forge:tower_recipe".into())];
    let click = |world: &TestWorld, unit: u32, recipe: &str| {
        let mut core = Core::default();
        let effects = core.step(
            &[InputEvent::RecipeTileRefused {
                unit: UnitId(unit),
                recipe: recipe.into(),
            }],
            world,
            &VIEW,
            50,
        );
        assert!(!core.placement_state().taking_input, "{effects:?}");
        assert!(sent(&effects).is_empty(), "{effects:?}");
        effects
            .into_iter()
            .filter(|effect| matches!(effect, Effect::RecipeRefused { .. }))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        click(&world, 1, "forge:tower_recipe"),
        vec![Effect::RecipeRefused {
            unit: UnitId(1),
            recipe: "forge:tower_recipe".into(),
        }]
    );
    // A tile that is available, and a unit that the world does not have, give nothing.
    assert_eq!(click(&world, 3, "forge:train_drone"), vec![]);
    assert_eq!(click(&world, 99, "forge:tower_recipe"), vec![]);
}
