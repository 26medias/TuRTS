//! Construction placement uses the same geometry rules as the authoritative server.

use super::{Core, Effect, InputEvent, Vec2, Viewport, WorldView};
use std::collections::BTreeMap;
use turts_mod_api::{Behaviour, Button, Facing, TargetKind};
use turts_net_protocol::{OrderEnvelope, OrderTarget, Pos, QueueMode, UnitId};
use turts_rules::placement::{self, BuildSource, Circle, Obstacle, ObstacleKind, Point, QueueFill};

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

impl State {
    /// The recipe that the player is placing, while the placement mode takes input.
    pub fn armed_content(&self) -> Option<&str> {
        self.taking_input.then_some(self.content.as_str())
    }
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
    /// The content id of the building that causes `site_blocked` or `site_near_building`: the name
    /// for the text at the pointer. `None` when the cause names no building, or when it is hidden.
    pub blocker: Option<String>,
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
    /// The content id of the unit or the held construction order behind each static obstacle.
    pub obstacle_content: BTreeMap<u32, String>,
    /// Shared immutable basis. Stale rows never become placement obstacles.
    pub knowledge: Option<std::sync::Arc<turts_mod_api::KnowledgeSnapshot>>,
    pub public_maxima: turts_rules::visibility_advice::PublicPlacementMaxima,
}

impl Core {
    pub fn placement_state(&self) -> &State {
        &self.placement
    }
}

/// The notice of a click that the ghost refuses: the constructor, the order of the placement, and
/// the building that is in the way when the cause names one.
fn refusal(core: &Core, reason: String, blocker: Option<String>) -> Effect {
    Effect::Notice {
        text_key: reason,
        units: vec![UnitId(core.placement.constructor)],
        order: Some(core.placement.order.clone()),
        blocker,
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

/// The sight rule of the placement (design 6.1, "One pure function, with visibility"): the cells
/// round the site that the rule needs must be observed. A map of the legal ground asks the rule for
/// every cell of the map, so it builds a table of sums over the observed cells: the answer for a
/// rectangle of cells then costs four reads, and it is the same answer as the walk over the cells.
struct Sight<'a> {
    /// The knowledge and its grid. `None` for a package with no fog of war. A knowledge with a grid
    /// that cannot be built has `None` for the grid: no point is observed.
    known: Option<(
        &'a turts_mod_api::KnowledgeSnapshot,
        Option<turts_rules::visibility::Grid>,
    )>,
    /// The unobserved cells above and left of each corner: `(columns + 1) * (rows + 1)` sums.
    table: Option<Vec<u32>>,
}

impl<'a> Sight<'a> {
    fn new(facts: &'a Facts) -> Self {
        Self {
            known: facts.knowledge.as_deref().map(|knowledge| {
                let shape = knowledge.grid;
                (
                    knowledge,
                    turts_rules::visibility::Grid::checked(
                        shape.size.x,
                        shape.size.y,
                        shape.cell_size,
                    ),
                )
            }),
            table: None,
        }
    }

    /// The same, with the table of sums for many questions.
    fn with_table(mut self) -> Self {
        if let Some((knowledge, Some(grid))) = self.known {
            let (columns, rows) = (grid.columns as usize, grid.rows as usize);
            let stride = columns + 1;
            let mut table = vec![0u32; stride * (rows + 1)];
            for row in 0..rows {
                for column in 0..columns {
                    let cell = row * columns + column;
                    let observed = knowledge
                        .observed
                        .get(cell / 8)
                        .is_some_and(|byte| byte & (1 << (cell % 8)) != 0);
                    table[(row + 1) * stride + column + 1] = u32::from(!observed)
                        + table[row * stride + column + 1]
                        + table[(row + 1) * stride + column]
                        - table[row * stride + column];
                }
            }
            self.table = Some(table);
        }
        self
    }

    /// True when the player sees all that the rule needs to judge a site at `point`. With no
    /// knowledge at all (a package without fog of war) every point is known.
    fn known(&self, facts: &Facts, recipe: &Recipe, point: Vec2, bounds: Vec2) -> bool {
        let Some((knowledge, grid)) = self.known else {
            return true;
        };
        let Some(grid) = grid else {
            return false;
        };
        let Some(region) = turts_rules::visibility_advice::required_region(
            Point {
                x: point.x,
                y: point.y,
            },
            recipe.radius,
            recipe.gap,
            recipe.node_clearance,
            facts.public_maxima,
            Point {
                x: bounds.x,
                y: bounds.y,
            },
        ) else {
            return false;
        };
        if region.min.x > region.max.x || region.min.y > region.max.y {
            return false;
        }
        let corner = |point: Point| {
            grid.cell(turts_rules::visibility::Point {
                x: point.x,
                y: point.y,
            })
        };
        let (Some(first), Some(last)) = (corner(region.min), corner(region.max)) else {
            return false;
        };
        if let Some(table) = &self.table {
            let columns = grid.columns;
            let stride = columns as usize + 1;
            let (left, top) = ((first % columns) as usize, (first / columns) as usize);
            let (right, bottom) = ((last % columns) as usize, (last / columns) as usize);
            if left > right || top > bottom {
                return false;
            }
            let at = |row: usize, column: usize| table[row * stride + column];
            let unobserved = at(bottom + 1, right + 1) + at(top, left)
                - at(top, right + 1)
                - at(bottom + 1, left);
            return unobserved == 0;
        }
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
}

/// The cause that the shared rule gives for a refused site, and the obstacle that it names.
struct Refusal {
    key: &'static str,
    blocker: Option<u32>,
}

/// The refusal of `turts_rules::placement::check` for `site` (the same function as the server
/// runs), or `None` when the site is legal. The one source of the ghost colour, of the text at the
/// pointer and of the map of the legal ground.
fn site_refusal(
    sources: &[BuildSource],
    nodes: &[Circle],
    site: &placement::Site,
    bounds: Vec2,
    obstacles: &[Obstacle],
) -> Option<Refusal> {
    let view = placement::View {
        map_width: bounds.x,
        map_height: bounds.y,
        build_sources: sources,
        obstacles,
        nodes,
    };
    match placement::check(site, &view, |_| true) {
        placement::Verdict::Valid => None,
        placement::Verdict::Refused { reason, blocker } => Some(Refusal {
            key: reason.key(),
            blocker: match reason {
                placement::Reason::SiteBlocked => blocker,
                placement::Reason::SiteNearBuilding => placement::gap_blocker(site, obstacles),
                _ => None,
            },
        }),
    }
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
    if !Sight::new(facts).known(facts, recipe, point, bounds) {
        return Some(Ghost {
            facing: None,
            line: Vec::new(),
            content: core.placement.content.clone(),
            point,
            height,
            radius: recipe.radius,
            valid: false,
            reason: Some("placement_unknown".into()),
            blocker: None,
            gap: recipe.gap,
            areas: areas(facts, recipe, world),
        });
    }
    let refusal = site_refusal(
        facts
            .build_sources
            .get(&world.own_slot().0)
            .map_or(&[], Vec::as_slice),
        &facts.nodes,
        &site,
        bounds,
        &facts.obstacles,
    );
    let blocker = refusal
        .as_ref()
        .and_then(|refusal| refusal.blocker)
        .and_then(|id| facts.obstacle_content.get(&id).cloned());
    let reason = foundation
        .err()
        .map(str::to_owned)
        .or_else(|| refusal.map(|refusal| refusal.key.to_owned()))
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
        blocker,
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
                    // A piece of the line gave the reason. Its building is not known here.
                    effects.push(refusal(core, reason, None));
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
                        effects.push(refusal(core, reason, ghost.blocker));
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

/// The keys that the ghost can give besides the causes of the shared rule (`turts_rules::placement::Reason`):
/// the ground that is not seen, the terrain, and a drill with no node in reach. Each must be a key of the mod
/// `reasons` map and have engine words (`turts_client::feedback::notice_fallback`); a test of the client
/// walks this list against both.
pub const GHOST_KEYS: [&str; 4] = [
    "placement_unknown",
    "placement_nonflat",
    "placement_terrain_refused",
    "target_invalid",
];

/// The class of one cell of the map of the legal ground. 0 is legal ground. The others are the causes
/// of the shared rule, in the order of its checks (design 6.1).
pub mod ground {
    pub const FREE: u8 = 0;
    /// `placement_unknown`: the player does not see the ground round the spot (fog of war).
    pub const UNSEEN: u8 = 1;
    /// `site_out_of_area`: no build area of the player reaches the spot.
    pub const OUT_OF_AREA: u8 = 2;
    /// `site_blocked`: a building or a site stands on the spot.
    pub const BLOCKED: u8 = 3;
    /// `site_near_building`: the spot is inside the gap of a building.
    pub const NEAR_BUILDING: u8 = 4;
    /// `site_near_resource`: the spot is too close to a resource field.
    pub const NEAR_RESOURCE: u8 = 5;
    /// The map edge or any other cause.
    pub const OTHER: u8 = 6;
    /// `placement_nonflat` (API 0.2.37): the ground under the footprint is not flat (a height step).
    pub const NONFLAT: u8 = 7;

    /// The class of the refusal key that the shared rule gives.
    pub fn class(key: &str) -> u8 {
        match key {
            "placement_unknown" => UNSEEN,
            "site_out_of_area" => OUT_OF_AREA,
            "site_blocked" => BLOCKED,
            "site_near_building" => NEAR_BUILDING,
            "site_near_resource" => NEAR_RESOURCE,
            "placement_nonflat" => NONFLAT,
            _ => OTHER,
        }
    }
}

/// Where the centre of a building can stand: one class for each cell of a square grid over the
/// map. It runs the rule of the ghost (`ghost_at`) for the centre of each cell, so the map and the
/// ghost cannot disagree. A mobile unit never counts: it moves away. On a map with a terrain
/// heightfield the map is made with [`ground_map_on`], and a footprint over a height step has the class
/// `ground::NONFLAT`. StarCraft II, Age of Empires II and
/// Command & Conquer paint the ground that refuses a building (red cells, a build-area ring).
#[derive(Debug, Clone, PartialEq)]
pub struct GroundMap {
    pub cell: f32,
    pub columns: u32,
    pub rows: u32,
    /// `columns * rows` classes, row by row from the origin of the map.
    pub classes: Vec<u8>,
}

/// The map of the legal ground for `content`, with at most `max_cells` cells. `None` when the
/// recipe or the map size is not known.
pub fn ground_map(
    facts: &Facts,
    content: &str,
    own_slot: u8,
    map: Vec2,
    max_cells: u32,
) -> Option<GroundMap> {
    ground_map_on(facts, content, own_slot, map, max_cells, None)
}

/// The check of the terrain under a footprint (API 0.2.37): the same function as
/// `WorldView::terrain_foundation`. It gives the height of the foundation, or the key of the refusal
/// (`placement_unknown`, `placement_nonflat`, ...).
pub type TerrainCheck<'a> = &'a dyn Fn(Vec2, f32) -> Result<f32, &'static str>;

/// [`ground_map`] on a map with a terrain heightfield. Each cell asks the terrain check first, in the
/// order of the ghost (`ghost_at`): the cause of the terrain comes before the cause of the shared rule.
pub fn ground_map_on(
    facts: &Facts,
    content: &str,
    own_slot: u8,
    map: Vec2,
    max_cells: u32,
    terrain: Option<TerrainCheck>,
) -> Option<GroundMap> {
    let recipe = facts.recipes.get(content)?;
    if !(map.x.is_finite() && map.y.is_finite() && map.x > 0.0 && map.y > 0.0) {
        return None;
    }
    // Half a metre steps, never finer than the budget allows.
    let cell = ((map.x * map.y / max_cells.max(1) as f32).sqrt() * 2.0)
        .ceil()
        .max(1.0)
        / 2.0;
    let columns = (map.x / cell).ceil() as u32;
    let rows = (map.y / cell).ceil() as u32;
    let statics: Vec<Obstacle> = facts
        .obstacles
        .iter()
        .filter(|obstacle| matches!(obstacle.kind, ObstacleKind::Static { .. }))
        .copied()
        .collect();
    let sources = facts
        .build_sources
        .get(&own_slot)
        .map_or(&[][..], Vec::as_slice);
    let sight = Sight::new(facts).with_table();
    let mut classes = vec![ground::FREE; columns as usize * rows as usize];
    // The map is cut into tiles. A tile asks the rule with the obstacles, the fields and the build areas
    // that can reach it, and with no others: a farther one cannot change a verdict, because each check is a
    // distance below a limit. That keeps the cost near the number of cells, not cells times buildings.
    const TILE: u32 = 16;
    let reach = |centre: Point, circle: f32, limit: f32, tile: [f32; 4]| {
        let dx = (tile[0] - centre.x).max(0.0).max(centre.x - tile[2]);
        let dy = (tile[1] - centre.y).max(0.0).max(centre.y - tile[3]);
        dx * dx + dy * dy <= (circle + limit + 0.01).powi(2)
    };
    for tile_row in 0..rows.div_ceil(TILE) {
        for tile_column in 0..columns.div_ceil(TILE) {
            let (first_column, first_row) = (tile_column * TILE, tile_row * TILE);
            let (last_column, last_row) = (
                (first_column + TILE).min(columns),
                (first_row + TILE).min(rows),
            );
            let tile = [
                first_column as f32 * cell,
                first_row as f32 * cell,
                (last_column as f32 * cell).min(map.x),
                (last_row as f32 * cell).min(map.y),
            ];
            let near_obstacles: Vec<Obstacle> = statics
                .iter()
                .filter(|obstacle| {
                    let ObstacleKind::Static { gap } = obstacle.kind else {
                        return false;
                    };
                    reach(
                        obstacle.footprint.centre,
                        obstacle.footprint.radius + recipe.radius,
                        recipe.gap.max(gap).max(0.0),
                        tile,
                    )
                })
                .copied()
                .collect();
            let near_nodes: Vec<Circle> = facts
                .nodes
                .iter()
                .filter(|node| {
                    reach(
                        node.centre,
                        node.radius + recipe.radius,
                        recipe.node_clearance.max(0.0),
                        tile,
                    )
                })
                .copied()
                .collect();
            let near_sources: Vec<BuildSource> = sources
                .iter()
                .filter(|source| {
                    reach(
                        source.footprint.centre,
                        source.footprint.radius,
                        source.build_area.max(0.0),
                        tile,
                    )
                })
                .copied()
                .collect();
            for row in first_row..last_row {
                for column in first_column..last_column {
                    let point = Vec2::new(
                        ((column as f32 + 0.5) * cell).min(map.x),
                        ((row as f32 + 0.5) * cell).min(map.y),
                    );
                    let class = if !sight.known(facts, recipe, point, map) {
                        ground::UNSEEN
                    } else if let Some(Err(key)) = terrain.map(|check| check(point, recipe.radius))
                    {
                        ground::class(key)
                    } else {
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
                            queue: None,
                        };
                        site_refusal(&near_sources, &near_nodes, &site, map, &near_obstacles)
                            .map_or(ground::FREE, |refusal| ground::class(refusal.key))
                    };
                    classes[(row * columns + column) as usize] = class;
                }
            }
        }
    }
    Some(GroundMap {
        cell,
        columns,
        rows,
        classes,
    })
}

/// A number that changes when the map of the legal ground for `content` would change: the
/// buildings, the build areas, the resource fields, the observed cells and the recipe.
pub fn ground_signature(facts: &Facts, content: &str, own_slot: u8) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    own_slot.hash(&mut hasher);
    let circle = |circle: &Circle, hasher: &mut std::collections::hash_map::DefaultHasher| {
        circle.centre.x.to_bits().hash(hasher);
        circle.centre.y.to_bits().hash(hasher);
        circle.radius.to_bits().hash(hasher);
    };
    for obstacle in &facts.obstacles {
        if let ObstacleKind::Static { gap } = obstacle.kind {
            obstacle.id.hash(&mut hasher);
            circle(&obstacle.footprint, &mut hasher);
            gap.to_bits().hash(&mut hasher);
        }
    }
    for source in facts.build_sources.get(&own_slot).into_iter().flatten() {
        circle(&source.footprint, &mut hasher);
        source.build_area.to_bits().hash(&mut hasher);
    }
    for node in &facts.nodes {
        circle(node, &mut hasher);
    }
    if let Some(knowledge) = facts.knowledge.as_deref() {
        knowledge.observed.hash(&mut hasher);
    }
    hasher.finish()
}
