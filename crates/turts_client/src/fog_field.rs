//! Smooth fog of war, presentation only. The server sends cell bits (visibility.rs). This module
//! turns them into one soft field that the ground shader and the minimap both read.
//!
//! Industry practice (SC2, AoE4, WC3 Reforged): a low-resolution visibility texture, blurred,
//! sampled with a smooth filter, and blended over time. Here: soften the cell bits with a
//! 1-2-1 kernel, move each texel toward that target over [FOG_BLEND_SECONDS], and let the GPU
//! filter the texels (ground: cubic B-spline in ground.wesl; minimap: bilinear).
//! The cell bits and the knowledge basis stay as the server sent them.
use crate::ingest::ReplicaState;
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use turts_mod_api::{ContentId, KnowledgeSnapshot};

/// Ground brightness of never-seen ground, as before the smooth fog (16/255).
pub const UNEXPLORED_LEVEL: f32 = 16.0 / 255.0;
/// Ground brightness of explored ground that no unit sees now (90/255).
pub const REMEMBERED_LEVEL: f32 = 90.0 / 255.0;
/// Minimap alpha of remembered ground. Never-seen ground is opaque.
pub const REMEMBERED_MINIMAP_ALPHA: f32 = 0.65;
/// Time for a texel to cover about 63% of the way to its target.
pub const FOG_BLEND_SECONDS: f32 = 0.18;
/// A frame longer than this counts as this long, so a stall does not skip the blend.
const MAX_STEP_SECONDS: f32 = 0.25;
/// Below this distance a texel snaps to its target, so the blend ends.
const SNAP: f32 = 1.0 / 512.0;

/// One texel: how much the viewer sees the ground now, and how much the viewer has explored it.
/// Both are 0 to 1. Observed never exceeds explored.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cell {
    pub observed: f32,
    pub explored: f32,
}

/// The hard 0-or-1 field of the server cells. Index is row * columns + column.
pub fn coverage_field(knowledge: &KnowledgeSnapshot) -> Vec<Cell> {
    use crate::visibility::{FogCell, cell_state};
    let cells = knowledge.grid.columns * knowledge.grid.rows;
    (0..cells)
        .map(|cell| match cell_state(knowledge, cell) {
            FogCell::Unexplored => Cell::default(),
            FogCell::Remembered => Cell {
                observed: 0.0,
                explored: 1.0,
            },
            FogCell::Observed => Cell {
                observed: 1.0,
                explored: 1.0,
            },
        })
        .collect()
}

/// A 1-2-1 blur in x, then in y. The edge texel repeats. A step edge becomes a ramp of about
/// three texels, so the sampler no longer shows cell squares.
pub fn soften(field: &[Cell], columns: u32, rows: u32) -> Vec<Cell> {
    let (columns, rows) = (columns as usize, rows as usize);
    assert_eq!(field.len(), columns * rows);
    let kernel = |a: Cell, b: Cell, c: Cell| Cell {
        observed: (a.observed + 2.0 * b.observed + c.observed) * 0.25,
        explored: (a.explored + 2.0 * b.explored + c.explored) * 0.25,
    };
    let mut across = field.to_vec();
    for y in 0..rows {
        for x in 0..columns {
            let at = |x: usize| field[y * columns + x];
            across[y * columns + x] =
                kernel(at(x.saturating_sub(1)), at(x), at((x + 1).min(columns - 1)));
        }
    }
    let mut out = across.clone();
    for y in 0..rows {
        for x in 0..columns {
            let at = |y: usize| across[y * columns + x];
            out[y * columns + x] =
                kernel(at(y.saturating_sub(1)), at(y), at((y + 1).min(rows - 1)));
        }
    }
    out
}

/// Move [current] toward [target] by a frame of [dt] seconds. Returns true when a texel changed.
pub fn blend_toward(current: &mut [Cell], target: &[Cell], dt: f32, seconds: f32) -> bool {
    let k = 1.0 - (-dt.clamp(0.0, MAX_STEP_SECONDS) / seconds.max(1e-3)).exp();
    let mut moved = false;
    let mut step = |value: &mut f32, goal: f32| {
        if *value == goal {
            return;
        }
        let next = *value + (goal - *value) * k;
        *value = if (goal - next).abs() < SNAP {
            goal
        } else {
            next
        };
        moved = true;
    };
    for (cell, goal) in current.iter_mut().zip(target) {
        step(&mut cell.observed, goal.observed);
        step(&mut cell.explored, goal.explored);
    }
    moved
}

/// First and last row where two fields of the same shape differ.
pub fn changed_rows(old: &[Cell], new: &[Cell], columns: usize) -> Option<(usize, usize)> {
    let mut rows = old
        .chunks(columns)
        .zip(new.chunks(columns))
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(row, _)| row);
    let first = rows.next()?;
    Some((first, rows.next_back().unwrap_or(first)))
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Ground texture texel: red is observed, green is explored. The shader reads both.
pub fn world_texel(cell: Cell) -> [u8; 4] {
    [byte(cell.observed), byte(cell.explored), 0, 255]
}

/// Ground brightness for a field value. ground.wesl computes the same formula.
pub fn ground_level(cell: Cell) -> f32 {
    let seen_before = UNEXPLORED_LEVEL + (REMEMBERED_LEVEL - UNEXPLORED_LEVEL) * cell.explored;
    seen_before + (1.0 - seen_before) * cell.observed
}

/// Minimap texel: a dark colour whose alpha is the fog. Observed ground is clear.
pub fn minimap_texel(cell: Cell) -> [u8; 4] {
    let cover = 1.0 - (1.0 - REMEMBERED_MINIMAP_ALPHA) * cell.explored;
    [2, 3, 4, byte((1.0 - cell.observed) * cover)]
}

fn field_image(columns: u32, rows: u32, pixels: Vec<u8>, format: TextureFormat) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: columns,
            height: rows,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        format,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// The shared smooth field and the two GPU images made from it. Frame-rate state only.
#[derive(Resource, Default)]
pub struct FogField {
    /// Ground texture: one texel per server cell. None while the client has no knowledge.
    pub world: Option<Handle<Image>>,
    /// Minimap overlay: the same texels, as alpha.
    pub minimap: Option<Handle<Image>>,
    /// cell_size, columns, rows, 1: the layout ground.wesl expects.
    pub grid: Vec4,
    /// Map size in cells (can be a fraction when the map is not a whole number of cells).
    pub view_cells: Vec2,
    identity: Option<(u64, ContentId, u32, u32, u32)>,
    observed: Vec<u8>,
    explored: Vec<u8>,
    target: Vec<Cell>,
    current: Vec<Cell>,
    /// Rows that still move toward the target. Every other row already equals it.
    moving: Option<(usize, usize)>,
}

impl FogField {
    pub fn current(&self) -> &[Cell] {
        &self.current
    }
    pub fn target(&self) -> &[Cell] {
        &self.target
    }
}

/// Update, before the ground sync. Rebuilds the target only when the cell bits changed, then
/// moves the shown field toward it. A new match, map, or grid shape snaps with no blend.
pub fn update_fog_field(
    time: Res<Time>,
    state: Res<ReplicaState>,
    mut images: ResMut<Assets<Image>>,
    mut field: ResMut<FogField>,
) {
    let knowledge = state
        .replica
        .as_ref()
        .and_then(|replica| replica.knowledge.as_ref());
    let Some(knowledge) = knowledge else {
        if field.identity.is_some() {
            *field = FogField::default();
        }
        return;
    };
    let grid = knowledge.grid;
    let identity = (
        knowledge.basis.match_id,
        knowledge.basis.map.clone(),
        grid.columns,
        grid.rows,
        grid.cell_size.to_bits(),
    );
    let field = field.bypass_change_detection();
    let fresh = field.identity.as_ref() != Some(&identity);
    let columns = grid.columns as usize;
    if fresh || field.observed != knowledge.observed || field.explored != knowledge.explored {
        let target = soften(&coverage_field(knowledge), grid.columns, grid.rows);
        let old = std::mem::replace(&mut field.target, target);
        field.observed.clone_from(&knowledge.observed);
        field.explored.clone_from(&knowledge.explored);
        if !fresh && let Some((first, last)) = changed_rows(&old, &field.target, columns) {
            field.moving = Some(match field.moving {
                Some((a, b)) => (a.min(first), b.max(last)),
                None => (first, last),
            });
        }
    }
    if fresh {
        field.current = field.target.clone();
        field.moving = None;
        let world = field.current.iter().flat_map(|c| world_texel(*c)).collect();
        let minimap = field
            .current
            .iter()
            .flat_map(|c| minimap_texel(*c))
            .collect();
        field.world = Some(images.add(field_image(
            grid.columns,
            grid.rows,
            world,
            TextureFormat::Rgba8Unorm,
        )));
        field.minimap = Some(images.add(field_image(
            grid.columns,
            grid.rows,
            minimap,
            TextureFormat::Rgba8UnormSrgb,
        )));
        field.grid = Vec4::new(grid.cell_size, grid.columns as f32, grid.rows as f32, 1.0);
        field.view_cells = Vec2::new(grid.size.x, grid.size.y) / grid.cell_size;
        field.identity = Some(identity);
        return;
    }
    // Only the rows that still move are blended and uploaded. All other rows already equal
    // the target, so a large map pays for the changed area, not for every cell.
    let Some((first, last)) = field.moving else {
        return;
    };
    let cells = first * columns..(last + 1) * columns;
    let moved = {
        let FogField {
            current, target, ..
        } = &mut *field;
        blend_toward(
            &mut current[cells.clone()],
            &target[cells.clone()],
            time.delta_secs(),
            FOG_BLEND_SECONDS,
        )
    };
    if !moved {
        field.moving = None;
        return;
    }
    for (handle, texel) in [
        (field.world.clone(), world_texel as fn(Cell) -> [u8; 4]),
        (field.minimap.clone(), minimap_texel as fn(Cell) -> [u8; 4]),
    ] {
        let Some(handle) = handle else { continue };
        let Some(mut image) = images.get_mut(&handle) else {
            continue;
        };
        if let Some(data) = image.data.as_mut() {
            let texels = data[cells.start * 4..cells.end * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut();
            for (chunk, cell) in texels.zip(&field.current[cells.clone()]) {
                *chunk = texel(*cell);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Duration};
    use turts_mod_api::{KnowledgeBasis, ObservationPhase, VisibilityGrid, WorldPos};

    fn knowledge(tick: u32, observed: u8, explored: u8) -> KnowledgeSnapshot {
        // 4 columns, 2 rows, cell size 2. Bit n is cell n (row * 4 + column).
        KnowledgeSnapshot {
            basis: KnowledgeBasis {
                match_id: 7,
                map: ContentId::parse("test:map").unwrap(),
                tick,
                phase: ObservationPhase::Completed,
            },
            viewer: 0,
            grid: VisibilityGrid {
                size: WorldPos { x: 8.0, y: 4.0 },
                cell_size: 2.0,
                columns: 4,
                rows: 2,
            },
            observed: vec![observed],
            explored: vec![explored],
            remembered_units: vec![],
            remembered_nodes: vec![],
            retention_truncated: false,
        }
    }

    fn app_with(knowledge: Option<KnowledgeSnapshot>) -> App {
        let mut replica = crate::replica::Replica::new(20);
        replica.knowledge = knowledge.map(Arc::new);
        let mut app = App::new();
        app.insert_resource(ReplicaState {
            replica: Some(replica),
            ..default()
        })
        .init_resource::<Time>()
        .init_resource::<Assets<Image>>()
        .init_resource::<FogField>()
        .add_systems(Update, update_fog_field);
        app
    }

    fn frame(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.update();
    }

    fn texels(app: &App, handle: &Handle<Image>) -> Vec<[u8; 4]> {
        let image = app.world().resource::<Assets<Image>>().get(handle).unwrap();
        image.data.as_ref().unwrap().as_chunks::<4>().0.to_vec()
    }

    /// Defect: the edge keeps its cell steps (the field is the raw 0-or-1 bits).
    #[test]
    fn a_cell_step_becomes_a_ramp_of_several_texels() {
        let on = Cell {
            observed: 1.0,
            explored: 1.0,
        };
        let row: Vec<Cell> = (0..8)
            .map(|x| if x < 4 { on } else { Cell::default() })
            .collect();
        let soft = soften(&row, 8, 1);
        let seen: Vec<f32> = soft.iter().map(|c| c.observed).collect();
        assert_eq!(seen[0], 1.0);
        assert_eq!(seen[7], 0.0);
        assert!(
            seen[3] > 0.0 && seen[3] < 1.0 && seen[4] > 0.0 && seen[4] < 1.0,
            "{seen:?}"
        );
        assert!(seen.windows(2).all(|w| w[0] >= w[1]), "{seen:?}");
    }

    /// Defect: a texel jumps to its new value in one frame (cells pop).
    #[test]
    fn a_texel_moves_part_way_each_frame_and_then_arrives_exactly() {
        let mut shown = [Cell::default()];
        let goal = [Cell {
            observed: 1.0,
            explored: 1.0,
        }];
        assert!(blend_toward(
            &mut shown,
            &goal,
            1.0 / 60.0,
            FOG_BLEND_SECONDS
        ));
        let first = shown[0].observed;
        assert!(first > 0.0 && first < 0.5, "{first}");
        let mut frames = 1;
        while blend_toward(&mut shown, &goal, 1.0 / 60.0, FOG_BLEND_SECONDS) {
            frames += 1;
            assert!(frames < 200, "blend never ends");
        }
        assert_eq!(shown, goal);
        assert!(frames > 10, "blend is too fast to see: {frames}");
        assert!(!blend_toward(&mut shown, &goal, 1.0, FOG_BLEND_SECONDS));
    }

    /// Defect: soft values leave the rule observed <= explored, so the shader would show
    /// light ground that counts as never explored.
    #[test]
    fn observed_never_exceeds_explored_through_soften_and_blend() {
        let k = knowledge(1, 0b0000_0010, 0b0011_1110);
        let target = soften(&coverage_field(&k), 4, 2);
        let mut shown = soften(&coverage_field(&knowledge(1, 0, 0b0000_0100)), 4, 2);
        for _ in 0..30 {
            blend_toward(&mut shown, &target, 0.03, FOG_BLEND_SECONDS);
            assert!(
                shown
                    .iter()
                    .chain(&target)
                    .all(|c| c.observed <= c.explored + 1e-6)
            );
        }
    }

    /// Defect: explored and never-seen ground look the same, or the minimap and the ground
    /// order the three states in different ways.
    #[test]
    fn ground_and_minimap_order_the_three_states_the_same_way() {
        let never = Cell::default();
        let explored = Cell {
            observed: 0.0,
            explored: 1.0,
        };
        let seen = Cell {
            observed: 1.0,
            explored: 1.0,
        };
        assert!(ground_level(never) < ground_level(explored));
        assert!(ground_level(explored) < ground_level(seen));
        assert_eq!(ground_level(seen), 1.0);
        let alpha = |c| minimap_texel(c)[3];
        assert!(alpha(never) > alpha(explored) && alpha(explored) > alpha(seen));
        assert_eq!(alpha(seen), 0);
        let mid = Cell {
            observed: 0.5,
            explored: 1.0,
        };
        assert!(
            ground_level(explored) < ground_level(mid) && ground_level(mid) < ground_level(seen)
        );
        assert!(alpha(explored) > alpha(mid) && alpha(mid) > alpha(seen));
    }

    /// Defect: the ground texture packs cells in a 1024-wide strip, so the GPU filter blends
    /// across unrelated cells (or cannot blend at all).
    #[test]
    fn the_ground_texture_has_one_texel_per_cell_in_grid_shape() {
        // Cell 5 (column 1, row 1) is observed. Cells 0 and 4 are explored.
        let mut app = app_with(Some(knowledge(1, 0b0010_0000, 0b0011_0001)));
        frame(&mut app, 0.0);
        let field = app.world().resource::<FogField>();
        let world = field.world.clone().unwrap();
        let minimap = field.minimap.clone().unwrap();
        assert_eq!(field.grid, Vec4::new(2.0, 4.0, 2.0, 1.0));
        for handle in [&world, &minimap] {
            let image = app.world().resource::<Assets<Image>>().get(handle).unwrap();
            assert_eq!((image.width(), image.height()), (4, 2));
        }
        let target = soften(
            &coverage_field(&knowledge(1, 0b0010_0000, 0b0011_0001)),
            4,
            2,
        );
        let expected: Vec<[u8; 4]> = target.iter().map(|c| world_texel(*c)).collect();
        assert_eq!(texels(&app, &world), expected);
        let hard = texels(&app, &world);
        assert!(
            hard[5][0] > hard[1][0],
            "the observed cell is the brightest"
        );
    }

    /// Defect: a moving unit's new cells appear at once (popping) instead of over time.
    #[test]
    fn a_new_observed_cell_fades_in_over_several_frames_on_both_images() {
        let mut app = app_with(Some(knowledge(1, 0b0000_0001, 0b0000_0001)));
        frame(&mut app, 0.0);
        let world = app.world().resource::<FogField>().world.clone().unwrap();
        let minimap = app.world().resource::<FogField>().minimap.clone().unwrap();
        let before = texels(&app, &world)[3][0];
        let before_alpha = texels(&app, &minimap)[3][3];
        // The unit moves: cells 2 and 3 become observed.
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            state.replica.as_mut().unwrap().knowledge =
                Some(Arc::new(knowledge(2, 0b0000_1100, 0b0000_1101)));
        }
        frame(&mut app, 1.0 / 60.0);
        let first = texels(&app, &world)[3][0];
        let first_alpha = texels(&app, &minimap)[3][3];
        assert!(first > before, "fade starts at once");
        assert!(first < 128, "no pop: {first}");
        assert!(first_alpha < before_alpha, "the minimap fades too");
        for _ in 0..120 {
            frame(&mut app, 1.0 / 60.0);
        }
        let target = soften(
            &coverage_field(&knowledge(2, 0b0000_1100, 0b0000_1101)),
            4,
            2,
        );
        let field = app.world().resource::<FogField>();
        assert_eq!(field.current(), field.target());
        assert_eq!(field.target(), target.as_slice());
        let end = texels(&app, &world)[3][0];
        assert_eq!(end, world_texel(target[3])[0]);
    }

    /// Defect: a small change still blends and uploads every row of a big grid.
    #[test]
    fn only_the_changed_rows_are_blended_and_written() {
        let rows = |a: &[Cell], b: &[Cell]| changed_rows(a, b, 3);
        let on = Cell {
            observed: 1.0,
            explored: 1.0,
        };
        let a = vec![Cell::default(); 12];
        let mut b = a.clone();
        assert_eq!(rows(&a, &b), None);
        b[4] = on;
        b[10] = on;
        assert_eq!(rows(&a, &b), Some((1, 3)));
        b = a.clone();
        b[7] = on;
        assert_eq!(rows(&a, &b), Some((2, 2)));
    }

    /// Defect: a new tick with the same cell bits rebuilds and re-uploads the texture.
    #[test]
    fn a_new_tick_with_the_same_cells_changes_nothing() {
        let mut app = app_with(Some(knowledge(1, 0b0000_0100, 0b0000_0100)));
        frame(&mut app, 0.0);
        let world = app.world().resource::<FogField>().world.clone().unwrap();
        frame(&mut app, 1.0);
        let stamp = app
            .world()
            .resource::<Assets<Image>>()
            .get(&world)
            .unwrap()
            .data
            .clone();
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            state.replica.as_mut().unwrap().knowledge =
                Some(Arc::new(knowledge(2, 0b0000_0100, 0b0000_0100)));
        }
        frame(&mut app, 1.0 / 60.0);
        assert_eq!(
            app.world()
                .resource::<Assets<Image>>()
                .get(&world)
                .unwrap()
                .data,
            stamp
        );
        assert!(!app.world().resource::<FogField>().current().is_empty());
    }

    /// Defect: the field outlives the knowledge, so a client with no knowledge still shades.
    #[test]
    fn no_knowledge_clears_the_field() {
        let mut app = app_with(Some(knowledge(1, 1, 1)));
        frame(&mut app, 0.0);
        assert!(app.world().resource::<FogField>().world.is_some());
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            state.replica.as_mut().unwrap().knowledge = None;
        }
        frame(&mut app, 0.0);
        let field = app.world().resource::<FogField>();
        assert!(field.world.is_none() && field.minimap.is_none());
        assert_eq!(field.grid, Vec4::ZERO);
    }
}
