// Forward/deferred PBR path from Bevy 0.20.0 (MIT OR Apache-2.0), with a bounded ground layer.
import bevy_pbr::{
    render::{
        pbr_types,
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
    },
    decal::clustered::apply_decals,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

@if(MESHLET_MESH_MATERIAL_PASS)
import bevy_pbr::meshlet::visibility_buffer_resolve::resolve_vertex_output;

@if(MATERIAL_OIT_ENABLED)
import bevy_core_pipeline::oit::draw::oit_draw;

@if(FORWARD_DECAL)
import bevy_pbr::decal::forward::get_forward_decal_info;

struct Patch {
    centre_rotation: vec4<f32>,
    half_size_feather_opacity: vec4<f32>,
}
struct Layer {
    colour: vec4<f32>,
    settings: vec4<f32>,
    patches: array<Patch, 16>,
}
@group(3) @binding(100) var<uniform> layer: Layer;
@group(3) @binding(101) var layer_texture: texture_2d<f32>;
@group(3) @binding(102) var layer_sampler: sampler;
@group(3) @binding(103) var<uniform> fog_grid: vec4<f32>;
@group(3) @binding(104) var fog_texture: texture_2d<f32>;
@group(3) @binding(105) var fog_sampler: sampler;

// API 0.2.34: ground layers (ground_splat.rs). info[i] is the tile size and the tint of layer i (0 is the
// base ground). params: x is the number of layers with the base, y the strength and z the size of the
// slow brightness change, w is 1 when the repeat of the images is broken.
struct Splat {
    area: vec4<f32>,
    info: array<vec4<f32>, 5>,
    params: vec4<f32>,
}
@group(3) @binding(106) var<uniform> splat: Splat;
@group(3) @binding(107) var splat_layers: texture_2d_array<f32>;
@group(3) @binding(108) var splat_layers_sampler: sampler;
@group(3) @binding(109) var splat_mask: texture_2d<f32>;
@group(3) @binding(110) var splat_mask_sampler: sampler;

// API 0.2.37: the map of the legal ground of the placement mode (placement_overlay.rs) on a map with terrain.
// placement.xy is the size of the map in metres, placement.z is 1 while the overlay is on.
@group(3) @binding(111) var<uniform> placement: vec4<f32>;
@group(3) @binding(112) var placement_map: texture_2d<f32>;
@group(3) @binding(113) var placement_map_sampler: sampler;

fn lattice(p: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(p.x) * 2654435761u) ^ (bitcast<u32>(p.y) * 2246822519u);
    h = h ^ (h >> 15u);
    h = h * 739982445u;
    h = h ^ (h >> 12u);
    h = h * 696954169u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 16777216.0;
}

// Smooth value noise from 0 to 1, the same as value_noise in turts_mod_api (ground_layers.rs).
fn value_noise(p: vec2<f32>) -> f32 {
    let base = floor(p);
    let f = p - base;
    let s = f * f * (3.0 - 2.0 * f);
    let i = vec2<i32>(base);
    let top = mix(lattice(i), lattice(i + vec2<i32>(1, 0)), s.x);
    let bottom = mix(lattice(i + vec2<i32>(0, 1)), lattice(i + vec2<i32>(1, 1)), s.x);
    return mix(top, bottom, s.y);
}

// One layer image at a world place. With break_tiling a second copy (turned, and at 0.71 of the scale)
// takes over where a smooth noise is high, so that no repeat shows. Gradients come from the caller, so a
// branch on the noise or on the mask never reads a wrong mip level.
fn sample_layer(i: u32, world: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let info = splat.info[i];
    let inv = 1.0 / info.x;
    var pick = 0.0;
    if splat.params.w > 0.5 {
        pick = smoothstep(0.3, 0.7, value_noise(world * inv / 1.7 + vec2<f32>(11.0 * f32(i), 3.0)));
    }
    var c = vec3<f32>(0.0);
    if pick < 0.999 {
        c = (1.0 - pick) * textureSampleGrad(splat_layers, splat_layers_sampler, world * inv, i32(i), dx * inv, dy * inv).rgb;
    }
    if pick > 0.001 {
        let turn = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
        let k = 0.71 * inv;
        let other = turn * world * k + vec2<f32>(0.37 * f32(i), 0.21);
        c += pick * textureSampleGrad(splat_layers, splat_layers_sampler, other, i32(i), turn * dx * k, turn * dy * k).rgb;
    }
    return c * info.yzw;
}

// Fog texels: red is observed, green is explored (fog_field.rs). Cubic B-spline through four
// bilinear taps (GPU Gems 2, ch. 20): smooth with no visible cell steps at any zoom.
fn fog_field(world: vec2<f32>) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(fog_texture));
    let coord = world / fog_grid.x - 0.5;
    let base = floor(coord);
    let f = coord - base;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    let w1 = (3.0 * f3 - 6.0 * f2 + 4.0) / 6.0;
    let w2 = (-3.0 * f3 + 3.0 * f2 + 3.0 * f + 1.0) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let p0 = (base - 1.0 + w1 / g0 + 0.5) / size;
    let p1 = (base + 1.0 + w3 / g1 + 0.5) / size;
    let a = textureSampleLevel(fog_texture, fog_sampler, vec2<f32>(p0.x, p0.y), 0.0).rg;
    let b = textureSampleLevel(fog_texture, fog_sampler, vec2<f32>(p1.x, p0.y), 0.0).rg;
    let c = textureSampleLevel(fog_texture, fog_sampler, vec2<f32>(p0.x, p1.y), 0.0).rg;
    let d = textureSampleLevel(fog_texture, fog_sampler, vec2<f32>(p1.x, p1.y), 0.0).rg;
    return g0.y * (g0.x * a + g1.x * b) + g1.y * (g0.x * c + g1.x * d);
}

fn layer_mask(world: vec2<f32>) -> f32 {
    var mask = 0.0;
    for (var i = 0u; i < min(u32(layer.settings.x),16u); i += 1u) {
        let zone = layer.patches[i];
        let delta = world - zone.centre_rotation.xy;
        let c = zone.centre_rotation.z;
        let s = zone.centre_rotation.w;
        let local = vec2<f32>(c*delta.x+s*delta.y, -s*delta.x+c*delta.y);
        let edge = zone.half_size_feather_opacity.xy - abs(local);
        let weight = smoothstep(0.0, max(zone.half_size_feather_opacity.z, 0.00001), min(edge.x,edge.y));
        mask = max(mask, weight * zone.half_size_feather_opacity.w);
    }
    return mask;
}

@fragment
fn fragment(
@if(MESHLET_MESH_MATERIAL_PASS)
    @builtin(position) frag_coord: vec4<f32>,
@if(!MESHLET_MESH_MATERIAL_PASS)
    vertex_output: VertexOutput,
@if(!MESHLET_MESH_MATERIAL_PASS)
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
@if(MESHLET_MESH_MATERIAL_PASS)
    let vertex_output = resolve_vertex_output(frag_coord);
@if(MESHLET_MESH_MATERIAL_PASS)
    let is_front = true;

    var in = vertex_output;

    // If we're in the crossfade section of a visibility range, conditionally
    // discard the fragment according to the visibility pattern.
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);

@if(FORWARD_DECAL)
    let forward_decal_info = get_forward_decal_info(in);
@if(FORWARD_DECAL)
    in.world_position = forward_decal_info.world_position;
@if(FORWARD_DECAL)
    in.uv = forward_decal_info.uv;

    // generate a PbrInput struct from the StandardMaterial bindings
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // The fog of war: red is observed, green is explored (fog_field above). A ground with no fog has all seen.
    var seen = vec2<f32>(1.0, 1.0);
    if fog_grid.w > 0.5 {
        seen = fog_field(in.world_position.xz);
    }
    // Decoration (layer.settings.w is 1) is not drawn on ground that nobody has explored: an unexplored
    // place must not show a rock, whatever the fog level is.
    if layer.settings.w > 0.5 && layer.settings.w < 1.5 && seen.y < 0.1 {
        discard;
    }

    if splat.params.x > 0.5 {
        let world = in.world_position.xz;
        let dx = dpdx(world);
        let dy = dpdy(world);
        let count = u32(splat.params.x);
        let m = textureSampleLevel(splat_mask, splat_mask_sampler, (world - splat.area.xy) * splat.area.zw, 0.0);
        let flat_ground = sample_layer(0u, world, dx, dy);
        var c = flat_ground;
        if count > 1u && m.r > 0.002 {
            c = mix(c, sample_layer(1u, world, dx, dy), m.r);
        }
        if count > 2u && m.g > 0.002 {
            c = mix(c, sample_layer(2u, world, dx, dy), m.g);
        }
        if count > 3u && m.b > 0.002 {
            c = mix(c, sample_layer(3u, world, dx, dy), m.b);
        }
        if count > 4u && m.a > 0.002 {
            c = mix(c, sample_layer(4u, world, dx, dy), m.a);
        }
        // A slow change of brightness over the ground: two scales of noise, so that no tile looks the same.
        let wide = value_noise(world / splat.params.z) * 2.0 - 1.0;
        let fine = value_noise(world / (splat.params.z * 0.29) + vec2<f32>(5.2, 1.3)) * 2.0 - 1.0;
        c = c * (1.0 + splat.params.y * (0.7 * wide + 0.3 * fine));
        // The painted detail (tracks, aprons, patches) fades out on ground that nobody has explored, so that
        // the layers do not show where the map leads through the fog.
        c = mix(flat_ground, c, smoothstep(0.0, 0.4, seen.y));
        // API 0.2.38: the vertex colour of the cell tops (the tint by height, the lip along a height edge, the shade at the foot of a
        // wall) works on a ground with layers too; the layers replaced the whole colour before.
@if(VERTEX_COLORS)
        c = c * in.color.rgb;
        pbr_input.material.base_color = vec4<f32>(c, pbr_input.material.base_color.a);
    }

    let mask = layer_mask(in.world_position.xz);
    // Always sample outside the varying mask branch so texture derivatives stay valid.
    let colour = layer.colour * textureSample(layer_texture, layer_sampler, in.world_position.xz / layer.settings.y);
    pbr_input.material.base_color = mix(pbr_input.material.base_color, colour, mask);
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, layer.settings.z, mask);
    pbr_input.N = normalize(mix(pbr_input.N, pbr_input.world_normal, mask));

    if fog_grid.w > 0.5 {
        // Same formula as fog_field::ground_level. Remembered ground also loses half its colour.
        var before = mix(0.0627, 0.3529, seen.y);
        // API 0.2.38: the walls (settings.w is 2) of ground that nobody has explored get a higher floor than the ground:
        // the rock image is darker than the ground image, so with the ground floor a wall there was a black box.
        if layer.settings.w > 1.5 {
            before = mix(0.34, 0.3529, seen.y);
        }
        let level = before + (1.0 - before) * seen.x;
        let rgb = pbr_input.material.base_color.rgb;
        let grey = vec3<f32>(dot(rgb, vec3<f32>(0.299, 0.587, 0.114)));
        let faded = mix(rgb, grey, 0.5 * clamp(seen.y - seen.x, 0.0, 1.0));
        pbr_input.material.base_color = vec4<f32>(faded * level, pbr_input.material.base_color.a);
    }

    // The placement overlay: on the cell tops (a face that looks up), over the surface, and on the walls of the own
    // cliff material (layer.settings.w is 2). The foot of such a wall leans out over the lower ground (API 0.2.38), so
    // it covers the first metres of the ground there: the map is painted on the wall by world X and Z, as a projection
    // from above, so that the map has no gap at the foot of a cliff. The old cell-top wall faces sideways and stays clear.
    if placement.z > 0.5 && (pbr_input.world_normal.y > 0.5 || layer.settings.w > 1.5) {
        let p = textureSampleLevel(placement_map, placement_map_sampler, in.world_position.xz / placement.xy, 0.0);
        pbr_input.material.base_color = vec4<f32>(mix(pbr_input.material.base_color.rgb, p.rgb, p.a), pbr_input.material.base_color.a);
        pbr_input.material.emissive = pbr_input.material.emissive + vec4<f32>(p.rgb * p.a * 0.35, 0.0);
    }

    // alpha discard
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    // clustered decals
    apply_decals(&pbr_input);

    // write the gbuffer, lighting pass id, and optionally normal and motion_vector textures
@if(PREPASS_PIPELINE)
    let out = deferred_output(in, pbr_input);
    // in forward mode, we calculate the lit color immediately, and then apply some post-lighting effects here.
    // in deferred mode the lit color and these effects will be calculated in the deferred lighting shader
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }

    // apply in-shader post processing (fog, alpha-premultiply, and also tonemapping, debanding if the camera is non-hdr)
    // note this does not include fullscreen postprocessing effects like bloom.
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

@if(MATERIAL_OIT_ENABLED) {
    let alpha_mode = pbr_input.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND {
        // The fragments will only be drawn during the oit resolve pass.
        oit_draw(in.position, vec4(out.color.rgb * out.color.a, out.color.a));
        discard;
    }
    // Both `Premultiplied` and `Add` colors are premultiplied in `premultiply_alpha()`
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED
        || alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        // The fragments will only be drawn during the oit resolve pass.
        oit_draw(in.position, out.color);
        discard;
    }
}

@if(FORWARD_DECAL)
        out.color.a = min(forward_decal_info.alpha, out.color.a);

        return out;
}
