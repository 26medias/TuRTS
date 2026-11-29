//! Construction placement uses the same geometry rules as the authoritative server.

use super::{Core, Effect, InputEvent, Vec2, Viewport, WorldView};
use std::collections::BTreeMap;
use turts_mod_api::{Behaviour, Button, Facing, TargetKind};
use turts_net_protocol::{OrderEnvelope, OrderTarget, Pos, QueueMode, UnitId};
use turts_rules::placement::{self, BuildSource, Circle, Obstacle, Point, QueueFill};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub taking_input: bool,
    constructor: u32,
    content: String,
    order: String,
    pressed: Option<(Button, Vec2)>,
    /// API 0.2.28 (G7): the side that the next belt piece or arm faces. `None` is `PosX`.
    facing: Option<Facing>,
}

/// The side after `facing` when the player presses the `rotate` action.
fn turned(facing: Facing) -> Facing {
    match facing {
        Facing::PosX => Facing::PosY,
        Facing::PosY => Facing::NegX,
        Facing::NegX => Facing::NegY,
        Facing::NegY => Facing::PosX,
    }
}

/// The most pieces of one drag: the server admits 64 orders in one burst.
pub const MAX_LINE_PIECES: usize = 60;

/// The pieces of a belt that a drag lays from `from` to `to` (world points), on a grid of
/// `pitch`. The line runs along the longer side first and turns once, as a belt does in Factorio.
/// A piece faces the next piece; the last piece keeps the side of the leg before it, or `single`
/// when the drag is one cell. A corner is the last piece of the first leg: it faces the second leg.
pub fn belt_path(from: Vec2, to: Vec2, pitch: f32, single: Facing) -> Vec<(Vec2, Facing)> {
    let cell = |point: Vec2| {
        (
            (point.x / pitch).round() as i32,
            (point.y / pitch).round() as i32,
        )
    };
    let (x0, y0) = cell(from);
    let (x1, y1) = cell(to);
    let (dx, dy) = (x1 - x0, y1 - y0);
    let mut cells = vec![(x0, y0)];
    let mut push = |x: i32, y: i32| cells.push((x, y));
    if dx.abs() >= dy.abs() {
        let step = dx.signum();
        for i in 1..=dx.abs() {
            push(x0 + step * i, y0);
        }
        let step = dy.signum();
        for i in 1..=dy.abs() {
            push(x1, y0 + step * i);
        }
    } else {
        let step = dy.signum();
        for i in 1..=dy.abs() {
            push(x0, y0 + step * i);
        }
        let step = dx.signum();
        for i in 1..=dx.abs() {
            push(x0 + step * i, y1);
        }
    }
    cells.truncate(MAX_LINE_PIECES);
    let side = |a: (i32, i32), b: (i32, i32)| match (b.0 - a.0, b.1 - a.1) {
        (1, 0) => Facing::PosX,
        (-1, 0) => Facing::NegX,
        (0, 1) => Facing::PosY,
        _ => Facing::NegY,
    };
    let mut facings: Vec<Facing> = cells
        .windows(2)
        .map(|pair| side(pair[0], pair[1]))
        .collect();
    facings.push(facings.last().copied().unwrap_or(single));
    cells
        .into_iter()
        .zip(facings)
        .map(|((x, y), facing)| (Vec2::new(x as f32 * pitch, y as f32 * pitch), facing))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Input {
    pub constructor: u32,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    pub ghost: Option<Ghost>,
}

/// One piece of the belt that a drag would lay.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostPiece {
    pub point: Vec2,
    pub facing: Facing,
    pub valid: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ghost {
    /// API 0.2.28 (G7): the side that the building faces (an arm, a belt piece), if it has one.
    pub facing: Option<Facing>,
    /// API 0.2.28 (G7): the pieces of a belt drag. Empty for any other placement.
    pub line: Vec<GhostPiece>,
    pub content: String,
    pub point: Vec2,
    pub height: f32,
    pub radius: f32,
    pub valid: bool,
    pub reason: Option<String>,
    /// `placement.gap` of the recipe: the ghost keeps this distance from other buildings.
    pub gap: f32,
    /// The rings of the build area of the own units that give one: the centre and the outer radius
    /// (the footprint radius and `build_area`). Empty when the recipe needs no build area.
    pub areas: Vec<(Vec2, f32)>,
}

/// How a building is laid (API 0.2.28, G7). It comes from the output unit of the recipe.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Lay {
    /// One click puts the building at the point.
    #[default]
    Point,
    /// An arm: one click, and the `rotate` action turns it before the click.
    Facing,
    /// A belt piece: one click, or a drag that lays a line on a grid of `pitch`.
    Line { pitch: f32 },
    /// A drill: the ghost snaps beside the nearest node, within `reach` of its edge.
    Drill { reach: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub lay: Lay,
    pub radius: f32,
    pub gap: f32,
    pub node_clearance: f32,
    pub in_build_area: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub recipes: BTreeMap<String, Recipe>,
    pub constructors: BTreeMap<u32, Vec<String>>,
    pub build_sources: BTreeMap<u8, Vec<BuildSource>>,
    pub obstacles: Vec<Obstacle>,
    pub nodes: Vec<Circle>,
    pub queues: BTreeMap<u32, QueueFill>,
    /// Shared immutable basis. Stale rows never become placement obstacles.
    pub knowledge: Option<std::sync::Arc<turts_mod_api::KnowledgeSnapshot>>,
    pub public_maxima: turts_rules::visibility_advice::PublicPlacementMaxima,
}

impl Core {
    pub fn placement_state(&self) -> &State {
        &self.placement
    }
}

fn cancel(core: &mut Core, effects: &mut Vec<Effect>) {
    core.placement = State::default();
    core.pending_order = None;
    core.pointer_down = None;
    effects.push(Effect::Placement(Output::default()));
    effects.push(Effect::Cursor {
        context: "default".into(),
    });
}

/// The point where the building would stand for a pointer on the ground. A belt piece goes to the
/// grid; a drill goes beside the nearest node, at half of its reach from the node edge.
fn snapped(raw: Vec2, recipe: &Recipe, facts: &Facts) -> Vec2 {
    match recipe.lay {
        Lay::Line { pitch } if pitch > 0.0 => Vec2::new(
            (raw.x / pitch).round() * pitch,
            (raw.y / pitch).round() * pitch,
        ),
        Lay::Drill { reach } => facts
            .nodes
            .iter()
            .map(|node| (Vec2::new(node.centre.x, node.centre.y), node.radius))
            .min_by(|a, b| a.0.distance(raw).total_cmp(&b.0.distance(raw)))
            .filter(|(centre, node_radius)| {
                centre.distance(raw) <= recipe.radius + node_radius + reach + SNAP_SLACK
            })
            .map_or(raw, |(centre, node_radius)| {
                let away = (raw - centre)
                    .try_normalize()
                    .unwrap_or(Vec2::new(1.0, 0.0));
                centre + away * (recipe.radius + node_radius + reach * 0.5)
            }),
        _ => raw,
    }
}

/// How far from the reach of a drill a node still pulls the ghost to it.
const SNAP_SLACK: f32 = 3.0;

fn ghost(
    core: &Core,
    px: Vec2,
    drag_from: Option<Vec2>,
    world: &dyn WorldView,
    view: &Viewport,
) -> Option<Ghost> {
    let raw = super::projection::screen_to_world_on(px, view, core.camera, world)?;
    let facts = world.placement_facts();
    let recipe = facts.recipes.get(&core.placement.content)?;
    let mut shown = ghost_at(core, snapped(raw, recipe, facts), world)?;
    let side = core.placement.facing.unwrap_or(Facing::PosX);
    match recipe.lay {
        Lay::Facing => shown.facing = Some(side),
        Lay::Line { pitch } => {
            shown.facing = Some(side);
            if let Some(start) = drag_from
                && start.distance(px) > super::CLICK_DRAG_PIXELS
                && let Some(from) =
                    super::projection::screen_to_world_on(start, view, core.camera, world)
            {
                let from = snapped(from, recipe, facts);
                shown.line = belt_path(from, shown.point, pitch, side)
                    .into_iter()
                    .map(|(point, facing)| {
                        let piece = ghost_at(core, point, world);
                        GhostPiece {
                            point,
                            facing,
                            valid: piece.as_ref().is_some_and(|piece| piece.valid),
                            reason: piece.and_then(|piece| piece.reason),
                        }
                    })
                    .collect();
            }
        }
        _ => {}
    }
    Some(shown)
}

/// The verdict of the shared placement rule for a building at `point`.
fn ghost_at(core: &Core, point: Vec2, world: &dyn WorldView) -> Option<Ghost> {
    let facts = world.placement_facts();
    let recipe = facts.recipes.get(&core.placement.content)?;
    let bounds = world.map_size()?;
    let foundation = world.terrain_foundation(point, recipe.radius);
    let height = foundation.unwrap_or_else(|_| world.camera_ground_height(point));
    let site = placement::Site {
        footprint: Circle {
            centre: Point {
                x: point.x,
                y: point.y,
            },
            radius: recipe.radius,
        },
        gap: recipe.gap,
        node_clearance: recipe.node_clearance,
        in_build_area: recipe.in_build_area,
        queue: facts.queues.get(&core.placement.constructor).copied(),
    };
    if let Some(knowledge) = facts.knowledge.as_deref() {
        let region = turts_rules::visibility_advice::required_region(
            site.footprint.centre,
            recipe.radius,
            recipe.gap,
            recipe.node_clearance,
            facts.public_maxima,
            Point {
                x: bounds.x,
                y: bounds.y,
            },
        );
        if region.is_none_or(|region| !observed_region(knowledge, region)) {
            return Some(Ghost {
                facing: None,
                line: Vec::new(),
                content: core.placement.content.clone(),
                point,
                height,
                radius: recipe.radius,
                valid: false,
                reason: Some("placement_unknown".into()),
                gap: recipe.gap,
                areas: areas(facts, recipe, world),
            });
        }
    }
    let verdict = placement::check(
        &site,
        &placement::View {
            map_width: bounds.x,
            map_height: bounds.y,
            build_sources: facts
                .build_sources
                .get(&world.own_slot().0)
                .map_or(&[], Vec::as_slice),
            obstacles: &facts.obstacles,
            nodes: &facts.nodes,
        },
        |_| true,
    );
    let reason = foundation
        .err()
        .map(str::to_owned)
        .or_else(|| match verdict {
            placement::Verdict::Valid => None,
            placement::Verdict::Refused { reason, .. } => Some(reason.key().into()),
        })
        .or_else(|| match recipe.lay {
            // A drill needs a node within its reach (the server checks the item too).
            Lay::Drill { reach } => (!facts.nodes.iter().any(|node| {
                Vec2::new(node.centre.x, node.centre.y).distance(point)
                    <= recipe.radius + node.radius + reach + 0.001
            }))
            .then(|| "target_invalid".to_owned()),
            _ => None,
        });
    Some(Ghost {
        facing: None,
        line: Vec::new(),
        content: core.placement.content.clone(),
        point,
        height,
        radius: recipe.radius,
        valid: reason.is_none(),
        reason,
        gap: recipe.gap,
        areas: areas(facts, recipe, world),
    })
}

/// The build-area rings of the own slot, for the ghost that needs a build area.
fn areas(facts: &Facts, recipe: &Recipe, world: &dyn WorldView) -> Vec<(Vec2, f32)> {
    if !recipe.in_build_area {
        return Vec::new();
    }
    facts
        .build_sources
        .get(&world.own_slot().0)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|source| {
            (
                Vec2::new(source.footprint.centre.x, source.footprint.centre.y),
                source.footprint.radius + source.build_area,
            )
        })
        .collect()
}

pub fn intercept(
    core: &mut Core,
    _input_index: usize,
    event: &InputEvent,
    world: &dyn WorldView,
    view: &Viewport,
    _now_ms: u64,
    effects: &mut Vec<Effect>,
) -> bool {
    if !core.placement.taking_input {
        return false;
    }
    match event {
        InputEvent::KeyDown { code, .. }
            if core.action_for_key(code, world).as_deref() == Some("cancel") =>
        {
            cancel(core, effects);
            true
        }
        InputEvent::KeyDown { code, .. }
            if core.action_for_key(code, world).as_deref() == Some("rotate") =>
        {
            let oriented = world
                .placement_facts()
                .recipes
                .get(&core.placement.content)
                .is_some_and(|recipe| matches!(recipe.lay, Lay::Facing | Lay::Line { .. }));
            if oriented {
                core.placement.facing = Some(turned(core.placement.facing.unwrap_or(Facing::PosX)));
            }
            true
        }
        InputEvent::PointerDown {
            button,
            px,
            over_widget: false,
        } if core.ui_capture.is_none() && matches!(button, Button::Left | Button::Right) => {
            core.placement.pressed = Some((*button, *px));
            core.pointer_down = None;
            core.pointer = Some((*px, false));
            true
        }
        InputEvent::PointerUp {
            button,
            px,
            over_widget,
        } if matches!(button, Button::Left | Button::Right) => {
            core.pointer_down = None;
            core.held_buttons.retain(|held| held != button);
            core.held_modifier_actions
                .remove(&format!("pointer:{button:?}"));
            let pressed = core.placement.pressed.take();
            // A drag with the left button lays a belt along the pointer (API 0.2.28, G7).
            if core.ui_capture.is_none()
                && !over_widget
                && *button == Button::Left
                && pressed.is_some_and(|(down, start)| {
                    down == *button && start.distance(*px) > super::CLICK_DRAG_PIXELS
                })
                && let Some(shown) = ghost(core, *px, pressed.map(|(_, start)| start), world, view)
                && !shown.line.is_empty()
            {
                let mut laid = 0;
                for piece in shown.line.iter().filter(|piece| piece.valid) {
                    effects.push(Effect::Send(OrderEnvelope {
                        order: core.placement.order.clone(),
                        units: vec![UnitId(core.placement.constructor)],
                        target: OrderTarget::ContentAtPoint {
                            content: core.placement.content.clone(),
                            point: Pos {
                                x: piece.point.x,
                                y: piece.point.y,
                            },
                            facing: Some(piece.facing),
                        },
                        queue: QueueMode::Replace,
                        group: 0,
                    }));
                    laid += 1;
                }
                if laid > 0 {
                    cancel(core, effects);
                } else if let Some(reason) =
                    shown.line.iter().find_map(|piece| piece.reason.clone())
                {
                    effects.push(Effect::Notice {
                        text_key: reason,
                        units: vec![UnitId(core.placement.constructor)],
                    });
                }
                return true;
            }
            if core.ui_capture.is_none()
                && !over_widget
                && pressed.is_some_and(|(down, start)| {
                    down == *button && start.distance(*px) <= super::CLICK_DRAG_PIXELS
                })
            {
                if *button == Button::Right {
                    cancel(core, effects);
                } else if let Some(ghost) = ghost(core, *px, None, world, view) {
                    if ghost.valid {
                        effects.push(Effect::Send(OrderEnvelope {
                            order: core.placement.order.clone(),
                            units: vec![UnitId(core.placement.constructor)],
                            target: OrderTarget::ContentAtPoint {
                                content: core.placement.content.clone(),
                                point: Pos {
                                    x: ghost.point.x,
                                    y: ghost.point.y,
                                },
                                facing: ghost.facing,
                            },
                            queue: QueueMode::Replace,
                            group: 0,
                        }));
                        cancel(core, effects);
                    } else if let Some(reason) = ghost.reason {
                        effects.push(Effect::Notice {
                            text_key: reason,
                            units: vec![UnitId(core.placement.constructor)],
                        });
                    }
                }
            }
            true
        }
        _ => false,
    }
}

pub fn on_input(
    core: &mut Core,
    input: &Input,
    world: &dyn WorldView,
    _view: &Viewport,
    _now_ms: u64,
    effects: &mut Vec<Effect>,
) {
    start(core, input, world, effects);
}

/// Start the placement mode for a recipe. The button of the build menu and the `hotkey` of a
/// recipe both end here, so they cannot differ. It returns true when the mode started.
pub(super) fn start(
    core: &mut Core,
    input: &Input,
    world: &dyn WorldView,
    effects: &mut Vec<Effect>,
) -> bool {
    if core.ui_capture.is_some() {
        return false;
    }
    let Some(unit) = world
        .units()
        .iter()
        .find(|unit| unit.id.0 == input.constructor && unit.owner_slot == world.own_slot())
    else {
        return false;
    };
    let facts = world.placement_facts();
    if !facts
        .constructors
        .get(&input.constructor)
        .is_some_and(|recipes| recipes.contains(&input.content))
        || !facts.recipes.contains_key(&input.content)
    {
        return false;
    }
    let Some(order) = world.orders().iter().find(|order| {
        order.behaviour == Behaviour::Construct
            && order.target == TargetKind::ContentAtPoint
            && (order.units.is_empty() || order.units.contains(&unit.content_id))
    }) else {
        return false;
    };
    core.placement = State {
        taking_input: true,
        constructor: input.constructor,
        content: input.content.clone(),
        order: order.id.clone(),
        pressed: None,
        facing: None,
    };
    core.pending_order = Some(order.id.clone());
    core.pointer_down = None;
    effects.push(Effect::Cursor {
        context: order.cursor.clone().unwrap_or_else(|| "default".into()),
    });
    true
}

pub fn update(
    core: &mut Core,
    events: &[InputEvent],
    world: &dyn WorldView,
    view: &Viewport,
    _now_ms: u64,
    effects: &mut Vec<Effect>,
) {
    if !core.placement.taking_input {
        return;
    }
    if events
        .iter()
        .any(|event| matches!(event, InputEvent::FocusLost))
        || !world
            .placement_facts()
            .constructors
            .contains_key(&core.placement.constructor)
    {
        cancel(core, effects);
        return;
    }
    // An ordinary cancel action or another targeting mode also ends placement.
    if core.pending_order.as_deref() != Some(core.placement.order.as_str()) {
        core.placement = State::default();
        effects.push(Effect::Placement(Output::default()));
        return;
    }
    let shown = if core.ui_capture.is_none() {
        core.pointer.and_then(|(px, over_widget)| {
            (!over_widget)
                .then(|| {
                    let drag_from = core
                        .placement
                        .pressed
                        .and_then(|(button, start)| (button == Button::Left).then_some(start));
                    ghost(core, px, drag_from, world, view)
                })
                .flatten()
        })
    } else {
        None
    };
    effects.push(Effect::Placement(Output { ghost: shown }));
}

fn observed_region(
    knowledge: &turts_mod_api::KnowledgeSnapshot,
    region: turts_rules::visibility_advice::AdviceRegion,
) -> bool {
    let shape = knowledge.grid;
    let Some(grid) =
        turts_rules::visibility::Grid::checked(shape.size.x, shape.size.y, shape.cell_size)
    else {
        return false;
    };
    grid.rectangle(
        turts_rules::visibility::Point {
            x: region.min.x,
            y: region.min.y,
        },
        turts_rules::visibility::Point {
            x: region.max.x,
            y: region.max.y,
        },
        |cell| {
            knowledge
                .observed
                .get(cell as usize / 8)
                .is_some_and(|byte| byte & (1 << (cell % 8)) != 0)
        },
    )
}
