//! Plateau top faces and exposed walls. Mesh tiling never changes authored cells.
use super::store::{Layout, PermittedTerrain};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use turts_mod_api::{TerrainCell, TerrainRect};

/// Bound one upload independently of an author's logical chunk size.
const TILE_CELLS: u32 = 16;

pub fn tiles(layout: &Layout, chunk: TerrainCell) -> Vec<TerrainRect> {
    if chunk.x >= layout.chunk_columns() || chunk.y >= layout.chunk_rows() {
        return vec![];
    }
    let min = TerrainCell {
        x: chunk.x * layout.chunk_width,
        y: chunk.y * layout.chunk_width,
    };
    let max = TerrainCell {
        x: min
            .x
            .saturating_add(layout.chunk_width)
            .min(layout.grid.columns),
        y: min
            .y
            .saturating_add(layout.chunk_width)
            .min(layout.grid.rows),
    };
    let mut result = Vec::new();
    for y in (min.y..max.y).step_by(TILE_CELLS as usize) {
        for x in (min.x..max.x).step_by(TILE_CELLS as usize) {
            result.push(TerrainRect {
                min: TerrainCell { x, y },
                max: TerrainCell {
                    x: (x + TILE_CELLS).min(max.x),
                    y: (y + TILE_CELLS).min(max.y),
                },
            });
        }
    }
    result
}

/// How the wall faces look (API 0.2.37). The wall of a cell is the vertical face between it and a lower
/// neighbour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallLook {
    /// The side of one image tile on the wall, in metres. The image maps by the distance along the
    /// wall and by the height, so it never smears.
    pub tile_size: f32,
    /// True: the wall has its own material (`ground.cliff`, or the engine rock), so the vertex colour is
    /// white. False: the wall has the material of the cell tops and its colour (the old look).
    pub own_material: bool,
    /// How dark the wall is at its foot, from 0 to 1, and the height over which it fades out.
    pub foot_shade: f32,
    pub foot_height: f32,
    /// API 0.2.38: how dark the top edge of the wall is, from 0 to 1, and the height over which the dark fades
    /// out below the edge. The rim breaks the straight box look of a cliff: the eye finds the edge of the plateau.
    pub rim_shade: f32,
    pub rim_height: f32,
    /// API 0.2.38: the wall is not vertical. Its foot leans out over the lower ground by this many metres for each metre
    /// of height, at most `skirt_cap` metres (0: a vertical wall). The cell edges of the simulation do not change.
    pub skirt_per_height: f32,
    pub skirt_cap: f32,
    /// API 0.2.38: the most that a point of the top edge of the wall is lifted, in metres (a rough edge).
    pub top_jitter: f32,
}

impl WallLook {
    /// The rim that the engine gives every wall with its own material: 30 percent darker at the edge, fading out
    /// over 0.4 m. (Shipped RTS games shade a cliff edge the same way, with a dark lip or an ambient occlusion
    /// line; the cost here is two more rows of vertices on each wall.)
    pub const RIM_SHADE: f32 = 0.3;
    pub const RIM_HEIGHT: f32 = 0.4;
    /// The lean of the wall: 0.55 m of run for each metre of height is a face of about 61 degrees from the level; the run is cut
    /// at 1.6 m, so that the skirt of a tall wall covers less than one cell of the lower ground (the keep-out of the decoration does not know the skirt; the
    /// build overlay paints on it, see `ground.wesl`).
    pub const SKIRT_PER_HEIGHT: f32 = 0.55;
    pub const SKIRT_CAP: f32 = 1.6;
    pub const TOP_JITTER: f32 = 0.12;
    /// The lip of the cell top along a height edge: the width, and how dark it is at the edge.
    pub const LIP_WIDTH: f32 = 1.2;
    pub const LIP_DARK: f32 = 0.5;
    /// The shade on the lower ground at the foot of a wall: the widest reach, and how dark it is at the foot.
    pub const FOOT_REACH: f32 = 3.5;
    pub const FOOT_DARK: f32 = 0.6;
}

/// The two meshes of one tile: the cell tops, and the walls (none when no wall stands in the tile).
pub struct Tile {
    pub tops: Mesh,
    pub walls: Option<Mesh>,
}

/// The heights of the four corners of a cell, in the order of the mesh. A cell outside the grid is the floor. \`None\`
/// when the cell is inside the grid and unknown.
fn cell_corners(terrain: &PermittedTerrain, x: i64, y: i64) -> Option<[f32; 4]> {
    if x < 0
        || y < 0
        || x >= i64::from(terrain.layout.grid.columns)
        || y >= i64::from(terrain.layout.grid.rows)
    {
        let floor = terrain.layout.elevation_height(terrain.layout.grid.floor);
        return Some([floor; 4]);
    }
    terrain.geometry.corner_heights(TerrainCell {
        x: x as u32,
        y: y as u32,
    })
}

/// One wall: the vertical face between a cell and a lower neighbour (a face that leans, API 0.2.38: see
/// \`WallLook::skirt_per_height\`). \`a\` and \`b\` are the two ends of the cell edge in the plan, in the order of the wall
/// quad (low A, low B, top B, top A); \`out\` is the plan direction to the lower neighbour.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WallEdge {
    a: [f32; 2],
    b: [f32; 2],
    out: [f32; 2],
    top: [f32; 2],
    low: [f32; 2],
}
impl WallEdge {
    fn height(&self) -> f32 {
        ((self.top[0] - self.low[0]) + (self.top[1] - self.low[1])) / 2.
    }
}

/// The wall of \`cell\` on the side (\`dx\`, \`dy\`), or \`None\` when the cell is not higher there. A wall stands where the cell
/// is higher at one end and not lower at the other; the floor outside the grid counts as the neighbour.
fn wall_edge(
    terrain: &PermittedTerrain,
    high: [f32; 4],
    cell: (i64, i64),
    (dx, dy): (i64, i64),
) -> Option<WallEdge> {
    let width = terrain.layout.cell_width();
    let (x0, x1, z0, z1) = (
        cell.0 as f32 * width,
        (cell.0 + 1) as f32 * width,
        cell.1 as f32 * width,
        (cell.1 + 1) as f32 * width,
    );
    let neighbour = cell_corners(terrain, cell.0 + dx, cell.1 + dy)?;
    // The heights at the two ends (A, B) of the shared edge. The corner order is (x0, z0), (x0, z1), (x1, z1), (x1, z0).
    let (top_a, top_b, low_a, low_b) = match (dx, dy) {
        (-1, 0) => (high[0], high[1], neighbour[3], neighbour[2]),
        (1, 0) => (high[2], high[3], neighbour[1], neighbour[0]),
        (0, -1) => (high[3], high[0], neighbour[2], neighbour[1]),
        _ => (high[1], high[2], neighbour[0], neighbour[3]),
    };
    if top_a < low_a || top_b < low_b || (top_a == low_a && top_b == low_b) {
        return None;
    }
    let (a, b) = match (dx, dy) {
        (-1, 0) => ([x0, z0], [x0, z1]),
        (1, 0) => ([x1, z1], [x1, z0]),
        (0, -1) => ([x1, z0], [x0, z0]),
        _ => ([x0, z1], [x1, z1]),
    };
    Some(WallEdge {
        a,
        b,
        out: [dx as f32, dy as f32],
        top: [top_a, top_b],
        low: [low_a, low_b],
    })
}

/// Test hook (API 0.2.38): switches the new looks of the walls and the cell tops off one by one, to take pictures from one camera:
/// the web page address has `?terrain_look_off=skirt,jitter,lip,foot,tint` (any of the five). A native build reads
/// the environment variable `TURTS_TERRAIN_LOOK_OFF` the same way. With nothing off, every look is on. The mask is read when
/// the client starts and never changes.
pub static LOOK_OFF: AtomicU32 = AtomicU32::new(0);
pub const OFF_SKIRT: u32 = 1;
pub const OFF_JITTER: u32 = 2;
pub const OFF_LIP: u32 = 4;
pub const OFF_FOOT: u32 = 8;
pub const OFF_TINT: u32 = 16;
/// A picture probe: the cell tops of a map with its own wall material are written in red, to see whether the vertex colour
/// reaches the screen.
pub const PROBE_RED: u32 = 32;

/// The mask of the words of a list `skirt,lip`; a word that is not one of the five is ignored.
pub fn look_off_mask(list: &str) -> u32 {
    list.split(',').fold(0, |mask, word| {
        mask | match word.trim() {
            "skirt" => OFF_SKIRT,
            "jitter" => OFF_JITTER,
            "lip" => OFF_LIP,
            "foot" => OFF_FOOT,
            "tint" => OFF_TINT,
            "probe" => PROBE_RED,
            _ => 0,
        }
    })
}

/// Read the test hook once, at the start of the client.
pub fn read_look_off() {
    #[cfg(target_family = "wasm")]
    let list = web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|q| {
            q.trim_start_matches('?')
                .split('&')
                .find_map(|v| v.strip_prefix("terrain_look_off=").map(str::to_string))
        });
    #[cfg(not(target_family = "wasm"))]
    let list = std::env::var("TURTS_TERRAIN_LOOK_OFF").ok();
    if let Some(list) = list {
        LOOK_OFF.store(look_off_mask(&list), Ordering::Relaxed);
    }
}

fn look_off(bit: u32) -> bool {
    LOOK_OFF.load(Ordering::Relaxed) & bit != 0
}

const SIDES: [(i64, i64); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// A hash from 0 to 1 of a place of the plan, rounded to 2 cm, so that two walls that meet at a corner agree.
fn place_hash(x: f32, z: f32) -> f32 {
    let (qx, qz) = (
        (x * 50.).round() as i32 as u32,
        (z * 50.).round() as i32 as u32,
    );
    let mut h = qx.wrapping_mul(0x9E37_79B1) ^ qz.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The distance from the point \`p\` to the segment \`a\` to \`b\`, in the plan.
fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (ab, ap) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let length2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if length2 > 0. {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / length2).clamp(0., 1.)
    } else {
        0.
    };
    ((ap[0] - ab[0] * t).powi(2) + (ap[1] - ab[1] * t).powi(2)).sqrt()
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// API 0.2.38: the colour factor of a point of a cell top at the height \`h\`. (1) The tint by height: higher ground is a
/// little lighter and warmer, low ground (a river bed) is darker and colder, so that a plateau differs from the plain also where
/// no wall shows. (2) The lip: the top is darker, and a little rough, along every height edge (the rim of a plateau, also the
/// sides and the back that the camera sees no wall of). (3) The shade at the foot: the lower ground is darker along the foot of a
/// wall (the ambient occlusion that a shipped game paints there), wider and stronger at a taller wall.
/// \`walls\` are the walls near the point.
fn top_shade(p: [f32; 2], h: f32, walls: &[WallEdge]) -> [f32; 3] {
    let k = if look_off(OFF_TINT) {
        0.
    } else {
        (h / 6.).clamp(-1., 1.)
    };
    let cool = 1. + 0.14 * k.min(0.);
    let mut factor = [
        (1. + 0.16 * k) * cool,
        (1. + 0.10 * k) * cool,
        (1. - 0.05 * k) * (1. + 0.06 * (-k).clamp(0., 1.)) * cool,
    ];
    let (mut lip, mut foot) = (0.0_f32, 0.0_f32);
    for wall in walls {
        let d = segment_distance(p, wall.a, wall.b);
        let middle = (wall.top[0] + wall.top[1] + wall.low[0] + wall.low[1]) / 4.;
        if h >= middle {
            if look_off(OFF_LIP) {
                continue;
            }
            lip = lip.max(1. - smoothstep(0., WallLook::LIP_WIDTH, d));
        } else {
            if look_off(OFF_FOOT) {
                continue;
            }
            let height = wall.height();
            let reach = (0.5 * height + 0.8).clamp(1.2, WallLook::FOOT_REACH);
            let strength = (height / 4.).clamp(0.4, 1.);
            let near = 1. - smoothstep(0., reach, d);
            foot = foot.max(strength * near * near);
        }
    }
    // The lip is rough: the dark changes by a third from one point to the next.
    let rough = 0.75 + 0.5 * place_hash(p[0] * 2., p[1] * 2.);
    let shade = (1. - WallLook::LIP_DARK * lip * rough) * (1. - WallLook::FOOT_DARK * foot);
    for channel in &mut factor {
        *channel *= shade;
    }
    factor
}

/// Materials are the canonical dictionary's linear RGBA colors. Unknown cells use
/// public map appearance, never a geological material chosen from generation rules.
pub fn build(
    terrain: &PermittedTerrain,
    rect: TerrainRect,
    materials: &[[f32; 4]],
    initial_color: [f32; 4],
    tile_size: f32,
    walls: WallLook,
) -> Option<Tile> {
    if rect.min.x >= rect.max.x
        || rect.min.y >= rect.max.y
        || rect.max.x > terrain.layout.grid.columns
        || rect.max.y > terrain.layout.grid.rows
        || rect.max.x - rect.min.x > TILE_CELLS
        || rect.max.y - rect.min.y > TILE_CELLS
        || !tile_size.is_finite()
        || tile_size <= 0.
    {
        return None;
    }
    let mut tops = Faces::default();
    let mut wall_faces = Faces::default();
    let mut walls = walls;
    if look_off(OFF_SKIRT) {
        walls.skirt_per_height = 0.;
    }
    if look_off(OFF_JITTER) {
        walls.top_jitter = 0.;
    }
    let width = terrain.layout.cell_width();
    // The walls near the tile (the cells of the tile and 3 cells around it): the lip and the shade at the foot of a wall
    // reach over the edge of the tile, and the two tiles that share the edge must agree.
    let mut near_walls: Vec<WallEdge> = Vec::new();
    let mut near_cells: HashSet<(i64, i64)> = HashSet::new();
    if walls.own_material {
        let margin = 3;
        for y in (i64::from(rect.min.y) - margin)..(i64::from(rect.max.y) + margin) {
            for x in (i64::from(rect.min.x) - margin)..(i64::from(rect.max.x) + margin) {
                if x < 0
                    || y < 0
                    || x >= i64::from(terrain.layout.grid.columns)
                    || y >= i64::from(terrain.layout.grid.rows)
                {
                    continue;
                }
                let Some(high) = cell_corners(terrain, x, y) else {
                    continue;
                };
                for side in SIDES {
                    if let Some(edge) = wall_edge(terrain, high, (x, y), side) {
                        near_walls.push(edge);
                        // The cells that the lip or the shade reaches: 2 cells around the cell of the wall.
                        for ny in (y - 2)..=(y + 2) {
                            for nx in (x - 2)..=(x + 2) {
                                near_cells.insert((nx, ny));
                            }
                        }
                    }
                }
            }
        }
    }
    for y in rect.min.y..rect.max.y {
        for x in rect.min.x..rect.max.x {
            let cell = TerrainCell { x, y };
            terrain.elevation(cell)?;
            let high = cell_corners(terrain, i64::from(x), i64::from(y))?;
            let (x0, z0) = (x as f32 * width, y as f32 * width);
            let mut color = terrain
                .surfaces
                .get(&cell)
                .and_then(|row| row.material)
                .and_then(|material| materials.get(material.0 as usize))
                .copied()
                .unwrap_or(initial_color);
            if terrain.surfaces.get(&cell).is_some_and(|row| !row.current) {
                let gray = (color[0] + color[1] + color[2]) / 3.;
                for channel in &mut color[..3] {
                    *channel = *channel * 0.35 + gray * 0.65;
                }
            }
            // A flat cell has the exact normal (0, 1, 0); a slope has the normal of its plane.
            let normal = if high.iter().all(|h| *h == high[0]) {
                [0., 1., 0.]
            } else {
                let a = Vec3::new(0., high[1] - high[0], width);
                let b = Vec3::new(width, high[3] - high[0], 0.);
                a.cross(b).normalize_or_zero().to_array()
            };
            // The height at the fractions (u, v) of the cell, along x and along z: a plane for a flat cell and a ramp cell.
            let height_at = |u: f32, v: f32| {
                (1. - u) * (1. - v) * high[0]
                    + (1. - u) * v * high[1]
                    + u * v * high[2]
                    + u * (1. - v) * high[3]
            };
            // A cell near a wall is cut into 4 by 4 pieces, so that the shade can change over it; the others are one quad.
            let pieces: u32 = if near_cells.contains(&(i64::from(x), i64::from(y))) {
                4
            } else {
                1
            };
            for j in 0..pieces {
                for i in 0..pieces {
                    let (u0, u1) = (i as f32 / pieces as f32, (i + 1) as f32 / pieces as f32);
                    let (v0, v1) = (j as f32 / pieces as f32, (j + 1) as f32 / pieces as f32);
                    let corners = [(u0, v0), (u0, v1), (u1, v1), (u1, v0)];
                    let points =
                        corners.map(|(u, v)| [x0 + u * width, height_at(u, v), z0 + v * width]);
                    let colours = points.map(|p| {
                        if walls.own_material {
                            // The colour of the cell does not go into the vertex colour of a map with its own wall material:
                            // the ground layers set the colour, and the vertex colour only shades it (API 0.2.38).
                            let f = top_shade([p[0], p[2]], p[1], &near_walls);
                            if look_off(PROBE_RED) {
                                return [2., 0.1, 0.1, color[3]];
                            }
                            [f[0], f[1], f[2], color[3]]
                        } else {
                            color
                        }
                    });
                    tops.quad_coloured(
                        points,
                        normal,
                        colours,
                        points.map(|p| [p[0], p[2]]),
                        tile_size,
                    );
                }
            }
            // A wall belongs to its higher cell. The adjacent chunk samples the same
            // permitted neighbor, so neither cracks nor duplicate faces are introduced.
            // The heights of the two ends of the edge come from the cell and from the neighbour,
            // so a wall beside a ramp is a triangle or a trapezoid that follows the slope.
            for side in SIDES {
                let (nx, ny) = (i64::from(x) + side.0, i64::from(y) + side.1);
                let inside = nx >= 0
                    && ny >= 0
                    && nx < i64::from(terrain.layout.grid.columns)
                    && ny < i64::from(terrain.layout.grid.rows);
                if inside {
                    terrain.elevation(TerrainCell {
                        x: nx as u32,
                        y: ny as u32,
                    })?;
                }
                let Some(edge) = wall_edge(terrain, high, (i64::from(x), i64::from(y)), side)
                else {
                    continue;
                };
                if walls.own_material {
                    skirt_bands(&mut wall_faces, &edge, walls);
                } else {
                    // The old look: one vertical quad with the colour of the cell, mapped like the cell tops.
                    let points = [
                        [edge.a[0], edge.low[0], edge.a[1]],
                        [edge.b[0], edge.low[1], edge.b[1]],
                        [edge.b[0], edge.top[1], edge.b[1]],
                        [edge.a[0], edge.top[0], edge.a[1]],
                    ];
                    let normal = [edge.out[0], 0., edge.out[1]];
                    let uvs = points.map(|p| [if side.0 == 0 { p[0] } else { p[2] }, p[1]]);
                    wall_faces.quad_coloured(points, normal, [color; 4], uvs, tile_size);
                }
            }
            if walls.own_material && walls.skirt_per_height > 0. {
                corner_fills(
                    terrain,
                    &mut wall_faces,
                    high,
                    (i64::from(x), i64::from(y)),
                    walls,
                );
            }
        }
    }
    let tops = tops.into_mesh(true)?;
    let walls = if wall_faces.indices.is_empty() {
        None
    } else {
        Some(wall_faces.into_mesh(true)?)
    };
    Some(Tile { tops, walls })
}

/// The shade of a point of a wall that stands \`d\` metres above the foot, on a wall of \`height\` metres: 1 is no
/// shade. The foot shade is the strongest at the foot and fades out over \`foot_height\` metres; the rim shade
/// is the strongest at the top edge and fades out over \`rim_height\` metres below it.
fn band_shade(d: f32, height: f32, look: WallLook) -> f32 {
    let foot = if look.foot_shade > 0. && look.foot_height > 0. {
        1. - look.foot_shade * (1. - d / look.foot_height).clamp(0., 1.)
    } else {
        1.
    };
    let rim = if look.rim_shade > 0. && look.rim_height > 0. {
        1. - look.rim_shade * (1. - (height - d) / look.rim_height).clamp(0., 1.)
    } else {
        1.
    };
    foot * rim
}

/// The way that the foot of a wall of \`height\` metres leans out over the lower ground, in metres (API 0.2.38).
fn skirt_run(height: f32, look: WallLook) -> f32 {
    (height * look.skirt_per_height).min(look.skirt_cap).max(0.)
}

/// The columns that a wall is cut into along its length, so that its top edge can be rough.
const WALL_COLUMNS: usize = 4;

/// A wall with its own material (API 0.2.38): a skirt that leans out at its foot over the lower cells (the cell edges of the
/// simulation do not change), as bands from the foot to the top: the foot band (dark to clear over \`foot_height\`), the
/// middle band (clear) and the rim band (clear to dark over \`rim_height\`). The shade is a vertex colour, so each band is
/// its own quad: a gradient over one quad of a wall of 3 m would run over the whole height, not over the foot. The wall
/// is cut into [\`WALL_COLUMNS\`] along its length, and the top row of the columns is lifted by up to \`top_jitter\`
/// metres (the same lift at the same place of the plan), so that the top is no ruler line. A band whose two ends have
/// no height is not written.
fn skirt_bands(faces: &mut Faces, edge: &WallEdge, look: WallLook) {
    // The four rows of one end, from the foot: the point, the shade and the normal of the leaning face.
    let rows = |at: [f32; 2], top: f32, low: f32| -> [([f32; 3], f32, Vec3); 4] {
        let height = top - low;
        let run = skirt_run(height, look);
        let out = Vec3::new(edge.out[0], 0., edge.out[1]);
        let normal = if height > 0. {
            (out * height + Vec3::Y * run).normalize()
        } else {
            out
        };
        let foot = look.foot_height.min(height);
        let rim = (height - look.rim_height).max(foot);
        [0., foot, rim, height].map(|d| {
            let lean = if height > 0. {
                run * (1. - d / height)
            } else {
                0.
            };
            (
                [
                    at[0] + edge.out[0] * lean,
                    low + d,
                    at[1] + edge.out[1] * lean,
                ],
                band_shade(d, height, look),
                normal,
            )
        })
    };
    let a = rows(edge.a, edge.top[0], edge.low[0]);
    let b = rows(edge.b, edge.top[1], edge.low[1]);
    let along_x = edge.out[0] == 0.;
    let point = |k: usize, t: f32| -> ([f32; 3], f32, Vec3) {
        let mix = |p: f32, q: f32| p + (q - p) * t;
        let mut position = [
            mix(a[k].0[0], b[k].0[0]),
            mix(a[k].0[1], b[k].0[1]),
            mix(a[k].0[2], b[k].0[2]),
        ];
        // The top row (and half of the rim row) is lifted by a hash of the place of the plan.
        let lift = look.top_jitter * place_hash(position[0], position[2]);
        match k {
            3 => position[1] += lift,
            2 => position[1] += 0.5 * lift,
            _ => {}
        }
        (
            position,
            mix(a[k].1, b[k].1),
            a[k].2.lerp(b[k].2, t).normalize(),
        )
    };
    for column in 0..WALL_COLUMNS {
        let (t0, t1) = (
            column as f32 / WALL_COLUMNS as f32,
            (column + 1) as f32 / WALL_COLUMNS as f32,
        );
        for k in 0..3 {
            if a[k].0 == a[k + 1].0 && b[k].0 == b[k + 1].0 {
                continue;
            }
            let corners = [
                point(k, t0),
                point(k, t1),
                point(k + 1, t1),
                point(k + 1, t0),
            ];
            let uv = |p: [f32; 3]| [if along_x { p[0] } else { p[2] }, p[1]];
            let first = faces.positions.len() as u32;
            for (position, shade, normal) in corners {
                faces.positions.push(position);
                faces.normals.push(normal.to_array());
                faces.colors.push([shade, shade, shade, 1.]);
                let uv = uv(position);
                faces
                    .uvs
                    .push([uv[0] / look.tile_size, uv[1] / look.tile_size]);
            }
            faces
                .indices
                .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
        }
    }
}

/// The corners of a plateau where two walls meet at a right angle (API 0.2.38): the two leaning faces leave a wedge open at the
/// corner, and this writes the triangle that closes it. Only a convex corner (the two neighbours and the diagonal cell are lower).
fn corner_fills(
    terrain: &PermittedTerrain,
    faces: &mut Faces,
    high: [f32; 4],
    cell: (i64, i64),
    look: WallLook,
) {
    for (sx, sz, index) in [(-1, -1, 0), (-1, 1, 1), (1, 1, 2), (1, -1, 3)] {
        let (Some(wall_x), Some(wall_z)) = (
            wall_edge(terrain, high, cell, (sx, 0)),
            wall_edge(terrain, high, cell, (0, sz)),
        ) else {
            continue;
        };
        let Some(diagonal) = cell_corners(terrain, cell.0 + sx, cell.1 + sz) else {
            continue;
        };
        let top = high[index];
        if diagonal.iter().any(|h| *h >= top) {
            continue;
        }
        // The end of each wall at this corner.
        let width = terrain.layout.cell_width();
        let corner = [
            (cell.0 + i64::from(sx > 0)) as f32 * width,
            (cell.1 + i64::from(sz > 0)) as f32 * width,
        ];
        let end = |wall: &WallEdge| {
            let at_a = (wall.a[0] - corner[0]).abs() < 1e-3 && (wall.a[1] - corner[1]).abs() < 1e-3;
            if at_a {
                (wall.top[0], wall.low[0])
            } else {
                (wall.top[1], wall.low[1])
            }
        };
        let (top_x, low_x) = end(&wall_x);
        let (top_z, low_z) = end(&wall_z);
        let run_x = skirt_run(top_x - low_x, look);
        let run_z = skirt_run(top_z - low_z, look);
        let p0 = [corner[0], top, corner[1]];
        let p1 = [corner[0] + sx as f32 * run_x, low_x, corner[1]];
        let p2 = [corner[0], low_z, corner[1] + sz as f32 * run_z];
        let outward = Vec3::new(sx as f32, 1., sz as f32);
        let mut normal = (Vec3::from(p1) - Vec3::from(p0))
            .cross(Vec3::from(p2) - Vec3::from(p0))
            .normalize_or_zero();
        let (mut q1, mut q2) = (p1, p2);
        if normal.dot(outward) < 0. {
            normal = -normal;
            std::mem::swap(&mut q1, &mut q2);
        }
        let rim = band_shade(top - low_x.min(low_z), top - low_x.min(low_z), look);
        let foot = band_shade(0., top - low_x.min(low_z), look);
        let first = faces.positions.len() as u32;
        for (p, shade) in [(p0, rim), (q1, foot), (q2, foot)] {
            faces.positions.push(p);
            faces.normals.push(normal.to_array());
            faces.colors.push([shade, shade, shade, 1.]);
            faces
                .uvs
                .push([(p[0] + p[2]) / look.tile_size, p[1] / look.tile_size]);
        }
        faces.indices.extend([first, first + 1, first + 2]);
    }
}

#[derive(Default)]
struct Faces {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}
impl Faces {
    fn quad(
        &mut self,
        points: [[f32; 3]; 4],
        normal: [f32; 3],
        color: [f32; 4],
        uvs: [[f32; 2]; 4],
        tile_size: f32,
    ) {
        self.quad_coloured(points, normal, [color; 4], uvs, tile_size);
    }
    fn quad_coloured(
        &mut self,
        points: [[f32; 3]; 4],
        normal: [f32; 3],
        colors: [[f32; 4]; 4],
        uvs: [[f32; 2]; 4],
        tile_size: f32,
    ) {
        let first = self.positions.len() as u32;
        self.positions.extend(points);
        self.normals.extend([normal; 4]);
        self.colors.extend(colors);
        self.uvs
            .extend(uvs.map(|uv| [uv[0] / tile_size, uv[1] / tile_size]));
        self.indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    /// The mesh of the faces. `None` when the tangents cannot be made.
    fn into_mesh(self, tangents: bool) -> Option<Mesh> {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices));
        if tangents {
            mesh.generate_tangents().ok()?;
        }
        Some(mesh)
    }
}

/// Keep authored landscape margins without drawing a flat plane through cuts.
/// No margin face overlaps a playable terrain cell.
pub(crate) fn margin(layout: &Layout, margin: f32, tile_size: f32, color: [f32; 4]) -> Mesh {
    let mut data = Faces::default();
    if margin.is_finite() && margin > 0. && tile_size.is_finite() && tile_size > 0. {
        let width = layout.grid.columns as f32 * layout.cell_width();
        let depth = layout.grid.rows as f32 * layout.cell_width();
        let height = layout.elevation_height(layout.grid.floor);
        for (x0, x1, z0, z1) in [
            (-margin, 0., -margin, depth + margin),
            (width, width + margin, -margin, depth + margin),
            (0., width, -margin, 0.),
            (0., width, depth, depth + margin),
        ] {
            data.quad(
                [
                    [x0, height, z0],
                    [x0, height, z1],
                    [x1, height, z1],
                    [x1, height, z0],
                ],
                [0., 1., 0.],
                color,
                [[x0, z0], [x0, z1], [x1, z1], [x1, z0]],
                tile_size,
            );
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
    .with_inserted_indices(Indices::U32(data.indices));
    let _ = mesh.generate_tangents();
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::ramp::tests::relief;

    const LOOK: WallLook = WallLook {
        tile_size: 4.0,
        own_material: true,
        foot_shade: 0.5,
        foot_height: 1.0,
        rim_shade: 0.0,
        rim_height: 0.4,
        skirt_per_height: 0.0,
        skirt_cap: 0.0,
        top_jitter: 0.0,
    };

    fn build_all(ramp: bool, look: WallLook) -> Tile {
        let terrain = relief(ramp);
        let rect = TerrainRect {
            min: TerrainCell { x: 0, y: 0 },
            max: TerrainCell { x: 8, y: 6 },
        };
        build(&terrain, rect, &[], [1.; 4], 1.0, look).unwrap()
    }

    fn positions(mesh: &Mesh) -> Vec<[f32; 3]> {
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
            .to_vec()
    }
    fn normals(mesh: &Mesh) -> Vec<[f32; 3]> {
        match mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x3(values) => values.clone(),
            _ => panic!("normals"),
        }
    }

    /// The vertical faces that face east or west at the given x, on the rows 1 to 3 (z from 2 m to 8 m),
    /// the rows of the landing.
    /// A wall is written as bands from the foot to the top, in columns along it (API 0.2.38): the faces are counted by the
    /// row of cells that they lie in, so that the bands and the columns of one wall count once.
    fn side_faces_at(walls: &Mesh, x: f32) -> usize {
        positions(walls)
            .chunks(4)
            .zip(normals(walls).chunks(4))
            .filter(|(quad, n)| {
                n[0][0].abs() == 1.0 && quad.iter().all(|p| p[0] == x && p[2] >= 2.0 && p[2] <= 8.0)
            })
            // The row of cells (2 m) that the quad lies in: the columns of one wall count once.
            .map(|(quad, _)| {
                (quad.iter().map(|p| p[2]).fold(f32::MAX, f32::min) / 2.0).floor() as i32
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }

    /// Red when a ramp keeps its steps: the old mesh has a wall of 1 m at x = 6 m (plateau to landing) and at
    /// x = 10 m (landing to low ground) on the rows 1 to 3 (3 cells each). With the ramp there is no vertical
    /// face inside the slope or at its two ends, because the slope meets the cells outside it. (The rows 0, 4
    /// and 5 are not the ramp: the plateau keeps its cliff of 2 m there.)
    #[test]
    fn a_ramp_has_no_wall_inside_the_slope_and_steps_have() {
        let steps = build_all(false, LOOK);
        let walls = steps.walls.as_ref().unwrap();
        for x in [6.0, 10.0] {
            assert_eq!(side_faces_at(walls, x), 3, "steps: x = {x}");
        }
        let slope = build_all(true, LOOK);
        let walls = slope.walls.as_ref().unwrap();
        for x in [6.0, 8.0, 10.0] {
            assert_eq!(side_faces_at(walls, x), 0, "ramp: x = {x}");
        }
        // The two long sides of the ramp (z = 2 m and z = 8 m, facing north and south) have a wall that
        // follows the slope: its top is 2 m at the plateau end and 0 m at the other end (a triangle).
        let tops: Vec<f32> = positions(walls)
            .chunks(4)
            .zip(normals(walls).chunks(4))
            .filter(|(quad, n)| {
                n[0][2].abs() == 1.0
                    && quad.iter().all(|p| p[2] == 2.0)
                    && quad[0][0] >= 6.0
                    && quad[0][0] < 10.0
            })
            .flat_map(|(quad, _)| quad.iter().map(|p| p[1]).collect::<Vec<_>>())
            .collect();
        assert!(tops.iter().any(|h| (*h - 2.0).abs() < 1e-6), "{tops:?}");
        assert!(tops.iter().any(|h| h.abs() < 1e-6), "{tops:?}");
    }

    /// Red when the tops of a ramp cell stay flat, or its normal stays up.
    #[test]
    fn the_top_of_a_ramp_cell_is_a_tilted_plane() {
        let slope = build_all(true, LOOK);
        let (positions, normals) = (positions(&slope.tops), normals(&slope.tops));
        // The cell (4, 2): x from 8 m to 10 m, z from 4 m to 6 m.
        let quad = positions
            .chunks(4)
            .zip(normals.chunks(4))
            .find(|(quad, _)| quad[0][0] == 8.0 && quad[0][2] == 4.0)
            .unwrap();
        assert_eq!(
            quad.0.iter().map(|p| p[1]).collect::<Vec<_>>(),
            // The cell is cut in pieces of 0.5 m (API 0.2.38: it is near a wall): the first piece runs from 8 m to 8.5 m.
            [1.0, 1.0, 0.75, 0.75]
        );
        let normal = quad.1[0];
        assert!(
            normal[0] > 0.2 && normal[1] < 0.99 && normal[1] > 0.5,
            "{normal:?}"
        );
        assert!(
            (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2] - 1.0).abs()
                < 1e-5
        );
    }

    /// The shade of the vertices of the wall of 2 m between the plateau (columns 0 to 2) and the low ground, at the
    /// edge x = 6 m of the row 0 (z from 0 to 2 m), by height: the foot is dark, the middle is clear, the rim is dark.
    fn shade_by_height(walls: &Mesh) -> Vec<(f32, f32)> {
        let colours = match walls.attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("colours"),
        };
        let mut found: Vec<(f32, f32)> = Vec::new();
        for (quad, shade) in positions(walls).chunks(4).zip(colours.chunks(4)) {
            // The bands of the wall of the row 0 only (its vertices at z = 2 m are also the ends of the wall
            // of the row 1, which stands lower).
            if quad.iter().all(|p| p[0] == 6.0 && p[2] <= 2.0) {
                found.extend(quad.iter().zip(shade).map(|(p, c)| (p[1], c[0])));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.dedup();
        found
    }

    /// Red when the shade of the foot runs over the whole wall (the old mesh: one quad per wall, so the middle of
    /// a wall of 2 m was at 0.75 and not clear), when the foot is not dark, when the rim is missing, or when the walls
    /// of the old look (the material of the cell tops) are dropped.
    #[test]
    fn a_wall_with_its_own_material_has_a_dark_foot_a_clear_middle_and_a_dark_rim() {
        let own = build_all(
            false,
            WallLook {
                rim_shade: 0.3,
                ..LOOK
            },
        );
        let walls = own.walls.unwrap();
        // Foot shade 0.5 over 1 m, rim shade 0.3 over the top 0.4 m: rows at 0, 1.0, 1.6 and 2.0 m.
        let rows = shade_by_height(&walls);
        let shade_at = |height: f32| {
            rows.iter()
                .find(|(h, _)| (*h - height).abs() < 1e-5)
                .unwrap_or_else(|| panic!("no row at {height}: {rows:?}"))
                .1
        };
        assert!((shade_at(0.0) - 0.5).abs() < 1e-5, "{rows:?}");
        assert!((shade_at(1.0) - 1.0).abs() < 1e-5, "{rows:?}");
        assert!((shade_at(1.6) - 1.0).abs() < 1e-5, "{rows:?}");
        assert!((shade_at(2.0) - 0.7).abs() < 1e-5, "{rows:?}");
        assert_eq!(rows.len(), 4, "{rows:?}");
        // With no rim the top is clear.
        let plain = build_all(false, LOOK).walls.unwrap();
        let rows = shade_by_height(&plain);
        assert!((rows.last().unwrap().1 - 1.0).abs() < 1e-5, "{rows:?}");
        // A wall of exactly the foot height (the landing, 1 m, to the low ground) runs from dark to clear in one band.
        let colours = match plain.attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("colours"),
        };
        let low: Vec<f32> = positions(&plain)
            .into_iter()
            .zip(colours)
            .filter(|(p, _)| p[0] == 10.0 && p[2] >= 2.0 && p[2] <= 8.0)
            .map(|(_, c)| c[0])
            .collect();
        // The landing (1 m) to the low ground (0 m) with no ramp: a wall of exactly the foot height.
        assert!(
            low.iter().any(|s| (*s - 0.5).abs() < 1e-5) && low.contains(&1.0),
            "{low:?}"
        );
        // The old look: no shade, and the colour of the cell.
        let old = build_all(
            false,
            WallLook {
                tile_size: 1.0,
                own_material: false,
                foot_shade: 0.0,
                foot_height: 1.0,
                rim_shade: 0.0,
                rim_height: 1.0,
                skirt_per_height: 0.0,
                skirt_cap: 0.0,
                top_jitter: 0.0,
            },
        );
        let colours = match old.walls.unwrap().attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("colours"),
        };
        assert!(colours.iter().all(|c| *c == [1.; 4]));
    }
    /// The vertex colours of the cell tops carry the shade (API 0.2.38). Red when the tops of a map with its own wall material have
    /// the plain colour everywhere (the lip, the shade at the foot and the tint are not written).
    #[test]
    fn the_vertex_colours_of_the_tops_carry_the_shade() {
        let tops = build_all(false, LOOK).tops;
        let colours = match tops.attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("colours"),
        };
        let lowest = colours.iter().map(|c| c[0]).fold(f32::MAX, f32::min);
        let highest = colours.iter().map(|c| c[0]).fold(f32::MIN, f32::max);
        assert!(lowest < 0.7, "the foot shade: {lowest}");
        assert!(highest > 1.03, "the tint of the plateau: {highest}");
    }

    /// The words of the test hook make the mask; an unknown word changes nothing. Red when a word maps to another bit.
    #[test]
    fn the_look_off_words_make_the_mask() {
        assert_eq!(look_off_mask(""), 0);
        assert_eq!(look_off_mask("skirt"), OFF_SKIRT);
        assert_eq!(
            look_off_mask("skirt, lip,foot"),
            OFF_SKIRT | OFF_LIP | OFF_FOOT
        );
        assert_eq!(look_off_mask("jitter,tint,nonsense"), OFF_JITTER | OFF_TINT);
    }

    const LEAN: WallLook = WallLook {
        skirt_per_height: 0.5,
        skirt_cap: 1.6,
        ..LOOK
    };

    /// The leaning face: the wall of 2 m between the plateau and the low ground at x = 6 m (row 0, z from 0 to 2 m) has its
    /// top at the cell edge and its foot 1 m out over the low ground (a run of 0.5 m for each metre), and its normal
    /// leans up. Red when the wall stays vertical, when the skirt goes the wrong way (over the plateau), when the run is not
    /// cut at the cap (a wall of 6 m would then cover 3 m), or when the normal stays level.
    #[test]
    fn the_foot_of_a_wall_leans_out_over_the_lower_cell_and_the_run_is_cut_at_the_cap() {
        let walls = build_all(false, LEAN).walls.unwrap();
        let (points, normals) = (positions(&walls), normals(&walls));
        let mut seen = Vec::new();
        for (quad, normal) in points.chunks(4).zip(normals.chunks(4)) {
            if quad
                .iter()
                .all(|p| p[2] <= 2.0 && p[0] >= 6.0 && p[0] <= 7.5)
                && normal[0][0] > 0.5
            {
                seen.extend(quad.iter().map(|p| (p[0], p[1])));
                assert!(normal[0][1] > 0.3 && normal[0][0] > 0.5, "{normal:?}");
            }
        }
        // The foot (0 m) is 1 m out, the top (2 m) is at the edge, a point at 1 m is half way.
        let x_at = |height: f32| {
            seen.iter()
                .find(|(_, y)| (*y - height).abs() < 1e-5)
                .map(|(x, _)| *x)
                .unwrap_or_else(|| panic!("no vertex at {height}: {seen:?}"))
        };
        assert!((x_at(0.0) - 7.0).abs() < 1e-5, "{seen:?}");
        assert!((x_at(2.0) - 6.0).abs() < 1e-5, "{seen:?}");
        assert!((x_at(1.0) - 6.5).abs() < 1e-5, "{seen:?}");
        // The cap: a wall of 6 m leans out by 1.6 m, not by 3 m.
        assert_eq!(skirt_run(6.0, LEAN), 1.6);
        assert_eq!(skirt_run(2.0, LEAN), 1.0);
        assert_eq!(skirt_run(2.0, LOOK), 0.0);
    }

    /// The top edge of the wall is not a ruler line: with a jitter of 0.12 m the top row of the wall at x = 6 m has points that
    /// are lifted, none by more than 0.12 m, and none under the top; the same place of the plan gets the same lift (two walls
    /// that meet at a corner agree). Red when the top stays straight, or when a point goes under the cell top (a slit).
    #[test]
    fn the_top_edge_of_a_wall_is_lifted_by_a_hash_of_the_place() {
        let rough = WallLook {
            top_jitter: 0.12,
            ..LEAN
        };
        let walls = build_all(false, rough).walls.unwrap();
        let heights: Vec<f32> = positions(&walls)
            .into_iter()
            .filter(|p| p[2] <= 2.0 && p[0] <= 6.0 + 1e-5 && p[0] >= 6.0 - 1e-5 && p[1] >= 1.9)
            .map(|p| p[1])
            .collect();
        assert!(
            heights.iter().all(|h| *h >= 2.0 && *h <= 2.12 + 1e-5),
            "{heights:?}"
        );
        assert!(heights.iter().any(|h| *h > 2.01), "{heights:?}");
        assert_eq!(place_hash(6.0, 1.0), place_hash(6.0, 1.0));
        assert_ne!(place_hash(6.0, 1.0), place_hash(6.0, 1.5));
    }

    /// A convex corner of the plateau is closed by one triangle. Cell (2, 0) of the test map is the plateau corner at x = 6 m,
    /// z = 0 m (the floor is outside the grid): its east wall and its north wall leave a wedge. Red when no triangle is
    /// written, when it is written for a corner that is not convex, or when its normal points into the rock.
    #[test]
    fn a_convex_corner_of_two_leaning_walls_is_closed() {
        let terrain = crate::terrain::ramp::tests::relief(false);
        let mut faces = Faces::default();
        let high = cell_corners(&terrain, 2, 0).unwrap();
        corner_fills(&terrain, &mut faces, high, (2, 0), LEAN);
        assert_eq!(faces.positions.len(), 3, "{:?}", faces.positions);
        let normal = Vec3::from(faces.normals[0]);
        assert!(
            normal.x > 0.0 && normal.z < 0.0 && normal.y > 0.0,
            "{normal:?}"
        );
        // Cell (1, 1) is in the middle of the plateau: no corner.
        let mut inside = Faces::default();
        corner_fills(
            &terrain,
            &mut inside,
            cell_corners(&terrain, 1, 1).unwrap(),
            (1, 1),
            LEAN,
        );
        assert!(inside.positions.is_empty());
    }

    /// The shade of the cell tops. Red when the plateau is not lighter than the plain (and the river bed darker and colder),
    /// when the lip is missing on the high side of a wall, or when the foot of the wall is not darker than the open ground.
    #[test]
    fn the_cell_tops_are_tinted_by_height_with_a_lip_and_a_shade_at_the_foot() {
        let far = [100.0, 100.0];
        let plain = top_shade(far, 0.0, &[]);
        let plateau = top_shade(far, 4.0, &[]);
        let bed = top_shade(far, -4.0, &[]);
        assert!(
            plateau[0] > plain[0] && plateau[0] / plateau[2] > plain[0] / plain[2],
            "{plateau:?} {plain:?}"
        );
        assert!(
            bed[0] < plain[0] && bed[2] / bed[0] > plain[2] / plain[0],
            "{bed:?} {plain:?}"
        );
        // A wall of 4 m along x = 6 m (z from 0 to 2 m), the plateau on the west.
        let wall = WallEdge {
            a: [6.0, 2.0],
            b: [6.0, 0.0],
            out: [1.0, 0.0],
            top: [4.0, 4.0],
            low: [0.0, 0.0],
        };
        let lip = top_shade([5.9, 1.0], 4.0, &[wall]);
        let inside = top_shade([3.0, 1.0], 4.0, &[wall]);
        assert!(lip[0] < inside[0] * 0.85, "{lip:?} {inside:?}");
        let foot = top_shade([6.1, 1.0], 0.0, &[wall]);
        let open = top_shade([12.0, 1.0], 0.0, &[wall]);
        assert!(foot[0] < open[0] * 0.7, "{foot:?} {open:?}");
        assert!(
            (open[0] - plain[0]).abs() < 1e-5,
            "the shade ends within {} m",
            WallLook::FOOT_REACH
        );
    }
}
