//! The placement mode for the widgets (API 0.2.4, row H10, `Predicate::Placing`; design 7.2). The
//! ghost and its rings are drawn by `visuals/placement.rs`.

use super::SourceContext;

/// What the sources read from the placement mode of the core (`CoreFeed::placement`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    /// The core is in the placement mode: a ghost follows the pointer.
    pub placing: bool,
}

/// The placement part of the feed, from the core (`core.placement_state()`).
pub(in crate::widgets) fn feed(core: Option<&turts_interaction::Core>) -> Feed {
    Feed {
        placing: core.is_some_and(|core| core.placement_state().taking_input),
    }
}

pub(in crate::widgets) fn predicate_placing(context: &SourceContext<'_>) -> bool {
    context.core.placement.placing
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Predicate::Placing` reads the feed of the core; with no core it does not hold. Red when
    /// the predicate is the stub that never holds.
    #[test]
    fn the_placing_predicate_follows_the_placement_mode() {
        use bevy::math::Vec2;
        use turts_interaction::{Core, InputEvent, Viewport, WorldView};
        use turts_mod_api::{Behaviour, OrderDef, OrderRulesDef, TargetKind};
        use turts_net_protocol::{SlotId, UnitId};

        struct World {
            units: Vec<turts_interaction::UnitView>,
            orders: Vec<OrderDef>,
            facts: turts_interaction::placement::Facts,
            rules: OrderRulesDef,
            input: turts_mod_api::InputMapDef,
        }
        impl WorldView for World {
            fn units(&self) -> &[turts_interaction::UnitView] {
                &self.units
            }
            fn nodes(&self) -> &[turts_interaction::NodeView] {
                &[]
            }
            fn own_slot(&self) -> SlotId {
                SlotId(0)
            }
            fn orders(&self) -> &[OrderDef] {
                &self.orders
            }
            fn order_rules(&self) -> &OrderRulesDef {
                &self.rules
            }
            fn input_map(&self) -> &turts_mod_api::InputMapDef {
                &self.input
            }
            fn selection_priority(&self) -> &[String] {
                &[]
            }
            fn can_gather(
                &self,
                _: &turts_interaction::UnitView,
                _: &turts_interaction::NodeView,
            ) -> bool {
                false
            }
            fn can_weapon_target(
                &self,
                _: &turts_interaction::UnitView,
                _: &turts_interaction::UnitView,
            ) -> bool {
                false
            }
            fn placement_facts(&self) -> &turts_interaction::placement::Facts {
                &self.facts
            }
        }
        let mut facts = turts_interaction::placement::Facts::default();
        facts.recipes.insert(
            "t:tower".into(),
            turts_interaction::placement::Recipe {
                lay: Default::default(),
                radius: 1.0,
                gap: 1.0,
                node_clearance: 1.0,
                in_build_area: false,
            },
        );
        facts.constructors.insert(1, vec!["t:tower".into()]);
        let world = World {
            units: vec![turts_interaction::UnitView {
                id: UnitId(1),
                content_id: "t:castle".into(),
                owner_slot: SlotId(0),
                position: Vec2::ZERO,
                footprint_radius: 1.0,
                capabilities: vec![],
                content_index: 0,
            }],
            orders: vec![OrderDef {
                id: "t:build".into(),
                name: "Build".into(),
                behaviour: Behaviour::Construct,
                target: TargetKind::ContentAtPoint,
                fire: None,
                engage: None,
                icon: "i".into(),
                hotkey: "k".into(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            }],
            facts,
            rules: OrderRulesDef {
                queue_depth: 16,
                smart: vec![],
                rally: None,
            },
            input: turts_mod_api::InputMapDef {
                actions: vec![],
                engine_overrides: vec![],
            },
        };
        let view = Viewport {
            size: Vec2::new(1280.0, 720.0),
            scale_factor: 1.0,
        };
        let mut core = Core::default();
        assert!(!feed(None).placing);
        assert!(!feed(Some(&core)).placing);
        core.step(
            &[InputEvent::Placement(turts_interaction::placement::Input {
                constructor: 1,
                content: "t:tower".into(),
            })],
            &world,
            &view,
            10,
        );
        assert!(
            feed(Some(&core)).placing,
            "the core is in the placement mode"
        );
        let replica = crate::replica::Replica::new(20);
        let content = crate::content::ClientContent::default();
        let groups = std::collections::BTreeMap::new();
        let bindings = std::collections::BTreeMap::new();
        let input_map = turts_mod_api::InputMapDef {
            actions: Vec::new(),
            engine_overrides: Vec::new(),
        };
        let core = crate::widgets::sources::CoreFeed {
            placement: Feed { placing: true },
            ..Default::default()
        };
        let context = SourceContext {
            binding_labels: None,
            replica: &replica,
            content: &content,
            selection: &[],
            owner_slot: 0,
            interface: None,
            interface_package: None,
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
        assert!(predicate_placing(&context));
    }
}
