//! Production adapter between Bevy's ordered window stream and the pure interaction core.

use bevy::camera::{PerspectiveProjection, Projection};
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::mouse::MouseMotion;
use bevy::platform::time::Instant;
use bevy::prelude::IntoScheduleConfigs;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};
use turts_interaction::{
    CameraState, Core, Effect, InputEvent, InteractionSettings, NodeView, UnitView, Viewport,
    WorldView, camera::CameraOptions,
};
use turts_mod_api::{
    Binding, Capability, ContentId, Footprint, InputMapDef, OrderDef, OrderRulesDef, SlotRelation,
};
use turts_net_protocol::{SlotId, UnitId};

use crate::{
    client_shell::BindingEditorState,
    commands::PendingCommands,
    debug_feed::{
        AudioFeed, ContextMenuFeed, CursorFeed, FocusFeed, GroupsFeed, MarkersShown, NoticesFeed,
        PlayerIdFeed, ResultsFeed, RingsShown, SelectionFeed,
    },
    ingest::{CommandResult, CommandResults, ReplicaState},
    join::AcquiredPackages,
    present::Presented,
    render::setup_scene,
    ui_shared::{Selection, UiCaptureRoot, UiPresentationSet, cursor_in_ui_viewport},
};

mod effects;
mod facts;
use effects::{
    apply_cursor, apply_marker, apply_notice, apply_recipe_refused, apply_send, apply_shell_action,
    apply_sound,
};

static CLEAR_FRAMES_REQUESTED: AtomicBool = AtomicBool::new(false);

type CapturePanelQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ComputedNode,
        &'static UiGlobalTransform,
        &'static InheritedVisibility,
        &'static ComputedUiTargetCamera,
        Option<&'static CalculatedClip>,
        &'static bevy::ui::ComputedStackIndex,
    ),
    With<UiCaptureRoot>,
>;

type MinimapInputQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ComputedNode,
        &'static UiGlobalTransform,
        &'static InheritedVisibility,
        &'static ComputedUiTargetCamera,
        Option<&'static CalculatedClip>,
    ),
    With<crate::widgets::primitives::MinimapViewConfig>,
>;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CoreAdapterSet;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameCloseSet;

/// Ordered input from presentation plugins and headless callers into the interaction core.
/// Producers enqueue events before [`CoreAdapterSet`] runs; the adapter drains them once.
#[derive(Resource, Default)]
pub struct CoreInputQueue(pub Vec<InputEvent>);

/// Called only by the browser harness' explicit `frames_clear` hook.
pub fn clear_frames() {
    CLEAR_FRAMES_REQUESTED.store(true, Ordering::Release);
}

/// Record the browser's actual pointer-lock state for the real game canvas. Bevy's
/// CursorOptions only describes a request; it does not prove that the browser granted it.
#[cfg(target_family = "wasm")]
fn refresh_actual_pointer_lock(mut cursor: ResMut<CursorFeed>) {
    cursor.lock_active = actual_canvas_pointer_lock();
}

#[cfg(not(target_family = "wasm"))]
fn refresh_actual_pointer_lock() {}

#[cfg(target_family = "wasm")]
fn actual_canvas_pointer_lock() -> Option<bool> {
    use wasm_bindgen::JsCast;

    let window = web_sys::window()?;
    let document = js_sys::Reflect::get(window.as_ref(), &"document".into()).ok()?;
    let canvas = js_sys::Reflect::get(&document, &"getElementById".into())
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?
        .call1(&document, &"turts".into())
        .ok()?;
    if canvas.is_null() || canvas.is_undefined() {
        return None;
    }
    let locked = js_sys::Reflect::get(&document, &"pointerLockElement".into()).ok()?;
    if locked.is_null() || locked.is_undefined() {
        Some(false)
    } else {
        Some(locked == canvas)
    }
}

/// Copy the renderer-independent camera state into Bevy's camera transform and projection.
pub fn camera_components(camera: CameraState) -> (Transform, Projection) {
    camera_components_at_height(camera, 0.)
}
fn camera_components_at_height(camera: CameraState, ground: f32) -> (Transform, Projection) {
    let look_at = Vec3::new(camera.look_at.x, ground, camera.look_at.y);
    let back = camera.height * camera.pitch.tan();
    let offset = Vec3::new(
        camera.yaw.sin() * back,
        camera.height,
        camera.yaw.cos() * back,
    );
    let transform = Transform::from_translation(look_at + offset).looking_at(look_at, Vec3::Y);
    let projection = Projection::Perspective(PerspectiveProjection {
        fov: camera.vertical_fov,
        ..Default::default()
    });
    (transform, projection)
}

#[derive(Resource, Default)]
pub struct CoreRuntime {
    pub(crate) placement_ghost: Option<turts_interaction::placement::Ghost>,
    pub(crate) terrain_preview: Option<turts_interaction::terrain::Preview>,
    /// The left press on the world that can become a visible drag rectangle (`drag_box.rs`).
    /// Presentation only: the core does not read it.
    pub(crate) drag_press: Option<crate::drag_box::DragPress>,
    /// The utility view, route preview and hover that the core last sent (M6).
    pub(crate) utility_output: turts_interaction::utility::Output,
    core: Option<Core>,
    /// Exact unshaken render pose, including the permitted terrain ground offset.
    base_camera_transform: Option<Transform>,
    content_index: Option<ContentIndex>,
    started: Option<Instant>,
    pressed_keys: HashSet<String>,
    cursor: Option<Vec2>,
    cursor_lock_requested: bool,
    cursor_lock_active: bool,
    relative_motion_this_frame: Vec2,
    pointer_over_widget: Option<bool>,
    minimap_pointer: Option<turts_mod_api::Button>,
    /// The left press on the minimap gave an armed order (the core took the click as an order):
    /// the moves and the release of that press must not move the camera.
    minimap_order_press: bool,
    window_focused: Option<bool>,
    last_ui_selection: Option<u32>,
    last_core_primary: Option<u32>,
    pending_sequences: Vec<u32>,
    order_intents_this_frame: Vec<u64>,
    last_effects: Vec<ValueEffect>,
    markers: Vec<serde_json::Value>,
    next_order_intent_id: u64,
    /// The facts of the owner tasks, kept from frame to frame (`facts.rs`).
    facts: facts::OwnerFacts,
}

#[derive(Resource, Debug, Clone, Default)]
pub struct CorePreferences {
    pub runtime_bindings: BTreeMap<String, Vec<Binding>>,
    pub interaction: InteractionSettings,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct CoreEffects(pub Vec<Effect>);
impl CoreRuntime {
    /// Feedback starts from the adapter's current base pose, never the prior shaken pose.
    pub(crate) fn base_camera_transform(&self) -> Option<Transform> {
        self.base_camera_transform
    }
    pub fn core(&self) -> Option<&Core> {
        self.core.as_ref()
    }
    /// The placement facts of the last frame: the buildings, the build areas, the held orders and the
    /// observed cells that the placement rule reads (the map of the legal ground reads them too).
    pub(crate) fn placement_facts_now(&self) -> &turts_interaction::placement::Facts {
        &self.facts.placement
    }
    pub fn effects(&self) -> &[ValueEffect] {
        &self.last_effects
    }
    /// A runtime whose last frame gave one effect, for the tests of the readers of `effects`.
    #[cfg(test)]
    pub(crate) fn with_effect(kind: &str, value: serde_json::Value) -> Self {
        Self {
            last_effects: vec![ValueEffect {
                kind: kind.into(),
                value,
            }],
            ..Default::default()
        }
    }
    /// The utility view state that the core last sent: view on, route preview, hover (M6).
    pub fn utility_output(&self) -> &turts_interaction::utility::Output {
        &self.utility_output
    }
    /// Read-only interaction state used to present the cursor for a pending target order.
    pub fn pending_order_id(&self) -> Option<&str> {
        self.core.as_ref()?.pending_order_id()
    }
    /// Read-only camera controller pan context for mod-authored cursor presentation.
    pub fn camera_pan_context(&self) -> Option<&str> {
        self.core.as_ref()?.camera_pan_context()
    }
    /// Whether world-space hover is allowed at the pointer's current physical location.
    pub fn pointer_world_hover_allowed(&self) -> bool {
        world_hover_allowed(self.pointer_over_widget, self.window_focused)
    }
    /// Position used by actual Core pointer events; this may be relative-motion-derived while
    /// the real window cursor position is unavailable under pointer lock.
    pub fn engine_cursor_position(&self) -> Option<Vec2> {
        self.cursor
    }
    pub fn cursor_lock_requested(&self) -> bool {
        self.cursor_lock_requested
    }
    pub fn cursor_lock_active(&self) -> bool {
        self.cursor_lock_active
    }
    pub fn relative_motion_this_frame(&self) -> Vec2 {
        self.relative_motion_this_frame
    }
}

fn world_hover_allowed(pointer_over_widget: Option<bool>, window_focused: Option<bool>) -> bool {
    pointer_over_widget != Some(true) && window_focused != Some(false)
}

#[derive(Clone, Debug)]
pub struct ValueEffect {
    pub kind: String,
    pub value: serde_json::Value,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct FrameRecord {
    pub frame_index: u64,
    pub wall_ms: u128,
    pub tick: u32,
    pub replica_tick: Option<u32>,
    pub applied_seq: Vec<u32>,
    pub selection: Vec<u32>,
    /// Actual Core group membership closed in the same frame as selection and dispatch.
    pub groups: BTreeMap<u8, Vec<u32>>,
    /// Actual Core target-order state after this frame's input dispatch.
    pub pending_order_id: Option<String>,
    pub positions: Vec<(u32, f32, f32)>,
    pub results: Vec<serde_json::Value>,
    /// Actual sequence-assigned orders emitted by this frame's core intents.
    pub emitted_orders: Vec<serde_json::Value>,
    /// Named actions observed at the renderer-independent Core dispatch branch.
    pub named_dispatches: Vec<serde_json::Value>,
    /// Dispatch observations omitted after the per-step evidence cap.
    pub named_dispatches_truncated: usize,
    pub markers: Vec<serde_json::Value>,
    pub rings: Vec<serde_json::Value>,
    pub feedback: crate::feedback::FrameFeedback,
}

pub type FrameFeeds = crate::debug_feed::FramesFeed;

#[derive(Clone)]
struct DenseUnit {
    shape: Option<turts_mod_api::Shape>,
    index: u32,
    footprint_radius: f32,
    capabilities: Vec<Capability>,
    gather_items: HashSet<u32>,
    target_slots: Option<SlotRelation>,
    /// API 0.2.26: the layers that the weapon hits, and whether this unit type flies.
    target_layers: turts_mod_api::TargetLayers,
    air: bool,
    repairer: Option<turts_mod_api::RepairerDef>,
    armour_class: Option<String>,
    terrain_tools: Vec<String>,
    stores_cargo: bool,
}
#[derive(Clone)]
struct DenseNode {
    shape: Option<turts_mod_api::Shape>,
    index: u32,
    radius: f32,
    item: u32,
}
#[derive(Clone, Default)]
struct ContentIndex {
    units: HashMap<String, DenseUnit>,
    nodes: HashMap<String, DenseNode>,
    ranks: HashMap<String, usize>,
    terrain_tools: HashMap<String, turts_mod_api::ResolvedTerrainTool>,
}

struct FrameWorld {
    model_yaws: HashMap<u32, f32>,
    facings: HashMap<u32, turts_net_protocol::Facing>,
    units: Vec<UnitView>,
    nodes: Vec<NodeView>,
    own_slot: SlotId,
    orders: Vec<OrderDef>,
    recipe_hotkeys: BTreeMap<String, String>,
    rules: OrderRulesDef,
    input: InputMapDef,
    priority: Vec<String>,
    runtime_bindings: BTreeMap<String, Vec<Binding>>,
    interaction: InteractionSettings,
    camera_options: CameraOptions,
    map_size: Option<Vec2>,
    terrain_enabled: bool,
    terrain_match: Option<u64>,
    terrain: Option<std::sync::Arc<crate::terrain::store::SurfaceView>>,
    knowledge: Option<std::sync::Arc<turts_mod_api::KnowledgeSnapshot>>,
    unit_heights: HashMap<u32, f32>,
    terrain_orders: HashMap<u32, (String, turts_mod_api::TerrainDesignation)>,
    node_heights: HashMap<u32, f32>,
    pick_budget: std::cell::RefCell<turts_rules::terrain::geometry::Budget>,
    index: ContentIndex,
    producible: HashSet<(u32, String)>,
    /// The recipes of the primary selected unit that its build menu shows as not available.
    blocked_recipes: HashSet<(u32, String)>,
    jobs: HashSet<(u32, u64)>,
    damaged_complete: HashSet<u32>,
    site_units: HashSet<u32>,
    facts: facts::OwnerFacts,
}
impl WorldView for FrameWorld {
    fn terrain_foundation(&self, point: Vec2, radius: f32) -> Result<f32, &'static str> {
        if !self.terrain_enabled {
            return Ok(0.);
        }
        let terrain = self.terrain.as_ref().ok_or("placement_unknown")?;
        crate::terrain::foundation(terrain, &|cell| self.terrain_current(cell), point, radius)
    }

    fn terrain_enabled(&self) -> bool {
        self.terrain_enabled
    }
    fn terrain_active_order(
        &self,
        unit: UnitId,
    ) -> Option<(&str, &turts_mod_api::TerrainDesignation)> {
        self.terrain_orders
            .get(&unit.0)
            .map(|(order, designation)| (order.as_str(), designation))
    }
    fn can_unload(&self, unit: &UnitView, target: &UnitView) -> bool {
        unit.owner_slot == self.own_slot
            && target.owner_slot == self.own_slot
            && unit.id != target.id
            && unit.capabilities.contains(&Capability::CargoUnloader)
            && self
                .index
                .units
                .get(&target.content_id)
                .is_some_and(|definition| definition.stores_cargo)
    }
    fn terrain_identity(&self) -> Option<(u64, ContentId)> {
        Some((
            self.terrain_match?,
            self.terrain.as_ref()?.layout.map.clone(),
        ))
    }
    fn terrain_grid(&self) -> Option<turts_rules::terrain::geometry::Grid> {
        self.terrain.as_ref().map(|view| view.layout.grid)
    }
    fn terrain_elevation(&self, cell: turts_mod_api::TerrainCell) -> Option<i32> {
        self.terrain.as_ref()?.elevation(cell)
    }
    fn terrain_current(&self, cell: turts_mod_api::TerrainCell) -> bool {
        let Some(terrain) = &self.terrain else {
            return false;
        };
        crate::terrain::cell_current(
            terrain,
            self.knowledge.as_deref(),
            cell,
            &mut self.pick_budget.borrow_mut(),
        )
    }
    fn terrain_tool(
        &self,
        unit: &UnitView,
        tool: &str,
    ) -> Option<&turts_mod_api::ResolvedTerrainTool> {
        self.index
            .units
            .get(&unit.content_id)?
            .terrain_tools
            .iter()
            .any(|id| id == tool)
            .then_some(())?;
        self.index.terrain_tools.get(tool)
    }
    fn camera_ground_height(&self, point: Vec2) -> f32 {
        let Some(terrain) = &self.terrain else {
            return 0.;
        };
        let mut budget = turts_rules::terrain::geometry::Budget::new(1);
        terrain
            .layout
            .grid
            .sample(
                terrain.as_ref(),
                turts_rules::terrain::geometry::Point {
                    x: f64::from(point.x),
                    y: f64::from(point.y),
                },
                &mut budget,
            )
            .map_or_else(
                |_| terrain.layout.elevation_height(terrain.layout.grid.floor),
                |sample| sample.height as f32,
            )
    }
    fn unit_ground_height(&self, unit: &UnitView) -> Option<f32> {
        if self.terrain_enabled {
            self.unit_heights.get(&unit.id.0).copied()
        } else {
            Some(0.)
        }
    }
    fn node_ground_height(&self, node: &NodeView) -> Option<f32> {
        if self.terrain_enabled {
            self.node_heights.get(&node.id.0).copied()
        } else {
            Some(0.)
        }
    }
    fn surface_occlusion(&self, origin: Vec3, direction: Vec3) -> Result<Option<f32>, ()> {
        if !self.terrain_enabled {
            return Ok(None);
        }
        let terrain = self.terrain.as_ref().ok_or(())?;
        use turts_rules::terrain::geometry::{Point3, Ray};
        // API 0.2.38: a unit on a ramp is hidden by the slope that is drawn, not by the flat step of its cell.
        crate::terrain::ramp::ray_hit_drawn(
            terrain.as_ref(),
            Ray {
                origin: Point3 {
                    x: f64::from(origin.x),
                    y: f64::from(origin.z),
                    z: f64::from(origin.y),
                },
                direction: Point3 {
                    x: f64::from(direction.x),
                    y: f64::from(direction.z),
                    z: f64::from(direction.y),
                },
            },
            &mut self.pick_budget.borrow_mut(),
        )
        .map(|hit| hit.map(|hit| hit.parameter as f32))
        .map_err(|_| ())
    }
    fn surface_hit(&self, origin: Vec3, direction: Vec3) -> Option<turts_interaction::SurfaceHit> {
        if !self.terrain_enabled {
            if !origin.is_finite() || !direction.is_finite() || direction.y.abs() < 1e-6 {
                return None;
            }
            let parameter = -origin.y / direction.y;
            if !parameter.is_finite() || parameter < 0. {
                return None;
            }
            let point = origin + direction * parameter;
            return Some(turts_interaction::SurfaceHit {
                position: Vec2::new(point.x, point.z),
                height: 0.,
                elevation: None,
                cell: None,
                parameter,
                current: true,
            });
        }
        let terrain = self.terrain.as_ref()?;
        use turts_rules::terrain::geometry::{Point3, Ray};
        let hit = crate::terrain::ramp::ray_hit_drawn(
            terrain.as_ref(),
            Ray {
                origin: Point3 {
                    x: f64::from(origin.x),
                    y: f64::from(origin.z),
                    z: f64::from(origin.y),
                },
                direction: Point3 {
                    x: f64::from(direction.x),
                    y: f64::from(direction.z),
                    z: f64::from(direction.y),
                },
            },
            &mut self.pick_budget.borrow_mut(),
        )
        .ok()??;
        let cell = turts_mod_api::TerrainCell {
            x: hit.cell.x,
            y: hit.cell.y,
        };
        let current = self.terrain_current(cell);
        Some(turts_interaction::SurfaceHit {
            position: Vec2::new(hit.position.x as f32, hit.position.y as f32),
            height: hit.position.z as f32,
            elevation: Some(hit.elevation),
            cell: Some(cell),
            parameter: hit.parameter as f32,
            current,
        })
    }
    fn unit_pick_shape(&self, unit: &UnitView) -> Option<(&turts_mod_api::Shape, f32)> {
        let shape = self.index.units.get(&unit.content_id)?.shape.as_ref()?;
        let yaw = self.facings.get(&unit.id.0).map_or(0.0, |facing| {
            crate::render::facing_rotation(*facing)
                .to_euler(EulerRot::YXZ)
                .0
        });
        Some((
            shape,
            self.model_yaws.get(&unit.id.0).copied().unwrap_or(yaw),
        ))
    }
    fn node_pick_shape(&self, node: &NodeView) -> Option<&turts_mod_api::Shape> {
        self.index.nodes.get(&node.content_id)?.shape.as_ref()
    }

    fn units(&self) -> &[UnitView] {
        &self.units
    }
    fn nodes(&self) -> &[NodeView] {
        &self.nodes
    }
    fn own_slot(&self) -> SlotId {
        self.own_slot
    }
    fn orders(&self) -> &[OrderDef] {
        &self.orders
    }
    fn recipe_hotkeys(&self) -> &BTreeMap<String, String> {
        &self.recipe_hotkeys
    }
    fn order_rules(&self) -> &OrderRulesDef {
        &self.rules
    }
    fn input_map(&self) -> &InputMapDef {
        &self.input
    }
    fn runtime_binding_overrides(&self) -> &BTreeMap<String, Vec<Binding>> {
        &self.runtime_bindings
    }
    fn interaction_settings(&self) -> InteractionSettings {
        self.interaction
    }
    fn camera_options(&self) -> CameraOptions {
        self.camera_options.clone()
    }
    fn map_size(&self) -> Option<Vec2> {
        self.map_size
    }
    fn selection_priority(&self) -> &[String] {
        &self.priority
    }
    fn selection_rank(&self, content_id: &str) -> usize {
        self.index
            .ranks
            .get(content_id)
            .copied()
            .unwrap_or(usize::MAX)
    }
    fn placement_facts(&self) -> &turts_interaction::placement::Facts {
        &self.facts.placement
    }
    fn utility_facts(&self) -> &turts_interaction::utility::Facts {
        &self.facts.utility
    }
    fn hint_facts(&self) -> &turts_interaction::hints::Facts {
        &self.facts.hints
    }
    fn can_gather(&self, unit: &UnitView, node: &NodeView) -> bool {
        self.index
            .units
            .get(&unit.content_id)
            .is_some_and(|unit_facts| {
                self.index
                    .nodes
                    .get(&node.content_id)
                    .is_some_and(|node_facts| unit_facts.gather_items.contains(&node_facts.item))
            })
    }
    fn can_produce(&self, unit: &UnitView, content_id: &str) -> bool {
        self.producible
            .contains(&(unit.id.0, content_id.to_owned()))
    }
    fn recipe_blocked(&self, unit: &UnitView, recipe: &str) -> bool {
        self.blocked_recipes
            .contains(&(unit.id.0, recipe.to_owned()))
    }
    fn has_job(&self, unit: &UnitView, job: turts_net_protocol::JobId) -> bool {
        self.jobs.contains(&(unit.id.0, job.0))
    }
    fn can_repair(&self, unit: &UnitView, target: &UnitView) -> bool {
        if self.site_units.contains(&unit.id.0) || !self.damaged_complete.contains(&target.id.0) {
            return false;
        }
        let Some(actor) = self
            .index
            .units
            .get(&unit.content_id)
            .and_then(|facts| facts.repairer.as_ref())
        else {
            return false;
        };
        crate::relation::holds_own_team(actor.targets.slots, unit.owner_slot.0, target.owner_slot.0)
            && (actor.classes.is_empty()
                || self
                    .index
                    .units
                    .get(&target.content_id)
                    .and_then(|facts| facts.armour_class.as_ref())
                    .is_some_and(|class| actor.classes.contains(class)))
    }
    fn can_weapon_target(&self, unit: &UnitView, target: &UnitView) -> bool {
        let facts = self.index.units.get(&unit.content_id);
        let relation = facts.and_then(|facts| facts.target_slots);
        let layers = facts.map_or_else(Default::default, |facts| facts.target_layers);
        let target_air = self
            .index
            .units
            .get(&target.content_id)
            .is_some_and(|facts| facts.air);
        // One rule for every relation (`turts_rules::relation`); the team of a slot is the slot
        // itself until the match config gives teams.
        relation.is_some_and(|relation| {
            crate::relation::holds_own_team(relation, unit.owner_slot.0, target.owner_slot.0)
        }) && layers.hits(target_air)
    }
}

fn content_index(state: &ReplicaState, acquired: Option<&AcquiredPackages>) -> ContentIndex {
    let Some(content) = state
        .content
        .as_ref()
        .or_else(|| acquired.map(|a| &a.0.content))
    else {
        return ContentIndex::default();
    };
    let items: HashMap<_, _> = content
        .catalog
        .resources
        .keys()
        .enumerate()
        .map(|(index, id)| (id.to_string(), index as u32))
        .collect();
    let units = content
        .catalog
        .units
        .iter()
        .enumerate()
        .map(|(index, (id, unit))| {
            let radius = match unit.footprint {
                Footprint::Circle { radius } => radius,
            };
            let mut capabilities = Vec::new();
            if unit.movement.is_some() {
                capabilities.push(Capability::Movement);
            }
            if unit.weapon.is_some() {
                capabilities.push(Capability::Weapon);
            }
            if unit.gatherer.is_some() {
                capabilities.push(Capability::Gatherer);
            }
            if unit.producer.is_some() {
                capabilities.push(Capability::Producer);
            }
            if unit.research.is_some() {
                capabilities.push(Capability::Research);
            }
            if unit.constructor.is_some() {
                capabilities.push(Capability::Constructor);
            }
            if unit.repairer.is_some() {
                capabilities.push(Capability::Repairer);
            }
            if !unit.terrain_tools.is_empty() {
                capabilities.push(Capability::TerrainWorker);
            }
            if unit.terrain_cargo.is_some() {
                capabilities.push(Capability::CargoUnloader);
            }
            let gather_items = unit
                .gatherer
                .as_ref()
                .map(|g| {
                    g.items
                        .iter()
                        .filter_map(|item| items.get(&item.to_string()).copied())
                        .collect()
                })
                .unwrap_or_default();
            (
                id.to_string(),
                DenseUnit {
                    shape: content
                        .model_pick_shapes
                        .get(&id.to_string())
                        .or_else(|| content.shapes.get(&id.to_string()))
                        .cloned(),
                    index: index as u32,
                    footprint_radius: radius,
                    capabilities,
                    gather_items,
                    target_slots: unit.weapon.as_ref().map(|w| w.targets.slots),
                    target_layers: unit
                        .weapon
                        .as_ref()
                        .map_or_else(Default::default, |w| w.targets.layers),
                    air: unit.movement.as_ref().is_some_and(|m| m.is_air()),
                    repairer: unit.repairer.clone(),
                    armour_class: unit.armour.as_ref().map(|armour| armour.class.clone()),
                    terrain_tools: unit.terrain_tools.iter().map(ToString::to_string).collect(),
                    stores_cargo: unit.inventory.is_some()
                        && unit.drop_off.as_ref().is_some_and(|dropoff| {
                            dropoff.rules.iter().any(|rule| {
                                matches!(rule.effect, turts_mod_api::ResolvedDropOffEffect::Store)
                            })
                        }),
                },
            )
        })
        .collect();
    let nodes = content
        .catalog
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, (id, node))| {
            items.get(&node.item.to_string()).map(|item| {
                (
                    id.to_string(),
                    DenseNode {
                        shape: content
                            .model_pick_shapes
                            .get(&id.to_string())
                            .or_else(|| content.shapes.get(&id.to_string()))
                            .cloned(),
                        index: index as u32,
                        radius: node.radius,
                        item: *item,
                    },
                )
            })
        })
        .collect();
    let ranks = content
        .selection_priority
        .iter()
        .enumerate()
        .map(|(rank, id)| (id.clone(), rank))
        .collect();
    ContentIndex {
        units,
        nodes,
        ranks,
        terrain_tools: content
            .catalog
            .terrain_tools
            .iter()
            .map(|(id, tool)| (id.to_string(), tool.clone()))
            .collect(),
    }
}

/// The recipes of the primary selected unit that its build menu shows as not available
/// (`WorldView::recipe_blocked`). The rows of the build menu give the answer
/// (`sources::recipe_tiles`), so the key of a recipe and its tile agree.
fn blocked_recipes(
    core: Option<&Core>,
    state: &ReplicaState,
    acquired: Option<&AcquiredPackages>,
) -> HashSet<(u32, String)> {
    let found = || {
        let unit = core?.selected_units().first()?.0;
        let (welcome, replica) = (state.welcome?, state.replica.as_ref()?);
        let content = state
            .content
            .as_ref()
            .or_else(|| acquired.map(|a| &a.0.content))?;
        let interface = acquired.and_then(|a| a.0.presentation.interface.as_ref());
        Some(
            crate::widgets::sources::recipe_tiles(replica, content, interface, welcome.slot, unit)
                .into_iter()
                .filter(|tile| !tile.enabled)
                .map(|tile| (unit, tile.content))
                .collect(),
        )
    };
    found().unwrap_or_default()
}

fn frame_world(
    state: &ReplicaState,
    acquired: Option<&AcquiredPackages>,
    presented: &Presented,
    index: ContentIndex,
    preferences: &CorePreferences,
    camera_options: CameraOptions,
    mut facts: facts::OwnerFacts,
) -> Option<FrameWorld> {
    let (welcome, replica, content) = (
        state.welcome?,
        state.replica.as_ref()?,
        state
            .content
            .as_ref()
            .or_else(|| acquired.map(|a| &a.0.content))?,
    );
    let positions: HashMap<_, _> = presented
        .units
        .iter()
        .map(|unit| (unit.unit_id, unit.pos))
        .collect();
    let mut units = Vec::with_capacity(replica.units.len());
    for (&id, unit) in &replica.units {
        let Some(pos) = positions
            .get(&id)
            .or_else(|| unit.samples.back().map(|(_, p)| p))
        else {
            continue;
        };
        let facts = index.units.get(&unit.content_id);
        units.push(UnitView {
            id: UnitId(id),
            content_id: unit.content_id.clone(),
            owner_slot: SlotId(unit.owner_slot),
            position: Vec2::new(pos.x, pos.y),
            footprint_radius: facts.map_or(0.5, |f| f.footprint_radius),
            capabilities: facts.map_or_else(Vec::new, |f| f.capabilities.clone()),
            content_index: facts.map_or(u32::MAX, |f| f.index),
        });
    }
    units.sort_by_key(|unit| unit.id.0);
    let mut nodes = Vec::with_capacity(replica.nodes.len());
    for (&id, node) in &replica.nodes {
        let facts = index.nodes.get(&node.content_id);
        nodes.push(NodeView {
            id,
            content_id: node.content_id.clone(),
            position: Vec2::new(node.pos.x, node.pos.y),
            radius: facts.map_or(0.0, |f| f.radius),
            content_index: facts.map_or(u32::MAX, |f| f.index),
        });
    }
    nodes.sort_by_key(|node| node.id.0);
    let mut producible = HashSet::new();
    for (&producer, unit) in &replica.units {
        let Ok(content_id) = ContentId::parse(&unit.content_id) else {
            continue;
        };
        let Some(definition) = content.catalog.units.get(&content_id) else {
            continue;
        };
        if let Some(producer_def) = &definition.producer {
            producible.extend(
                producer_def
                    .recipes
                    .iter()
                    .map(|id| (producer, id.to_string())),
            );
        }
        if let Some(research_def) = &definition.research {
            producible.extend(
                research_def
                    .technologies
                    .iter()
                    .map(|id| (producer, id.to_string())),
            );
        }
    }
    let jobs = replica
        .economy
        .queues
        .iter()
        .flat_map(|queue| {
            queue
                .jobs
                .iter()
                .map(move |job| (queue.producer.0, job.id.0))
        })
        .collect();
    let damaged_complete = replica
        .healths
        .iter()
        .filter_map(|health| {
            if health.current == 0 || replica.is_site(health.unit.0) {
                return None;
            }
            // Protocol 16: the maximum that the server sent (own research included).
            (health.current < health.max && replica.units.contains_key(&health.unit.0))
                .then_some(health.unit.0)
        })
        .collect();
    // The height that a unit is drawn at (its record of contact; API 0.2.38: on a ramp the slope under its drawn
    // position), so the click picks the body that the player sees.
    let unit_heights: HashMap<u32, f32> = replica
        .terrain
        .as_ref()
        .map(|terrain| {
            units
                .iter()
                .filter_map(|unit| {
                    crate::terrain::render::live_height_at(
                        Some(terrain),
                        unit.id.0,
                        unit.position.x,
                        unit.position.y,
                    )
                    .map(|height| (unit.id.0, height))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(FrameWorld {
        model_yaws: HashMap::new(),
        facings: replica
            .units
            .iter()
            .filter_map(|(id, unit)| unit.facing.map(|facing| (*id, facing)))
            .collect(),
        units,
        nodes,
        own_slot: SlotId(welcome.slot),
        orders: content
            .catalog
            .orders
            .iter()
            .map(|(id, definition)| {
                let mut definition = definition.clone();
                definition.id = id.to_string();
                definition
            })
            .collect(),
        recipe_hotkeys: content.recipe_hotkeys.clone(),
        rules: content.order_rules.clone(),
        input: content.input_map.clone(),
        priority: content.selection_priority.clone(),
        runtime_bindings: preferences.runtime_bindings.clone(),
        interaction: preferences.interaction,
        camera_options,
        map_size: acquired.map(|a| Vec2::new(a.0.map_size.0, a.0.map_size.1)),
        terrain_enabled: content.terrain.is_some(),
        terrain_match: replica
            .terrain
            .as_ref()
            .map(|terrain| terrain.basis.match_id),
        terrain: replica
            .terrain
            .as_ref()
            .map(|terrain| terrain.geometry.clone()),
        knowledge: replica.knowledge.clone(),
        terrain_orders: replica
            .unit_orders
            .iter()
            .filter_map(|(id, row)| {
                let current = row.current.as_ref()?;
                let turts_net_protocol::OrderTarget::TerrainWork(designation) = &current.target
                else {
                    return None;
                };
                replica
                    .units
                    .get(id)
                    .filter(|unit| unit.owner_slot == welcome.slot)?;
                Some((*id, (current.order.clone(), designation.clone())))
            })
            .collect(),
        unit_heights,
        node_heights: replica
            .nodes
            .values()
            .filter_map(|node| {
                let radius = index
                    .nodes
                    .get(&node.content_id)
                    .map_or(0., |definition| definition.radius);
                crate::terrain::render::infrastructure_height(
                    content.terrain.as_deref(),
                    node.pos,
                    radius,
                )
                .map(|height| (node.id.0, height))
            })
            .collect(),
        pick_budget: std::cell::RefCell::new(turts_rules::terrain::geometry::Budget::new(
            8_388_608,
        )),
        index,
        producible,
        blocked_recipes: HashSet::new(),
        jobs,
        damaged_complete,
        site_units: replica.sites().collect(),
        facts: {
            facts.build(replica, content);
            facts
        },
    })
}

fn mods_from_pressed(keys: &HashSet<String>) -> Vec<turts_mod_api::Mod> {
    let mut mods = Vec::new();
    if keys.iter().any(|key| key.starts_with("Shift")) {
        mods.push(turts_mod_api::Mod::Shift);
    }
    if keys.iter().any(|key| key.starts_with("Control")) {
        mods.push(turts_mod_api::Mod::Ctrl);
    }
    if keys.iter().any(|key| key.starts_with("Alt")) {
        mods.push(turts_mod_api::Mod::Alt);
    }
    mods
}
fn pointer_button(button: bevy::input::mouse::MouseButton) -> Option<turts_mod_api::Button> {
    use bevy::input::mouse::MouseButton as M;
    Some(match button {
        M::Left => turts_mod_api::Button::Left,
        M::Right => turts_mod_api::Button::Right,
        M::Middle => turts_mod_api::Button::Middle,
        M::Back => turts_mod_api::Button::Back,
        M::Forward => turts_mod_api::Button::Forward,
        _ => return None,
    })
}

/// The press that the drag rectangle starts from, after one pointer button event. A left press
/// on the world starts a box selection, or the work area of an armed terrain tool. A press that the
/// core reads as another gesture (a target of a pending order, a placement) starts none. Every
/// other button event ends it.
fn drag_press(
    runtime: &CoreRuntime,
    button: turts_mod_api::Button,
    state: ButtonState,
    px: Vec2,
    over_widget: bool,
) -> Option<crate::drag_box::DragPress> {
    use crate::drag_box::{DragKind, DragPress};
    if button != turts_mod_api::Button::Left || state != ButtonState::Pressed || over_widget {
        return None;
    }
    let kind = match runtime.terrain_preview.as_ref() {
        Some(_) => DragKind::TerrainWork,
        None if runtime.pending_order_id().is_some() || runtime.placement_ghost.is_some() => {
            return None;
        }
        None => DragKind::Selection,
    };
    Some(DragPress { at: px, kind })
}

fn over_widget(
    cursor: Vec2,
    panels: &CapturePanelQuery<'_, '_>,
    cameras: &Query<(Entity, &Camera), With<Camera3d>>,
) -> bool {
    capture_stack_at(cursor, panels, cameras, None).is_some()
}

fn capture_stack_at(
    cursor: Vec2,
    panels: &CapturePanelQuery<'_, '_>,
    cameras: &Query<(Entity, &Camera), With<Camera3d>>,
    target_camera: Option<Entity>,
) -> Option<(Entity, u32)> {
    panels
        .iter()
        .filter_map(|(entity, node, transform, visible, target, clip, stack)| {
            if !visible.get() || node.size().min_element() <= 0.0 {
                return None;
            }
            let camera_id = target.get()?;
            if target_camera.is_some_and(|expected| expected != camera_id) {
                return None;
            }
            let (_, camera) = cameras.iter().find(|(entity, _)| *entity == camera_id)?;
            if !camera.is_active {
                return None;
            }
            let point = cursor_in_ui_viewport(cursor, camera)?;
            if !node.contains_point(*transform, point) {
                return None;
            }
            let inside_clip = match clip {
                Some(CalculatedClip::FullyClipped) => false,
                Some(CalculatedClip::Rects(clips)) => clips.iter().all(|clip| {
                    clip.rect
                        .contains(clip.world_to_clip_local.transform_point2(point))
                }),
                None => true,
            };
            inside_clip.then_some((entity, stack.0))
        })
        .max_by_key(|(_, stack)| *stack)
}

fn minimap_local_point(
    node: &ComputedNode,
    transform: UiGlobalTransform,
    visible: bool,
    clip: Option<&CalculatedClip>,
    point: Vec2,
) -> Option<[f32; 2]> {
    if !visible || node.size().min_element() <= 0.0 || !node.contains_point(transform, point) {
        return None;
    }
    if let Some(clip) = clip {
        match clip {
            CalculatedClip::FullyClipped => return None,
            CalculatedClip::Rects(rects)
                if !rects.iter().all(|rect| {
                    rect.rect
                        .contains(rect.world_to_clip_local.transform_point2(point))
                }) =>
            {
                return None;
            }
            CalculatedClip::Rects(_) => {}
        }
    }
    let local = transform.try_inverse()?.transform_point2(point);
    let half = node.size() * 0.5;
    let normalized = Vec2::new(
        (local.x + half.x) / node.size().x,
        (local.y + half.y) / node.size().y,
    );
    (normalized.is_finite()
        && normalized.x >= 0.0
        && normalized.y >= 0.0
        && normalized.x <= 1.0
        && normalized.y <= 1.0)
        .then_some([normalized.x, normalized.y])
}

fn minimap_at(
    cursor: Vec2,
    minimaps: &MinimapInputQuery<'_, '_>,
    panels: &CapturePanelQuery<'_, '_>,
    cameras: &Query<(Entity, &Camera), With<Camera3d>>,
) -> Option<[f32; 2]> {
    minimaps
        .iter()
        .find_map(|(entity, node, transform, visible, target, clip)| {
            if !visible.get() {
                return None;
            }
            let camera_id = target.get()?;
            let (_, camera) = cameras.iter().find(|(entity, _)| *entity == camera_id)?;
            if !camera.is_active {
                return None;
            }
            let (topmost, _) = capture_stack_at(cursor, panels, cameras, Some(camera_id))?;
            if entity != topmost {
                return None;
            }
            let point = cursor_in_ui_viewport(cursor, camera)?;
            minimap_local_point(node, *transform, visible.get(), clip, point)
        })
}

#[derive(SystemParam)]
struct AdapterInputs<'w, 's> {
    model_state: Option<Res<'w, crate::models::ModelState>>,
    windows: Query<
        'w,
        's,
        (
            Entity,
            &'static Window,
            Option<&'static bevy::window::CursorOptions>,
        ),
        With<PrimaryWindow>,
    >,
    window_events: MessageReader<'w, 's, WindowEvent>,
    mouse_motion: MessageReader<'w, 's, MouseMotion>,
    cursor_feed: Res<'w, CursorFeed>,
    panels: CapturePanelQuery<'w, 's>,
    settings_menus: Query<'w, 's, (), With<crate::client_shell::SettingsMenuOverlay>>,
    minimaps: MinimapInputQuery<'w, 's>,
    cameras: Query<'w, 's, (Entity, &'static Camera), With<Camera3d>>,
    camera_query: Query<'w, 's, (&'static mut Transform, &'static mut Projection), With<Camera3d>>,
}

#[derive(SystemParam)]
struct AdapterOutputs<'w> {
    pending: ResMut<'w, PendingCommands>,
    ui_selection: ResMut<'w, Selection>,
    selection_requests: ResMut<'w, crate::ui_shared::SelectionRequests>,
    input_events: ResMut<'w, CoreInputQueue>,
    core_effects: ResMut<'w, CoreEffects>,
    order_marker_feed: ResMut<'w, crate::commands::OrderMarkerFeed>,
    status: Res<'w, crate::commands::CommandSendStatus>,
    selection_feed: ResMut<'w, SelectionFeed>,
    groups_feed: ResMut<'w, GroupsFeed>,
    focus_feed: ResMut<'w, FocusFeed>,
    player_feed: ResMut<'w, PlayerIdFeed>,
    player_id: Option<Res<'w, crate::PlayerId>>,
    binding_editor: Option<Res<'w, BindingEditorState>>,
}

#[allow(clippy::too_many_arguments)]
fn drive_core_adapter(
    mut runtime: ResMut<CoreRuntime>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    presented: Res<Presented>,
    preferences: Res<CorePreferences>,
    mut camera_configuration: ResMut<crate::camera::CameraConfiguration>,
    mut input: AdapterInputs,
    mut output: AdapterOutputs,
) {
    // A no-world, focus, or session early return must not let last frame's intent
    // masquerade as a click produced by this frame when visuals observe a reset.
    output.order_marker_feed.begin_interaction_frame();
    runtime.order_intents_this_frame.clear();
    if runtime.content_index.is_none() && (state.content.is_some() || acquired.is_some()) {
        runtime.content_index = Some(content_index(&state, acquired.as_deref()));
    }
    if runtime.content_index.is_none() {
        return;
    }
    if camera_configuration.options.authored.is_none()
        && let Some(content) = state
            .content
            .as_ref()
            .or_else(|| acquired.as_ref().map(|value| &value.0.content))
    {
        camera_configuration.options.authored = content.camera.clone();
    }
    let Some(mut world) = frame_world(
        &state,
        acquired.as_deref(),
        &presented,
        runtime.content_index.clone().unwrap_or_default(),
        &preferences,
        camera_configuration.options.clone(),
        std::mem::take(&mut runtime.facts),
    ) else {
        return;
    };
    if let Some(models) = input.model_state.as_deref() {
        world.model_yaws = models.yaws();
    }
    if !world.recipe_hotkeys().is_empty() {
        world.blocked_recipes = blocked_recipes(runtime.core(), &state, acquired.as_deref());
    }
    if runtime.core.is_none() {
        if !state
            .replica
            .as_ref()
            .is_some_and(|replica| replica.snapshot_tick.is_some())
        {
            return;
        }
        let Some(map_size) = world.map_size() else {
            return;
        };
        let initial_camera = camera_configuration.initial_pose.unwrap_or(CameraState {
            look_at: map_size * 0.5,
            height: 40.0,
            pitch: (30.0f32 / 40.0).atan(),
            yaw: 0.0,
            vertical_fov: std::f32::consts::FRAC_PI_4,
        });
        runtime.core = Some(Core::new(initial_camera));
    }
    let mut events = Vec::new();
    let (lock_requested, primary_window_size) = input
        .windows
        .iter()
        .next()
        .map(|(_, window, cursor)| {
            (
                cursor
                    .is_some_and(|cursor| cursor.grab_mode == bevy::window::CursorGrabMode::Locked),
                Vec2::new(window.width(), window.height()),
            )
        })
        .unwrap_or((false, Vec2::ZERO));
    let relative_motion = input
        .mouse_motion
        .read()
        .fold(Vec2::ZERO, |sum, motion| sum + motion.delta);
    runtime.cursor_lock_requested = lock_requested;
    let lock_active = input.cursor_feed.lock_active == Some(true);
    runtime.cursor_lock_active = lock_active;
    runtime.relative_motion_this_frame = if lock_active {
        relative_motion
    } else {
        Vec2::ZERO
    };
    let binding_capture_active = output
        .binding_editor
        .as_deref()
        .is_some_and(|editor| editor.capturing.is_some());
    if binding_capture_active || !input.settings_menus.is_empty() {
        events.push(InputEvent::UiCapture {
            allow_shell: !binding_capture_active,
        });
    }
    let starting_cursor = if input.cursor_feed.lock_active == Some(false) {
        input
            .windows
            .iter()
            .next()
            .and_then(|(_, window, _)| window.cursor_position())
    } else {
        runtime.cursor
    };
    let mut current_cursor = (runtime.window_focused != Some(false))
        .then_some(starting_cursor)
        .flatten();
    for event in input.window_events.read() {
        let primary = input.windows.iter().next().map(|(entity, _, _)| entity);
        match event {
            WindowEvent::CursorMoved(value) if Some(value.window) == primary => {
                if runtime.window_focused != Some(false) && !lock_active {
                    current_cursor = Some(value.position);
                    let over = over_widget(value.position, &input.panels, &input.cameras);
                    runtime.pointer_over_widget = Some(over);
                    events.push(InputEvent::PointerMove {
                        px: value.position,
                        over_widget: over,
                    });
                    if runtime.minimap_pointer == Some(turts_mod_api::Button::Left)
                        && !runtime.minimap_order_press
                        && let Some(local) = minimap_at(
                            value.position,
                            &input.minimaps,
                            &input.panels,
                            &input.cameras,
                        )
                    {
                        events.push(InputEvent::Minimap {
                            button: turts_mod_api::Button::Left,
                            local,
                        });
                    }
                }
            }
            WindowEvent::CursorLeft(value) if Some(value.window) == primary => {
                current_cursor = None;
                runtime.drag_press = None;
                runtime.pointer_over_widget = None;
                runtime.minimap_pointer = None;
                events.push(InputEvent::PointerLeft);
            }
            WindowEvent::KeyboardInput(value) if Some(value.window) == primary && !value.repeat => {
                let code = format!("{:?}", value.key_code);
                match value.state {
                    ButtonState::Pressed => {
                        runtime.pressed_keys.insert(code.clone());
                        events.push(InputEvent::KeyDown {
                            code,
                            mods: mods_from_pressed(&runtime.pressed_keys),
                        });
                    }
                    ButtonState::Released => {
                        events.push(InputEvent::KeyUp { code: code.clone() });
                        runtime.pressed_keys.remove(&code);
                    }
                }
            }
            WindowEvent::MouseButtonInput(value) if Some(value.window) == primary => {
                if value.state == ButtonState::Released
                    && current_cursor.is_none()
                    && pointer_button(value.button) == runtime.minimap_pointer
                {
                    runtime.minimap_pointer = None;
                }
                if let (Some(button), Some(px)) = (pointer_button(value.button), current_cursor) {
                    let over = over_widget(px, &input.panels, &input.cameras);
                    let minimap = minimap_at(px, &input.minimaps, &input.panels, &input.cameras);
                    if value.state == ButtonState::Pressed {
                        if let Some(local) = minimap {
                            runtime.minimap_pointer = Some(button);
                            if button == turts_mod_api::Button::Left {
                                runtime.minimap_order_press = runtime
                                    .core
                                    .as_ref()
                                    .is_some_and(|core| core.pending_order_id().is_some());
                                events.push(InputEvent::Minimap { button, local });
                            }
                            continue;
                        }
                    } else if runtime.minimap_pointer == Some(button) {
                        runtime.minimap_pointer = None;
                        let order_press = std::mem::take(&mut runtime.minimap_order_press);
                        if !order_press && let Some(local) = minimap {
                            events.push(InputEvent::Minimap { button, local });
                        }
                        continue;
                    }
                    runtime.drag_press = drag_press(&runtime, button, value.state, px, over);
                    match value.state {
                        ButtonState::Pressed => events.push(InputEvent::PointerDown {
                            button,
                            px,
                            over_widget: over,
                        }),
                        ButtonState::Released => events.push(InputEvent::PointerUp {
                            button,
                            px,
                            over_widget: over,
                        }),
                    }
                }
            }
            WindowEvent::MouseWheel(value) if Some(value.window) == primary => {
                let over_ui = current_cursor
                    .is_some_and(|cursor| over_widget(cursor, &input.panels, &input.cameras));
                if !over_ui
                    && !runtime
                        .pressed_keys
                        .iter()
                        .any(|key| key.starts_with("Control"))
                {
                    // Browser wheels and touchpads report pixels, not wheel notches.
                    // Keep fractional motion so small gestures give small zoom changes.
                    let delta = match value.unit {
                        bevy::input::mouse::MouseScrollUnit::Line => value.y,
                        bevy::input::mouse::MouseScrollUnit::Pixel => value.y / 100.0,
                    };
                    events.push(InputEvent::Wheel { delta });
                }
            }
            WindowEvent::WindowFocused(value) if Some(value.window) == primary => {
                output.focus_feed.0 = value.focused;
                runtime.window_focused = Some(value.focused);
                if !value.focused {
                    runtime.pressed_keys.clear();
                    runtime.minimap_pointer = None;
                    current_cursor = None;
                    runtime.pointer_over_widget = None;
                    events.push(InputEvent::FocusLost);
                }
            }
            WindowEvent::KeyboardFocusLost(_) => {
                output.focus_feed.0 = false;
                runtime.pressed_keys.clear();
                runtime.minimap_pointer = None;
                current_cursor = None;
                runtime.pointer_over_widget = None;
                events.push(InputEvent::FocusLost);
            }
            _ => {}
        }
    }
    if lock_active
        && runtime.window_focused != Some(false)
        && relative_motion.is_finite()
        && relative_motion != Vec2::ZERO
    {
        let start = current_cursor.or_else(|| {
            input
                .windows
                .iter()
                .next()
                .and_then(|(_, window, _)| window.cursor_position())
        });
        if let Some(position) = start
            && primary_window_size.is_finite()
            && primary_window_size.x > 0.0
            && primary_window_size.y > 0.0
        {
            current_cursor = Some(
                (position + relative_motion)
                    .clamp(Vec2::ZERO, primary_window_size - Vec2::splat(1.0)),
            );
            let position = current_cursor.expect("the virtual cursor was just assigned");
            let over = over_widget(position, &input.panels, &input.cameras);
            runtime.pointer_over_widget = Some(over);
            events.push(InputEvent::PointerMove {
                px: position,
                over_widget: over,
            });
        }
    }
    events.append(&mut output.input_events.0);
    if runtime.window_focused != Some(false)
        && let Some(px) = current_cursor
        && !events
            .iter()
            .any(|event| matches!(event, InputEvent::PointerMove { .. }))
    {
        // Re-evaluate capture while the physical pointer is stationary. UI visibility and
        // clipping can change under it without a new OS CursorMoved event.
        let over = over_widget(px, &input.panels, &input.cameras);
        if runtime.pointer_over_widget != Some(over) {
            runtime.pointer_over_widget = Some(over);
            events.push(InputEvent::PointerMove {
                px,
                over_widget: over,
            });
        }
    }
    runtime.cursor = current_cursor;
    for unit in std::mem::take(&mut output.selection_requests.0) {
        events.push(InputEvent::UiAction {
            name: format!("ui_select:{unit}"),
        });
    }
    #[cfg(target_family = "wasm")]
    runtime.pending_sequences.extend(drain_harness_sequences());
    if output.ui_selection.0 != runtime.last_ui_selection
        && output.ui_selection.0 != runtime.last_core_primary
        && let Some(id) = output.ui_selection.0
    {
        events.push(InputEvent::UiAction {
            name: format!("ui_select:{id}"),
        });
    }
    let view = input
        .windows
        .iter()
        .next()
        .map(|(_, window, _)| Viewport {
            size: Vec2::new(window.width(), window.height()),
            scale_factor: window.scale_factor(),
        })
        .unwrap_or(Viewport {
            size: Vec2::new(1280.0, 720.0),
            scale_factor: 1.0,
        });
    let started = runtime.started.get_or_insert_with(Instant::now);
    let now_ms = started.elapsed().as_millis() as u64;
    let (effects, primary, camera_state) = {
        let core = runtime.core.as_mut().expect("initialized above");
        let effects = core.step(&events, &world, &view, now_ms);
        let primary = core.selected_units().first().map(|id| id.0);
        (effects, primary, core.camera_state())
    };
    output.core_effects.0 = effects.clone();
    runtime.last_effects.clear();
    runtime.markers.clear();
    for effect in effects {
        match effect {
            Effect::Send(order) if !output.status.reconnect_required => {
                apply_send(order, &mut runtime, &state, &mut output);
            }
            Effect::SelectionChanged => {}
            Effect::Marker { point, kind } => {
                apply_marker(point, kind, &mut runtime);
            }
            Effect::Notice {
                text_key,
                units,
                order,
                blocker,
            } => {
                apply_notice(text_key, units, order, blocker, &mut runtime);
            }
            Effect::RecipeRefused { unit, recipe } => {
                apply_recipe_refused(unit, recipe, &mut runtime);
            }
            Effect::Sound { id, category } => {
                apply_sound(id, category, &mut runtime);
            }
            Effect::Cursor { context } => {
                apply_cursor(context, &mut runtime);
            }
            Effect::ShellAction { action } => {
                apply_shell_action(action, &mut runtime);
            }
            Effect::TerrainWork(output) => runtime.terrain_preview = output.preview,
            Effect::Utility(output) => runtime.utility_output = output,
            Effect::Placement(output) => effects::placement::apply(output, &mut runtime),
            Effect::Hint(output) => effects::hint::apply(output, &mut runtime),
            Effect::GroupsChanged | Effect::CameraChanged => {}
            Effect::Send(_) => {}
        }
    }
    output.ui_selection.0 = primary;
    runtime.last_core_primary = primary;
    runtime.last_ui_selection = output.ui_selection.0;
    output.selection_feed.0 = runtime
        .core
        .as_ref()
        .map(|core| core.selected_units().iter().map(|id| id.0).collect())
        .unwrap_or_default();
    if let Some(core) = runtime.core.as_ref() {
        output.groups_feed.0 = (1..=9)
            .map(|group| {
                (
                    group,
                    core.group_members(group).iter().map(|id| id.0).collect(),
                )
            })
            .collect();
    }
    output.player_feed.0 = output.player_id.as_deref().map(|player| player.0);
    let (transform, projection) = camera_components_at_height(
        camera_state,
        world.camera_ground_height(camera_state.look_at),
    );
    runtime.base_camera_transform = Some(transform);
    for (mut current_transform, mut current_projection) in &mut input.camera_query {
        *current_transform = transform;
        *current_projection = projection.clone();
    }
    // The owner facts go back to the runtime, so the next frame's `build` sees what this one left.
    // (An early return above drops them: the next frame then starts from the default.)
    runtime.facts = world.facts;
}

fn apply_frame_clear(mut feeds: ResMut<FrameFeeds>, mut runtime: ResMut<CoreRuntime>) {
    if CLEAR_FRAMES_REQUESTED.swap(false, Ordering::AcqRel) {
        feeds.recent.clear();
        feeds.retained_input.clear();
        runtime.pending_sequences.clear();
    }
}

pub fn result_values(results: &[CommandResult]) -> Vec<serde_json::Value> {
    let mut output = Vec::new();
    for result in results {
        if let CommandResult::Order {
            seq,
            tick,
            accepted,
            refused,
            envelope,
            ..
        } = result
        {
            output.extend(accepted.iter().map(
                |unit| serde_json::json!({"seq":seq,"tick":tick,"unit":unit.0,"status":"accepted"}),
            ));
            output.extend(refused.iter().map(|refusal|serde_json::json!({"seq":seq,"tick":tick,"unit":refusal.unit.0,"status":"refused","reason":refusal.reason.as_str()})));
            if accepted.is_empty()
                && refused.is_empty()
                && let Some(reason) = envelope
            {
                output.push(serde_json::json!({"seq":seq,"tick":tick,"status":"rejected","reason":reason.as_str()}));
            }
        }
    }
    output
}

// A Bevy system reads the frame, replica, presentation, result, and widget feeds at Last.
#[allow(clippy::too_many_arguments)]
fn close_core_frame(
    mut feeds: ResMut<FrameFeeds>,
    mut runtime: ResMut<CoreRuntime>,
    presented: Res<Presented>,
    results: Res<CommandResults>,
    state: Res<ReplicaState>,
    mut results_feed: ResMut<ResultsFeed>,
    order_marker_feed: Res<crate::commands::OrderMarkerFeed>,
    markers: Res<MarkersShown>,
    rings: Res<RingsShown>,
    feedback: Res<crate::feedback::FrameFeedback>,
) {
    if state.welcome.is_none() {
        return;
    }
    feeds.frame_index = feeds.frame_index.wrapping_add(1);
    let selection = runtime
        .core
        .as_ref()
        .map(|core| core.selected_units().iter().map(|unit| unit.0).collect())
        .unwrap_or_default();
    let groups = runtime
        .core
        .as_ref()
        .map(|core| {
            (1..=9)
                .map(|group| {
                    (
                        group,
                        core.group_members(group)
                            .iter()
                            .map(|unit| unit.0)
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let (named_dispatches, named_dispatches_truncated) = runtime
        .core
        .as_ref()
        .map(|core| {
            (
                core.dispatch_records()
                    .iter()
                    .map(|dispatch| {
                        serde_json::json!({
                            "input_index": dispatch.input_index,
                            "origin": dispatch.origin,
                            "code": dispatch.code,
                            "matched_action": dispatch.matched_action,
                            "matched_order": dispatch.matched_order,
                        })
                    })
                    .collect(),
                core.dispatch_records_truncated(),
            )
        })
        .unwrap_or_default();
    let pending_order_id = runtime
        .core
        .as_ref()
        .and_then(|core| core.pending_order_id().map(str::to_owned));
    let new_results = results.0.get(feeds.last_result_count..).unwrap_or_default();
    let result_records = result_values(new_results);
    results_feed.0.extend(result_records.iter().cloned());
    feeds.last_result_count = results.0.len();
    let current_intents = std::mem::take(&mut runtime.order_intents_this_frame);
    let emitted_orders = emitted_order_values(&order_marker_feed, &current_intents);
    let record = FrameRecord {
        frame_index: feeds.frame_index,
        wall_ms: presented.frame_ns / 1_000_000,
        tick: presented.latest_tick,
        replica_tick: state
            .replica
            .as_ref()
            .and_then(|replica| replica.last_applied_tick),
        applied_seq: std::mem::take(&mut runtime.pending_sequences),
        selection,
        groups,
        pending_order_id,
        positions: presented
            .units
            .iter()
            .map(|unit| (unit.unit_id, unit.pos.x, unit.pos.y))
            .collect(),
        results: result_records,
        emitted_orders,
        named_dispatches,
        named_dispatches_truncated,
        markers: markers.0.clone(),
        rings: rings.0.clone(),
        feedback: feedback.clone(),
    };
    feeds.recent.push_back(record.clone());
    while feeds.recent.len() > 64 {
        feeds.recent.pop_front();
    }
    // Historical name: this bounded causal history retains physical-input
    // frames and later result-bearing frames needed to connect outcomes back
    // to their emitted command sequence.
    if !record.applied_seq.is_empty()
        || !record.results.is_empty()
        || !record.feedback.alerts.is_empty()
        || !record.named_dispatches.is_empty()
    {
        feeds.retained_input.push_back(record);
        while feeds.retained_input.len() > 4096 {
            feeds.retained_input.pop_front();
        }
    }
}

fn emitted_order_values(
    feed: &crate::commands::OrderMarkerFeed,
    current_intents: &[u64],
) -> Vec<serde_json::Value> {
    let current_intents: HashSet<_> = current_intents.iter().copied().collect();
    feed.sent
        .iter()
        .filter(|fragment| current_intents.contains(&fragment.intent_id))
        .map(|fragment| {
            serde_json::json!({
                "intent_id": fragment.intent_id,
                "seq": fragment.seq,
                "order": &fragment.order.order,
                "units": fragment.order.units.iter().map(|unit| unit.0).collect::<Vec<_>>(),
                "target": &fragment.order.target,
            })
        })
        .collect()
}

#[cfg(target_family = "wasm")]
fn drain_harness_sequences() -> Vec<u32> {
    use js_sys::wasm_bindgen::JsValue;
    let global = js_sys::global();
    let Ok(value) = js_sys::Reflect::get(&global, &JsValue::from_str("__turts_seq_queue")) else {
        return Vec::new();
    };
    let array = js_sys::Array::from(&value);
    let values = array
        .iter()
        .filter_map(|value| {
            js_sys::Reflect::get(&value, &JsValue::from_str("seq"))
                .ok()?
                .as_f64()
        })
        .filter(|value| value.is_finite() && *value >= 0.0 && *value <= u32::MAX as f64)
        .map(|value| value as u32)
        .collect();
    let _ = js_sys::Reflect::set(
        &global,
        &JsValue::from_str("__turts_seq_queue"),
        &js_sys::Array::new(),
    );
    values
}

pub struct CoreAdapterPlugin;
#[derive(Resource, Default)]
struct FocusFeedWindow(Option<Entity>);

impl Plugin for CoreAdapterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CoreRuntime>()
            .init_resource::<CorePreferences>()
            .init_resource::<CoreEffects>()
            .init_resource::<crate::commands::OrderMarkerFeed>()
            .init_resource::<crate::camera::CameraConfiguration>()
            .init_resource::<crate::feedback::FrameFeedback>()
            .init_resource::<CoreInputQueue>()
            .init_resource::<FrameFeeds>()
            .add_message::<WindowEvent>()
            .add_message::<MouseMotion>()
            .init_resource::<Selection>()
            .init_resource::<crate::ui_shared::SelectionRequests>()
            .init_resource::<SelectionFeed>()
            .init_resource::<GroupsFeed>()
            .init_resource::<ResultsFeed>()
            .init_resource::<CursorFeed>()
            .init_resource::<crate::debug_feed::UiSnapshotFeed>()
            .init_resource::<NoticesFeed>()
            .init_resource::<crate::debug_feed::AlertsFeed>()
            .init_resource::<AudioFeed>()
            .init_resource::<ContextMenuFeed>()
            .init_resource::<FocusFeed>()
            .init_resource::<FocusFeedWindow>()
            .init_resource::<PlayerIdFeed>()
            .init_resource::<crate::debug_feed::AlertPingsFeed>()
            .init_resource::<MarkersShown>()
            .init_resource::<RingsShown>()
            .add_systems(PreUpdate, apply_frame_clear)
            .add_systems(
                Update,
                (refresh_actual_pointer_lock, update_primary_window_focus).before(CoreAdapterSet),
            )
            .add_systems(
                Update,
                drive_core_adapter
                    .in_set(CoreAdapterSet)
                    .before(UiPresentationSet)
                    .after(crate::present::update_presented)
                    .after(setup_scene),
            )
            .add_systems(
                Last,
                close_core_frame
                    .in_set(FrameCloseSet)
                    .before(crate::debug::rebuild_debug_state),
            );
    }
}

fn update_primary_window_focus(
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut events: MessageReader<WindowEvent>,
    mut focus: ResMut<FocusFeed>,
    mut focus_window: ResMut<FocusFeedWindow>,
) {
    let Some((primary, window)) = windows.iter().next() else {
        events.read().for_each(drop);
        focus_window.0 = None;
        return;
    };
    if focus_window.0 != Some(primary) {
        focus.0 = window.focused;
        focus_window.0 = Some(primary);
    }
    for event in events.read() {
        match event {
            WindowEvent::WindowFocused(value) if value.window == primary => {
                focus.0 = value.focused;
            }
            WindowEvent::KeyboardFocusLost(_) => focus.0 = false,
            _ => {}
        }
    }
}

#[cfg(test)]
mod adapter_tests;

#[cfg(test)]
#[path = "core_adapter/camera_feedback_tests.rs"]
mod camera_feedback_tests;
