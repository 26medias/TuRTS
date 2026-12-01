//! API 0.2.34: ground layers and decoration. Both are client presentation only. The simulation never
//! reads them, they are not on the wire, and they never change a rule.
//!
//! A map names up to four ground layers (`ground.layers`). Each layer is an image that tiles over the
//! base ground, and a list of painted shapes (circles, rectangles, paths and polygons with a soft edge)
//! that say where the layer shows. A map also names decoration (`ground.decoration`): models that the
//! client scatters from a seed. The same shape type gives the area of a decoration.
//!
//! API 0.2.37: a map with a terrain heightfield can have layers and decoration too. Decoration then
//! stands on the surface and keeps off the height steps (`DecorTerrainDef`). The map can also name the
//! look of the cliff walls (`CliffDef`) and mark ramps that the client draws as a slope (`RampDef`).
//! All three are client presentation only: the simulation does not read them.
use serde::{Deserialize, Serialize};

use crate::{ContentRef, MapSize, WorldPos};

/// The most layers painted over the base ground.
pub const MAX_GROUND_LAYERS: usize = 4;
/// The most shapes in one layer, in one area list, or in one exclude list.
pub const MAX_GROUND_SHAPES: usize = 512;
/// The most points in one path or polygon.
pub const MAX_SHAPE_POINTS: usize = 512;
/// The most decoration entries in a map.
pub const MAX_DECORATIONS: usize = 16;
/// The most objects in one decoration entry.
pub const MAX_DECOR_COUNT: u32 = 5000;
/// The most objects that all decoration entries of a map place together.
pub const MAX_DECOR_TOTAL: u32 = 8000;
/// The most model choices in one decoration entry.
pub const MAX_DECOR_MODELS: usize = 8;

/// API 0.2.34: layers painted over the base ground (`ground.base_colour`). Layer `n` paints over layer
/// `n - 1`. The base ground shows where no layer shows. Every layer image is resampled to one square size
/// (the largest of the images, at most the limit of the graphics quality), so square images of one size
/// are best.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundLayersDef {
    /// One to four layers.
    pub layers: Vec<GroundLayerDef>,
    /// A colour (`#RRGGBB`) that multiplies the base ground. Default: white (no change).
    #[serde(default = "white")]
    pub base_tint: String,
    /// The anti-tiling settings. They apply to the base ground and to all layers.
    #[serde(default)]
    pub variation: GroundVariationDef,
}

/// One painted layer: an image that tiles in world space, and the shapes where it shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundLayerDef {
    /// An image of `assets.images`.
    pub base_colour: ContentRef,
    /// The side of one tile of the image, in metres.
    pub tile_size: f32,
    /// A colour (`#RRGGBB`) that multiplies the image. Default: white.
    #[serde(default = "white")]
    pub tint: String,
    /// Where the layer shows. Where shapes overlap, the strongest one counts.
    pub shapes: Vec<GroundShapeDef>,
}

/// How the engine hides the repeat of a tiled image. The slow change of brightness is on by default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundVariationDef {
    /// The size of the slow change of brightness over the ground, from 0 (none) to 1. Default: 0.22.
    #[serde(default = "default_macro_strength")]
    pub macro_strength: f32,
    /// The distance, in metres, over which the slow change repeats. Default: 40.
    #[serde(default = "default_macro_scale")]
    pub macro_scale: f32,
    /// Blend each image with a second copy at another scale and angle, so that no repeat shows. It costs
    /// a second texture read and a noise for each layer on each pixel: in the browser test of
    /// `docs/measurements/ground-layers.md` it doubled the frame time of the `hvm` ground. Default: false.
    #[serde(default)]
    pub break_tiling: bool,
}
impl Default for GroundVariationDef {
    fn default() -> Self {
        Self {
            macro_strength: default_macro_strength(),
            macro_scale: default_macro_scale(),
            break_tiling: false,
        }
    }
}

/// A painted shape. `coverage` is 0 outside the shape, grows to `opacity` over `feather` metres inside
/// the edge, and stays there. `wobble` moves the edge by up to that many metres with smooth noise, so
/// that a patch does not look drawn with a compass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundShapeDef {
    pub shape: GroundShapeKind,
    /// The width of the soft edge, in metres, inside the edge. At least 0.00001.
    pub feather: f32,
    /// The strongest coverage, from 0 to 1. Default: 1.
    #[serde(default = "default_one")]
    pub opacity: f32,
    /// The most that the noise moves the edge, in metres. Default: 0.
    #[serde(default)]
    pub wobble: f32,
    /// The distance, in metres, over which the noise changes. Default: 8.
    #[serde(default = "default_wobble_scale")]
    pub wobble_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GroundShapeKind {
    Circle {
        centre: WorldPos,
        radius: f32,
    },
    Rect {
        centre: WorldPos,
        size: MapSize,
        #[serde(default)]
        rotation_deg: f32,
    },
    /// A line of `width` metres through the points, with round ends: a track or a road.
    Path {
        points: Vec<WorldPos>,
        width: f32,
    },
    /// The inside of a closed line (at least three points).
    Polygon {
        points: Vec<WorldPos>,
    },
}

/// API 0.2.34: models that the client scatters over the ground. The client computes the places from
/// `seed`, so all clients show the same objects. A scattered object is not simulated, is not on the
/// wire, blocks nothing, and cannot be selected or clicked. It darkens under fog as the ground does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorationDef {
    /// A name for the messages of the packer.
    pub id: String,
    /// One to eight model choices. Each object takes one, by `weight`.
    pub models: Vec<DecorModelDef>,
    /// The number of objects to place (at most 5000; at most 8000 in all entries of a map). The client
    /// can place fewer when the area, the spacing or the keep-out distances leave no room.
    pub count: u32,
    pub seed: u64,
    /// The smallest and the largest scale factor, for a random size of each object. Default: (0.8, 1.25).
    #[serde(default = "default_scale_range")]
    pub scale_range: (f32, f32),
    /// The smallest distance between two objects of this entry, in metres. Default: 0.
    #[serde(default)]
    pub min_spacing: f32,
    /// Where objects can stand. The coverage of a shape is the chance to place an object there, so a
    /// soft edge thins the objects out. Empty: the whole map.
    #[serde(default)]
    pub area: Vec<GroundShapeDef>,
    /// Where no object stands (a play path, a base).
    #[serde(default)]
    pub exclude: Vec<GroundShapeDef>,
    /// The distance that objects keep from the places that the map knows at its start.
    #[serde(default)]
    pub keep_out: DecorKeepOutDef,
    /// Push each object down into the ground by this many metres. Default: 0.
    #[serde(default)]
    pub sink: f32,
    /// Cast a shadow. Default: false (an object with no shadow costs less).
    #[serde(default)]
    pub shadow: bool,
    /// API 0.2.37: how the objects keep off the height steps of a map with a terrain heightfield.
    /// A map with no terrain ignores it.
    #[serde(default, skip_serializing_if = "DecorTerrainDef::is_default")]
    pub terrain: DecorTerrainDef,
}

/// API 0.2.37: the rules of decoration on a map with a terrain heightfield. An object stands at the
/// surface height of its place. It never stands on a height step: the client drops an object that has a
/// cell of another elevation inside its clearance circle, and the clearance circle is never smaller than
/// the object itself (its scaled footprint).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorTerrainDef {
    /// The least distance, in metres, between an object and a cell edge where the elevation changes.
    /// Default: 1.
    #[serde(default = "default_step_clearance")]
    pub step_clearance: f32,
    /// The largest footprint radius, in metres, of an object that may stand on a ramp (`ground.ramps`).
    /// A larger object never stands on a ramp cell, or within its clearance of one. Default: 0.4.
    #[serde(default = "default_ramp_max_radius")]
    pub ramp_max_radius: f32,
}
impl Default for DecorTerrainDef {
    fn default() -> Self {
        Self {
            step_clearance: default_step_clearance(),
            ramp_max_radius: default_ramp_max_radius(),
        }
    }
}
impl DecorTerrainDef {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// API 0.2.37: the look of the cliff walls of a map with a terrain heightfield. The wall is the vertical
/// face between two cells of different elevation. The image maps on the wall by the distance along the
/// wall and by the height, so it never smears. A map with no `cliff` keeps the ground texture on the walls,
/// except a map with ground layers: its walls get the engine rock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliffDef {
    /// An image of `assets.images` that tiles in both directions.
    pub base_colour: ContentRef,
    /// The side of one tile of the image, in metres. Default: 4.
    #[serde(default = "default_cliff_tile")]
    pub tile_size: f32,
    /// A colour (`#RRGGBB`) that multiplies the image. Default: white.
    #[serde(default = "white")]
    pub tint: String,
    /// How dark the wall is at its foot, from 0 (no shade) to 1 (black). The shade fades out over the
    /// `foot_height` metres above the foot, so that the height reads from the camera. Default: 0.45.
    #[serde(default = "default_foot_shade")]
    pub foot_shade: f32,
    /// The height, in metres, over which the foot shade fades out. Default: 1.2.
    #[serde(default = "default_foot_height")]
    pub foot_height: f32,
}

/// API 0.2.37: a rectangle of terrain cells that the client draws as a slope. The simulation does not
/// change: the cells keep their elevation, and the movement class decides what climbs them. The slope
/// runs between the cells just outside the rectangle, on the two sides that differ in elevation
/// (the longer difference counts, X on a tie). A row of the rectangle whose cells do not lie between
/// those two elevations (after an edit) is drawn as steps again. Units, markers and decoration on the
/// rectangle follow the slope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RampDef {
    /// The cells of the ramp: `min` is included, `max` is not.
    pub cells: crate::TerrainRect,
}

/// One model choice of a decoration entry. The client puts the lowest point of the scaled model on the
/// ground (less `sink`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorModelDef {
    /// A model of `assets.models`.
    pub asset: ContentRef,
    /// The chance of this model against the others. Default: 1.
    #[serde(default = "default_one")]
    pub weight: f32,
    /// The scale of the model before the random factor. Default: 1.
    #[serde(default = "default_one")]
    pub scale: f32,
    /// Turn the model about the vertical axis before the random turn, in degrees. Default: 0.
    #[serde(default)]
    pub yaw_deg: f32,
}

/// The distances, in metres, that decoration keeps from the start places (`visibility.start_locations`),
/// from the resource nodes (`nodes`) and from the placed units (`placements`) of the map. Default: 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorKeepOutDef {
    #[serde(default)]
    pub start_places: f32,
    #[serde(default)]
    pub nodes: f32,
    #[serde(default)]
    pub placements: f32,
}

fn white() -> String {
    "#ffffff".to_string()
}
fn default_one() -> f32 {
    1.0
}
fn default_macro_strength() -> f32 {
    0.22
}
fn default_macro_scale() -> f32 {
    40.0
}
fn default_wobble_scale() -> f32 {
    8.0
}
fn default_scale_range() -> (f32, f32) {
    (0.8, 1.25)
}
fn default_step_clearance() -> f32 {
    1.0
}
fn default_ramp_max_radius() -> f32 {
    0.4
}
fn default_cliff_tile() -> f32 {
    4.0
}
fn default_foot_shade() -> f32 {
    0.45
}
fn default_foot_height() -> f32 {
    1.2
}

impl GroundShapeKind {
    /// The distance to the edge, in metres: negative inside, positive outside.
    pub fn signed_distance(&self, x: f32, y: f32) -> f32 {
        match self {
            Self::Circle { centre, radius } => (x - centre.x).hypot(y - centre.y) - radius,
            Self::Rect {
                centre,
                size,
                rotation_deg,
            } => {
                let (sin, cos) = rotation_deg.to_radians().sin_cos();
                let (dx, dy) = (x - centre.x, y - centre.y);
                let (lx, ly) = (cos * dx + sin * dy, -sin * dx + cos * dy);
                let (qx, qy) = (lx.abs() - size.x * 0.5, ly.abs() - size.y * 0.5);
                qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)
            }
            Self::Path { points, width } => {
                let mut best = f32::INFINITY;
                for (i, point) in points.iter().enumerate() {
                    let next = points.get(i + 1).unwrap_or(point);
                    best = best.min(segment_distance(x, y, point, next));
                }
                best - width * 0.5
            }
            Self::Polygon { points } => {
                let mut best = f32::INFINITY;
                let mut inside = false;
                for (i, a) in points.iter().enumerate() {
                    let b = &points[(i + 1) % points.len()];
                    best = best.min(segment_distance(x, y, a, b));
                    if (a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x {
                        inside = !inside;
                    }
                }
                if inside { -best } else { best }
            }
        }
    }

    /// The box that holds the shape: (min x, min y, max x, max y).
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        match self {
            Self::Circle { centre, radius } => (
                centre.x - radius,
                centre.y - radius,
                centre.x + radius,
                centre.y + radius,
            ),
            Self::Rect {
                centre,
                size,
                rotation_deg,
            } => {
                let (sin, cos) = rotation_deg.to_radians().sin_cos();
                let half_x = (cos.abs() * size.x + sin.abs() * size.y) * 0.5;
                let half_y = (sin.abs() * size.x + cos.abs() * size.y) * 0.5;
                (
                    centre.x - half_x,
                    centre.y - half_y,
                    centre.x + half_x,
                    centre.y + half_y,
                )
            }
            Self::Path { points, width } => point_bounds(points, width * 0.5),
            Self::Polygon { points } => point_bounds(points, 0.0),
        }
    }

    /// The number of points that a path or a polygon has (0 for the other shapes).
    pub fn point_count(&self) -> usize {
        match self {
            Self::Path { points, .. } | Self::Polygon { points } => points.len(),
            _ => 0,
        }
    }
}

impl GroundShapeDef {
    /// The coverage at a world point (x, y of the map), from 0 to `opacity`.
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        let mut distance = self.shape.signed_distance(x, y);
        if self.wobble > 0.0 {
            let scale = self.wobble_scale.max(0.001);
            distance += self.wobble * (value_noise(x / scale, y / scale) * 2.0 - 1.0);
        }
        let t = (-distance / self.feather.max(0.00001)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t) * self.opacity
    }

    /// The box in which `coverage` can be above 0.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let (x0, y0, x1, y1) = self.shape.bounds();
        (
            x0 - self.wobble,
            y0 - self.wobble,
            x1 + self.wobble,
            y1 + self.wobble,
        )
    }
}

fn point_bounds(points: &[WorldPos], margin: f32) -> (f32, f32, f32, f32) {
    let mut bounds = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for point in points {
        bounds.0 = bounds.0.min(point.x - margin);
        bounds.1 = bounds.1.min(point.y - margin);
        bounds.2 = bounds.2.max(point.x + margin);
        bounds.3 = bounds.3.max(point.y + margin);
    }
    bounds
}

fn segment_distance(x: f32, y: f32, a: &WorldPos, b: &WorldPos) -> f32 {
    let (abx, aby) = (b.x - a.x, b.y - a.y);
    let length_squared = abx * abx + aby * aby;
    let t = if length_squared <= f32::EPSILON {
        0.0
    } else {
        (((x - a.x) * abx + (y - a.y) * aby) / length_squared).clamp(0.0, 1.0)
    };
    (x - (a.x + abx * t)).hypot(y - (a.y + aby * t))
}

/// Smooth noise from 0 to 1 on a grid of one unit. Integer maths and IEEE operations only, so every
/// machine gets the same value.
pub fn value_noise(x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let (ix, iy) = (fx as i32, fy as i32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let a = lattice(ix, iy);
    let b = lattice(ix + 1, iy);
    let c = lattice(ix, iy + 1);
    let d = lattice(ix + 1, iy + 1);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

fn lattice(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(x: f32, y: f32, radius: f32, feather: f32) -> GroundShapeDef {
        GroundShapeDef {
            shape: GroundShapeKind::Circle {
                centre: WorldPos { x, y },
                radius,
            },
            feather,
            opacity: 1.0,
            wobble: 0.0,
            wobble_scale: 8.0,
        }
    }

    /// Red when the soft edge lies outside the shape (the coverage is above 0 outside), or when the
    /// full coverage starts later than `feather` metres inside the edge.
    #[test]
    fn coverage_is_zero_outside_and_full_one_feather_inside_the_edge() {
        let shape = circle(10.0, 10.0, 5.0, 2.0);
        assert_eq!(shape.coverage(15.5, 10.0), 0.0);
        assert_eq!(shape.coverage(15.0, 10.0), 0.0);
        assert!((shape.coverage(14.0, 10.0) - 0.5).abs() < 1e-6);
        assert_eq!(shape.coverage(13.0, 10.0), 1.0);
        assert_eq!(shape.coverage(10.0, 10.0), 1.0);
    }

    /// Red when the polygon treats the outside as inside (sign) or when a path loses its round ends.
    #[test]
    fn polygon_and_path_distances_have_the_right_sign() {
        let square = GroundShapeKind::Polygon {
            points: vec![
                WorldPos { x: 0.0, y: 0.0 },
                WorldPos { x: 10.0, y: 0.0 },
                WorldPos { x: 10.0, y: 10.0 },
                WorldPos { x: 0.0, y: 10.0 },
            ],
        };
        assert_eq!(square.signed_distance(5.0, 5.0), -5.0);
        assert_eq!(square.signed_distance(13.0, 5.0), 3.0);
        let path = GroundShapeKind::Path {
            points: vec![WorldPos { x: 0.0, y: 0.0 }, WorldPos { x: 10.0, y: 0.0 }],
            width: 4.0,
        };
        assert_eq!(path.signed_distance(5.0, 0.0), -2.0);
        assert_eq!(path.signed_distance(5.0, 3.0), 1.0);
        assert!((path.signed_distance(12.0, 0.0)).abs() < 1e-6);
        assert!((path.signed_distance(13.0, 0.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_rotated_rect_uses_its_own_axes() {
        let rect = GroundShapeKind::Rect {
            centre: WorldPos { x: 0.0, y: 0.0 },
            size: MapSize { x: 10.0, y: 2.0 },
            rotation_deg: 90.0,
        };
        assert!(rect.signed_distance(0.0, 4.0) < 0.0);
        assert!(rect.signed_distance(4.0, 0.0) > 0.0);
    }

    /// Red when the box is smaller than the area that can have coverage (a raster would cut the shape).
    #[test]
    fn the_bounds_hold_every_point_with_coverage() {
        let mut shape = circle(20.0, 20.0, 6.0, 3.0);
        shape.wobble = 2.0;
        let (x0, y0, x1, y1) = shape.bounds();
        for i in 0..80 {
            for j in 0..80 {
                let (x, y) = (i as f32 * 0.5, j as f32 * 0.5);
                if shape.coverage(x, y) > 0.0 {
                    assert!(x >= x0 && x <= x1 && y >= y0 && y <= y1, "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn value_noise_is_smooth_in_range_and_repeatable() {
        let mut last = value_noise(0.0, 3.3);
        for step in 1..400 {
            let value = value_noise(step as f32 * 0.01, 3.3);
            assert!((0.0..=1.0).contains(&value));
            assert!((value - last).abs() < 0.1);
            last = value;
        }
        assert_eq!(value_noise(2.5, 7.25), value_noise(2.5, 7.25));
        // A pinned value: a changed hash gives other ground on every client.
        assert_eq!(value_noise(2.5, 7.25).to_bits(), 1057737142);
    }
}
