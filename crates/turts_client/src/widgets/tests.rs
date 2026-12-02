use super::*;
use std::collections::BTreeMap;

fn test_tooltip_style() -> turts_mod_api::TooltipStyle {
    turts_mod_api::TooltipStyle {
        background: "#000000".into(),
        colour: "#ffffff".into(),
        font: None,
        size: 12,
    }
}

/// API 0.2.4, row H13: the `size` of a button sets the pixel size of its label, and with no `size`
/// the label keeps 14 pixels (the tooltip font of 0.2.3). Red when the size is ignored.
#[test]
fn a_button_label_takes_the_size_of_the_button_and_keeps_14_without_one() {
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let (selection, groups, alerts, bindings) =
        (Vec::new(), BTreeMap::new(), Vec::new(), BTreeMap::new());
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let button = |size: Option<u16>| Widget {
        id: "b".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(80.0),
            h: turts_mod_api::Dimension::Px(24.0),
        },
        layer: 1,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: Some(TextValue::Literal("Go".into())),
            action: ButtonAction::Input("toggle_guide".into()),
            hotkey_label: false,
            font: turts_mod_api::Written::from_source(None),
            size: turts_mod_api::Written::from_source(size),
        },
    };
    let mut size_of = |size: Option<u16>| {
        let id = spawn_widget(
            &mut world,
            None,
            &button(size),
            Vec2::splat(400.0),
            &context,
            "test",
            &test_tooltip_style(),
            None,
        );
        world.get::<TextFont>(id).expect("the label").font_size
    };
    assert_eq!(size_of(Some(21)), FontSize::Px(21.0));
    assert_eq!(size_of(None), FontSize::Px(14.0));
}

#[test]
fn authored_minimap_root_clips_marker_extents_to_its_widget_rect() {
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let alerts = Vec::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let widget = Widget {
        id: "minimap".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(200.0),
            h: turts_mod_api::Dimension::Px(200.0),
        },
        layer: 1,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::MinimapView {
            background: None,
            frame: "#ffffff".into(),
            unit_size: 4.0,
            ping: Some("#ffcc00".into()),
        },
    };

    let root = spawn_widget(
        &mut world,
        None,
        &widget,
        Vec2::splat(400.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );

    assert_eq!(
        world.get::<Node>(root).unwrap().overflow,
        Overflow::clip(),
        "the authored minimap root must clip frame, unit, node, and ping pixels to its rectangle"
    );
}

#[test]
fn hidden_widget_ancestor_hides_child_and_removes_its_world_capture() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::asset::AssetPlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::transform::TransformPlugin,
        bevy::camera::visibility::VisibilityPlugin,
    ));
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let alerts = Vec::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let child = Widget {
        id: "guide.close".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(80.0),
            h: turts_mod_api::Dimension::Px(24.0),
        },
        layer: 1,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: Some(TextValue::Literal("Close".into())),
            action: ButtonAction::Input("toggle_guide".into()),
            hotkey_label: false,
            font: Default::default(),
            size: Default::default(),
        },
    };
    let parent = Widget {
        id: "guide".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(200.0),
            h: turts_mod_api::Dimension::Px(100.0),
        },
        layer: 0,
        visible: vec![Predicate::GuideOpen],
        tooltip: None,
        widget: Primitive::Box {
            fill: None,
            border: None,
            children: vec![child],
        },
    };
    let parent_id = spawn_widget(
        app.world_mut(),
        None,
        &parent,
        Vec2::new(200.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    let child_id = app
        .world()
        .get::<Children>(parent_id)
        .and_then(|children| children.iter().next())
        .expect("guide parent has its authored close button");

    app.update();

    assert_eq!(
        app.world().get::<InheritedVisibility>(child_id),
        Some(&InheritedVisibility::HIDDEN),
        "a hidden guide child must not remain visible in the hierarchy"
    );
    assert!(
        !app.world().iter_entities().any(|entity| {
            entity.contains::<UiCaptureRoot>()
                && entity
                    .get::<InheritedVisibility>()
                    .is_some_and(|visibility| visibility.get())
        }),
        "a hidden guide close button must not capture world input"
    );

    let open_context = sources::SourceContext {
        guide_open: true,
        ..context
    };
    refresh_bound_widgets(app.world_mut(), &open_context);
    app.update();
    assert_eq!(
        app.world().get::<InheritedVisibility>(child_id),
        Some(&InheritedVisibility::VISIBLE),
        "opening the guide must make its inherited child visible"
    );
    assert!(
        app.world().iter_entities().any(|entity| {
            entity.contains::<UiCaptureRoot>()
                && entity
                    .get::<InheritedVisibility>()
                    .is_some_and(|visibility| visibility.get())
        }),
        "an open guide button must capture world input"
    );

    refresh_bound_widgets(app.world_mut(), &context);
    app.update();
    assert_eq!(
        app.world().get::<InheritedVisibility>(child_id),
        Some(&InheritedVisibility::HIDDEN),
        "closing the guide must hide the inherited child again"
    );
    assert!(
        !app.world().iter_entities().any(|entity| {
            entity.contains::<UiCaptureRoot>()
                && entity
                    .get::<InheritedVisibility>()
                    .is_some_and(|visibility| visibility.get())
        }),
        "a closed guide button must not capture world input"
    );
}

#[test]
fn icon_only_hotkey_button_still_renders_effective_binding_and_tracks_hover() {
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: vec![turts_mod_api::ActionDef {
            name: "centre_selection".into(),
            default: vec![turts_mod_api::Binding::Key {
                code: "KeyC".into(),
                mods: Vec::new(),
            }],
        }],
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let widget = Widget {
        id: "card/centre".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(40.0),
            h: turts_mod_api::Dimension::Px(40.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: None,
            action: ButtonAction::Input("centre_selection".into()),
            hotkey_label: true,
            font: Default::default(),
            size: Default::default(),
        },
    };
    let entity = spawn_widget(
        &mut world,
        None,
        &widget,
        Vec2::new(100.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    // A button with no label shows the key alone: no space before it.
    assert_eq!(world.get::<Text>(entity).unwrap().0, "[C]");
    assert_eq!(
        world.get::<bevy::picking::hover::Hovered>(entity),
        Some(&bevy::picking::hover::Hovered(false))
    );
}

/// HUD4, defect 1 (found in the browser). Red when a `Text` widget of `wrap: false` and
/// `align: Centre` stays at the left edge of its box: the alert row of the HUD then hid the first
/// letters (the unit name) of a notice. The padding is the free room: half for Centre, all for Right.
#[test]
fn unwrapped_centre_and_right_text_gets_the_free_room_as_left_padding() {
    use turts_mod_api::TextAlign;
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let text_widget = |align, wrap| Widget {
        id: "notice".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(700.0),
            h: turts_mod_api::Dimension::Px(24.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Text {
            text: turts_mod_api::TextValue::Literal("Gun turret: That unit cannot do this.".into()),
            font: None,
            size: 17,
            colour: "#ffffff".into(),
            align,
            wrap,
        },
    };
    let spawn = |world: &mut World, align, wrap| {
        let entity = spawn_widget(
            world,
            None,
            &text_widget(align, wrap),
            Vec2::new(1280.0, 720.0),
            &context,
            "test",
            &test_tooltip_style(),
            None,
        );
        // The layout of the last frame: a node of 700 pixels and a text of 300 pixels.
        world.entity_mut(entity).insert((
            ComputedNode {
                size: Vec2::new(700.0, 24.0),
                ..default()
            },
            bevy::text::TextLayoutInfo {
                scale_factor: 1.0,
                size: Vec2::new(300.0, 17.0),
                ..default()
            },
        ));
        entity
    };
    let centre = spawn(&mut world, TextAlign::Centre, false);
    let right = spawn(&mut world, TextAlign::Right, false);
    let left = spawn(&mut world, TextAlign::Left, false);
    let wrapped = spawn(&mut world, TextAlign::Centre, true);
    align_unwrapped_text(&mut world);
    let padding = |world: &World, entity| world.get::<Node>(entity).unwrap().padding.left;
    assert_eq!(padding(&world, centre), Val::Px(200.0));
    assert_eq!(padding(&world, right), Val::Px(400.0));
    assert_eq!(padding(&world, left), Val::ZERO);
    assert_eq!(
        padding(&world, wrapped),
        Val::ZERO,
        "a wrapped text is laid out in the width of its box by Bevy"
    );
    // A text wider than its box gets no padding.
    world.entity_mut(centre).insert(bevy::text::TextLayoutInfo {
        scale_factor: 1.0,
        size: Vec2::new(900.0, 17.0),
        ..default()
    });
    align_unwrapped_text(&mut world);
    assert_eq!(padding(&world, centre), Val::ZERO);
}

/// The text of an icon-only hotkey button of `width` pixels that the key `code` triggers.
fn hotkey_button_text(code: &str, width: f32) -> String {
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: vec![turts_mod_api::ActionDef {
            name: "centre_selection".into(),
            default: vec![turts_mod_api::Binding::Key {
                code: code.into(),
                mods: Vec::new(),
            }],
        }],
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let widget = Widget {
        id: "card/key".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(width),
            h: turts_mod_api::Dimension::Px(56.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: None,
            action: ButtonAction::Input("centre_selection".into()),
            hotkey_label: true,
            font: Default::default(),
            size: Default::default(),
        },
    };
    let entity = spawn_widget(
        &mut world,
        None,
        &widget,
        Vec2::new(400.0, 400.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    world.get::<Text>(entity).unwrap().0.clone()
}

/// HUD4, defect 2. Red when a long key name ("Delete") is the label of a 56 pixel command button:
/// the label of the screenshot was "[Delete" with the bracket cut off.
#[test]
fn a_command_button_shows_the_short_key_name_and_never_a_word_wider_than_itself() {
    // A long name has a short form, so the whole label shows: "[Del]", not " [Delete]".
    assert_eq!(hotkey_button_text("Delete", 56.0), "[Del]");
    assert_eq!(hotkey_button_text("PageDown", 56.0), "[PgDn]");
    assert_eq!(hotkey_button_text("Escape", 56.0), "[Esc]");
    assert_eq!(hotkey_button_text("KeyQ", 56.0), "[Q]");
    // A button too small for the short form cuts the word, it does not let it out of the button.
    let narrow = hotkey_button_text("Backspace", 40.0);
    assert!(
        narrow.chars().count() as f32 * 0.6 * 14.0 <= 40.0,
        "the label {narrow:?} is wider than a 40 pixel button"
    );
}

#[test]
fn dynamic_list_values_refresh_without_replacing_button_entities() {
    let mut world = World::new();
    let mut replica = crate::replica::Replica::new(20);
    replica.units.insert(
        1,
        crate::replica::UnitReplica {
            content_id: "test:scout".into(),
            owner_slot: 0,
            facing: None,
            samples: std::collections::VecDeque::from([(
                1,
                turts_net_protocol::Pos { x: 1.0, y: 1.0 },
            )]),
        },
    );
    let mut content = crate::content::ClientContent::default();
    let id = turts_mod_api::ContentId::parse("test:scout").unwrap();
    content.catalog.units.insert(
        id.clone(),
        turts_mod_api::ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: vec![],
            vision: None,
            consumes: Vec::new(),
            income: None,
            provides: Vec::new(),

            acquire: None,
            armour: None,
            constructor: None,
            repairer: None,
            placement: None,
            build_area: None,
            id,
            name: "Scout".into(),
            footprint: turts_mod_api::Footprint::Circle { radius: 1.0 },
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            field: None,
        },
    );
    let initial_content = content.clone();
    let selection = [1];
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &initial_content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    assert_eq!(
        text_value(
            &TextValue::Format(
                "value {0} then {1}".into(),
                vec![Value::Literal("{1}".into()), Value::Literal("done".into())]
            ),
            &context,
            None
        ),
        "value {1} then done",
        "renderer formatting must not rescan inserted placeholder text",
    );
    let row = Widget {
        id: "row".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(80.0),
            h: turts_mod_api::Dimension::Px(20.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Box {
            fill: None,
            border: Some("#abcdef".into()),
            children: vec![Widget {
                id: "row.button".into(),
                at: None,
                size: Size {
                    w: turts_mod_api::Dimension::Px(80.0),
                    h: turts_mod_api::Dimension::Px(20.0),
                },
                layer: 0,
                visible: Vec::new(),
                tooltip: None,
                widget: Primitive::Button {
                    icon: None,
                    label: Some(TextValue::Item(ItemField::Name)),
                    action: ButtonAction::Item(turts_mod_api::ActionField::Action),
                    hotkey_label: false,
                    font: Default::default(),
                    size: Default::default(),
                },
            }],
        },
    };
    let list = Widget {
        id: "units".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(100.0),
            h: turts_mod_api::Dimension::Px(100.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::List {
            source: turts_mod_api::Source::SelectionUnits,
            direction: turts_mod_api::Direction::Vertical,
            gap: 2,
            max_items: 4,
            item: Box::new(row),
        },
    };
    let root = spawn_widget(
        &mut world,
        None,
        &list,
        Vec2::new(100.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    refresh_bound_widgets(&mut world, &context);
    let row_entity = world
        .iter_entities()
        .find(|entity| {
            entity
                .get::<primitives::AuthoredWidgetId>()
                .is_some_and(|id| id.0.starts_with("units/row["))
        })
        .unwrap()
        .id();
    let row_id = world.get::<Children>(row_entity).unwrap()[0];
    assert_eq!(
        world.get::<Node>(row_entity).unwrap().border,
        UiRect::all(placement::pixel(1.0)),
        "the authored Box row keeps its border after initial placement"
    );
    world.get_mut::<Node>(row_entity).unwrap().overflow = Overflow::scroll();
    assert_eq!(world.get::<Text>(row_id).unwrap().0, "Scout");
    assert_eq!(
        world
            .get::<primitives::WidgetButtonAction>(row_id)
            .unwrap()
            .0,
        primitives::WidgetAction::Select { unit: 1 }
    );

    content
        .catalog
        .units
        .get_mut(&turts_mod_api::ContentId::parse("test:scout").unwrap())
        .unwrap()
        .name = "Scout II".into();
    let updated_context = sources::SourceContext {
        content: &content,
        ..context
    };
    refresh_bound_widgets(&mut world, &updated_context);
    let updated_row = world
        .iter_entities()
        .find(|entity| {
            entity
                .get::<primitives::AuthoredWidgetId>()
                .is_some_and(|id| id.0.starts_with("units/row["))
        })
        .unwrap()
        .id();
    assert_eq!(
        updated_row, row_entity,
        "the real row entity survives changing source values"
    );
    let updated_button = world.get::<Children>(updated_row).unwrap()[0];
    assert_eq!(updated_button, row_id);
    assert_eq!(world.get::<Text>(updated_button).unwrap().0, "Scout II");
    assert_eq!(
        world.get::<Node>(updated_row).unwrap().border,
        UiRect::all(placement::pixel(1.0)),
        "reconciliation updates geometry without replacing the Box border"
    );
    assert_eq!(
        world.get::<Node>(updated_row).unwrap().overflow,
        Overflow::scroll(),
        "reconciliation preserves the row's existing overflow style"
    );
    assert!(
        world
            .get::<Children>(root)
            .is_some_and(|children| children.contains(&updated_row))
    );
}

#[test]
fn text_that_appears_after_an_empty_binding_keeps_authored_typography() {
    let mut world = World::new();
    world.insert_resource(assets::WidgetAssets::default());
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let alerts = Vec::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let text = Widget {
        id: "notice".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Fit,
            h: turts_mod_api::Dimension::Fit,
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Text {
            text: TextValue::Bind(Value::LastNotice),
            font: None,
            size: 21,
            colour: "#abcdef".into(),
            align: turts_mod_api::TextAlign::Centre,
            wrap: true,
        },
    };
    let entity = spawn_widget(
        &mut world,
        None,
        &text,
        Vec2::new(300.0, 120.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    refresh_bound_widgets(&mut world, &context);
    assert!(world.get::<Text>(entity).is_none());

    let updated_context = sources::SourceContext {
        last_notice: Some("New alert"),
        ..context
    };
    refresh_bound_widgets(&mut world, &updated_context);
    assert_eq!(world.get::<Text>(entity).unwrap().0, "New alert");
    assert_eq!(
        world.get::<TextFont>(entity).unwrap().font_size,
        FontSize::Px(21.0)
    );
    assert_eq!(
        world.get::<TextColor>(entity).unwrap().0,
        primitives::parse_colour("#abcdef").unwrap()
    );
    assert!(world.get::<TextLayout>(entity).is_some());
}

#[test]
fn grid_item_tooltips_inherit_context_and_template_tooltips_override_it() {
    let mut replica = crate::replica::Replica::new(20);
    replica.units.insert(
        1,
        crate::replica::UnitReplica {
            content_id: "test:worker".into(),
            owner_slot: 0,
            facing: None,
            samples: Default::default(),
        },
    );
    let worker_id = turts_mod_api::ContentId::parse("test:worker").unwrap();
    let mut content = crate::content::ClientContent::default();
    content.catalog.units.insert(
        worker_id.clone(),
        turts_mod_api::ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: vec![],
            vision: None,
            consumes: Vec::new(),
            income: None,
            provides: Vec::new(),

            acquire: None,
            armour: None,
            constructor: None,
            repairer: None,
            placement: None,
            build_area: None,
            id: worker_id.clone(),
            name: "Worker".into(),
            footprint: turts_mod_api::Footprint::Circle { radius: 1.0 },
            movement: Some(turts_mod_api::MovementDef::ground(2.0)),
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            field: None,
        },
    );
    let move_id = turts_mod_api::ContentId::parse("test:move").unwrap();
    let attack_id = turts_mod_api::ContentId::parse("test:attack").unwrap();
    let order = |id: &str,
                 name: &str,
                 behaviour: turts_mod_api::Behaviour,
                 target: turts_mod_api::TargetKind,
                 hotkey: &str,
                 description: &str,
                 column: u8| turts_mod_api::OrderDef {
        id: id.into(),
        name: name.into(),
        behaviour,
        target,
        fire: None,
        engage: None,
        icon: String::new(),
        hotkey: hotkey.into(),
        cursor: None,
        card: Some(turts_mod_api::CardCell { row: 0, column }),
        units: vec![worker_id.to_string()],
        description: description.into(),
    };
    content.catalog.orders.insert(
        move_id.clone(),
        order(
            "test:move",
            "Move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            "key_move",
            "Move description",
            0,
        ),
    );
    content.catalog.orders.insert(
        attack_id.clone(),
        order(
            "test:attack",
            "Attack",
            turts_mod_api::Behaviour::Attack,
            turts_mod_api::TargetKind::Unit,
            "key_attack",
            "Attack description",
            1,
        ),
    );
    content.input_map.actions = vec![
        turts_mod_api::ActionDef {
            name: "key_move".into(),
            default: vec![turts_mod_api::Binding::Key {
                code: "KeyM".into(),
                mods: Vec::new(),
            }],
        },
        turts_mod_api::ActionDef {
            name: "key_attack".into(),
            default: vec![turts_mod_api::Binding::Key {
                code: "KeyA".into(),
                mods: Vec::new(),
            }],
        },
    ];
    content.order_rules.smart = vec![
        turts_mod_api::SmartOrder {
            target: turts_mod_api::SmartTarget::Ground,
            needs: turts_mod_api::Capability::Movement,
            order: "test:move".into(),
        },
        turts_mod_api::SmartOrder {
            target: turts_mod_api::SmartTarget::ForeignUnit,
            needs: turts_mod_api::Capability::Weapon,
            order: "test:attack".into(),
        },
    ];
    let selection = [1];
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &content.input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let inherited = Value::Format(
        "{0} | {1} | {2} | {3}".into(),
        vec![
            Value::Item(ItemField::Name),
            Value::Item(ItemField::Title),
            Value::Item(ItemField::Body),
            Value::Item(ItemField::Reason),
        ],
    );
    let make_grid = |id: &str, template_tooltip: Option<Value>| Widget {
        id: id.into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(130.0),
            h: turts_mod_api::Dimension::Px(36.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: Some(inherited.clone()),
        widget: Primitive::Grid {
            source: turts_mod_api::Source::CommandCard,
            columns: 2,
            rows: 1,
            cell: (64, 32),
            gap: 2,
            item: Box::new(Widget {
                id: "order".into(),
                at: None,
                size: Size {
                    w: turts_mod_api::Dimension::Fill,
                    h: turts_mod_api::Dimension::Fill,
                },
                layer: 0,
                visible: Vec::new(),
                tooltip: template_tooltip,
                widget: Primitive::Button {
                    icon: None,
                    label: Some(TextValue::Item(ItemField::Name)),
                    action: ButtonAction::Item(turts_mod_api::ActionField::Action),
                    hotkey_label: false,
                    font: Default::default(),
                    size: Default::default(),
                },
            }),
        },
    };

    let mut world = World::new();
    let grid = spawn_widget(
        &mut world,
        None,
        &make_grid("card", None),
        Vec2::new(200.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    refresh_bound_widgets(&mut world, &context);
    assert!(world.get::<primitives::WidgetTooltip>(grid).is_none());
    let mut rows = world
        .iter_entities()
        .filter_map(|entity| {
            let action = entity.get::<primitives::WidgetButtonAction>()?;
            Some((action.0.clone(), entity.id()))
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|(action, _)| format!("{action:?}"));
    assert_eq!(rows.len(), 2);
    let move_button = rows
        .iter()
        .find(|(action, _)| {
            action
                == &primitives::WidgetAction::Order {
                    id: "test:move".into(),
                }
        })
        .unwrap()
        .1;
    let attack_button = rows
        .iter()
        .find(|(action, _)| {
            action
                == &primitives::WidgetAction::Order {
                    id: "test:attack".into(),
                }
        })
        .unwrap()
        .1;
    assert_eq!(
        world
            .get::<primitives::WidgetTooltip>(move_button)
            .unwrap()
            .0,
        // The reason is empty: the separator before it goes (the rule of `format_value`).
        "Move | M | Move description"
    );
    assert_eq!(
        world
            .get::<primitives::WidgetTooltip>(attack_button)
            .unwrap()
            .0,
        "Attack | A | Attack description | Requires a selected unit with this capability"
    );
    assert_eq!(
        world.get::<primitives::WidgetEnabled>(attack_button),
        Some(&primitives::WidgetEnabled(false))
    );

    let override_grid = spawn_widget(
        &mut world,
        None,
        &make_grid("override_card", Some(Value::Item(ItemField::Name))),
        Vec2::new(200.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        None,
    );
    refresh_bound_widgets(&mut world, &context);
    let override_button = world
        .iter_entities()
        .find(|entity| {
            entity.contains::<Button>()
                && entity
                    .get::<primitives::AuthoredWidgetId>()
                    .is_some_and(|id| {
                        id.0.starts_with("override_card/") && id.0.contains("test:move")
                    })
        })
        .unwrap()
        .id();
    assert_eq!(
        world
            .get::<primitives::WidgetTooltip>(override_button)
            .unwrap()
            .0,
        "Move"
    );
    assert!(
        world
            .get::<primitives::WidgetTooltip>(override_grid)
            .is_none()
    );
}

#[test]
fn disabled_authored_button_cannot_dispatch_an_action() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, WidgetsPlugin))
        .init_resource::<CoreInputQueue>()
        .init_resource::<crate::ingest::ReplicaState>()
        .init_resource::<crate::commands::PendingCommands>();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let item = sources::ItemData {
        fields: vec![(ItemField::Enabled, serde_json::json!(false))],
        ..Default::default()
    };
    let button = Widget {
        id: "test.disabled".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(80.0),
            h: turts_mod_api::Dimension::Px(24.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: Some(TextValue::Literal("Disabled".into())),
            action: ButtonAction::Input("toggle_guide".into()),
            hotkey_label: false,
            font: Default::default(),
            size: Default::default(),
        },
    };
    let entity = spawn_widget(
        app.world_mut(),
        None,
        &button,
        Vec2::new(100.0, 100.0),
        &context,
        "test",
        &test_tooltip_style(),
        Some(&item),
    );
    refresh_bound_widgets(app.world_mut(), &context);
    assert!(
        app.world()
            .get::<bevy::ui::InteractionDisabled>(entity)
            .is_some()
    );
    app.world_mut().trigger(Activate { entity });
    assert!(app.world().resource::<CoreInputQueue>().0.is_empty());
    assert!(!app.world().resource::<guide::GuideOpen>().is_open);
}

/// API 0.2.4, row H25: a mod button with the action `toggle_sound` flips the sound switch and sends
/// nothing to the interaction core; `Bind(SoundState)` reads the words of the state in the context
/// (the same rule as the engine switch); `SoundOn` follows the same state.
#[test]
fn toggle_sound_button_flips_the_switch_and_its_words_and_predicate_follow_the_state() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, WidgetsPlugin))
        .init_resource::<CoreInputQueue>()
        .init_resource::<crate::ingest::ReplicaState>()
        .init_resource::<crate::commands::PendingCommands>()
        .insert_resource(crate::volume_settings::VolumeSettings::default());
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let off = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let on = sources::SourceContext {
        sound_on: true,
        ..off
    };
    assert!(!values::predicate_matches(&Predicate::SoundOn, &off));
    assert!(values::predicate_matches(&Predicate::SoundOn, &on));
    assert!(values::predicate_matches(
        &Predicate::Not(Box::new(Predicate::SoundOn)),
        &off
    ));
    assert_eq!(
        sources::read_value(&Value::SoundState, off),
        serde_json::json!("Sound: off")
    );
    assert_eq!(
        sources::read_value(&Value::SoundState, on),
        serde_json::json!("Sound: on")
    );

    let button = Widget {
        id: "test.sound".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(124.0),
            h: turts_mod_api::Dimension::Px(28.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Button {
            icon: None,
            label: Some(TextValue::Bind(Value::SoundState)),
            action: ButtonAction::Input("toggle_sound".into()),
            hotkey_label: false,
            font: Default::default(),
            size: Default::default(),
        },
    };
    let entity = spawn_widget(
        app.world_mut(),
        None,
        &button,
        Vec2::new(200.0, 200.0),
        &off,
        "test",
        &test_tooltip_style(),
        None,
    );
    refresh_bound_widgets(app.world_mut(), &off);
    assert_eq!(app.world().get::<Text>(entity).unwrap().0, "Sound: off");

    app.world_mut().trigger(Activate { entity });
    assert!(
        app.world()
            .resource::<crate::volume_settings::VolumeSettings>()
            .sound_on,
        "the button turns the sound on"
    );
    assert!(
        app.world().resource::<CoreInputQueue>().0.is_empty(),
        "the action is a client preference: nothing goes to the interaction core"
    );
    refresh_bound_widgets(app.world_mut(), &on);
    assert_eq!(app.world().get::<Text>(entity).unwrap().0, "Sound: on");
    app.world_mut().trigger(Activate { entity });
    assert!(
        !app.world()
            .resource::<crate::volume_settings::VolumeSettings>()
            .sound_on
    );
}

/// A key that a mod bound to the engine action `toggle_sound` (`engine_overrides`) sends the shell
/// action; the client flips the switch. A shell action of another name does not.
#[test]
fn the_shell_action_toggle_sound_flips_the_switch() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<guide::GuideOpen>()
        .insert_resource(crate::volume_settings::VolumeSettings::default())
        .insert_resource(crate::core_adapter::CoreEffects(vec![
            turts_interaction::Effect::ShellAction {
                action: "toggle_sound".into(),
            },
        ]))
        .add_systems(Update, consume_shell_actions);
    app.update();
    assert!(
        app.world()
            .resource::<crate::volume_settings::VolumeSettings>()
            .sound_on
    );
    app.world_mut()
        .insert_resource(crate::core_adapter::CoreEffects(vec![
            turts_interaction::Effect::ShellAction {
                action: "menu".into(),
            },
        ]));
    app.update();
    assert!(
        app.world()
            .resource::<crate::volume_settings::VolumeSettings>()
            .sound_on,
        "another shell action leaves the switch alone"
    );
    app.world_mut()
        .insert_resource(crate::core_adapter::CoreEffects(vec![
            turts_interaction::Effect::ShellAction {
                action: "toggle_sound".into(),
            },
        ]));
    app.update();
    assert!(
        !app.world()
            .resource::<crate::volume_settings::VolumeSettings>()
            .sound_on
    );
}

#[test]
fn fit_text_and_image_use_real_asset_components_with_bevy_auto_sizing() {
    let mut world = World::new();
    let mut image_store = Assets::<Image>::default();
    let image_handle = image_store.add(Image::default());
    let mut font_store = Assets::<Font>::default();
    let font_handle = font_store.add(Font::from_bytes(
        include_bytes!("../../../../mods/muster/assets/fonts/Roboto-Regular.ttf").to_vec(),
    ));
    let mut widget_assets = assets::WidgetAssets::default();
    widget_assets
        .images
        .insert("test:icon".into(), image_handle.clone());
    widget_assets
        .fonts
        .insert("test:font".into(), font_handle.clone());
    widget_assets
        .nine_slices
        .insert("test:icon".into(), (2, 3, 4, 5));
    world.insert_resource(widget_assets);
    world.insert_resource(image_store);

    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let fit = Size {
        w: turts_mod_api::Dimension::Fit,
        h: turts_mod_api::Dimension::Fit,
    };
    let text = Widget {
        id: "fit.text".into(),
        at: None,
        size: fit,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Text {
            text: TextValue::Literal("Measured by the installed font".into()),
            font: Some("font".into()),
            size: 19,
            colour: "#ffffff".into(),
            align: turts_mod_api::TextAlign::Left,
            wrap: false,
        },
    };
    let image = Widget {
        id: "fit.image".into(),
        at: None,
        size: fit,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Image {
            image: ButtonIcon::Asset("icon".into()),
            nine_slice: None,
            tint: None,
        },
    };
    let style = test_tooltip_style();
    let text_entity = spawn_widget(
        &mut world,
        None,
        &text,
        Vec2::new(500.0, 300.0),
        &context,
        "test",
        &style,
        None,
    );
    let image_entity = spawn_widget(
        &mut world,
        None,
        &image,
        Vec2::new(500.0, 300.0),
        &context,
        "test",
        &style,
        None,
    );
    for entity in [text_entity, image_entity] {
        let node = world.get::<Node>(entity).unwrap();
        assert_eq!(node.width, Val::Auto);
        assert_eq!(node.height, Val::Auto);
    }
    assert_eq!(
        world.get::<TextFont>(text_entity).unwrap().font,
        FontSource::Handle(font_handle)
    );
    assert_eq!(
        world.get::<ImageNode>(image_entity).unwrap().image,
        image_handle
    );

    let sliced = Widget {
        id: "fit.sliced-image".into(),
        at: None,
        size: fit,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Image {
            image: ButtonIcon::Asset("icon".into()),
            nine_slice: Some((1, 1, 1, 1)),
            tint: None,
        },
    };
    let sliced_entity = spawn_widget(
        &mut world,
        None,
        &sliced,
        Vec2::new(500.0, 300.0),
        &context,
        "test",
        &style,
        None,
    );
    assert!(matches!(
        world.get::<ImageNode>(sliced_entity).unwrap().image_mode,
        NodeImageMode::Sliced(_)
    ));
    update_fit_layout(&mut world);
    assert_eq!(
        world.get::<Node>(sliced_entity).unwrap().width,
        placement::pixel(1.0),
        "Fit for Sliced images uses actual retained image dimensions"
    );

    let bar = Widget {
        id: "fit.bar".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(120.0),
            h: turts_mod_api::Dimension::Px(12.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Bar {
            value: Value::Literal("3".into()),
            max: Value::Literal("4".into()),
            fill: Fill::Image {
                id: "icon".into(),
                nine_slice: None,
            },
            background: Fill::Image {
                id: "icon".into(),
                nine_slice: None,
            },
            direction: turts_mod_api::Direction::Horizontal,
        },
    };
    let bar_entity = spawn_widget(
        &mut world,
        None,
        &bar,
        Vec2::new(500.0, 300.0),
        &context,
        "test",
        &style,
        None,
    );
    let background = world.get::<ImageNode>(bar_entity).unwrap();
    assert_eq!(background.image, image_handle);
    assert!(matches!(background.image_mode, NodeImageMode::Sliced(_)));
    let fill = world
        .get::<Children>(bar_entity)
        .unwrap()
        .iter()
        .find_map(|child| world.get::<ImageNode>(child))
        .expect("Bar image fill keeps its own rendered image");
    assert_eq!(fill.image, image_handle);
    assert!(matches!(fill.image_mode, NodeImageMode::Sliced(_)));

    let measured_child = Widget {
        id: "fit.measured-child".into(),
        at: Some(turts_mod_api::At {
            anchor: Anchor::BottomRight,
            offset: (-4.0, -3.0),
            pivot: Some(Anchor::BottomRight),
        }),
        size: fit,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Text {
            text: TextValue::Literal("measured child".into()),
            font: Some("font".into()),
            size: 19,
            colour: "#ffffff".into(),
            align: turts_mod_api::TextAlign::Left,
            wrap: false,
        },
    };
    let containers = [
        Primitive::Box {
            fill: None,
            border: None,
            children: vec![measured_child.clone()],
        },
        Primitive::List {
            source: turts_mod_api::Source::Balances,
            direction: turts_mod_api::Direction::Vertical,
            gap: 0,
            max_items: 1,
            item: Box::new(measured_child.clone()),
        },
        Primitive::Grid {
            source: turts_mod_api::Source::Balances,
            columns: 1,
            rows: 1,
            cell: (1, 1),
            gap: 0,
            item: Box::new(measured_child.clone()),
        },
    ];
    for (index, primitive) in containers.into_iter().enumerate() {
        let container = Widget {
            id: format!("fit.container.{index}"),
            at: None,
            size: fit,
            layer: 0,
            visible: Vec::new(),
            tooltip: None,
            widget: primitive.clone(),
        };
        let parent = spawn_widget(
            &mut world,
            None,
            &container,
            Vec2::new(500.0, 300.0),
            &context,
            "test",
            &style,
            None,
        );
        if !matches!(primitive, Primitive::Box { .. }) {
            let child = spawn_widget(
                &mut world,
                Some(parent),
                &measured_child,
                Vec2::new(500.0, 300.0),
                &context,
                "test",
                &style,
                None,
            );
            world.entity_mut(child).insert(ComputedNode {
                size: Vec2::new(80.0, 40.0),
                inverse_scale_factor: 0.5,
                ..default()
            });
        } else {
            let child = world.get::<Children>(parent).unwrap()[0];
            world.entity_mut(child).insert(ComputedNode {
                size: Vec2::new(80.0, 40.0),
                inverse_scale_factor: 0.5,
                ..default()
            });
        }
        let child = world.get::<Children>(parent).unwrap()[0];
        if !matches!(primitive, Primitive::Box { .. })
            && let Some(mut node) = world.get_mut::<Node>(child)
        {
            node.border = UiRect::all(placement::pixel(3.0));
            node.overflow = Overflow::scroll();
        }
        update_fit_layout(&mut world);
        let node = world.get::<Node>(parent).unwrap();
        assert_eq!(
            node.width,
            placement::pixel(44.0),
            "Fit {index} width uses the measured child and bottom-right inset"
        );
        assert_eq!(node.height, placement::pixel(23.0));
        let child = world.get::<Children>(parent).unwrap()[0];
        assert_eq!(
            world.get::<Node>(child).unwrap().left,
            placement::pixel(40.0),
            "the anchored child is repositioned relative to the resolved Fit width"
        );
        assert_eq!(
            world.get::<Node>(child).unwrap().top,
            placement::pixel(20.0)
        );
        if !matches!(primitive, Primitive::Box { .. }) {
            let node = world.get::<Node>(child).unwrap();
            assert_eq!(node.border, UiRect::all(placement::pixel(3.0)));
            assert_eq!(node.overflow, Overflow::scroll());
        }
        world.entity_mut(child).insert(ComputedNode {
            size: Vec2::new(120.0, 60.0),
            inverse_scale_factor: 0.5,
            ..default()
        });
        update_fit_layout(&mut world);
        assert_eq!(
            world.get::<Node>(parent).unwrap().width,
            placement::pixel(64.0),
            "Fit containers follow later measured content changes"
        );
        assert_eq!(
            world.get::<Node>(child).unwrap().left,
            placement::pixel(60.0),
            "the anchored child follows the updated natural container size"
        );
    }
}

#[test]
fn normal_hovered_pressed_and_disabled_buttons_receive_distinct_states() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_systems(Update, update_widget_button_states);
    let normal = app
        .world_mut()
        .spawn((
            Button,
            primitives::WidgetEnabled(true),
            BackgroundColor(Color::NONE),
        ))
        .id();
    let hovered = app
        .world_mut()
        .spawn((
            Button,
            primitives::WidgetEnabled(true),
            bevy::picking::hover::Hovered(true),
            BackgroundColor(Color::NONE),
        ))
        .id();
    let pressed = app
        .world_mut()
        .spawn((
            Button,
            primitives::WidgetEnabled(true),
            bevy::ui::Pressed,
            BackgroundColor(Color::NONE),
        ))
        .id();
    let disabled = app
        .world_mut()
        .spawn((
            Button,
            primitives::WidgetEnabled(false),
            BackgroundColor(Color::NONE),
        ))
        .id();
    app.update();
    let colour = |entity| app.world().get::<BackgroundColor>(entity).unwrap().0;
    assert_eq!(colour(normal), Color::srgb(0.13, 0.26, 0.30));
    assert_eq!(colour(hovered), Color::srgb(0.18, 0.40, 0.44));
    assert_eq!(colour(pressed), Color::srgb(0.10, 0.30, 0.36));
    assert_eq!(colour(disabled), Color::srgb(0.20, 0.20, 0.20));
}

#[test]
fn colour_buttons_retain_their_palette_under_normal_hovered_and_pressed_states() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_systems(Update, update_widget_button_states);
    let palette = [Color::srgb_u8(0, 114, 178), Color::srgb_u8(230, 159, 0)];
    for colour in palette {
        let button = app
            .world_mut()
            .spawn((
                Button,
                primitives::WidgetEnabled(true),
                primitives::WidgetButtonColour(colour),
                BackgroundColor(Color::NONE),
            ))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<BackgroundColor>(button).unwrap().0,
            colour
        );
        app.world_mut()
            .entity_mut(button)
            .insert(bevy::picking::hover::Hovered(true));
        app.update();
        assert_eq!(
            app.world().get::<BackgroundColor>(button).unwrap().0,
            colour
        );
        app.world_mut().entity_mut(button).insert(bevy::ui::Pressed);
        app.update();
        assert_eq!(
            app.world().get::<BackgroundColor>(button).unwrap().0,
            colour
        );
        app.world_mut()
            .entity_mut(button)
            .insert(primitives::WidgetEnabled(false));
        app.update();
        assert_eq!(
            app.world().get::<BackgroundColor>(button).unwrap().0,
            colour.with_alpha(0.35)
        );
    }
}

#[test]
fn bar_refresh_tracks_bound_progress_without_replacing_fill_entity() {
    let mut world = World::new();
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let item = sources::ItemData {
        fields: vec![
            (ItemField::Progress, serde_json::json!(20.0)),
            (ItemField::Count, serde_json::json!(100.0)),
        ],
        ..Default::default()
    };
    let bar = Widget {
        id: "progress".into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(100.0),
            h: turts_mod_api::Dimension::Px(8.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Bar {
            value: Value::Item(ItemField::Progress),
            max: Value::Item(ItemField::Count),
            fill: Fill::Colour("#00ff00".into()),
            background: Fill::Colour("#000000".into()),
            direction: turts_mod_api::Direction::Horizontal,
        },
    };
    let root = spawn_widget(
        &mut world,
        None,
        &bar,
        Vec2::new(100.0, 8.0),
        &context,
        "test",
        &test_tooltip_style(),
        Some(&item),
    );
    let fill = world
        .get::<Children>(root)
        .unwrap()
        .first()
        .copied()
        .unwrap();
    let action_identity = fill;
    refresh_bound_widgets(&mut world, &context);
    assert_eq!(
        world.get::<Node>(fill).unwrap().width,
        placement::percent(20.0)
    );
    let updated = sources::ItemData {
        fields: vec![
            (ItemField::Progress, serde_json::json!(80.0)),
            (ItemField::Count, serde_json::json!(100.0)),
        ],
        ..Default::default()
    };
    world.get_mut::<WidgetBinding>(root).unwrap().item = Some(updated);
    refresh_bound_widgets(&mut world, &context);
    assert_eq!(
        world.get::<Children>(root).unwrap().first().copied(),
        Some(action_identity)
    );
    assert_eq!(
        world.get::<Node>(fill).unwrap().width,
        placement::percent(80.0)
    );
}

#[test]
fn command_card_grid_requires_authored_cells_but_generic_grid_can_flow() {
    let command_card = turts_mod_api::Source::CommandCard;
    let located = sources::ItemData {
        fields: vec![(
            ItemField::CardCell,
            serde_json::json!({ "row": 1, "column": 2 }),
        )],
        ..Default::default()
    };
    let unplaced = sources::ItemData::default();
    assert!(grid_item_included(&command_card, true, &located));
    assert!(
        !grid_item_included(&command_card, true, &unplaced),
        "an unplaced action does not claim a reserved card cell"
    );
    assert!(
        grid_item_included(&command_card, false, &unplaced),
        "the same source can still drive an authored list"
    );
    assert!(
        grid_item_included(&turts_mod_api::Source::Balances, true, &unplaced),
        "generic grids retain sequential flow"
    );
}

fn forge_interface() -> turts_mod_api::InterfaceDef {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/forge");
    let manifest: turts_mod_api::Manifest =
        ron::from_str(&std::fs::read_to_string(dir.join("manifest.ron")).unwrap()).unwrap();
    ron::from_str(&std::fs::read_to_string(dir.join(&manifest.exports.interface[0])).unwrap())
        .unwrap()
}

fn find_item_template<'a>(widgets: &'a [Widget], id: &str) -> Option<&'a Widget> {
    widgets.iter().find_map(|widget| match &widget.widget {
        Primitive::List { item, .. } | Primitive::Grid { item, .. } if widget.id == id => {
            Some(item.as_ref())
        }
        Primitive::Box { children, .. } => find_item_template(children, id),
        _ => None,
    })
}

/// PT1 step 5: button labels with "×" and "—" use the interface font, not the Bevy default
/// font. The default font has only U+0020 to U+007E, so these glyphs show as boxes.
#[test]
fn button_labels_use_the_interface_tooltip_font() {
    let interface = forge_interface();
    assert_eq!(interface.tooltip_style.font.as_deref(), Some("forge_ui"));
    let mut world = World::new();
    let mut font_store = Assets::<Font>::default();
    let forge_font = font_store.add(Font::from_bytes(
        include_bytes!("../../../../mods/forge/assets/fonts/Roboto-Regular.ttf").to_vec(),
    ));
    let mut widget_assets = assets::WidgetAssets::default();
    widget_assets
        .fonts
        .insert("forge:forge_ui".into(), forge_font.clone());
    world.insert_resource(widget_assets);

    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = Default::default();
    let alerts = Vec::new();
    let bindings = Default::default();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: Some(&interface),
        interface_package: Some("forge"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let cases = [
        (
            "selection_units",
            sources::ItemData {
                fields: vec![
                    (ItemField::Name, serde_json::json!("Proving Lab")),
                    (ItemField::Count, serde_json::json!(1)),
                    (ItemField::Health, serde_json::json!(300)),
                ],
                ..Default::default()
            },
            "Proving Lab ×1 — 300 HP",
        ),
        (
            "research_entries",
            sources::ItemData {
                fields: vec![
                    (ItemField::Name, serde_json::json!("Hardened Shells")),
                    (
                        ItemField::Reason,
                        serde_json::json!("Needs 10 Shell (0/10)"),
                    ),
                ],
                ..Default::default()
            },
            "Hardened Shells — Needs 10 Shell (0/10)",
        ),
    ];
    for (list, item, expected) in cases {
        let template = find_item_template(&interface.root, list).unwrap();
        let entity = spawn_widget(
            &mut world,
            None,
            template,
            Vec2::new(256.0, 40.0),
            &context,
            "forge",
            &interface.tooltip_style,
            Some(&item),
        );
        assert_eq!(world.get::<Text>(entity).unwrap().0, expected);
        let font = world.get::<TextFont>(entity).unwrap();
        assert_eq!(
            font.font,
            FontSource::Handle(forge_font.clone()),
            "{list}: the label must use the interface font"
        );
        assert_eq!(font.font_size, FontSize::Px(14.0));

        // A label that the refresh adds later takes the same font.
        world.entity_mut(entity).remove::<(Text, TextFont)>();
        refresh_bound_widgets(&mut world, &context);
        assert_eq!(world.get::<Text>(entity).unwrap().0, expected);
        assert_eq!(
            world.get::<TextFont>(entity).unwrap().font,
            FontSource::Handle(forge_font.clone()),
            "{list}: the refreshed label must use the interface font"
        );
    }

    // With no interface font, the label keeps the default font.
    let mut plain = interface.tooltip_style.clone();
    plain.font = None;
    let template = find_item_template(&interface.root, "research_entries").unwrap();
    let entity = spawn_widget(
        &mut world,
        None,
        template,
        Vec2::new(256.0, 40.0),
        &context,
        "forge",
        &plain,
        Some(&sources::ItemData {
            fields: vec![(ItemField::Name, serde_json::json!("Plain"))],
            ..Default::default()
        }),
    );
    assert_eq!(
        world.get::<TextFont>(entity).unwrap().font,
        FontSource::Handle(Handle::default())
    );
}

/// The contract of the 0.2.4 source stubs of L0-CORE (`widgets/sources/*.rs`, plan 5.3): until the
/// owner task builds a variant, a list source has no rows, a value is null, a predicate does not
/// hold. The context has one selected unit, so the primary field arms reach their stub. Each owner
/// task replaces its own test here with its own.
mod stub_contract {
    use super::*;
    use crate::replica::UnitReplica;
    use std::collections::VecDeque;
    use turts_mod_api::{OutcomeKind, OutcomeReasonKind, PrimaryField, Source, StatField};

    fn with_context(check: impl FnOnce(&sources::SourceContext<'_>)) {
        with_replica(|_| {}, check);
    }

    /// The context of `with_context`, after `prepare` changed its replica (unit 1, slot 0).
    fn with_replica(
        prepare: impl FnOnce(&mut crate::replica::Replica),
        check: impl FnOnce(&sources::SourceContext<'_>),
    ) {
        let mut replica = crate::replica::Replica::new(20);
        replica.units.insert(
            1,
            UnitReplica {
                content_id: "test:unit".into(),
                owner_slot: 0,
                facing: None,
                samples: VecDeque::from([(1, turts_net_protocol::Pos { x: 0.0, y: 0.0 })]),
            },
        );
        prepare(&mut replica);
        let content = crate::content::ClientContent::default();
        let selection = vec![1];
        let groups = BTreeMap::new();
        let alerts = Vec::new();
        let bindings = BTreeMap::new();
        let input_map = turts_mod_api::InputMapDef {
            actions: Vec::new(),
            engine_overrides: Vec::new(),
        };
        let guide = Vec::new();
        check(&sources::SourceContext {
            binding_labels: None,
            replica: &replica,
            content: &content,
            selection: &selection,
            owner_slot: 0,
            interface: None,
            interface_package: Some("test"),
            control_groups: &groups,
            alerts: &alerts,
            bindings: &bindings,
            input_map: &input_map,
            guide: &guide,
            guide_open: false,
            sound_on: false,
            last_notice: None,
            core: sources::CoreFeed::empty(),
        });
    }

    fn assert_null(value: Value, context: &sources::SourceContext<'_>) {
        assert_eq!(
            sources::read_value(&value, *context),
            serde_json::Value::Null,
            "{value:?} must read null until its owner builds it"
        );
    }

    fn assert_no_rows(source: Source, context: &sources::SourceContext<'_>) {
        let data = sources::read_source(&source, *context);
        assert!(
            data.scalar.is_none() && data.items.is_empty(),
            "{source:?} must have no rows until its owner builds it"
        );
    }

    fn assert_does_not_hold(predicate: Predicate, context: &sources::SourceContext<'_>) {
        assert!(
            !predicate_matches(&predicate, context),
            "{predicate:?} must not hold until its owner builds it"
        );
        assert!(
            predicate_matches(&Predicate::Not(Box::new(predicate)), context),
            "Not of a predicate that does not hold must hold"
        );
    }

    #[test]
    fn ui_hud_stubs_have_no_rows_no_value_and_no_predicate() {
        with_context(|context| {
            assert_no_rows(Source::ConstructionQueue, context);
            assert_no_rows(Source::Sites, context);
            assert_no_rows(Source::Notices, context);
            assert_no_rows(Source::SelectionTypes, context);
            assert_null(
                Value::Supply("test:supply".into(), turts_mod_api::SupplySide::Provided),
                context,
            );
            assert_null(
                Value::Supply("test:supply".into(), turts_mod_api::SupplySide::Consumed),
                context,
            );
            assert_does_not_hold(Predicate::SupplyShort("test:supply".into()), context);
            assert_does_not_hold(Predicate::ItemHas(ItemField::Role), context);
        });
    }

    #[test]
    fn result_sources_start_with_a_zero_clock_and_no_outcome() {
        with_context(|context| {
            assert_null(Value::Outcome, context);
            assert_null(Value::OutcomeReason, context);
            assert_eq!(
                sources::read_value(&Value::MatchClock, *context),
                serde_json::json!(0.0)
            );
            assert_does_not_hold(Predicate::MatchOver, context);
            assert_does_not_hold(Predicate::OutcomeIs(OutcomeKind::Victory), context);
            assert_does_not_hold(
                Predicate::OutcomeReasonIs(OutcomeReasonKind::KeyUnitsLost),
                context,
            );
        });
    }

    /// `Predicate::OutcomeScriptKeyIs` holds for the own slot when a script ended the match with
    /// that key, and not for another key, another kind of reason, or no result. `OutcomeReasonIs`
    /// reads the new `ScriptFault` reason. Red when the predicate ignores the key.
    #[test]
    fn a_script_result_key_is_a_predicate_value() {
        use turts_net_protocol::{
            MatchState, Outcome, OutcomeReason, SlotOutcome, Snapshot, SnapshotRecords,
        };
        let key = turts_mod_api::ReasonKey::new("hill_held").unwrap();
        let result = |reason| {
            move |replica: &mut crate::replica::Replica| {
                replica.set_context(crate::replica::ReplicaContext::new(
                    crate::content::ClientContent::default(),
                    0,
                ));
                let snapshot = Snapshot {
                    tick: 5,
                    records: SnapshotRecords {
                        match_state: Some(MatchState {
                            connections: Vec::new(),
                            outcomes: vec![
                                Some(SlotOutcome {
                                    outcome: Outcome::Victory,
                                    reason,
                                    tick: 5,
                                }),
                                None,
                            ],
                        }),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                assert!(matches!(
                    replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
                    crate::replica::SnapshotOutcome::Applied { .. }
                ));
            }
        };
        with_replica(result(OutcomeReason::Scripted(key)), |context| {
            assert!(predicate_matches(
                &Predicate::OutcomeScriptKeyIs("hill_held".into()),
                context
            ));
            assert!(!predicate_matches(
                &Predicate::OutcomeScriptKeyIs("end_match".into()),
                context
            ));
            assert!(!predicate_matches(
                &Predicate::OutcomeReasonIs(OutcomeReasonKind::ScriptFault),
                context
            ));
        });
        with_replica(result(OutcomeReason::ScriptFault), |context| {
            assert!(predicate_matches(
                &Predicate::OutcomeReasonIs(OutcomeReasonKind::ScriptFault),
                context
            ));
            assert!(!predicate_matches(
                &Predicate::OutcomeScriptKeyIs("hill_held".into()),
                context
            ));
        });
        with_context(|context| {
            assert_does_not_hold(Predicate::OutcomeScriptKeyIs("hill_held".into()), context);
        });
    }

    fn result_record() -> turts_net_protocol::MatchResult {
        use turts_net_protocol::{
            GatheredStat, MatchResult, Outcome, OutcomeReason, ResultSlot, SlotId, SlotStats,
        };
        let stats = |slot: u8, base: u32| SlotStats {
            slot: SlotId(slot),
            units_trained: base + 1,
            units_lost: base + 2,
            units_destroyed: base + 3,
            neutral_destroyed: base + 7,
            structures_completed: base + 4,
            structures_lost: base + 5,
            structures_destroyed: base + 6,
            gathered: vec![GatheredStat {
                resource: "test:credits".into(),
                amount: u64::from(base) + 700,
            }],
            spent: vec![GatheredStat {
                resource: "test:credits".into(),
                amount: u64::from(base) + 600,
            }],
        };
        MatchResult {
            end_tick: 100,
            slots: vec![
                ResultSlot {
                    slot: SlotId(0),
                    label: "Player 1".into(),
                    outcome: Outcome::Victory,
                    reason: OutcomeReason::OpponentsDefeated,
                    tick: 100,
                },
                ResultSlot {
                    slot: SlotId(1),
                    label: "Player 2".into(),
                    outcome: Outcome::Defeat,
                    reason: OutcomeReason::KeyUnitsLost,
                    tick: 100,
                },
            ],
            stats: vec![stats(0, 10), stats(1, 20)],
            duration_ticks: 100,
        }
    }

    fn with_result(check: impl FnOnce(&sources::SourceContext<'_>)) {
        with_replica(
            |replica| {
                replica.set_context(crate::replica::ReplicaContext::new(
                    crate::content::ClientContent::default(),
                    0,
                ));
                replica.match_result = Some(result_record());
            },
            check,
        );
    }

    /// Before the result arrives every statistic is `null` and the table has no rows: the replica
    /// holds no numbers of any slot during the match. Red when a value reads a number with no result.
    #[test]
    fn match_stats_are_null_and_the_table_is_empty_until_the_result_arrives() {
        with_replica(
            |replica| {
                replica.set_context(crate::replica::ReplicaContext::new(
                    crate::content::ClientContent::default(),
                    0,
                ));
            },
            |context| {
                assert_null(Value::MatchStats(StatField::UnitsTrained), context);
                assert_null(
                    Value::MatchStats(StatField::Gathered("test:credits".into())),
                    context,
                );
                assert_no_rows(Source::MatchSlots, context);
            },
        );
    }

    /// With the result: outside a row `MatchStats` is the own slot (0), inside a row of
    /// `MatchSlots` it is the slot of the row. Red when a row reads the own slot (both rows show
    /// 11), when a field maps to another counter, or when a resource is not looked up by id.
    #[test]
    fn match_stats_read_the_own_slot_and_the_slot_of_the_row() {
        with_result(|context| {
            let read = |field: StatField, row: Option<&sources::ItemData>| {
                sources::read_value_for_item(&Value::MatchStats(field), *context, row)
            };
            let rows = sources::read_source(&Source::MatchSlots, *context).items;
            assert_eq!(rows.len(), 2);
            for (field, own, other) in [
                (StatField::UnitsTrained, 11, 21),
                (StatField::UnitsLost, 12, 22),
                (StatField::UnitsDestroyed, 13, 23),
                (StatField::StructuresCompleted, 14, 24),
                (StatField::StructuresLost, 15, 25),
                (StatField::StructuresDestroyed, 16, 26),
                (StatField::Gathered("test:credits".into()), 710, 720),
                (StatField::Spent("test:credits".into()), 610, 620),
                (StatField::Gathered("test:other".into()), 0, 0),
            ] {
                assert_eq!(
                    read(field.clone(), None),
                    serde_json::json!(own),
                    "{field:?}"
                );
                assert_eq!(read(field.clone(), Some(&rows[0])), serde_json::json!(own));
                assert_eq!(
                    read(field.clone(), Some(&rows[1])),
                    serde_json::json!(other),
                    "{field:?} in the row of slot 1"
                );
            }
            let text = |row: &sources::ItemData, field| {
                row.get(field).cloned().unwrap_or(serde_json::Value::Null)
            };
            assert_eq!(
                text(&rows[0], ItemField::Name),
                serde_json::json!("Player 1")
            );
            assert_eq!(
                text(&rows[0], ItemField::State),
                serde_json::json!("Victory")
            );
            assert_eq!(
                text(&rows[0], ItemField::Body),
                serde_json::json!("Opponents defeated")
            );
            assert_eq!(
                text(&rows[1], ItemField::State),
                serde_json::json!("Defeat")
            );
            assert_eq!(
                text(&rows[1], ItemField::Body),
                serde_json::json!("Key units lost")
            );
            assert_eq!(text(&rows[1], ItemField::Count), serde_json::json!(2));
        });
    }

    /// `Value::Connection` is the seconds that are left for the away opponent, and
    /// `Predicate::SlotAway` holds only while a forfeit time runs. A match against the computer (no
    /// row) reads null and false. Red when the value counts the own slot, or keeps the predicate
    /// true after the slot is forfeited.
    #[test]
    fn connection_reads_the_seconds_left_and_slot_away_holds_while_the_time_runs() {
        let row =
            |slot: u8, connected: bool, forfeit: Option<u32>| turts_net_protocol::SlotConnection {
                slot: turts_net_protocol::SlotId(slot),
                connected,
                since_tick: 10,
                forfeit_tick: forfeit,
            };
        let with_rows = |rows: Vec<turts_net_protocol::SlotConnection>, tick: u32| {
            move |replica: &mut crate::replica::Replica| {
                replica.set_context(crate::replica::ReplicaContext::new(
                    crate::content::ClientContent::default(),
                    0,
                ));
                replica.apply_snapshot(
                    &turts_net_protocol::Snapshot {
                        tick,
                        records: turts_net_protocol::SnapshotRecords {
                            match_state: Some(turts_net_protocol::MatchState {
                                connections: rows,
                                outcomes: vec![],
                            }),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    bevy::platform::time::Instant::now(),
                );
            }
        };
        with_replica(with_rows(vec![], 20), |context| {
            assert_null(Value::Connection, context);
            assert_does_not_hold(Predicate::SlotAway, context);
        });
        with_replica(
            with_rows(vec![row(0, true, None), row(1, false, Some(1220))], 20),
            |context| {
                assert_eq!(
                    sources::read_value(&Value::Connection, *context),
                    serde_json::json!(60)
                );
                assert!(predicate_matches(&Predicate::SlotAway, context));
            },
        );
        with_replica(
            with_rows(vec![row(0, false, Some(1220)), row(1, true, None)], 20),
            |context| {
                assert_null(Value::Connection, context);
                assert_does_not_hold(Predicate::SlotAway, context);
            },
        );
        with_replica(
            with_rows(vec![row(0, true, None), row(1, false, None)], 1300),
            |context| {
                assert_null(Value::Connection, context);
                assert_does_not_hold(Predicate::SlotAway, context);
            },
        );
    }

    /// API 0.2.27 (G14). `SlotOption` holds only for the choice that the own slot picked, and `OwnHas`
    /// only while the own slot has a finished unit of the type. Red when the predicate reads the
    /// choice of another slot, ignores the `is` key, counts a unit of the other slot, or counts a
    /// type that the slot does not have.
    #[test]
    fn slot_option_and_own_has_read_the_choice_and_the_units_of_the_own_slot() {
        let options = vec![turts_mod_api::LobbyOptionDef {
            key: "faction".into(),
            label: "Faction".into(),
            choices: ["humans", "machines"]
                .map(|key| turts_mod_api::OptionChoiceDef {
                    key: key.into(),
                    label: key.into(),
                })
                .to_vec(),
            default: "humans".into(),
            distinct: false,
        }];
        let prepare = move |replica: &mut crate::replica::Replica| {
            replica.set_context(crate::replica::ReplicaContext::new(
                crate::content::ClientContent {
                    lobby_options: options.clone(),
                    ..Default::default()
                },
                0,
            ));
            replica.set_slot_options(vec![1]);
            // The unit of the other slot is a pylon; the own unit (unit 1) is "test:unit".
            replica.units.insert(
                2,
                UnitReplica {
                    content_id: "test:pylon".into(),
                    owner_slot: 1,
                    facing: None,
                    samples: VecDeque::from([(1, turts_net_protocol::Pos { x: 1.0, y: 1.0 })]),
                },
            );
        };
        let slot_option = |option: &str, is: &str| Predicate::SlotOption {
            option: option.into(),
            is: is.into(),
        };
        with_replica(prepare, |context| {
            assert!(predicate_matches(
                &slot_option("faction", "machines"),
                context
            ));
            assert_does_not_hold(slot_option("faction", "humans"), context);
            assert_does_not_hold(slot_option("faction", "robots"), context);
            assert_does_not_hold(slot_option("colour", "machines"), context);
            assert!(predicate_matches(
                &Predicate::OwnHas("test:unit".into()),
                context
            ));
            assert_does_not_hold(Predicate::OwnHas("test:pylon".into()), context);
            assert_does_not_hold(Predicate::OwnHas("test:other".into()), context);
        });
        // A client that has no choice yet (before the Welcome) shows no faction widget.
        with_replica(
            |_| {},
            |context| assert_does_not_hold(slot_option("faction", "humans"), context),
        );
    }

    #[test]
    fn ui_hint_stubs_have_no_value_and_no_predicate() {
        with_context(|context| {
            assert_null(Value::Hint, context);
            assert_does_not_hold(Predicate::HintShown, context);
        });
    }

    #[test]
    fn ui_place_stub_does_not_hold() {
        with_context(|context| assert_does_not_hold(Predicate::Placing, context));
    }

    #[test]
    fn ui2_hud_stubs_have_no_primary_value_and_no_predicate() {
        with_context(|context| {
            for field in [
                PrimaryField::Activity,
                PrimaryField::Cargo,
                PrimaryField::Armour,
            ] {
                assert_null(Value::SelectionPrimary(field), context);
                assert_does_not_hold(Predicate::PrimaryHasValue(field), context);
            }
        });
    }

    fn order_record(activity: turts_net_protocol::Activity) -> turts_net_protocol::UnitOrderRecord {
        turts_net_protocol::UnitOrderRecord {
            unit: turts_net_protocol::UnitId(1),
            activity,
            current: None,
            queued: Vec::new(),
            last_failure: None,
            rally: None,
        }
    }

    #[test]
    fn primary_activity_is_the_replicated_activity_of_the_selected_own_unit() {
        use turts_net_protocol::Activity;
        for (activity, text) in [
            (Activity::Idle, "Idle"),
            (Activity::Pending, "Order received"),
            (Activity::Moving, "Moving"),
            (Activity::Attacking, "Attacking"),
            (Activity::Holding, "Holding position"),
            (Activity::Gathering, "Gathering"),
            (Activity::Blocked, "Blocked"),
        ] {
            with_replica(
                |replica| {
                    replica.unit_orders.insert(1, order_record(activity));
                },
                |context| {
                    assert_eq!(
                        sources::read_primary(PrimaryField::Activity, *context),
                        serde_json::json!(text)
                    );
                    assert!(predicate_matches(
                        &Predicate::PrimaryHasValue(PrimaryField::Activity),
                        context
                    ));
                },
            );
        }
    }

    #[test]
    fn primary_activity_of_a_blocked_unit_with_a_current_order_is_a_wait() {
        let current = turts_net_protocol::OrderSummary {
            order: "test:order_move".into(),
            target: turts_net_protocol::OrderTarget::Point(turts_net_protocol::Pos {
                x: 5.0,
                y: 5.0,
            }),
        };
        for (current, text) in [(Some(current), "Waiting (blocked)"), (None, "Blocked")] {
            with_replica(
                |replica| {
                    let mut record = order_record(turts_net_protocol::Activity::Blocked);
                    record.current = current;
                    replica.unit_orders.insert(1, record);
                },
                |context| {
                    assert_eq!(
                        sources::read_primary(PrimaryField::Activity, *context),
                        serde_json::json!(text)
                    );
                },
            );
        }
    }

    #[test]
    fn primary_activity_follows_a_change_and_ends_with_the_record() {
        use turts_net_protocol::Activity;
        let mut replica = crate::replica::Replica::new(20);
        let read = |replica: &crate::replica::Replica| {
            let mut value = serde_json::Value::Null;
            with_replica(
                |fresh| fresh.unit_orders.clone_from(&replica.unit_orders),
                |context| value = sources::read_primary(PrimaryField::Activity, *context),
            );
            value
        };
        replica
            .unit_orders
            .insert(1, order_record(Activity::Blocked));
        assert_eq!(read(&replica), serde_json::json!("Blocked"));
        replica
            .unit_orders
            .insert(1, order_record(Activity::Moving));
        assert_eq!(read(&replica), serde_json::json!("Moving"));
        replica.unit_orders.remove(&1);
        assert_eq!(read(&replica), serde_json::Value::Null);
    }

    #[test]
    fn primary_activity_is_not_given_for_a_unit_of_another_slot() {
        with_replica(
            |replica| {
                replica.units.get_mut(&1).expect("unit 1").owner_slot = 1;
                replica
                    .unit_orders
                    .insert(1, order_record(turts_net_protocol::Activity::Blocked));
            },
            |context| assert_null(Value::SelectionPrimary(PrimaryField::Activity), context),
        );
    }

    #[test]
    fn alert_actions_queue_focus_and_unavailable_actions_queue_nothing() {
        use turts_interaction::InputEvent;
        for action in [
            primitives::WidgetAction::Place {
                constructor: 1,
                content: "test:building".into(),
            },
            primitives::WidgetAction::FocusAlert {
                x: 3.0,
                y: 4.0,
                unit: Some(1),
            },
            primitives::WidgetAction::FocusAlert {
                x: 3.0,
                y: 4.0,
                unit: None,
            },
            primitives::WidgetAction::Input {
                name: "leave_match".into(),
            },
        ] {
            let mut app = App::new();
            app.init_resource::<CoreInputQueue>();
            app.init_resource::<ReplicaState>();
            app.add_observer(activate_widget);
            let button = app
                .world_mut()
                .spawn((
                    Button,
                    primitives::WidgetButtonAction(action.clone()),
                    primitives::WidgetEnabled(true),
                ))
                .id();
            app.world_mut().trigger(Activate { entity: button });
            let queued: &Vec<InputEvent> = &app.world().resource::<CoreInputQueue>().0;
            if let primitives::WidgetAction::FocusAlert { x, y, unit } = action {
                assert_eq!(
                    queued,
                    &[InputEvent::Alert(turts_interaction::alerts::Input {
                        x,
                        y,
                        unit
                    })]
                );
            } else {
                assert!(
                    queued.is_empty(),
                    "unavailable action {action:?}: {queued:?}"
                );
            }
        }
    }

    /// Red when the package button `leave_match` queues an input for the core, or does not ask the
    /// "Surrender?" question while the match runs.
    #[test]
    fn leave_match_asks_the_surrender_question_and_queues_nothing_for_the_core() {
        let mut app = App::new();
        app.init_resource::<CoreInputQueue>();
        app.insert_resource(crate::surrender::tests::state(true));
        app.init_resource::<crate::surrender::SurrenderPrompt>();
        app.add_observer(activate_widget);
        let button = app
            .world_mut()
            .spawn((
                Button,
                primitives::WidgetButtonAction(primitives::WidgetAction::Input {
                    name: "leave_match".into(),
                }),
                primitives::WidgetEnabled(true),
            ))
            .id();
        app.world_mut().trigger(Activate { entity: button });
        assert!(
            app.world()
                .resource::<crate::surrender::SurrenderPrompt>()
                .open
        );
        assert!(app.world().resource::<CoreInputQueue>().0.is_empty());
    }

    /// Control: the guard of `leave_match` leaves every other engine action to the core.
    #[test]
    fn other_input_actions_still_reach_the_core() {
        let mut app = App::new();
        app.init_resource::<CoreInputQueue>();
        app.init_resource::<ReplicaState>();
        app.add_observer(activate_widget);
        let button = app
            .world_mut()
            .spawn((
                Button,
                primitives::WidgetButtonAction(primitives::WidgetAction::Input {
                    name: "zoom_in".into(),
                }),
                primitives::WidgetEnabled(true),
            ))
            .id();
        app.world_mut().trigger(Activate { entity: button });
        assert_eq!(
            app.world().resource::<CoreInputQueue>().0,
            vec![turts_interaction::InputEvent::UiAction {
                name: "zoom_in".into()
            }]
        );
    }
}

#[test]
fn operating_supply_hud_tracks_accepted_owner_totals_and_explicit_zero_baselines() {
    use crate::replica::{DeltaOutcome, Replica, ReplicaContext, SnapshotOutcome};
    use bevy::platform::time::Instant;
    use turts_mod_api::{
        ContentId, ResourceDef, ResourceKind, SupplyCounts, SupplyScope, SupplySide,
    };
    use turts_net_protocol::{
        DeltaRecords, SlotId, Snapshot, SnapshotRecords, SupplyRecord, WorldDelta,
    };

    let mut content = crate::content::ClientContent::default();
    for name in ["power", "population"] {
        content.catalog.resources.insert(
            ContentId::parse(&format!("test:{name}")).unwrap(),
            ResourceDef {
                id: name.into(),
                name: name.into(),
                unit_name: name.into(),
                kind: ResourceKind::Supply {
                    scope: SupplyScope::Slot,
                    counts: SupplyCounts::Completed,
                },
            },
        );
    }
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(content.clone(), 0));
    let row = |resource: &str, provided, consumed| SupplyRecord {
        slot: SlotId(0),
        resource: resource.into(),
        provided,
        consumed,
    };
    assert_eq!(
        replica.apply_snapshot(
            &Snapshot {
                tick: 1,
                records: SnapshotRecords {
                    supply: vec![row("test:power", 10, 8), row("test:population", 0, 0)],
                    ..Default::default()
                },
                ..Default::default()
            },
            Instant::now()
        ),
        SnapshotOutcome::Applied { replayed: 0 }
    );

    let read = |replica: &Replica, resource: &str| {
        let groups = BTreeMap::new();
        let bindings = BTreeMap::new();
        let input_map = turts_mod_api::InputMapDef {
            actions: vec![],
            engine_overrides: vec![],
        };
        let context = sources::SourceContext {
            binding_labels: None,
            replica,
            content: &content,
            selection: &[],
            owner_slot: 0,
            interface: None,
            interface_package: Some("test"),
            control_groups: &groups,
            alerts: &[],
            bindings: &bindings,
            input_map: &input_map,
            guide: &[],
            guide_open: false,
            sound_on: false,
            last_notice: None,
            core: sources::CoreFeed::empty(),
        };
        (
            sources::read_value(
                &Value::Supply(resource.into(), SupplySide::Provided),
                context,
            ),
            sources::read_value(
                &Value::Supply(resource.into(), SupplySide::Consumed),
                context,
            ),
            predicate_matches(&Predicate::SupplyShort(resource.into()), &context),
        )
    };
    assert_eq!(
        read(&replica, "test:power"),
        (serde_json::json!(10), serde_json::json!(8), false)
    );
    assert_eq!(
        read(&replica, "test:population"),
        (serde_json::json!(0), serde_json::json!(0), false),
        "zero supply must render as zero, not missing"
    );
    assert_eq!(
        read(&replica, "test:unknown"),
        (serde_json::Value::Null, serde_json::Value::Null, false)
    );

    let mut foreign = row("test:power", 1000, 9999);
    foreign.slot = SlotId(1);
    assert_eq!(
        replica.apply_snapshot(
            &Snapshot {
                tick: 2,
                records: SnapshotRecords {
                    supply: vec![foreign],
                    ..Default::default()
                },
                ..Default::default()
            },
            Instant::now()
        ),
        SnapshotOutcome::Invalid
    );
    assert_eq!(
        read(&replica, "test:power"),
        (serde_json::json!(10), serde_json::json!(8), false),
        "foreign records cannot replace the owner's display"
    );

    assert_eq!(
        replica.apply_snapshot(
            &Snapshot {
                tick: 3,
                records: SnapshotRecords {
                    supply: vec![row("test:power", 8, 8)],
                    ..Default::default()
                },
                ..Default::default()
            },
            Instant::now()
        ),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(
        read(&replica, "test:power"),
        (serde_json::json!(8), serde_json::json!(8), false),
        "equality is sufficient supply"
    );
    assert_eq!(
        read(&replica, "test:population"),
        (serde_json::Value::Null, serde_json::Value::Null, false),
        "resync replaces stale supply rows"
    );

    for (tick, provided, consumed, short) in [(4, 0, 8, true), (5, 0, 0, false)] {
        assert_eq!(
            replica.apply_delta(
                &WorldDelta {
                    tick,
                    base_tick: tick - 1,
                    records: DeltaRecords {
                        supply: vec![row("test:power", provided, consumed)],
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Instant::now()
            ),
            DeltaOutcome::Applied
        );
        assert_eq!(
            read(&replica, "test:power"),
            (
                serde_json::json!(provided),
                serde_json::json!(consumed),
                short
            )
        );
    }
}

pub(super) use crate::repair_test_catalog as repair_catalog;

#[test]
fn repair_hud_uses_owner_actions_and_clears_stale_names() {
    use crate::replica::{Replica, ReplicaContext, SnapshotOutcome};
    use turts_mod_api::{Capability, Predicate, PrimaryField, RepairStateKind};
    use turts_net_protocol::{
        DeltaRecords, HealthRecord, Pos, RepairRecord, RepairState, SlotId, Snapshot,
        SnapshotRecords, UnitId, UnitSnapshot, WorldDelta,
    };
    let content = crate::content::ClientContent {
        catalog: repair_catalog::catalog(),
        ..Default::default()
    };
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: vec![],
        engine_overrides: vec![],
    };
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(content.clone(), 0));
    let mut snapshot = Snapshot {
        tick: 10,
        units: [(1, "engineer", 0), (2, "barracks", 0), (3, "engineer", 1)]
            .into_iter()
            .map(|(id, name, slot)| UnitSnapshot {
                unit_id: UnitId(id),
                content_id: format!("skirmish:{name}"),
                owner_slot: SlotId(slot),
                pos: Pos {
                    x: id as f32 * 4.0,
                    y: 4.0,
                },
                facing: None,
                site: false,
            })
            .collect(),
        healths: [(1, 60), (2, 200), (3, 60)]
            .into_iter()
            .map(|(id, current)| HealthRecord {
                unit: UnitId(id),
                current,
                max: current,
            })
            .collect(),
        ..Default::default()
    };
    for (state, kind, key, resource) in [
        (
            RepairState::Approaching,
            RepairStateKind::Approaching,
            "approaching",
            serde_json::Value::Null,
        ),
        (
            RepairState::Working,
            RepairStateKind::Working,
            "working",
            serde_json::Value::Null,
        ),
        (
            RepairState::WaitingForFunds("skirmish:credits".into()),
            RepairStateKind::WaitingForFunds,
            "waiting_for_funds",
            serde_json::json!(
                content.catalog.resources
                    [&turts_mod_api::ContentId::parse("skirmish:credits").unwrap()]
                    .name
            ),
        ),
    ] {
        snapshot.records = SnapshotRecords {
            repairs: vec![RepairRecord {
                repairer: UnitId(1),
                target: UnitId(2),
                state,
            }],
            ..Default::default()
        };
        assert_eq!(
            replica.apply_snapshot(&snapshot, bevy::platform::time::Instant::now()),
            SnapshotOutcome::Applied { replayed: 0 }
        );
        for selection in [&[1_u32][..], &[3_u32][..], &[][..]] {
            let context = sources::SourceContext {
                binding_labels: None,
                replica: &replica,
                content: &content,
                selection,
                owner_slot: 0,
                interface: None,
                interface_package: Some("skirmish"),
                control_groups: &groups,
                alerts: &[],
                bindings: &bindings,
                input_map: &input_map,
                guide: &[],
                guide_open: false,
                sound_on: false,
                last_notice: None,
                core: sources::CoreFeed::empty(),
            };
            let own = selection == [1];
            assert_eq!(
                sources::read_primary(PrimaryField::RepairState, context),
                if own {
                    serde_json::json!(key)
                } else {
                    serde_json::Value::Null
                }
            );
            assert_eq!(
                sources::read_primary(PrimaryField::RepairTargetName, context),
                if own {
                    serde_json::json!(
                        content.catalog.units
                            [&turts_mod_api::ContentId::parse("skirmish:barracks").unwrap()]
                            .name
                    )
                } else {
                    serde_json::Value::Null
                }
            );
            assert_eq!(
                sources::read_primary(PrimaryField::RepairResourceName, context),
                if own {
                    resource.clone()
                } else {
                    serde_json::Value::Null
                }
            );
            for test_kind in [
                RepairStateKind::Approaching,
                RepairStateKind::Working,
                RepairStateKind::WaitingForFunds,
            ] {
                assert_eq!(
                    values::predicate_matches(&Predicate::RepairStateIs(test_kind), &context),
                    own && test_kind == kind
                );
            }
            assert_eq!(
                values::predicate_matches(
                    &Predicate::PrimaryHasValue(PrimaryField::RepairState),
                    &context
                ),
                own
            );
            if own {
                assert!(values::predicate_matches(
                    &Predicate::PrimaryHas(Capability::Repairer),
                    &context
                ));
                assert!(values::predicate_matches(
                    &Predicate::PrimaryHas(Capability::Constructor),
                    &context
                ));
            }
        }
        snapshot.tick += 1;
    }
    let clear = WorldDelta {
        tick: snapshot.tick,
        base_tick: snapshot.tick - 1,
        records: DeltaRecords {
            repairs_cleared: vec![UnitId(1)],
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        replica.apply_delta(&clear, bevy::platform::time::Instant::now()),
        crate::replica::DeltaOutcome::Applied
    );
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &[1],
        owner_slot: 0,
        interface: None,
        interface_package: Some("skirmish"),
        control_groups: &groups,
        alerts: &[],
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    for field in [
        PrimaryField::RepairState,
        PrimaryField::RepairTargetName,
        PrimaryField::RepairResourceName,
    ] {
        assert!(sources::read_primary(field, context).is_null());
        assert!(!values::predicate_matches(
            &Predicate::PrimaryHasValue(field),
            &context
        ));
    }
}

/// An app with the real Bevy UI plugins and a window: `app.update()` runs the real UI layout.
fn live_ui_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::asset::AssetPlugin::default(),
        bevy::input::InputPlugin,
        bevy::window::WindowPlugin {
            primary_window: None,
            ..Default::default()
        },
        bevy::transform::TransformPlugin,
        bevy::image::ImagePlugin::default(),
        bevy::image::TextureAtlasPlugin,
        bevy::mesh::MeshPlugin,
        bevy::text::TextPlugin,
        bevy::camera::CameraPlugin,
        bevy::picking::PickingPlugin,
        bevy::picking::InteractionPlugin,
        bevy::input_focus::InputFocusPlugin,
        bevy::input_focus::InputDispatchPlugin,
        bevy::ui::UiPlugin,
    ));
    app.world_mut()
        .spawn((Window::default(), bevy::window::PrimaryWindow));
    app.finish();
    app.cleanup();
    app
}

/// The UI camera of `live_ui_app`: a target of 1280 by 720 at scale 1, so the layout is in the
/// pixels of the play window.
fn spawn_ui_camera(app: &mut App) {
    let camera = app
        .world_mut()
        .spawn((Camera3d::default(), bevy::ui::IsDefaultUiCamera))
        .id();
    app.world_mut()
        .get_mut::<Camera>(camera)
        .unwrap()
        .computed
        .target_info = Some(bevy::camera::RenderTargetInfo {
        physical_size: UVec2::new(1280, 720),
        scale_factor: 1.0,
    });
}

#[test]
fn overlapping_root_widgets_of_one_layer_stack_in_declaration_order() {
    // The widget tree is despawned and spawned again on every selection change (the `key` in
    // tree.rs has the selection), so all its roots are new in one frame. Bevy sorts new roots of
    // one z index with an unstable sort and no rule (bevy_ui-0.20.0/src/stack.rs:112-113), so the
    // order comes from where the ECS keeps the roots. In the release game the command card and the
    // build card overlap: when the command card got the upper place, the train buttons of a
    // barracks got no pointer. Here the earlier root is in a table that the ECS visits later.
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let alerts = Vec::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let boxed = |id: &str, fill: Option<Fill>| Widget {
        id: id.into(),
        at: None,
        size: Size {
            w: turts_mod_api::Dimension::Px(100.0),
            h: turts_mod_api::Dimension::Px(100.0),
        },
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Box {
            fill,
            border: None,
            children: Vec::new(),
        },
    };
    let mut app = live_ui_app();
    let size = Vec2::new(1280.0, 720.0);
    let style = test_tooltip_style();
    // The ECS visits roots of one table in the order of its rows. Despawning the first root moves
    // the last root to its row (swap remove), as a rebuild of the tree next to other roots does.
    let widgets = [
        boxed("filler", None),
        boxed("earlier", None),
        boxed("later", None),
    ];
    let ids = widgets
        .iter()
        .enumerate()
        .map(|(index, widget)| {
            spawn_root_widget(
                app.world_mut(),
                index,
                widget,
                size,
                &context,
                "test",
                &style,
            )
        })
        .collect::<Vec<_>>();
    app.world_mut().despawn(ids[0]);
    let ids = &ids[1..];
    app.update();
    let stack = |entity: Entity| {
        app.world()
            .get::<bevy::ui::ComputedStackIndex>(entity)
            .expect("a root has a stack index")
            .0
    };
    assert!(
        stack(ids[0]) < stack(ids[1]),
        "the later root of one layer must stack above the earlier one: {} and {}",
        stack(ids[0]),
        stack(ids[1])
    );
}

/// T-79, rule 6, in the real Bevy UI layout (the first repair had a test with sizes set by hand and
/// did not act on the screen: Bevy gives each UI node a clear `BorderColor`, and the capture rule
/// read that component as a border). The alert list of a HUD (380 by 160 at (12,100), rows of 28)
/// takes the pointer from the world only while its rows do not fit. Its rows take the pointer for
/// themselves. Red when a list with no row, or with rows that fit, takes the pointer in its whole
/// rectangle: a click, an order, the wheel and the ghost at (330,250) then do not come to the world.
#[test]
fn an_alert_list_takes_the_pointer_only_while_it_can_scroll_in_the_real_layout() {
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let in_list_below_rows = Vec2::new(330.0, 250.0);
    let on_first_row = Vec2::new(100.0, 110.0);
    // (alert rows, height of the list, the list takes the pointer, a point, the point is taken)
    let cases = [
        (0, 160.0, false, in_list_below_rows, false),
        (1, 160.0, false, in_list_below_rows, false),
        (1, 160.0, false, on_first_row, true),
        // Five rows end at y 256: the fifth row takes (330,250), and nothing takes (330,258).
        (5, 160.0, false, in_list_below_rows, true),
        (5, 160.0, false, Vec2::new(330.0, 258.0), false),
        (5, 100.0, true, Vec2::new(330.0, 195.0), true),
    ];
    for (count, height, list_captures, point, point_taken) in cases {
        let alerts: Vec<serde_json::Value> = (0..count)
            .map(|index| serde_json::json!({"id": "a", "text": format!("alert {index}")}))
            .collect();
        let context = sources::SourceContext {
            binding_labels: None,
            replica: &replica,
            content: &content,
            selection: &selection,
            owner_slot: 0,
            interface: None,
            interface_package: Some("test"),
            control_groups: &groups,
            alerts: &alerts,
            bindings: &bindings,
            input_map: &input_map,
            guide: &guide,
            guide_open: false,
            sound_on: false,
            last_notice: None,
            core: sources::CoreFeed::empty(),
        };
        let mut app = live_ui_app();
        spawn_ui_camera(&mut app);
        let list: Widget = ron::from_str(&format!(
            r#"(id: "alerts", at: Some((anchor: TopLeft, offset: (12.0, 100.0), pivot: None)),
                size: (w: Px(380.0), h: Px({height:?})), layer: 60,
                widget: List(source: Alerts, direction: Vertical, gap: 4, max_items: 5,
                    item: (id: "row", size: (w: Px(380.0), h: Px(28.0)),
                        widget: Button(icon: None, label: Some(Item(Name)), action: Item(Action), hotkey_label: false))))"#
        ))
        .unwrap();
        let id = spawn_root_widget(
            app.world_mut(),
            0,
            &list,
            Vec2::new(1280.0, 720.0),
            &context,
            "test",
            &test_tooltip_style(),
        );
        // The game does this in each frame: the layout, the rows of the lists, the bound values.
        for _ in 0..3 {
            app.update();
            reconcile_list_rows(app.world_mut(), &context);
            values::refresh_bound_widgets(app.world_mut(), &context);
        }
        let case = format!("{count} rows in a list of height {height}");
        let world = app.world_mut();
        let node = world.get::<ComputedNode>(id).unwrap();
        assert_eq!(node.size, Vec2::new(380.0, height), "{case}");
        assert_eq!(
            node.content_size.y > node.size.y,
            list_captures,
            "the real layout gives the size of the rows: {case}, content {}",
            node.content_size
        );
        assert_eq!(
            world.get::<crate::ui_shared::UiCaptureRoot>(id).is_some(),
            list_captures,
            "{case}"
        );
        // The same question that the input of the world asks (`core_adapter.rs`, `input.rs`).
        let mut roots = world.query_filtered::<
            (&ComputedNode, &bevy::ui::UiGlobalTransform),
            With<crate::ui_shared::UiCaptureRoot>,
        >();
        let taken = roots
            .iter(world)
            .any(|(node, transform)| node.contains_point(*transform, point));
        assert_eq!(taken, point_taken, "{case}, the point {point}");
    }
}

/// T-79, N1, in the real Bevy UI layout: a notice is never cut. The notice list of a HUD is 700
/// wide with rows of 24 and `wrap: false`. A notice of 72 letters at size 17 is wider than 700: it
/// wraps, its row takes the height of its two lines, and the next row starts below it. A short
/// notice keeps the authored height. Red when the row keeps one line (the text is wider than the
/// row and the end of the reason is cut), or when the row keeps its height (the second line lies
/// on the next row).
#[test]
fn a_long_notice_wraps_and_its_row_grows_in_the_real_layout() {
    const LONG: &str = "Field headquarters: Place building - Too close to the Field headquarters.";
    const SHORT: &str = "Supply truck: Move - That unit cannot do this.";
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    // The newest notice is the first row.
    let feed = vec![
        serde_json::json!({"text": SHORT, "at": 0.0}),
        serde_json::json!({"text": LONG, "at": 1.0}),
    ];
    let core = sources::CoreFeed::default().with_notices(&feed);
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &[],
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: &core,
    };
    let mut app = live_ui_app();
    spawn_ui_camera(&mut app);
    let list: Widget = ron::from_str(
        r##"(id: "notice", at: Some((anchor: Top, offset: (0.0, 40.0), pivot: None)),
            size: (w: Px(700.0), h: Px(120.0)),
            widget: List(source: Notices, direction: Vertical, gap: 2, max_items: 2,
                item: (id: "notice_row", size: (w: Px(700.0), h: Px(24.0)),
                    widget: Text(text: Item(Name), font: None, size: 17, colour: "#ffb0a0", align: Centre, wrap: false))))"##,
    )
    .unwrap();
    let id = spawn_root_widget(
        app.world_mut(),
        0,
        &list,
        Vec2::new(1280.0, 720.0),
        &context,
        "test",
        &test_tooltip_style(),
    );
    // The game does this in each frame. The row grows one frame after the text layout, and the
    // next row moves one frame after that.
    for _ in 0..4 {
        app.update();
        reconcile_list_rows(app.world_mut(), &context);
        values::refresh_bound_widgets(app.world_mut(), &context);
    }
    let world = app.world();
    // (top, bottom, width of the lines, height of the lines) of the row with this text.
    let row = |text: &str| {
        let entity = world
            .get::<Children>(id)
            .expect("the list has rows")
            .iter()
            .find(|row| world.get::<Text>(*row).is_some_and(|row| row.0 == text))
            .expect("a row has the text");
        let node = world.get::<ComputedNode>(entity).unwrap();
        let centre = world
            .get::<bevy::ui::UiGlobalTransform>(entity)
            .unwrap()
            .to_scale_angle_translation()
            .2;
        let lines = world
            .get::<bevy::text::TextLayoutInfo>(entity)
            .unwrap()
            .size;
        assert_eq!(node.size.x, 700.0, "the row keeps its width: {text}");
        (
            centre.y - node.size.y / 2.0,
            centre.y + node.size.y / 2.0,
            lines.x,
            lines.y,
        )
    };
    let (long_top, long_bottom, long_width, long_lines) = row(LONG);
    let (short_top, short_bottom, short_width, short_lines) = row(SHORT);
    assert!(
        long_width <= 700.0 && short_width <= 700.0,
        "each line is inside the row: {long_width} and {short_width}"
    );
    assert!(
        long_lines > 1.5 * short_lines,
        "the long notice has two lines: {long_lines} against {short_lines}"
    );
    assert!(
        long_bottom - long_top >= long_lines,
        "the row of the long notice holds its lines: {long_top} to {long_bottom}, lines {long_lines}"
    );
    assert_eq!(
        long_top, 40.0,
        "the first row starts at the top of the list"
    );
    assert_eq!(
        short_bottom - short_top,
        24.0,
        "a notice of one line keeps the authored height"
    );
    assert_eq!(
        short_top,
        long_bottom + 2.0,
        "the next row starts below the long notice, after the gap"
    );
}

#[test]
fn a_list_and_a_grid_do_not_take_the_pointer_but_a_box_with_a_fill_does() {
    // The command card and the build card of a package overlap. The card that lay over the buttons
    // of the other took their pointer (hover and click), so the train buttons of a barracks did not
    // answer. A list or a grid only lays out rows; its rows stay hit targets.
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let selection = Vec::new();
    let groups = BTreeMap::new();
    let alerts = Vec::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let guide = Vec::new();
    let context = sources::SourceContext {
        binding_labels: None,
        replica: &replica,
        content: &content,
        selection: &selection,
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &alerts,
        bindings: &bindings,
        input_map: &input_map,
        guide: &guide,
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    let size = Size {
        w: turts_mod_api::Dimension::Px(100.0),
        h: turts_mod_api::Dimension::Px(100.0),
    };
    let item = Widget {
        id: "item".into(),
        at: None,
        size,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: Primitive::Box {
            fill: Some(Fill::Colour("#ffffff".into())),
            border: None,
            children: Vec::new(),
        },
    };
    let root = |id: &str, primitive: Primitive| Widget {
        id: id.into(),
        at: None,
        size,
        layer: 0,
        visible: Vec::new(),
        tooltip: None,
        widget: primitive,
    };
    let grid = root(
        "grid",
        Primitive::Grid {
            source: turts_mod_api::Source::BuildMenu,
            columns: 3,
            rows: 2,
            cell: (100, 50),
            gap: 4,
            item: Box::new(item.clone()),
        },
    );
    let list = root(
        "list",
        Primitive::List {
            source: turts_mod_api::Source::BuildMenu,
            direction: turts_mod_api::Direction::Horizontal,
            gap: 4,
            max_items: 3,
            item: Box::new(item.clone()),
        },
    );
    let panel = root(
        "panel",
        Primitive::Box {
            fill: Some(Fill::Colour("#ffffff".into())),
            border: None,
            children: Vec::new(),
        },
    );
    let mut world = World::new();
    let [grid, list, panel] = [&grid, &list, &panel].map(|widget| {
        spawn_widget(
            &mut world,
            None,
            widget,
            Vec2::new(1280.0, 720.0),
            &context,
            "test",
            &test_tooltip_style(),
            None,
        )
    });
    let ignores = |entity: Entity| {
        world
            .get::<bevy::picking::Pickable>(entity)
            .is_some_and(|pickable| *pickable == bevy::picking::Pickable::IGNORE)
    };
    assert!(ignores(grid), "a grid must not take the pointer");
    assert!(ignores(list), "a list must not take the pointer");
    assert!(!ignores(panel), "a panel with a fill must take the pointer");
}

/// A notice leaves the screen after `NOTICE_SECS`, in the last-notice text and in the `Notices`
/// list. Red when `fresh_entries` keeps every entry (the notice of 75 s that the player saw).
#[test]
fn the_notices_list_shows_the_fresh_notices_newest_first_and_a_notice_leaves_after_its_time() {
    use crate::feedback::{NOTICE_SECS, fresh_entries};
    let feed = vec![
        serde_json::json!({"text": "old", "at": 0.0}),
        serde_json::json!({"text": "new", "at": 4.0}),
        serde_json::json!({"text": "no time"}),
    ];
    let replica = crate::replica::Replica::new(20);
    let content = crate::content::ClientContent::default();
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let rows_at = |now: f64| {
        let fresh = fresh_entries(&feed, now, NOTICE_SECS);
        let core = sources::CoreFeed::default().with_notices(&fresh);
        let context = sources::SourceContext {
            binding_labels: None,
            replica: &replica,
            content: &content,
            selection: &[],
            owner_slot: 0,
            interface: None,
            interface_package: Some("test"),
            control_groups: &groups,
            alerts: &[],
            bindings: &bindings,
            input_map: &input_map,
            guide: &[],
            guide_open: false,
            sound_on: false,
            last_notice: None,
            core: &core,
        };
        sources::read_source(&turts_mod_api::Source::Notices, context)
            .items
            .iter()
            .map(|row| {
                row.get(ItemField::Name)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(rows_at(5.0), ["no time", "new", "old"]);
    assert_eq!(
        rows_at(7.0),
        ["no time", "new"],
        "6 s after 0.0 the old notice is gone"
    );
    assert_eq!(
        rows_at(11.0),
        ["no time"],
        "an entry with no time never expires"
    );
}

/// The hint line of `mods/holdfast`: each step shows until the player did the thing, and the next
/// one comes. Red when the facts miss an accepted order, a job or a pending building.
#[test]
fn the_hint_line_follows_the_steps_of_the_holdfast_list_and_goes_away_with_the_last() {
    use turts_net_protocol::{
        Activity, EconomyState, JobId, JobStage, JobState, OrderSummary, OrderTarget, Pos,
        QueueState, RallyTarget, SlotId, Snapshot, UnitId, UnitOrderRecord, UnitSnapshot,
    };
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = turts_mod_runtime::archive::PackageArchive::parse(
        &turts_mod_runtime::pack::pack_dir(&base).unwrap(),
    )
    .unwrap();
    let content = crate::content::ClientContent::from_archives(&[archive]).unwrap();
    let interface: turts_mod_api::InterfaceDef =
        ron::from_str(&std::fs::read_to_string(base.join("interface/hud.ron")).unwrap()).unwrap();
    let unit = |id: u32, name: &str| UnitSnapshot {
        unit_id: UnitId(id),
        content_id: format!("holdfast:{name}"),
        owner_slot: SlotId(0),
        facing: None,
        pos: Pos {
            x: id as f32,
            y: 1.0,
        },
        site: false,
    };
    let mut replica = crate::replica::Replica::new(20);
    replica.set_context(crate::replica::ReplicaContext::new(content.clone(), 0));
    replica.apply_snapshot(
        &Snapshot {
            tick: 10,
            units: vec![unit(1, "worker"), unit(2, "base")],
            economy: EconomyState::default(),
            ..Default::default()
        },
        bevy::platform::time::Instant::now(),
    );
    let order = |order: &str, target: OrderTarget| UnitOrderRecord {
        unit: UnitId(0),
        activity: Activity::Gathering,
        current: Some(OrderSummary {
            order: order.into(),
            target,
        }),
        queued: vec![],
        last_failure: None,
        rally: None,
    };
    let mut engine = sources::hint::HintEngine::default();
    let mut shown = |replica: &crate::replica::Replica, now: f64| {
        sources::hint::update(&mut engine, 1, &interface, replica, &content, &[], 0, now)
            .shown
            .and_then(|line| line.id)
    };
    assert_eq!(shown(&replica, 0.0).as_deref(), Some("gather"));
    // A gather order of an own villager ends step 1.
    replica.last_applied_tick = Some(11);
    replica.unit_orders.insert(
        1,
        order(
            "holdfast:order_gather",
            OrderTarget::Point(Pos { x: 3.0, y: 3.0 }),
        ),
    );
    assert_eq!(shown(&replica, 1.0).as_deref(), Some("rally"));
    // A rally of the own castle ends step 2. The client reads it from the order record of the
    // castle (`UnitOrderRecord::rally`), as the server sends it.
    replica.last_applied_tick = Some(12);
    replica.unit_orders.insert(
        2,
        UnitOrderRecord {
            unit: UnitId(2),
            activity: Activity::Idle,
            current: None,
            queued: vec![],
            last_failure: None,
            rally: Some(RallyTarget::Point(Pos { x: 3.0, y: 3.0 })),
        },
    );
    assert_eq!(shown(&replica, 1.5).as_deref(), Some("train"));
    // A villager in the queue of the castle ends step 3.
    replica.last_applied_tick = Some(13);
    replica.economy.queues.push(QueueState {
        producer: UnitId(2),
        enabled: true,
        jobs: vec![JobState {
            id: JobId(1),
            recipe: "holdfast:train_worker".into(),
            stage: JobStage::Running,
            duration_ticks: 240,
            charged: vec![],
            reserved: vec![],
        }],
    });
    assert_eq!(shown(&replica, 2.0).as_deref(), Some("barracks"));
    // A placement that the server accepted but with no site yet counts as the Barracks.
    replica.last_applied_tick = Some(14);
    replica.unit_orders.insert(
        2,
        order(
            "holdfast:order_construct",
            OrderTarget::ContentAtPoint {
                content: "holdfast:build_barracks".into(),
                point: Pos { x: 9.0, y: 9.0 },
                facing: None,
            },
        ),
    );
    assert_eq!(
        shown(&replica, 3.0),
        None,
        "step 4 waits for a finished Barracks"
    );
    replica.last_applied_tick = Some(15);
    replica.units.insert(
        3,
        crate::replica::UnitReplica {
            content_id: "holdfast:barracks".into(),
            owner_slot: 0,
            facing: None,
            samples: Default::default(),
        },
    );
    assert_eq!(shown(&replica, 4.0).as_deref(), Some("soldiers"));
    replica.last_applied_tick = Some(16);
    replica.economy.queues[0].jobs[0].recipe = "holdfast:train_swordsman".into();
    assert_eq!(shown(&replica, 5.0), None, "the last step is done: no line");
}

/// API 0.2.33: the guide panel at the join follows `guide_open_at_start` of the interface of the package.
mod guide_start_tests {
    use super::*;
    use crate::acquire::{Acquired, PresentationContent};
    use crate::content::ClientContent;
    use crate::join::AcquiredPackages;

    fn hud(package: &str) -> turts_mod_api::InterfaceDef {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods")
            .join(package)
            .join("interface/hud.ron");
        ron::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// An app that has joined (phase `Joined`) with the given interface, after one frame.
    fn joined_guide(interface: Option<turts_mod_api::InterfaceDef>) -> guide::GuideOpen {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<guide::GuideOpen>()
            .insert_resource(Phase::Joined { slot: 0 })
            .insert_resource(AcquiredPackages(Acquired {
                lockfile_hash: "fixture".into(),
                visuals: Default::default(),
                map_size: (128.0, 72.0),
                unit_names: Default::default(),
                content: ClientContent::default(),
                presentation: PresentationContent {
                    interface,
                    ..Default::default()
                },
                verified_root_mod: None,
            }))
            .add_systems(Update, observe_guide_phase);
        app.update();
        *app.world().resource::<guide::GuideOpen>()
    }

    /// Red when the guide opens at the join of a package that wrote `guide_open_at_start: Some(false)`
    /// (the system ignores the field), or stays closed for a package that did not write it.
    #[test]
    fn the_guide_opens_at_the_join_unless_the_package_says_no() {
        assert!(
            !joined_guide(Some(hud("showcase_factions"))).is_open,
            "showcase_factions starts with the guide closed"
        );
        assert!(
            joined_guide(Some(hud("holdfast"))).is_open,
            "a package with no field opens the guide, as before"
        );
        assert!(
            joined_guide(None).is_open,
            "no interface: the guide opens, as before"
        );
    }

    /// Red when a closed start still counts as an unseen join: the guide would open at the next joined phase.
    #[test]
    fn a_closed_start_does_not_open_the_guide_at_a_later_joined_phase() {
        let mut state = guide::GuideOpen::default();
        guide::observe_phase_with(&Phase::Joined { slot: 0 }, &mut state, false);
        assert!(!state.is_open);
        guide::observe_phase_with(&Phase::Joined { slot: 0 }, &mut state, true);
        assert!(
            !state.is_open,
            "the first join was the only one that counts"
        );
    }
}
