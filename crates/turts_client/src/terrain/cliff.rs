//! API 0.2.37: the own material of the cliff walls. A map names an image (`ground.cliff`); a map with
//! ground layers and no `cliff` gets the engine rock (a small tileable noise image made here), so that
//! the walls never show the painted layers stretched. How shipped games do it: StarCraft II and Age of
//! Empires II draw cliffs with their own rock texture, not with the ground texture.
use super::render::CliffLook;
use crate::{
    ground::{GroundExtension, GroundMaterial},
    join::AcquiredPackages,
    models::{ModelState, Quality},
};
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// The side of the engine rock image, in texels.
const ROCK_SIDE: usize = 128;

/// A hash of a lattice point that repeats every `period_x` cells along x and `period_y` along y.
fn hash_xy(x: i32, y: i32, period_x: i32, period_y: i32) -> f32 {
    let (x, y) = (x.rem_euclid(period_x) as u32, y.rem_euclid(period_y) as u32);
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ (period_x as u32) << 20;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise that repeats every `period` cells in both directions.
fn tile_noise(x: f32, y: f32, period: i32) -> f32 {
    tile_noise_xy(x, y, period, period)
}

/// Smooth value noise that repeats every `period_x` cells along x and `period_y` along y. With a
/// small `period_y` and a large `period_x` the features are long along y.
fn tile_noise_xy(x: f32, y: f32, period_x: i32, period_y: i32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let (sx, sy) = (tx * tx * (3. - 2. * tx), ty * ty * (3. - 2. * ty));
    let (ix, iy) = (fx as i32, fy as i32);
    let at = |dx: i32, dy: i32| hash_xy(ix + dx, iy + dy, period_x, period_y);
    let top = at(0, 0) * (1. - sx) + at(1, 0) * sx;
    let bottom = at(0, 1) * (1. - sx) + at(1, 1) * sx;
    top * (1. - sy) + bottom * sy
}

/// The engine rock: grey-brown stone with faint horizontal strata, cracks, and long vertical cracks
/// (a wall is vertical, and a shipped game draws a cliff face with cracks that run down it). It tiles in
/// both directions.
pub(crate) fn rock_image() -> Image {
    let mut bytes = Vec::with_capacity(ROCK_SIDE * ROCK_SIDE * 4);
    for row in 0..ROCK_SIDE {
        for column in 0..ROCK_SIDE {
            let (u, v) = (
                column as f32 / ROCK_SIDE as f32,
                row as f32 / ROCK_SIDE as f32,
            );
            // Three scales of noise, each with a whole number of cells over the image.
            let coarse = tile_noise(u * 4., v * 4., 4);
            let medium = tile_noise(u * 8., v * 8., 8);
            let fine = tile_noise(u * 32., v * 32., 32);
            // Strata: bands along u, bent by the coarse noise, so that the lines are not ruler straight.
            let band = ((v * 6. + coarse * 1.5) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            // Cracks: dark thin lines where a ridged noise is near zero.
            let crack =
                1. - (1. - ((tile_noise(u * 6., v * 6., 6) - 0.5).abs() * 9.).min(1.)) * 0.35;
            // Vertical cracks: the same ridged noise, with 10 cells across the image and 2 down it, so that
            // each line runs about five times longer down the wall than it is wide. The medium noise bends
            // the lines, so that no crack is ruler straight.
            let line = tile_noise_xy(u * 10. + (medium - 0.5) * 0.9, v * 2., 10, 2);
            let vertical = 1. - (1. - ((line - 0.5).abs() * 18.).min(1.)) * 0.8;
            let value = (0.46
                + 0.26 * (coarse - 0.5)
                + 0.2 * (medium - 0.5)
                + 0.12 * (fine - 0.5)
                + 0.06 * (band - 0.5))
                * crack
                * vertical;
            let value = value.clamp(0.05, 0.95);
            // A grey with a little warmth, in sRGB.
            let channel = |k: f32| ((value * k).clamp(0., 1.) * 255.) as u8;
            bytes.extend([channel(1.08), channel(0.98), channel(0.88), 255]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: ROCK_SIDE as u32,
            height: ROCK_SIDE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = repeat();
    image
}

fn repeat() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        // A wall is seen at a steep angle from the camera of a strategy game: without this the rock
        // blurs in the distance.
        anisotropy_clamp: 8,
        ..default()
    })
}

/// The image with its mip levels (a box-like reduction of each level from the one above), so that a
/// wall far from the camera does not shimmer. The data holds the levels one after the other.
pub(crate) fn with_mips(image: Image) -> Image {
    let Ok(dynamic) = image.clone().try_into_dynamic() else {
        return image;
    };
    let rgba = dynamic.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let levels = 32 - width.max(height).leading_zeros();
    let mut data = Vec::new();
    for level in 0..levels {
        let (w, h) = ((width >> level).max(1), (height >> level).max(1));
        if level == 0 {
            data.extend_from_slice(rgba.as_raw());
        } else {
            let reduced =
                image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle);
            data.extend_from_slice(reduced.as_raw());
        }
    }
    // `Image::new` checks (in a debug build) that the data is exactly one level. So the image is made
    // from the first level, and the data of all levels and their count are set after.
    let mut out = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.as_raw().clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    out.data = Some(data);
    out.texture_descriptor.mip_level_count = levels;
    out.sampler = repeat();
    out
}

/// The look of the walls of the selected map, or `None` when the walls keep the ground material (the
/// map has terrain, and neither a `ground.cliff` nor ground layers).
pub(crate) fn cliff_look(
    acquired: &AcquiredPackages,
    has_layers: bool,
    quality: Quality,
    images: &mut Assets<Image>,
    model_state: &mut ModelState,
    materials: &mut Assets<GroundMaterial>,
) -> Option<CliffLook> {
    let cliff = acquired
        .0
        .presentation
        .ground
        .as_ref()
        .and_then(|ground| ground.cliff.as_ref());
    if cliff.is_none() && !has_layers {
        return None;
    }
    let authored = cliff.and_then(|cliff| {
        let bytes = &acquired
            .0
            .presentation
            .images
            .get(&cliff.base_colour)?
            .bytes;
        let dynamic = image::load_from_memory(bytes).ok()?;
        let mut image = Image::from_dynamic(dynamic, true, RenderAssetUsages::MAIN_WORLD);
        image.sampler = repeat();
        Some(images.add(with_mips(image)))
    });
    let source = authored.unwrap_or_else(|| images.add(with_mips(rock_image())));
    let tint = cliff
        .and_then(|cliff| crate::widgets::primitives::parse_colour(&cliff.tint))
        .unwrap_or(Color::WHITE);
    let base = StandardMaterial {
        base_color: tint,
        base_color_texture: Some(model_state.texture(&source, quality, images)),
        perceptual_roughness: 1.0,
        reflectance: 0.1,
        ..default()
    };
    Some(CliffLook {
        material: materials.add(GroundMaterial {
            base,
            extension: GroundExtension::wall(),
        }),
        tile_size: cliff.map_or(4., |cliff| cliff.tile_size),
        foot_shade: cliff.map_or(0.45, |cliff| cliff.foot_shade),
        foot_height: cliff.map_or(1.2, |cliff| cliff.foot_height),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when the engine rock does not tile: the left column must continue into the right column and
    /// the top row into the bottom row with no more change than a neighbouring pair inside the image.
    /// (A noise with the wrong period shows a seam that the wall repeats every four metres.)
    #[test]
    fn the_engine_rock_tiles_without_a_seam() {
        let image = rock_image();
        let data = image.data.as_ref().unwrap();
        let at = |x: usize, y: usize| data[(y * ROCK_SIDE + x) * 4] as i32;
        let (mut inside, mut seam) = (0i64, 0i64);
        for i in 0..ROCK_SIDE {
            for j in 0..ROCK_SIDE - 1 {
                inside += i64::from((at(j, i) - at(j + 1, i)).abs());
                inside += i64::from((at(i, j) - at(i, j + 1)).abs());
            }
            seam += i64::from((at(ROCK_SIDE - 1, i) - at(0, i)).abs());
            seam += i64::from((at(i, ROCK_SIDE - 1) - at(i, 0)).abs());
        }
        let per_pair_inside = inside as f64 / (2 * ROCK_SIDE * (ROCK_SIDE - 1)) as f64;
        let per_pair_seam = seam as f64 / (2 * ROCK_SIDE) as f64;
        assert!(
            per_pair_seam < per_pair_inside * 1.6 + 1.0,
            "seam {per_pair_seam} against {per_pair_inside}"
        );
        // The mip levels hold every level down to 1 by 1.
        let mipped = with_mips(rock_image());
        assert_eq!(mipped.texture_descriptor.mip_level_count, 8);
        let bytes: usize = (0..8).map(|l| ((ROCK_SIDE >> l).max(1)).pow(2) * 4).sum();
        assert_eq!(mipped.data.as_ref().unwrap().len(), bytes);
        // It is rock, not a flat colour.
        let (min, max) = data
            .chunks(4)
            .fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        assert!(max - min > 60, "{min}..{max}");
    }

    /// Red when the engine rock has no vertical cracks. A crack is a texel that is darker than both
    /// of its neighbours 3 texels away on one axis: a vertical crack is dark against its left and
    /// right neighbours, a horizontal one against the texels above and below. The rock of a wall
    /// must have more vertical cracks than horizontal ones (the strata are not cracks: they change
    /// slowly, so no texel is much darker than the texels 3 away).
    #[test]
    fn the_engine_rock_has_vertical_cracks() {
        let image = rock_image();
        let data = image.data.as_ref().unwrap();
        let at = |x: i32, y: i32| {
            let side = ROCK_SIDE as i32;
            i32::from(
                data[(y.rem_euclid(side) as usize * ROCK_SIDE + x.rem_euclid(side) as usize) * 4],
            )
        };
        let (mut vertical, mut horizontal) = (0u32, 0u32);
        for y in 0..ROCK_SIDE as i32 {
            for x in 0..ROCK_SIDE as i32 {
                let here = at(x, y);
                if here + 20 < at(x - 3, y) && here + 20 < at(x + 3, y) {
                    vertical += 1;
                }
                if here + 20 < at(x, y - 3) && here + 20 < at(x, y + 3) {
                    horizontal += 1;
                }
            }
        }
        assert!(
            vertical > horizontal * 2 && vertical > 150,
            "vertical {vertical} against horizontal {horizontal}"
        );
    }
}
