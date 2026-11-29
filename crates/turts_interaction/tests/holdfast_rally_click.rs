//! The castle rally on a resource node: with the castle selected, a right-click on a tree stand
//! composes the node rally order, and the other clicks keep their orders (release 1, gap 1).
use std::path::PathBuf;

use glam::Vec2;
use turts_interaction::{
    Button, CameraState, Core, InputEvent, NodeView, UnitView, Viewport, WorldView,
};
use turts_mod_api::{Capability, ContentId, Footprint, InputMapDef, OrderDef, OrderRulesDef};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_net_protocol::{NodeId, OrderTarget, Pos, SlotId, UnitId};

const VIEW: Viewport = Viewport {
    size: Vec2::new(1280.0, 720.0),
    scale_factor: 1.0,
};

struct HoldfastWorld {
    units: Vec<UnitView>,
    nodes: Vec<NodeView>,
    orders: Vec<OrderDef>,
    rules: OrderRulesDef,
    input: InputMapDef,
    priority: Vec<String>,
    size: Vec2,
}

impl HoldfastWorld {
    fn authored() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
        let archive = PackageArchive::parse(&pack_dir(&root).expect("pack authored Holdfast"))
            .expect("parse authored Holdfast");
        let catalog = archive.content().expect("resolve authored catalog");
        let (_, map) = archive
            .maps()
            .expect("read authored maps")
            .into_iter()
            .find(|(path, _)| path == "maps/field.ron")
            .expect("authored field map");
        let units = map
            .placements
            .iter()
            .enumerate()
            .map(|(index, placement)| {
                let content_id = placement.unit.to_string();
                let definition = catalog
                    .units
                    .get(&ContentId::parse(&content_id).expect("unit content id"))
                    .expect("authored unit definition");
                let mut capabilities = Vec::new();
                if definition.movement.is_some() {
                    capabilities.push(Capability::Movement);
                }
                if definition.weapon.is_some() {
                    capabilities.push(Capability::Weapon);
                }
                if definition.gatherer.is_some() {
                    capabilities.push(Capability::Gatherer);
                }
                if definition.producer.is_some() {
                    capabilities.push(Capability::Producer);
                }
                if definition.research.is_some() {
                    capabilities.push(Capability::Research);
                }
                let Footprint::Circle { radius } = definition.footprint;
                UnitView {
                    id: UnitId(index as u32 + 1),
                    content_id,
                    owner_slot: SlotId(placement.owner_slot),
                    position: Vec2::new(placement.pos.x, placement.pos.y),
                    footprint_radius: radius,
                    capabilities,
                    content_index: index as u32,
                }
            })
            .collect();
        let nodes = map
            .nodes
            .iter()
            .enumerate()
            .map(|(index, placement)| {
                let content_id = placement.node.to_string();
                let definition = catalog
                    .nodes
                    .get(&ContentId::parse(&content_id).expect("node content id"))
                    .expect("authored node definition");
                NodeView {
                    id: NodeId(index as u32 + 1),
                    content_id,
                    position: Vec2::new(placement.pos.x, placement.pos.y),
                    radius: definition.radius,
                    content_index: index as u32,
                }
            })
            .collect();
        let orders = catalog
            .orders
            .iter()
            .map(|(id, order)| {
                let mut order = order.clone();
                order.id = id.to_string();
                order
            })
            .collect();
        let rules = archive
            .order_rules()
            .expect("read authored smart rules")
            .into_iter()
            .next()
            .expect("authored smart rules")
            .1;
        let input = archive
            .input_maps()
            .expect("read authored input maps")
            .into_iter()
            .next()
            .expect("authored input map")
            .1;
        Self {
            units,
            nodes,
            orders,
            rules,
            input,
            priority: vec![
                "holdfast:worker".into(),
                "holdfast:base".into(),
                "holdfast:keep".into(),
            ],
            size: Vec2::new(map.size.x, map.size.y),
        }
    }
}

impl WorldView for HoldfastWorld {
    fn units(&self) -> &[UnitView] {
        &self.units
    }
    fn nodes(&self) -> &[NodeView] {
        &self.nodes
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
    fn input_map(&self) -> &InputMapDef {
        &self.input
    }
    fn map_size(&self) -> Option<Vec2> {
        Some(self.size)
    }
    fn selection_priority(&self) -> &[String] {
        &self.priority
    }
    fn can_gather(&self, unit: &UnitView, node: &NodeView) -> bool {
        unit.capabilities.contains(&Capability::Gatherer) && node.content_id == "holdfast:trees"
    }
    fn can_weapon_target(&self, unit: &UnitView, target: &UnitView) -> bool {
        unit.capabilities.contains(&Capability::Weapon)
            && target.owner_slot != unit.owner_slot
            && unit.capabilities.contains(&Capability::Weapon)
    }
}

fn click(
    core: &mut Core,
    world: &HoldfastWorld,
    button: Button,
    point: Vec2,
    now: u64,
) -> Vec<turts_interaction::Effect> {
    let px = core.project_world_to_screen(point, &VIEW);
    assert!(
        px.x >= 0.0 && px.y >= 0.0 && px.x < VIEW.size.x && px.y < VIEW.size.y,
        "the point {point:?} projects inside the viewport: {px:?}"
    );
    core.step(
        &[
            InputEvent::PointerDown {
                button,
                px,
                over_widget: false,
            },
            InputEvent::PointerUp {
                button,
                px,
                over_widget: false,
            },
        ],
        world,
        &VIEW,
        now,
    )
}

fn sent(effects: &[turts_interaction::Effect]) -> Vec<&turts_net_protocol::OrderEnvelope> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            turts_interaction::Effect::Send(order) => Some(order),
            _ => None,
        })
        .collect()
}

fn own(world: &HoldfastWorld, content: &str) -> UnitView {
    world
        .units
        .iter()
        .find(|unit| unit.content_id == content && unit.owner_slot == SlotId(0))
        .unwrap_or_else(|| panic!("an own {content} on the authored map"))
        .clone()
}

fn core_with(world: &HoldfastWorld, unit: &UnitView) -> Core {
    let mut core = Core::new(CameraState {
        look_at: Vec2::new(22.0, 47.0),
        height: 38.0,
        pitch: 0.7,
        yaw: 0.0,
        vertical_fov: 60.0_f32.to_radians(),
    });
    click(&mut core, world, Button::Left, unit.position, 10);
    assert_eq!(
        core.selected_units(),
        &[unit.id],
        "one left click selects the unit"
    );
    core
}

/// The first own stand of the authored map, at 26,41 (the nearest to the castle).
fn stand(world: &HoldfastWorld) -> NodeView {
    world
        .nodes
        .iter()
        .find(|node| node.position == Vec2::new(26.0, 41.0))
        .expect("the authored stand at 26,41")
        .clone()
}

#[test]
fn castle_right_click_on_a_stand_sets_the_stand_as_rally() {
    let world = HoldfastWorld::authored();
    let castle = own(&world, "holdfast:base");
    let stand = stand(&world);
    let mut core = core_with(&world, &castle);
    let mut effects = Vec::new();
    core.smart_command_at_world_point(stand.position, &world, &mut effects);
    let envelopes = sent(&effects);
    assert_eq!(envelopes.len(), 1, "one order for the castle: {effects:?}");
    assert_eq!(envelopes[0].order, "holdfast:order_rally_node");
    assert_eq!(envelopes[0].units, vec![castle.id]);
    assert_eq!(envelopes[0].target, OrderTarget::Node(stand.id));
}

#[test]
fn castle_right_click_on_the_ground_still_sets_a_ground_rally() {
    let world = HoldfastWorld::authored();
    let castle = own(&world, "holdfast:base");
    let mut core = core_with(&world, &castle);
    let mut effects = Vec::new();
    core.smart_command_at_world_point(Vec2::new(24.0, 50.0), &world, &mut effects);
    let envelopes = sent(&effects);
    assert_eq!(envelopes.len(), 1, "one order for the castle: {effects:?}");
    assert_eq!(envelopes[0].order, "holdfast:order_rally");
    assert_eq!(
        envelopes[0].target,
        OrderTarget::Point(Pos { x: 24.0, y: 50.0 })
    );
}

#[test]
fn villager_right_click_on_a_stand_still_gathers() {
    let world = HoldfastWorld::authored();
    let villager = own(&world, "holdfast:worker");
    let stand = stand(&world);
    let mut core = core_with(&world, &villager);
    let mut effects = Vec::new();
    core.smart_command_at_world_point(stand.position, &world, &mut effects);
    let envelopes = sent(&effects);
    assert_eq!(
        envelopes.len(),
        1,
        "one order for the villager: {effects:?}"
    );
    assert_eq!(envelopes[0].order, "holdfast:order_gather");
    assert_eq!(envelopes[0].target, OrderTarget::Node(stand.id));
}
