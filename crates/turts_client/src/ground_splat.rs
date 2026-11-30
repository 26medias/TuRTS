//! API 0.2.34: ground layers. The map paints up to four layers over the base ground with shapes
//! (`turts_mod_api::ground_layers`). The client turns the shapes into one RGBA mask at load, and the
//! layer images into one array texture with mip levels. The ground shader (`ground.wesl`) blends them.
//! This is presentation only: no system here reads or writes simulation state.
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{
        Extent3d, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
        TextureViewDescriptor, TextureViewDimension,
    },
};
use turts_mod_api::GroundLayersDef;

use crate::{ground::Splat, models::Quality};

/// The side of one mask texel in metres, when the map is small enough. A larger ground gets larger
/// texels so that the mask never has more than `MAX_MASK_SIDE` texels on a side.
pub const MASK_TEXEL: f32 = 0.5;
pub const MAX_MASK_SIDE: u32 = 2048;

/// The mask of the layers: the channels red, green, blue and alpha are layers 1 to 4.
#[derive(Debug, PartialEq)]
pub struct MaskRaster {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Paint the shapes of every layer into a mask that covers the ground: `origin` is the world point
/// (x, z) of the corner of texel (0, 0) and `extent` is the size of the ground. A texel takes the
/// strongest coverage of the shapes of its layer, sampled at the centre of the texel.
pub fn rasterise_mask(layers: &GroundLayersDef, origin: Vec2, extent: Vec2) -> MaskRaster {
    let texel = MASK_TEXEL.max(extent.max_element() / MAX_MASK_SIDE as f32);
    let width = ((extent.x / texel).ceil() as u32).clamp(1, MAX_MASK_SIDE);
    let height = ((extent.y / texel).ceil() as u32).clamp(1, MAX_MASK_SIDE);
    let mut data = vec![0u8; (width * height * 4) as usize];
    // The texel size that makes the mask cover the whole ground.
    let step = Vec2::new(extent.x / width as f32, extent.y / height as f32);
    for (channel, layer) in layers.layers.iter().enumerate().take(4) {
        for shape in &layer.shapes {
            let (x0, y0, x1, y1) = shape.bounds();
            let first = |low: f32, base: f32, size: f32, count: u32| {
                (((low - base) / size).floor().max(0.0) as u32).min(count)
            };
            let last = |high: f32, base: f32, size: f32, count: u32| {
                (((high - base) / size).ceil().max(0.0) as u32 + 1).min(count)
            };
            let (px0, px1) = (
                first(x0, origin.x, step.x, width),
                last(x1, origin.x, step.x, width),
            );
            let (py0, py1) = (
                first(y0, origin.y, step.y, height),
                last(y1, origin.y, step.y, height),
            );
            for py in py0..py1 {
                let y = origin.y + (py as f32 + 0.5) * step.y;
                for px in px0..px1 {
                    let x = origin.x + (px as f32 + 0.5) * step.x;
                    let coverage = shape.coverage(x, y);
                    if coverage <= 0.0 {
                        continue;
                    }
                    let value = (coverage * 255.0).round() as u8;
                    let at = ((py * width + px) * 4) as usize + channel;
                    data[at] = data[at].max(value);
                }
            }
        }
    }
    MaskRaster {
        width,
        height,
        data,
    }
}

/// The number of mip levels of a square texture, down to 1 by 1.
pub fn mip_levels(side: u32) -> u32 {
    32 - side.max(1).leading_zeros()
}

/// One array texture from the layer images, in layer order. Every image is resampled to `side` by
/// `side` texels. The data holds each layer with all its mip levels, one layer after the other.
pub fn layer_array(sources: &[image::RgbaImage], side: u32) -> Image {
    let levels = mip_levels(side);
    let mut data = Vec::new();
    for source in sources {
        let mut level = if source.width() == side && source.height() == side {
            source.clone()
        } else {
            image::imageops::resize(source, side, side, image::imageops::FilterType::Triangle)
        };
        for index in 0..levels {
            data.extend_from_slice(level.as_raw());
            if index + 1 < levels {
                level = image::imageops::resize(
                    &level,
                    (level.width() / 2).max(1),
                    (level.height() / 2).max(1),
                    image::imageops::FilterType::Triangle,
                );
            }
        }
    }
    Image {
        data: Some(data),
        texture_descriptor: TextureDescriptor {
            label: Some("ground layers"),
            size: Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: sources.len() as u32,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        texture_view_descriptor: Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..default()
        }),
        sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            anisotropy_clamp: 8,
            ..default()
        }),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    }
}

/// The mask as an image: bilinear, clamped at the edge, no mip levels.
pub fn mask_image(mask: MaskRaster) -> Image {
    let mut result = Image::new(
        Extent3d {
            width: mask.width,
            height: mask.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        mask.data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    result.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    result
}

/// The GPU side of the layers of one map. The materials of the ground hold clones of the handles.
#[derive(Resource, Clone)]
pub struct SplatGround {
    pub layers: Handle<Image>,
    pub mask: Handle<Image>,
    pub uniform: Splat,
    pub quality: Quality,
    pub side: u32,
}

fn linear_tint(hex: &str) -> Vec3 {
    let colour = crate::widgets::primitives::parse_colour(hex)
        .unwrap_or(Color::WHITE)
        .to_linear();
    Vec3::new(colour.red, colour.green, colour.blue)
}

/// The images of the layers, base ground first. `None` when one of them does not decode.
fn decode_layers(
    presentation: &crate::acquire::PresentationContent,
) -> Option<Vec<image::RgbaImage>> {
    let ground = presentation.ground.as_ref()?;
    let layers = ground.layers.as_ref()?;
    std::iter::once(&ground.base_colour)
        .chain(layers.layers.iter().map(|layer| &layer.base_colour))
        .map(|id| {
            let bytes = &presentation.images.get(id)?.bytes;
            image::load_from_memory(bytes)
                .ok()
                .map(|image| image.to_rgba8())
        })
        .collect()
}

/// Build the mask and the array of a map that has `ground.layers`. The array has the side of the
/// largest layer image, at most the limit of the graphics quality.
pub fn build_splat(
    presentation: &crate::acquire::PresentationContent,
    map_size: (f32, f32),
    quality: Quality,
    images: &mut Assets<Image>,
) -> Option<SplatGround> {
    let ground = presentation.ground.as_ref()?;
    let definition = ground.layers.as_ref()?;
    let sources = decode_layers(presentation)?;
    let margin = presentation
        .environment
        .as_ref()
        .map_or(0.0, |environment| environment.ground_margin);
    let (width, depth) =
        crate::environment::ground_extent(map_size, presentation.environment.as_ref());
    let origin = Vec2::splat(-margin);
    let extent = Vec2::new(width, depth);
    let side = sources
        .iter()
        .map(|source| source.width().max(source.height()))
        .max()?
        .min(quality.texture_limit());
    let mask = images.add(mask_image(rasterise_mask(definition, origin, extent)));
    let layers = images.add(layer_array(&sources, side));
    let mut uniform = Splat {
        area: Vec4::new(origin.x, origin.y, 1.0 / extent.x, 1.0 / extent.y),
        ..Splat::default()
    };
    let base_tint = linear_tint(&definition.base_tint);
    uniform.info[0] = Vec4::new(ground.tile_size, base_tint.x, base_tint.y, base_tint.z);
    for (slot, layer) in definition.layers.iter().enumerate() {
        let tint = linear_tint(&layer.tint);
        uniform.info[slot + 1] = Vec4::new(layer.tile_size, tint.x, tint.y, tint.z);
    }
    uniform.params = Vec4::new(
        (definition.layers.len() + 1) as f32,
        definition.variation.macro_strength,
        definition.variation.macro_scale,
        f32::from(u8::from(definition.variation.break_tiling)),
    );
    Some(SplatGround {
        layers,
        mask,
        uniform,
        quality,
        side,
    })
}

/// `Update`: when the graphics quality changes, build the layer array again at the new size and point
/// every ground material at it. The mask does not depend on the quality, but it is cheap to paint again.
pub fn sync_splat_quality(
    settings: Res<crate::models::GraphicsSettings>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    splat: Option<ResMut<SplatGround>>,
    mut materials: ResMut<Assets<crate::ground::GroundMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let (Some(acquired), Some(mut splat)) = (acquired, splat) else {
        return;
    };
    if splat.quality == settings.quality {
        return;
    }
    let Some(next) = build_splat(
        &acquired.0.presentation,
        acquired.0.map_size,
        settings.quality,
        &mut images,
    ) else {
        splat.quality = settings.quality;
        return;
    };
    let ids: Vec<_> = materials
        .iter()
        .filter(|(_, material)| material.extension.splat_layers.is_some())
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        if let Some(mut material) = materials.get_mut(id) {
            material.extension.set_splat(&next);
        }
    }
    *splat = next;
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{GroundLayerDef, GroundShapeDef, GroundShapeKind, WorldPos};

    fn disc(x: f32, y: f32, radius: f32, feather: f32) -> GroundShapeDef {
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

    fn layers(shapes_by_layer: Vec<Vec<GroundShapeDef>>) -> GroundLayersDef {
        GroundLayersDef {
            layers: shapes_by_layer
                .into_iter()
                .map(|shapes| GroundLayerDef {
                    base_colour: "t:x".into(),
                    tile_size: 8.0,
                    tint: "#ffffff".into(),
                    shapes,
                })
                .collect(),
            base_tint: "#ffffff".into(),
            variation: default(),
        }
    }

    /// Red when a layer paints into the channel of another layer, when the mask origin is wrong (the
    /// shape lands at the wrong world place), or when a texel outside the shape is not 0.
    #[test]
    fn each_layer_paints_its_own_channel_at_the_right_world_place() {
        let def = layers(vec![
            vec![disc(10.0, 6.0, 4.0, 1.0)],
            vec![],
            vec![disc(20.0, 12.0, 2.0, 1.0)],
        ]);
        // The ground starts at (-5, -5) and is 40 by 30 metres.
        let mask = rasterise_mask(&def, Vec2::splat(-5.0), Vec2::new(40.0, 30.0));
        assert_eq!((mask.width, mask.height), (80, 60));
        let at = |x: f32, y: f32, channel: usize| {
            let px = ((x + 5.0) / 0.5) as u32;
            let py = ((y + 5.0) / 0.5) as u32;
            mask.data[((py * mask.width + px) * 4) as usize + channel]
        };
        assert_eq!(at(10.0, 6.0, 0), 255);
        assert_eq!(at(10.0, 6.0, 2), 0);
        assert_eq!(at(20.0, 12.0, 2), 255);
        assert_eq!(at(20.0, 12.0, 0), 0);
        assert_eq!(at(10.0, 12.0, 0), 0);
        assert_eq!(at(0.0, 0.0, 1), 0);
        // The edge: 0 outside, between 0 and 255 inside the feather.
        assert_eq!(at(14.4, 6.0, 0), 0);
        let soft = at(13.6, 6.0, 0);
        assert!(soft > 0 && soft < 255, "{soft}");
    }

    /// Red when a big ground gets more than 2048 texels on a side.
    #[test]
    fn a_big_ground_gets_larger_texels() {
        let def = layers(vec![vec![disc(500.0, 500.0, 100.0, 5.0)]]);
        let mask = rasterise_mask(&def, Vec2::ZERO, Vec2::new(4000.0, 1000.0));
        assert_eq!(mask.width, MAX_MASK_SIDE);
        assert_eq!(mask.height, 512);
        let at = |x: usize, y: usize| mask.data[(y * mask.width as usize + x) * 4];
        assert_eq!(at((500.0 / 4000.0 * 2048.0) as usize, 256), 255);
    }

    /// Red when the mip data does not hold every level of every layer (the GPU upload would fail or
    /// read the wrong layer).
    #[test]
    fn the_array_holds_every_level_of_every_layer() {
        assert_eq!(mip_levels(1024), 11);
        assert_eq!(mip_levels(512), 10);
        assert_eq!(mip_levels(1), 1);
        let red = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 0, 255]));
        let blue = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 0, 255, 255]));
        let array = layer_array(&[red, blue], 64);
        let one_layer: usize = (0..7).map(|l| (64usize >> l).pow(2) * 4).sum();
        let data = array.data.as_ref().unwrap();
        assert_eq!(data.len(), one_layer * 2);
        assert_eq!(&data[..4], &[255, 0, 0, 255]);
        assert_eq!(&data[one_layer..one_layer + 4], &[0, 0, 255, 255]);
        let size = array.texture_descriptor.size;
        assert_eq!(
            (size.width, size.height, size.depth_or_array_layers),
            (64, 64, 2)
        );
        assert_eq!(array.texture_descriptor.mip_level_count, 7);
    }
}
