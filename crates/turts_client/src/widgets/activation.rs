//! Button activation: the button state colours, and the input or order that an activated
//! widget button sends to the interaction core.

use super::*;

// One file for each task that writes an activation (plan 3.4, L0-CORE): `place` (`UI-PLACE`),
// `alert` (`UI-ALERT`), `cancel` (`UI-HUD`, the arm of `CancelProduction` moved as it was) and
// `leave` (`UI-RESULT`). Each task fills its own file; the arm that calls it exists.
mod alert;
mod cancel;
mod leave;
mod place;

type ButtonVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static bevy::ui::Pressed>,
        Option<&'static bevy::picking::hover::Hovered>,
        &'static primitives::WidgetEnabled,
        Option<&'static primitives::WidgetButtonColour>,
        Option<&'static primitives::WidgetButtonAction>,
        &'static mut BackgroundColor,
        Option<&'static mut ImageNode>,
    ),
    With<Button>,
>;

type ButtonActionQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static primitives::WidgetButtonAction,
        Option<&'static primitives::WidgetEnabled>,
        Has<bevy::ui::InteractionDisabled>,
    ),
    With<Button>,
>;

/// The background of the button of the armed terrain tool.
pub(super) const ARMED_BUTTON: Color = Color::srgb(0.62, 0.45, 0.08);
/// The tint of the icon of a button that is not enabled: dark and part clear. The icon covers the
/// background of its button, so the background alone does not show the state.
pub(super) const DIM_ICON: Color = Color::srgba(0.42, 0.42, 0.42, 0.55);

pub(super) fn update_widget_button_states(
    runtime: Option<Res<crate::core_adapter::CoreRuntime>>,
    mut buttons: ButtonVisualQuery<'_, '_>,
) {
    let armed = runtime.as_deref().and_then(|r| r.terrain_preview.as_ref());
    for (pressed, hovered, enabled, colour, action, mut background, icon) in &mut buttons {
        let tint = if enabled.0 { Color::WHITE } else { DIM_ICON };
        if let Some(mut icon) = icon
            && icon.color != tint
        {
            icon.color = tint;
        }
        let is_armed = armed.is_some_and(|preview| {
            matches!(action.map(|action| &action.0), Some(primitives::WidgetAction::TerrainWork { tool, .. }) if *tool == preview.input.tool)
        });
        *background = BackgroundColor(if let Some(colour) = colour {
            colour.0.with_alpha(if enabled.0 { 1.0 } else { 0.35 })
        } else if !enabled.0 {
            Color::srgb(0.20, 0.20, 0.20)
        } else if is_armed {
            ARMED_BUTTON
        } else if pressed.is_some() {
            Color::srgb(0.10, 0.30, 0.36)
        } else if hovered.is_some_and(|hovered| hovered.0) {
            Color::srgb(0.18, 0.40, 0.44)
        } else {
            Color::srgb(0.13, 0.26, 0.30)
        });
    }
}

/// A click on a tile of the build menu that is not enabled. Bevy gives no `Activate` for a button
/// with `InteractionDisabled`, so the click itself is read: the interaction core gets the tile,
/// and the player gets the reason of the tile as a notice, as with the key of the recipe.
pub(super) fn refuse_disabled_tile(
    click: On<bevy::picking::events::PointerClick>,
    actions: ButtonActionQuery<'_, '_>,
    queue: Option<ResMut<CoreInputQueue>>,
) {
    if click.button != bevy::picking::pointer::PointerButton::Primary {
        return;
    }
    let (Ok((action, enabled, interaction_disabled)), Some(mut queue)) =
        (actions.get(click.entity), queue)
    else {
        return;
    };
    if !(interaction_disabled || enabled.is_some_and(|enabled| !enabled.0)) {
        return;
    }
    let (unit, recipe) = match &action.0 {
        primitives::WidgetAction::Place {
            constructor,
            content,
        } => (*constructor, content),
        primitives::WidgetAction::Produce {
            producer,
            content_id,
        } => (*producer, content_id),
        _ => return,
    };
    queue
        .0
        .push(turts_interaction::InputEvent::RecipeTileRefused {
            unit: turts_net_protocol::UnitId(unit),
            recipe: recipe.clone(),
        });
}

pub(super) fn activate_widget(
    trigger: On<Activate>,
    actions: ButtonActionQuery<'_, '_>,
    mut queue: ResMut<CoreInputQueue>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut volumes: Option<ResMut<crate::volume_settings::VolumeSettings>>,
    mut surrender: Option<ResMut<crate::surrender::SurrenderPrompt>>,
) {
    let Ok((action, enabled, interaction_disabled)) = actions.get(trigger.entity) else {
        return;
    };
    if interaction_disabled || enabled.is_some_and(|enabled| !enabled.0) {
        return;
    }
    match &action.0 {
        // The engine action `leave_match` (API 0.2.4, row H23) asks "Surrender?"; every other input
        // goes to the core as before.
        primitives::WidgetAction::Input { name } if name == "leave_match" => {
            leave::activate(surrender.as_deref_mut(), &state)
        }
        // The engine action `toggle_sound` (API 0.2.4, row H25) flips the sound switch. It is a
        // client preference, so it never goes to the interaction core.
        primitives::WidgetAction::Input { name } if name == "toggle_sound" => {
            if let Some(volumes) = volumes.as_mut() {
                volumes.sound_on = !volumes.sound_on;
            }
        }
        primitives::WidgetAction::Input { name } => {
            queue
                .0
                .push(turts_interaction::InputEvent::UiAction { name: name.clone() });
        }
        primitives::WidgetAction::Order { id } => queue
            .0
            .push(turts_interaction::InputEvent::UiAction { name: id.clone() }),
        primitives::WidgetAction::TerrainWork { order, tool } => queue.0.push(
            turts_interaction::InputEvent::TerrainWork(turts_interaction::terrain::Input {
                order: order.clone(),
                tool: tool.clone(),
            }),
        ),
        primitives::WidgetAction::UtilityRoute { order, utility } => queue.0.push(
            turts_interaction::InputEvent::UtilityRoute(turts_interaction::utility::Input {
                order: order.clone(),
                utility: utility.clone(),
            }),
        ),
        primitives::WidgetAction::UnloadResume {
            match_id,
            map,
            unit,
            depot,
            unload_order,
            work_order,
            designation,
        } => {
            if let (Ok(match_id), Ok(map)) =
                (match_id.parse(), turts_mod_api::ContentId::parse(map))
            {
                queue.0.push(turts_interaction::InputEvent::UnloadResume(
                    turts_interaction::terrain::UnloadResume {
                        identity: (match_id, map),
                        unit: turts_net_protocol::UnitId(*unit),
                        depot: turts_net_protocol::UnitId(*depot),
                        unload_order: unload_order.clone(),
                        work_order: work_order.clone(),
                        designation: designation.clone(),
                    },
                ));
            }
        }
        primitives::WidgetAction::CenterCamera { x, y } => {
            if x.is_finite() && y.is_finite() {
                queue.0.push(turts_interaction::InputEvent::UiCameraCenter {
                    position: Vec2::new(*x, *y),
                });
            }
        }
        primitives::WidgetAction::Select { unit } => {
            queue.0.push(turts_interaction::InputEvent::UiAction {
                name: format!("ui_select:{unit}"),
            })
        }
        primitives::WidgetAction::Produce {
            producer,
            content_id,
        } => {
            let Some(acquired) = acquired.as_ref() else {
                return;
            };
            let Some(slot) = state.welcome.map(|welcome| welcome.slot) else {
                return;
            };
            let Some(replica) = state.replica.as_ref() else {
                return;
            };
            let Some(unit) = replica
                .units
                .get(producer)
                .filter(|unit| unit.owner_slot == slot)
            else {
                return;
            };
            let Some(unit_id) = turts_mod_api::ContentId::parse(&unit.content_id).ok() else {
                return;
            };
            let Some(definition) = acquired.0.content.catalog.units.get(&unit_id) else {
                return;
            };
            let accepts = definition.producer.as_ref().is_some_and(|producer| {
                producer
                    .recipes
                    .iter()
                    .any(|recipe| recipe.to_string() == *content_id)
            }) || definition.research.as_ref().is_some_and(|station| {
                station
                    .technologies
                    .iter()
                    .any(|technology| technology.to_string() == *content_id)
            });
            if accepts {
                let Some(order) = sources::produce_order(&acquired.0.content, &unit.content_id)
                    .map(|(id, _)| id.to_string())
                else {
                    return;
                };
                queue.0.push(turts_interaction::InputEvent::UiOrder {
                    order,
                    units: vec![turts_net_protocol::UnitId(*producer)],
                    target: turts_interaction::UiOrderTarget::Content(content_id.clone()),
                });
            }
        }
        primitives::WidgetAction::CancelProduction {
            producer,
            job: job_id,
        } => cancel::activate(producer, job_id, &mut queue, &state, acquired.as_deref()),
        primitives::WidgetAction::Place {
            constructor,
            content,
        } => place::activate(
            *constructor,
            content,
            &mut queue,
            &state,
            acquired.as_deref(),
        ),
        primitives::WidgetAction::FocusAlert { x, y, unit } => {
            alert::activate(*x, *y, *unit, &mut queue, &state, acquired.as_deref())
        }
    }
}

#[cfg(test)]
mod armed_tests {
    use super::*;
    use crate::core_adapter::CoreRuntime;

    #[test]
    fn the_button_of_the_armed_terrain_tool_shows_as_active() {
        let mut app = App::new();
        let mut runtime = CoreRuntime::default();
        runtime.terrain_preview = Some(turts_interaction::terrain::Preview {
            input: turts_interaction::terrain::Input {
                order: "quarry:order_work".into(),
                tool: "quarry:spade".into(),
            },
            target_elevation: None,
            cells: vec![],
            rectangle: None,
            can_submit: false,
            reason: None,
        });
        app.insert_resource(runtime);
        app.add_systems(Update, update_widget_button_states);
        let button = |tool: &str| {
            (
                Button,
                primitives::WidgetEnabled(true),
                primitives::WidgetButtonAction(primitives::WidgetAction::TerrainWork {
                    order: "quarry:order_work".into(),
                    tool: tool.into(),
                }),
                BackgroundColor::default(),
            )
        };
        let armed = app.world_mut().spawn(button("quarry:spade")).id();
        let other = app.world_mut().spawn(button("quarry:backfill")).id();
        app.update();
        let colour = |app: &App, entity| app.world().get::<BackgroundColor>(entity).unwrap().0;
        assert_eq!(colour(&app, armed), ARMED_BUTTON);
        assert_ne!(colour(&app, other), ARMED_BUTTON);
        app.world_mut()
            .resource_mut::<CoreRuntime>()
            .terrain_preview = None;
        app.update();
        assert_ne!(colour(&app, armed), ARMED_BUTTON);
    }

    /// T-79, N4: a click on a tile of the build menu that is not enabled tells the interaction
    /// core which tile it was (the core gives the reason of the tile as a notice). Red when a dim
    /// tile is silent: Bevy gives no `Activate` for a button with `InteractionDisabled`. An
    /// enabled tile, the right mouse button, and a dim button that is not a tile give nothing here.
    #[test]
    fn a_click_on_a_tile_that_is_not_enabled_tells_the_core_which_tile() {
        use bevy::picking::pointer::PointerButton;
        let mut app = App::new();
        app.init_resource::<CoreInputQueue>()
            .add_observer(refuse_disabled_tile);
        let window = app.world_mut().spawn(Window::default()).id();
        let button = |app: &mut App, enabled: bool, action: primitives::WidgetAction| {
            let mut entity = app.world_mut().spawn((
                Button,
                primitives::WidgetEnabled(enabled),
                primitives::WidgetButtonAction(action),
            ));
            if !enabled {
                entity.insert(bevy::ui::InteractionDisabled);
            }
            entity.id()
        };
        let place = primitives::WidgetAction::Place {
            constructor: 4,
            content: "muster:turret_recipe".into(),
        };
        let produce = primitives::WidgetAction::Produce {
            producer: 6,
            content_id: "muster:scout_recipe".into(),
        };
        let menu = primitives::WidgetAction::Input {
            name: "menu".into(),
        };
        let refused = |unit: u32, recipe: &str| turts_interaction::InputEvent::RecipeTileRefused {
            unit: turts_net_protocol::UnitId(unit),
            recipe: recipe.into(),
        };
        let cases = [
            (
                false,
                place.clone(),
                PointerButton::Primary,
                Some(refused(4, "muster:turret_recipe")),
            ),
            (
                false,
                produce,
                PointerButton::Primary,
                Some(refused(6, "muster:scout_recipe")),
            ),
            (true, place.clone(), PointerButton::Primary, None),
            (false, place, PointerButton::Secondary, None),
            (false, menu, PointerButton::Primary, None),
        ];
        for (enabled, action, mouse_button, expected) in cases {
            let entity = button(&mut app, enabled, action.clone());
            let location = bevy::picking::pointer::Location {
                target: bevy::camera::NormalizedRenderTarget::Window(
                    bevy::window::WindowRef::Entity(window)
                        .normalize(Some(window))
                        .unwrap(),
                ),
                position: Vec2::ZERO,
            };
            app.world_mut()
                .trigger(bevy::picking::events::PointerClick {
                    entity,
                    pointer: bevy::picking::events::Pointer::new(
                        bevy::picking::pointer::PointerId::Mouse,
                        location,
                    ),
                    button: mouse_button,
                    hit: bevy::picking::backend::HitData::new(window, 0.0, None, None),
                    duration: std::time::Duration::from_millis(10),
                    count: 1,
                });
            app.world_mut().flush();
            let queued = std::mem::take(&mut app.world_mut().resource_mut::<CoreInputQueue>().0);
            assert_eq!(
                queued,
                expected.into_iter().collect::<Vec<_>>(),
                "enabled {enabled}, {action:?}, {mouse_button:?}"
            );
        }
    }

    /// T-79, rule 7: a button that is not enabled dims its icon too, because the icon covers the
    /// background of the button. Red when only the background changes: the icon stays white.
    #[test]
    fn a_button_that_is_not_enabled_dims_its_icon() {
        let mut app = App::new();
        app.add_systems(Update, update_widget_button_states);
        let button = |enabled| {
            (
                Button,
                primitives::WidgetEnabled(enabled),
                BackgroundColor::default(),
                ImageNode::default(),
            )
        };
        let (dim, lit) = (
            app.world_mut().spawn(button(false)).id(),
            app.world_mut().spawn(button(true)).id(),
        );
        app.update();
        let icon = |app: &App, entity| app.world().get::<ImageNode>(entity).unwrap().color;
        assert_eq!(icon(&app, dim), DIM_ICON);
        assert_eq!(icon(&app, lit), Color::WHITE);
        // The state changes back with the button.
        app.world_mut()
            .get_mut::<primitives::WidgetEnabled>(dim)
            .unwrap()
            .0 = true;
        app.update();
        assert_eq!(icon(&app, dim), Color::WHITE);
    }
}
