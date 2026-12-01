//! Plateau top faces and exposed walls. Mesh tiling never changes authored cells.
use super::store::{Layout, PermittedTerrain};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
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
}

impl WallLook {
    /// The rim that the engine gives every wall with its own material: 30 percent darker at the edge, fading out
    /// over 0.4 m. (Shipped RTS games shade a cliff edge the same way, with a dark lip or an ambient occlusion
    /// line; the cost here is two more rows of vertices on each wall.)
    pub const RIM_SHADE: f32 = 0.3;
    pub const RIM_HEIGHT: f32 = 0.4;
}

/// The two meshes of one tile: the cell tops, and the walls (none when no wall stands in the tile).
pub struct Tile {
    pub tops: Mesh,
    pub walls: Option<Mesh>,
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
    let width = terrain.layout.cell_width();
    let surface = &terrain.geometry;
    let corners = |x: i64, y: i64| -> Option<[f32; 4]> {
        if x < 0
            || y < 0
            || x >= i64::from(terrain.layout.grid.columns)
            || y >= i64::from(terrain.layout.grid.rows)
        {
            let floor = terrain.layout.elevation_height(terrain.layout.grid.floor);
            return Some([floor; 4]);
        }
        surface.corner_heights(TerrainCell {
            x: x as u32,
            y: y as u32,
        })
    };
    for y in rect.min.y..rect.max.y {
        for x in rect.min.x..rect.max.x {
            let cell = TerrainCell { x, y };
            terrain.elevation(cell)?;
            let high = corners(i64::from(x), i64::from(y))?;
            let (x0, x1, z0, z1) = (
                x as f32 * width,
                (x + 1) as f32 * width,
                y as f32 * width,
                (y + 1) as f32 * width,
            );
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
            let top = [
                [x0, high[0], z0],
                [x0, high[1], z1],
                [x1, high[2], z1],
                [x1, high[3], z0],
            ];
            // A flat cell has the exact normal (0, 1, 0); a slope has the normal of its plane.
            let normal = if high.iter().all(|h| *h == high[0]) {
                [0., 1., 0.]
            } else {
                let a = Vec3::from(top[1]) - Vec3::from(top[0]);
                let b = Vec3::from(top[3]) - Vec3::from(top[0]);
                a.cross(b).normalize_or_zero().to_array()
            };
            tops.quad(
                top,
                normal,
                color,
                [[x0, z0], [x0, z1], [x1, z1], [x1, z0]],
                tile_size,
            );
            // A wall belongs to its higher cell. The adjacent chunk samples the same
            // permitted neighbor, so neither cracks nor duplicate faces are introduced.
            // The heights of the two ends of the edge come from the cell and from the neighbour,
            // so a wall beside a ramp is a triangle or a trapezoid that follows the slope.
            for (dx, dy, normal) in [
                (-1i64, 0i64, [-1., 0., 0.]),
                (1, 0, [1., 0., 0.]),
                (0, -1, [0., 0., -1.]),
                (0, 1, [0., 0., 1.]),
            ] {
                let (nx, ny) = (i64::from(x) + dx, i64::from(y) + dy);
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
                let neighbour = corners(nx, ny)?;
                // The heights at the two ends (A, B) of the shared edge, in the order of the points
                // below (low A, low B, top B, top A). The corner order is (x0, z0), (x0, z1), (x1, z1),
                // (x1, z0).
                let (top_a, top_b, low_a, low_b) = match (dx, dy) {
                    (-1, 0) => (high[0], high[1], neighbour[3], neighbour[2]),
                    (1, 0) => (high[2], high[3], neighbour[1], neighbour[0]),
                    (0, -1) => (high[3], high[0], neighbour[2], neighbour[1]),
                    _ => (high[1], high[2], neighbour[0], neighbour[3]),
                };
                // A wall stands where the cell is higher at one end and not lower at the other. The
                // floor outside the grid counts as the neighbour.
                if top_a < low_a || top_b < low_b || (top_a == low_a && top_b == low_b) {
                    continue;
                }
                let points = match (dx, dy) {
                    (-1, 0) => [
                        [x0, low_a, z0],
                        [x0, low_b, z1],
                        [x0, top_b, z1],
                        [x0, top_a, z0],
                    ],
                    (1, 0) => [
                        [x1, low_a, z1],
                        [x1, low_b, z0],
                        [x1, top_b, z0],
                        [x1, top_a, z1],
                    ],
                    (0, -1) => [
                        [x1, low_a, z0],
                        [x0, low_b, z0],
                        [x0, top_b, z0],
                        [x1, top_a, z0],
                    ],
                    _ => [
                        [x0, low_a, z1],
                        [x1, low_b, z1],
                        [x1, top_b, z1],
                        [x0, top_a, z1],
                    ],
                };
                if walls.own_material {
                    wall_bands(&mut wall_faces, points, normal, dx == 0, walls);
                } else {
                    // The old look: one quad with the colour of the cell, mapped like the cell tops.
                    let uvs = points.map(|p| [if dx == 0 { p[0] } else { p[2] }, p[1]]);
                    wall_faces.quad_coloured(points, normal, [color; 4], uvs, tile_size);
                }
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

/// The shade of a point of a wall that stands `d` metres above the foot, on a wall of `height` metres: 1 is no
/// shade. The foot shade is the strongest at the foot and fades out over `foot_height` metres; the rim shade
/// is the strongest at the top edge and fades out over `rim_height` metres below it.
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

/// A wall with its own material, as three bands from the foot to the top: the foot band (dark to clear over
/// `foot_height`), the middle band (clear) and the rim band (clear to dark over `rim_height`). The shade is a
/// vertex colour, so each band is its own quad: a gradient over one quad of a wall of 3 m would run over the
/// whole height, not over the foot. `points` are the corners of the wall: low A, low B, top B, top A (the two
/// ends are vertical, so each end holds its rows at the same plan point). A band whose two ends have no height
/// is not written.
fn wall_bands(
    faces: &mut Faces,
    points: [[f32; 3]; 4],
    normal: [f32; 3],
    along_x: bool,
    look: WallLook,
) {
    let rows = |low: [f32; 3], top: [f32; 3]| -> [([f32; 3], f32); 4] {
        let height = top[1] - low[1];
        let foot = look.foot_height.min(height);
        let rim = (height - look.rim_height).max(foot);
        [0., foot, rim, height].map(|d| ([low[0], low[1] + d, low[2]], band_shade(d, height, look)))
    };
    let a = rows(points[0], points[3]);
    let b = rows(points[1], points[2]);
    for k in 0..3 {
        if a[k].0 == a[k + 1].0 && b[k].0 == b[k + 1].0 {
            continue;
        }
        let corners = [a[k], b[k], b[k + 1], a[k + 1]];
        let positions = corners.map(|(p, _)| p);
        let shade = corners.map(|(_, s)| [s, s, s, 1.]);
        let uvs = positions.map(|p| [if along_x { p[0] } else { p[2] }, p[1]]);
        faces.quad_coloured(positions, normal, shade, uvs, look.tile_size);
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
    /// A wall is written as bands from the foot to the top (API 0.2.38): the faces are counted by their extent
    /// along the wall, so that the bands of one wall count once.
    fn side_faces_at(walls: &Mesh, x: f32) -> usize {
        positions(walls)
            .chunks(4)
            .zip(normals(walls).chunks(4))
            .filter(|(quad, n)| {
                n[0][0].abs() == 1.0 && quad.iter().all(|p| p[0] == x && p[2] >= 2.0 && p[2] <= 8.0)
            })
            .map(|(quad, _)| {
                let z = quad.iter().map(|p| p[2]);
                (
                    z.clone().fold(f32::MAX, f32::min).to_bits(),
                    z.fold(f32::MIN, f32::max).to_bits(),
                )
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
            [1.0, 1.0, 0.0, 0.0]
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
            },
        );
        let colours = match old.walls.unwrap().attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("colours"),
        };
        assert!(colours.iter().all(|c| *c == [1.; 4]));
    }
}
