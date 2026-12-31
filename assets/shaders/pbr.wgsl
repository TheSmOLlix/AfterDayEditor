// The loop of `parallax_uv` ends at another step in every pixel. Its heights need no exact mip level,
// and browsers refuse the shader without this.
diagnostic(off, derivative_uniformity);

// AfterDay Engine - Clean-Room Cook-Torrance GGX PBR + ClearCoat + SSS + PCF Shadows + Height Fog (WGSL)

const PI: f32 = 3.14159265359;

// What a pipeline is made for. What it rules out is not even part of its shader, which on a phone
// costs time in every pixel although nothing uses it.
override MOTION: bool = true;  // how things moved is written down for the smoothing over frames
override LEAN: bool = false;   // `classic` light without spots, paint, probes or anything read from the screen
override SURFACE: u32 = 0u;    // 0=any, 1=a model without coat, pattern or relief, 2=the ground
override VIEW: u32 = 0u;       // what a tester wants to see instead, see debug.rs
override WIRE: bool = false;   // only the edges of the triangles

fn is_classic() -> bool {
    return LEAN || frame.classic_params.x > 0.5;
}

struct FrameUniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    unjittered_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    sun_view_proj: array<mat4x4<f32>, 3>,
    cascade_splits: vec4<f32>,
    camera_forward: vec4<f32>,
    camera_pos_time: vec4<f32>,
    sun_dir_intensity: vec4<f32>,
    sun_color_bias: vec4<f32>,
    sky_zenith_intensity: vec4<f32>,
    sky_horizon_rayleigh: vec4<f32>,
    sky_ground_mie: vec4<f32>,
    fog_color_density: vec4<f32>,
    fog_sun_falloff: vec4<f32>,
    fog_params: vec4<f32>,
    misc_params: vec4<f32>,
    screen_params: vec4<f32>,
    spot_params: vec4<f32>,    // x=spot light count, y=frame number for shadow noise
    classic_params: vec4<f32>, // x=1 if Godot's formulas rule, y=ambient, z=aerial perspective, w=haze density
    haze: vec4<f32>,           // rgb, w=anisotropy
    mist_center: vec4<f32>,    // xyz, w=density
    mist_half: vec4<f32>,      // xyz, w=falloff
    mist_color: vec4<f32>,     // rgb, w=edge
    mist_glow: vec4<f32>,      // rgb, w=how much of the sky lights the haze
    snow: vec4<f32>,           // xyz=center, w=how much
};

struct GpuPointLight {
    pos_radius: vec4<f32>,     // xyz=world pos, w=radius
    color_intensity: vec4<f32>, // rgb=color, w=intensity
    shadow_params: vec4<f32>,  // x=first cube face layer, -1=no shadow
};

struct GpuSpotLight {
    pos_range: vec4<f32>,       // xyz=world pos, w=range
    dir_cos_outer: vec4<f32>,   // xyz=direction of the beam, w=cos(outer angle)
    radiance_falloff: vec4<f32>, // rgb=color * intensity, w=1 / half distance squared
    cone_shadow: vec4<f32>,     // x=cos(inner angle), y=shadow map layer or -1, z=map width at 1 m, w=near plane
    view_proj: mat4x4<f32>,
};

struct InstanceData {
    model: mat4x4<f32>,
    prev_model: mat4x4<f32>,
    normal_matrix: mat4x4<f32>,
    base_color: vec4<f32>,
    material_params: vec4<f32>,   // x=metallic, y=roughness, z=reflectance, w=ao
    coat_sss_params: vec4<f32>,   // x=clearcoat, y=clearcoat_roughness, z=subsurface, w=detail_scale
    subsurface_color: vec4<f32>,  // rgb=sss color, a=detail_strength
    emissive_color: vec4<f32>,    // rgb=emissive, a=emissive_strength
    texture_params: vec4<f32>,    // x=base color texture array layer, -1=none
    surface_params: vec4<f32>,    // x=uv_scale, y=normal_strength, z=sheen, w=pattern_id
    filter_params: vec4<f32>,     // x=1 for nearest (pixel-art) sampling
    texture_params2: vec4<f32>,   // x=ao, y=height, z=emissive, w=roughness
    veil: vec4<f32>,              // xy=direction (xz world), z=reach, w=1 when there is one
};

struct GpuTerrainMaterial {
    layer_colors: array<vec4<f32>, 8>,
    layer_params: array<vec4<f32>, 8>, // x=roughness, y=metallic, z=uv_scale, w=base_color_tex
    layer_normal_tex: vec4<f32>,
    slope_params: vec4<f32>,           // x=auto_slope_enabled, y=slope_start, z=slope_end
    ground: vec4<f32>,                 // x=first point or -1, y=points in a row, z=step
    ground_origin: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(1) var<storage, read> point_lights: array<GpuPointLight>;
@group(0) @binding(2) var shadow_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(4) var ssao_tex: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var ibl_cubemap: texture_cube<f32>;
@group(0) @binding(7) var<storage, read> spot_lights: array<GpuSpotLight>;
@group(0) @binding(8) var spot_shadow_maps: texture_depth_2d_array;

struct PaintLayer {
    corner: vec4<f32>, // x, z=corner, y=height of the floor, w=cells per metre
    size: vec4<f32>,   // x, y=cells, z=roughness, w=1 if there is a layer
    color: vec4<f32>,
    glow: vec4<f32>,
};
@group(0) @binding(9) var<uniform> paint_layer: PaintLayer;
@group(0) @binding(10) var paint_tex: texture_2d<f32>; // r=paint, g=water
@group(0) @binding(11) var scene_depth: texture_depth_2d;
@group(0) @binding(12) var scene_hdr: texture_2d<f32>;
@group(0) @binding(13) var point_shadow_maps: texture_depth_2d_array;
@group(0) @binding(14) var probe_cubemap: texture_cube<f32>;

@group(1) @binding(0) var<storage, read> instances: array<InstanceData>;
@group(1) @binding(1) var base_color_textures: texture_2d_array<f32>;
@group(1) @binding(2) var material_sampler: sampler;
@group(1) @binding(3) var linear_material_textures: texture_2d_array<f32>;
@group(1) @binding(4) var<storage, read> skin_matrices: array<mat4x4<f32>>;
@group(1) @binding(5) var<storage, read> terrain_materials: array<GpuTerrainMaterial>;
@group(1) @binding(6) var nearest_sampler: sampler;
@group(1) @binding(7) var<storage, read> ground_points: array<u32>;

const HEIGHTS_AT: u32 = 1062262u;

fn ground_layer(t_idx: u32, id: u32, turn: f32, at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let lp = terrain_materials[t_idx].layer_params[id];
    let tint = terrain_materials[t_idx].layer_colors[id].rgb;
    if (lp.w < 0.0) {
        return tint;
    }
    let cs = vec2<f32>(cos(turn), sin(turn)) * lp.z;
    let m = mat2x2<f32>(cs.x, -cs.y, cs.y, cs.x);
    return tint * textureSampleGrad(base_color_textures, material_sampler, m * at - 0.5, i32(lp.w), m * dx, m * dy).rgb;
}

fn ground_height(slot: u32, row: i32, cell: vec2<i32>) -> f32 {
    // A row is one longer than the terrain: it ends in the next one.
    let c = clamp(cell, vec2<i32>(0), vec2<i32>(row));
    return bitcast<f32>(ground_points[HEIGHTS_AT + slot * 66564u + u32(c.y * (row + 1) + c.x)]);
}

// The slope at a point is that of the cell after it; between points it is mixed over the square, not over triangles.
fn ground_normal(t_idx: u32, world: vec3<f32>) -> vec3<f32> {
    let grid = terrain_materials[t_idx].ground;
    let row = i32(grid.y);
    let at = clamp((world.xz - terrain_materials[t_idx].ground_origin.xz) / grid.z, vec2<f32>(0.0), vec2<f32>(grid.y - 1.0001));
    let cell = vec2<i32>(floor(at));
    let f = at - floor(at);
    var h: array<f32, 9>;
    for (var i = 0; i < 9; i++) {
        h[i] = ground_height(t_idx, row, cell + vec2<i32>(i % 3, i / 3));
    }
    let a = normalize(vec3<f32>(h[0] - h[1], grid.z, h[0] - h[3]));
    let b = normalize(vec3<f32>(h[1] - h[2], grid.z, h[1] - h[4]));
    let c = normalize(vec3<f32>(h[3] - h[4], grid.z, h[3] - h[6]));
    let d = normalize(vec3<f32>(h[4] - h[5], grid.z, h[4] - h[7]));
    return normalize(mix(mix(a, b, f.x), mix(c, d, f.x), f.y));
}

// Every grid point holds its own layers and turn of the picture. A point's
// layer wins sharply where it covers more of the cell than the others.
fn ground_color(t_idx: u32, world: vec3<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let grid = terrain_materials[t_idx].ground;
    let row = i32(grid.y);
    let first = i32(grid.x);
    let at = clamp((world.xz - terrain_materials[t_idx].ground_origin.xz) / grid.z, vec2<f32>(0.0), vec2<f32>(grid.y - 1.0001));
    let cell = vec2<i32>(floor(at));
    let f = at - floor(at);
    let cover = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    let start = first + cell.y * row + cell.x;
    let word = vec4<u32>(ground_points[start], ground_points[start + 1], ground_points[start + row], ground_points[start + row + 1]);
    let base = word & vec4<u32>(15u);
    let over = (word >> vec4<u32>(4u)) & vec4<u32>(15u);
    let blend = vec4<f32>((word >> vec4<u32>(8u)) & vec4<u32>(255u)) / 255.0;
    let base_cover = cover * (1.0 - blend);
    let over_cover = cover * blend;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var c = 0; c < 4; c++) {
        // Points that hold the same thing are drawn once.
        var seen = false;
        for (var d = 0; d < c; d++) {
            seen = seen || word[d] == word[c];
        }
        if (seen) {
            continue;
        }
        let same = word == vec4<u32>(word[c]);
        let turn = f32((word[c] >> 16u) & 15u) * -0.392699082;
        if (blend[c] < 1.0) {
            let whole = dot(base_cover, vec4<f32>(base == vec4<u32>(base[c]))) + dot(over_cover, vec4<f32>(over == vec4<u32>(base[c])));
            let w = dot(pow((cover + whole + 1.0) / 3.0, vec4<f32>(34.0)) * cover, vec4<f32>(same));
            sum += ground_layer(t_idx, base[c], turn, world.xz, dx, dy) * w;
            total += w;
        }
        if (blend[c] > 0.0 && over[c] != base[c]) {
            let whole = dot(base_cover, vec4<f32>(base == vec4<u32>(over[c]))) + dot(over_cover, vec4<f32>(over == vec4<u32>(over[c])));
            let w = dot(pow((cover + whole + 1.0) / 3.0, vec4<f32>(34.0)) * cover, vec4<f32>(same));
            sum += ground_layer(t_idx, over[c], turn, world.xz, dx, dy) * w;
            total += w;
        }
    }
    return sum / max(total, 1e-20);
}

// `skin_matrices` holds this frame's joints, then the previous frame's from this index on.
const PREVIOUS_SKIN: u32 = 8192u;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) instance_id: u32,
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) world_tangent: vec3<f32>,
    @location(3) tangent_sign: f32,
    @location(4) uv: vec2<f32>,
    @location(5) @interpolate(flat) instance_idx: u32,
    @location(6) curr_unjittered_clip: vec4<f32>,
    @location(7) prev_unjittered_clip: vec4<f32>,
    @location(8) splat_weights: vec4<f32>,
};

struct FsOut {
    @location(0) color: vec4<f32>,
    @location(1) velocity: vec2<f32>,
};

// --- Godot's ProceduralSkyMaterial, its ambient light and its fog ---
// How the pixel is turned against its neighbours in all that is read at random points.
var<private> turn: f32;

fn set_turn(pixel: vec2<f32>) {
    let at = pixel + 5.588238 * frame.spot_params.y;
    turn = fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

fn from_disk(i: i32, count: f32) -> vec2<f32> {
    let angle = f32(i) * 2.39996323 + turn * 6.2831853;
    return vec2<f32>(cos(angle), sin(angle)) * sqrt((f32(i) + 0.5) / count);
}

// The sun's shadow, wider the further away its caster is.
fn soft_shadow(uv: vec2<f32>, cascade: i32, ref_depth: f32) -> f32 {
    let m = frame.sun_view_proj[cascade];
    let reach = 1.0 / length(vec3<f32>(m[0].x, m[1].x, m[2].x)); // half of the map, in metres
    let size = vec2<f32>(textureDimensions(shadow_map));
    let texel = 1.0 / size.x;
    let look = 0.45 / (2.0 * reach);
    var sum = 0.0;
    var count = 0.0;
    for (var i = 0; i < 8; i++) {
        let at = vec2<i32>((uv + from_disk(i, 8.0) * look) * size);
        let depth = textureLoad(shadow_map, clamp(at, vec2<i32>(0), vec2<i32>(size) - 1), cascade, 0);
        if (depth < ref_depth) {
            sum += depth;
            count += 1.0;
        }
    }
    let gap = select(0.0, (ref_depth - sum / max(count, 1.0)) * (2.0 * reach + 200.0), count > 0.5);
    let radius = max(min(gap * 0.05, 0.45) / (2.0 * reach), 1.6 * texel);
    var lit = 0.0;
    for (var i = 0; i < 14; i++) {
        lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + from_disk(i, 14.0) * radius, cascade, ref_depth);
    }
    return lit / 14.0;
}

// How much of the way from the eye to a point the sun shines on.
fn sunlit_way(cam_pos: vec3<f32>, dir: vec3<f32>, dist: f32) -> f32 {
    let far = min(dist, frame.cascade_splits.z * 0.8);
    var lit = 0.0;
    for (var i = 0; i < 10; i++) {
        let p = cam_pos + dir * far * (f32(i) + turn) / 10.0;
        let depth = dot(p - cam_pos, frame.camera_forward.xyz);
        let cascade = select(select(2, 1, depth < frame.cascade_splits.y), 0, depth < frame.cascade_splits.x);
        let q = frame.sun_view_proj[cascade] * vec4<f32>(p, 1.0);
        lit += textureSampleCompareLevel(shadow_map, shadow_sampler, q.xy * vec2<f32>(0.5, -0.5) + 0.5, cascade, q.z);
    }
    return lit / 10.0;
}

fn classic_gradient(dir: vec3<f32>, top: vec3<f32>, horizon: vec3<f32>, bottom: vec3<f32>, sun_dir: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let angle = acos(clamp(dir.y, -1.0, 1.0));
    if (dir.y < 0.0) {
        let c = clamp((angle - 1.5707963) / 1.5707963, 0.0, 1.0);
        return mix(horizon * 0.755, bottom, clamp(1.0 - pow(1.0 - c, 30.0), 0.0, 1.0));
    }
    let c = clamp(1.0 - angle / 1.5707963, 0.0, 1.0);
    let sky = mix(horizon, top, clamp(1.0 - pow(1.0 - c, 4.0), 0.0, 1.0));
    let from_sun = acos(clamp(dot(dir, sun_dir), -1.0, 1.0));
    let k = clamp(from_sun / 0.5235988, 0.0, 1.0);
    return mix(sun, sky, clamp(1.0 - pow(1.0 - k, 10.667), 0.0, 1.0));
}

fn classic_sky(dir: vec3<f32>) -> vec3<f32> {
    return classic_gradient(dir, frame.sky_zenith_intensity.rgb, frame.sky_horizon_rayleigh.rgb, frame.sky_ground_mie.rgb,
        normalize(frame.sun_dir_intensity.xyz), frame.sun_color_bias.rgb * frame.sun_dir_intensity.w / 3.14159265);
}

// What falls from that sky on a surface: the integral of the gradient, seen from above, beside and below.
fn classic_irradiance(n: vec3<f32>) -> vec3<f32> {
    let top = frame.sky_zenith_intensity.rgb;
    let horizon = frame.sky_horizon_rayleigh.rgb;
    let up = mix(horizon, top, 0.861);
    let down = frame.sky_ground_mie.rgb;
    let side = 0.5 * mix(horizon, top, 0.641) + 0.5 * mix(horizon * 0.755, down, 0.935);
    let y = clamp(n.y, -1.0, 1.0);
    return (side + (up - down) * 0.5 * y + ((up + down) * 0.5 - side) * y * y) * frame.classic_params.y;
}

fn classic_fog(color: vec3<f32>, world_pos: vec3<f32>, cam_pos: vec3<f32>) -> vec3<f32> {
    let to_pixel = world_pos - cam_pos;
    let dist = length(to_pixel);
    let dir = to_pixel / max(dist, 1e-4);
    var out = color;
    if (frame.fog_params.w > 0.5) {
        let fog_color = mix(frame.fog_color_density.rgb, classic_sky(dir), frame.classic_params.z);
        out = mix(out, fog_color, 1.0 - exp(-dist * frame.fog_color_density.w));
    }
    // Haze and mist, lit by the sun and the sky.
    let g = frame.haze.w;
    let toward = dot(dir, normalize(frame.sun_dir_intensity.xyz));
    let phase = 0.0795774715 * (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * toward, 1e-3), 1.5);
    var sunlit = 1.0;
    if (!LEAN && frame.spot_params.w > 0.5) {
        sunlit = sunlit_way(cam_pos, dir, dist);
    }
    let light = frame.sun_color_bias.rgb * frame.sun_dir_intensity.w * phase * frame.fog_params.z * sunlit
        + classic_irradiance(vec3<f32>(0.0, 1.0, 0.0)) * frame.mist_glow.w;
    var mist = 0.0;
    if (frame.mist_center.w > 0.0) {
        let far = 1.0 / select(dir, vec3<f32>(1e-5), abs(dir) < vec3<f32>(1e-5));
        let a = (frame.mist_center.xyz - frame.mist_half.xyz - cam_pos) * far;
        let b = (frame.mist_center.xyz + frame.mist_half.xyz - cam_pos) * far;
        let near_t = max(max(max(min(a.x, b.x), min(a.y, b.y)), min(a.z, b.z)), 0.0);
        let far_t = min(min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z)), dist);
        if (far_t > near_t) {
            let least = min(min(frame.mist_half.x, frame.mist_half.y), frame.mist_half.z);
            for (var i = 0; i < 6; i++) {
                let p = cam_pos + dir * mix(near_t, far_t, (f32(i) + 0.5) / 6.0) - frame.mist_center.xyz;
                let q = frame.mist_half.xyz - abs(p);
                let inside = clamp(min(min(q.x, q.y), q.z) / least, 0.0, 1.0);
                mist += clamp(exp2(-frame.mist_half.w * p.y), 0.0, 1.0) * pow(inside, frame.mist_color.w);
            }
            mist *= frame.mist_center.w * (far_t - near_t) / 6.0;
        }
    }
    let haze = frame.classic_params.w * min(dist, 450.0);
    let all = haze + mist;
    if (all > 1e-5) {
        let share = mist / all;
        let scattered = light * mix(frame.haze.rgb, frame.mist_color.rgb, share) + frame.mist_glow.rgb * share;
        out = mix(out, scattered, 1.0 - exp(-all));
    }
    return out;
}

fn snow_hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn snow_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(snow_hash21(i), snow_hash21(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(snow_hash21(i + vec2<f32>(0.0, 1.0)), snow_hash21(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y
    );
}

fn snow_fbm3(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 3; i = i + 1) {
        v += amp * snow_vnoise(p);
        p *= 2.05;
        amp *= 0.5;
    }
    return v;
}

fn displace_pattern_local(
    pos_in: vec3<f32>,
    local_normal: vec3<f32>,
    uv: vec2<f32>,
    inst: InstanceData,
    time_sec: f32,
) -> vec3<f32> {
    let pid = i32(round(inst.surface_params.w));
    var p = pos_in;
    if (pid == 6) {
        // LavaCozy (lava_cozy.gdshader)
        p += local_normal * (sin(time_sec * 1.4 + p.x * 0.6 + p.z * 0.45) * 0.035);
    } else if (pid == 7) {
        // LavaFlow (lava_flow.gdshader)
        let edge_f = max(0.0, 1.0 - abs(uv.x - 0.5) * 2.0);
        p += local_normal * (sin(uv.y * 3.0 + time_sec * 0.8) * 0.025 * edge_f);
    } else if (pid == 8) {
        // IslandClouds (island_clouds.gdshader, scaled for r=0.5 unit sphere)
        let world_base = (inst.model * vec4<f32>(p, 1.0)).xyz;
        let center_xz = vec2<f32>(inst.coat_sss_params.x, inst.coat_sss_params.z);
        let radius = max(inst.coat_sss_params.w, 1.0);
        let radial_t = clamp(length(world_base.xz - center_xz) / radius, 0.0, 1.5);
        let reveal = clamp(inst.subsurface_color.a, 0.0, 1.0);
        let t = time_sec * 0.40;
        let wave_a = sin(world_base.x * 0.08 + t * 1.3 + world_base.z * 0.06);
        let wave_b = cos(world_base.z * 0.09 - t * 1.1 + world_base.x * 0.05);
        let eq = sqrt(max(1.0 - (p.y * 1.92) * (p.y * 1.92), 0.10));
        let puff = (wave_a * 0.6 + wave_b * 0.4) * 0.11 * eq;
        p += vec3<f32>(local_normal.x * eq, local_normal.y * 0.45, local_normal.z * eq) * puff;
        p.x += sin(time_sec * 0.30 + world_base.z * 0.04) * 0.045;
        p.z += cos(time_sec * 0.30 * 0.85 + world_base.x * 0.04) * 0.035;
        if (reveal > 0.001) {
            let local_reveal = clamp(reveal * 1.45 - radial_t * 0.45, 0.0, 1.0);
            if (local_reveal > 0.92) {
                p = vec3<f32>(0.0);
            } else {
                let shrink = max(0.0, 1.0 - pow(local_reveal, 1.25));
                p *= shrink;
                p.y += local_reveal * 2.5;
            }
        }
    } else if (pid == 9) {
        // SnowAccumulation (snow_accumulation.gdshader)
        let snow_amt = clamp(inst.subsurface_color.a, 0.0, 1.0);
        if (snow_amt > 0.001) {
            let wp = (inst.model * vec4<f32>(p, 1.0)).xyz;
            let wn = normalize((inst.model * vec4<f32>(local_normal, 0.0)).xyz);
            let up_mask = smoothstep(0.62, 0.78, wn.y);
            let n = snow_fbm3(wp.xz * 1.6);
            let cover = clamp((snow_amt * 1.35 - (1.0 - n) * 0.55) * up_mask, 0.0, 1.0);
            p += local_normal * (cover * 0.05);
        }
    }
    return p;
}

@vertex
fn vs_main(input: VertexInput) -> VsOut {
    let inst = instances[input.instance_id];
    var local_pos = vec4<f32>(input.position, 1.0);
    var prev_local_pos = local_pos;
    var local_normal = input.normal;
    var local_tangent = input.tangent.xyz;
    var splat_or_meta = input.weights;
    let pid = i32(round(inst.surface_params.w));

    if (SURFACE != 2u && inst.texture_params.w >= 0.0) {
        let base = u32(inst.texture_params.w);
        let skin_mat =
            skin_matrices[base + input.joints.x] * input.weights.x +
            skin_matrices[base + input.joints.y] * input.weights.y +
            skin_matrices[base + input.joints.z] * input.weights.z +
            skin_matrices[base + input.joints.w] * input.weights.w;
        let prev_base = base + PREVIOUS_SKIN;
        if (MOTION) { prev_local_pos =
            skin_matrices[prev_base + input.joints.x] * local_pos * input.weights.x +
            skin_matrices[prev_base + input.joints.y] * local_pos * input.weights.y +
            skin_matrices[prev_base + input.joints.z] * local_pos * input.weights.z +
            skin_matrices[prev_base + input.joints.w] * local_pos * input.weights.w; }
        local_pos = skin_mat * local_pos;
        let skin3 = mat3x3<f32>(skin_mat[0].xyz, skin_mat[1].xyz, skin_mat[2].xyz);
        local_normal = skin3 * local_normal;
        local_tangent = skin3 * local_tangent;
    } else if (SURFACE == 0u && pid >= 6) {
        if (pid == 8) {
            let world_base = (inst.model * vec4<f32>(input.position, 1.0)).xyz;
            let center_xz = vec2<f32>(inst.coat_sss_params.x, inst.coat_sss_params.z);
            let radius = max(inst.coat_sss_params.w, 1.0);
            let radial_t = clamp(length(world_base.xz - center_xz) / radius, 0.0, 1.5);
            splat_or_meta = vec4<f32>(input.position.y * 2.0, radial_t, 0.0, 0.0);
        }
        let now_t = frame.camera_pos_time.w;
        local_pos = vec4<f32>(
            displace_pattern_local(local_pos.xyz, local_normal, input.uv, inst, now_t),
            1.0
        );
        if (MOTION) {
            prev_local_pos = vec4<f32>(
                displace_pattern_local(prev_local_pos.xyz, local_normal, input.uv, inst, max(now_t - 0.016, 0.0)),
                1.0
            );
        }
    }

    var world_pos4 = inst.model * local_pos;
    if (WIRE) {
        // A little nearer than the surface that the lines lie on.
        world_pos4 = vec4<f32>(mix(world_pos4.xyz, frame.camera_pos_time.xyz, 0.003), 1.0);
    }
    let nmat = mat3x3<f32>(
        inst.normal_matrix[0].xyz,
        inst.normal_matrix[1].xyz,
        inst.normal_matrix[2].xyz
    );
    let t_world = normalize((inst.model * vec4<f32>(local_tangent, 0.0)).xyz);

    var out: VsOut;
    out.clip_pos = frame.view_proj * world_pos4;
    out.world_pos = world_pos4.xyz;
    out.world_normal = normalize(nmat * local_normal);
    out.world_tangent = t_world;
    out.tangent_sign = input.tangent.w;
    out.uv = input.uv;
    out.instance_idx = input.instance_id;
    if (MOTION || VIEW == 21u) {
        out.curr_unjittered_clip = frame.unjittered_view_proj * world_pos4;
        out.prev_unjittered_clip = frame.prev_view_proj * (inst.prev_model * prev_local_pos);
    }
    out.splat_weights = splat_or_meta;
    return out;
}

// --- GGX Microfacet PBR Functions ---

fn d_ggx(ndoth: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let f = (ndoth * a2 - ndoth) * ndoth + 1.0;
    return a2 / max(PI * f * f, 1e-6);
}

fn v_smith_ggx_correlated(ndotv: f32, ndotl: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let ggxv = ndotl * sqrt(ndotv * ndotv * (1.0 - a2) + a2);
    let ggxl = ndotv * sqrt(ndotl * ndotl * (1.0 - a2) + a2);
    return 0.5 / max(ggxv + ggxl, 1e-5);
}

fn f_schlick(u: f32, f0: vec3<f32>) -> vec3<f32> {
    let m = clamp(1.0 - u, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (vec3<f32>(1.0) - f0) * (m2 * m2 * m);
}

fn f_schlick_scalar(u: f32, f0: f32) -> f32 {
    let m = clamp(1.0 - u, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (1.0 - f0) * (m2 * m2 * m);
}

// Burley roughness-dependent diffuse term.
fn fd_burley(ndotv: f32, ndotl: f32, ldoth: f32, roughness: f32) -> f32 {
    let f90 = 0.5 + 2.0 * roughness * ldoth * ldoth;
    let light_scatter = 1.0 + (f90 - 1.0) * pow(1.0 - ndotl, 5.0);
    let view_scatter = 1.0 + (f90 - 1.0) * pow(1.0 - ndotv, 5.0);
    return (light_scatter * view_scatter) / PI;
}

// Analytic DFG approximation for ambient specular IBL & multi-scatter compensation.
fn env_brdf_approx(roughness: f32, ndotv: f32) -> vec2<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndotv)) * r.x + r.y;
    return vec2<f32>(-1.04, 1.04) * a004 + r.zw;
}

fn eval_pbr_lobe(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    radiance: vec3<f32>,
    diffuse_color: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    subsurface: f32,
    sss_color: vec3<f32>,
    energy_comp: vec3<f32>,
) -> vec3<f32> {
    let h = normalize(v + l);
    let ndotv = max(dot(n, v), 1e-4);
    let ndotl_raw = dot(n, l);
    let ndotl = max(ndotl_raw, 0.0);
    let ndoth = max(dot(n, h), 0.0);
    let ldoth = max(dot(l, h), 0.0);
    let vdoth = max(dot(v, h), 0.0);

    let alpha = max(roughness * roughness, 0.002);
    let d = d_ggx(ndoth, alpha);
    let vis = v_smith_ggx_correlated(ndotv, ndotl, alpha);
    let fresnel = f_schlick(vdoth, f0);
    let specular = (d * vis) * fresnel * energy_comp;

    let diffuse = diffuse_color * fd_burley(ndotv, ndotl, ldoth, roughness);

    var direct = (diffuse + specular) * radiance * ndotl;
    if (clearcoat > 0.0) {
        // ClearCoat dual dielectric layer (IOR 1.5 -> F0 = 0.04).
        let cc_alpha = max(clearcoat_roughness * clearcoat_roughness, 0.002);
        let cc_d = d_ggx(ndoth, cc_alpha);
        let cc_vis = v_smith_ggx_correlated(ndotv, ndotl, cc_alpha);
        let cc_f = f_schlick_scalar(vdoth, 0.04) * clearcoat;
        let cc_spec = vec3<f32>(cc_d * cc_vis * cc_f);
        direct = ((diffuse + specular) * (1.0 - cc_f) + cc_spec) * radiance * ndotl;
    }

    // Wrap + view-transmitted subsurface approximation.
    if (subsurface > 0.001) {
        let wrap = clamp((ndotl_raw + 0.45) / 1.45, 0.0, 1.0);
        let back = pow(clamp(dot(v, -l + n * 0.35), 0.0, 1.0), 3.0);
        direct += sss_color * radiance * subsurface * (wrap * 0.32 + back * 0.55);
    }

    return direct;
}

// The same as nine blended lookups around a point, three each way, read with four.
fn shadow_3x3(uv: vec2<f32>, cascade: i32, ref_depth: f32) -> f32 {
    let size = vec2<f32>(textureDimensions(shadow_map));
    let at = uv * size - 0.5;
    let f = fract(at);
    let first = floor(at) - 0.5;
    let a = (first + 1.0 / (2.0 - f)) / size;
    let b = (first + 2.0 + f / (1.0 + f)) / size;
    let wa = 2.0 - f;
    let wb = 1.0 + f;
    return (textureSampleCompareLevel(shadow_map, shadow_sampler, a, cascade, ref_depth) * wa.x * wa.y
        + textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(b.x, a.y), cascade, ref_depth) * wb.x * wa.y
        + textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(a.x, b.y), cascade, ref_depth) * wa.x * wb.y
        + textureSampleCompareLevel(shadow_map, shadow_sampler, b, cascade, ref_depth) * wb.x * wb.y) / 9.0;
}

fn sample_shadow_pcf(world_pos: vec3<f32>, world_normal: vec3<f32>, sun_dir: vec3<f32>, more_bias: f32) -> f32 {
    let view_depth = dot(world_pos - frame.camera_pos_time.xyz, frame.camera_forward.xyz);
    let c0 = select(1, 0, view_depth < frame.cascade_splits.x);
    let cascade = select(2, c0, view_depth < frame.cascade_splits.y);

    let ndotl = max(dot(world_normal, sun_dir), 0.0);
    // Steep ground would else throw its own coarse outline on itself.
    let steep = select(0.0, 0.3 * (1.0 - clamp(world_normal.y, 0.0, 1.0)), more_bias > 0.0);
    let normal_offset = world_normal * ((0.025 * (1.0 - ndotl) + 0.006) * (1.0 + f32(cascade)) + steep);
    let light_space = frame.sun_view_proj[cascade] * vec4<f32>(world_pos + normal_offset, 1.0);
    let proj = light_space.xyz / max(abs(light_space.w), 1e-5);
    let uv = proj.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    let bias = (frame.sun_color_bias.w + more_bias) * (1.0 + 1.5 * (1.0 - ndotl)) * (1.0 + 0.5 * f32(cascade));
    let ref_depth = proj.z - bias;

    let tex_dims = vec2<f32>(textureDimensions(shadow_map));
    let texel = 1.0 / tex_dims;

    var shadow = 0.0;
    if (!LEAN && frame.classic_params.x > 0.5 && frame.cascade_splits.w > 0.5) {
        shadow = soft_shadow(uv, cascade, ref_depth);
    } else if (is_classic()) {
        // Godot's edge is as sharp far from what casts it as beside it, so there is nothing
        // to search for.
        shadow = shadow_3x3(uv, cascade, ref_depth);
    } else {
        // PCSS: find blockers, then widen the filter with the gap to the receiver.
        var blockers = 0.0;
        var blocker_depth = 0.0;
        for (var i = 0; i < 8; i++) {
            let angle = f32(i) * 2.39996323;
            let offset = vec2<f32>(cos(angle), sin(angle)) * texel * (2.0 + f32(i) * 0.7);
            let sample_uv = clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0));
            let lit = textureSampleCompareLevel(shadow_map, shadow_sampler, sample_uv, cascade, ref_depth);
            if (lit < 0.5) {
                blockers += 1.0;
                blocker_depth += ref_depth - 0.01;
            }
        }
        var radius = 1.4;
        if (blockers > 0.5) {
            let avg = blocker_depth / blockers;
            radius = clamp(1.2 + (ref_depth - avg) * 48.0, 1.2, 6.5);
        }
        var sum = 0.0;
        for (var y = -2; y <= 2; y++) {
            for (var x = -2; x <= 2; x++) {
                let offset = vec2<f32>(f32(x), f32(y)) * texel * radius;
                sum += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset, cascade, ref_depth);
            }
        }
        shadow = sum / 25.0;
    }

    let in_bounds = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0) * step(0.0, proj.z) * step(proj.z, 1.0);
    let cascade_shadow = mix(1.0, shadow, in_bounds);
    let fade = smoothstep(frame.cascade_splits.z * 0.85, frame.cascade_splits.z, view_depth);
    return mix(cascade_shadow, 1.0, fade);
}

fn interleaved_gradient_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// Radius of the glowing lens in metres. Shadows get softer the farther they fall.
const SPOT_LENS_RADIUS: f32 = 0.018;

// Fraction of a spot light that reaches the point: 0 in shadow, 1 lit, soft in between.
fn sample_spot_shadow(
    spot: GpuSpotLight,
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    l: vec3<f32>,
    dist: f32,
    pixel: vec2<f32>,
) -> f32 {
    let layer = i32(spot.cone_shadow.y);
    if (layer < 0) {
        return 1.0;
    }
    let size = f32(textureDimensions(spot_shadow_maps).x);
    let depth = dist * dot(-l, spot.dir_cos_outer.xyz);
    let texel = depth * spot.cone_shadow.z / size;
    let ndotl = clamp(dot(normal, l), 0.0, 1.0);
    let slope = sqrt(1.0 - ndotl * ndotl);

    // Lift the point off its surface, or the surface would shadow itself.
    let lifted = world_pos + normal * texel * (1.0 + 2.0 * slope) + l * texel;
    let clip = spot.view_proj * vec4<f32>(lifted, 1.0);
    let ndc = clip.xyz / max(clip.w, 1e-4);
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);

    // Average distance of whatever stands between the lens and the point.
    let near = spot.cone_shadow.w;
    let far = spot.pos_range.w;
    // Samples beside the point see the same tilted surface at another depth. This is how much
    // map depth to forgive per unit of map offset.
    let steepness = min(slope / max(ndotl, 0.05), 6.0);
    let slack = steepness * spot.cone_shadow.z * near * far / ((far - near) * depth);
    let turn = 6.2831853 * interleaved_gradient_noise(pixel + 5.588238 * frame.spot_params.y);
    let search = SPOT_LENS_RADIUS * 1.5 / (depth * spot.cone_shadow.z);
    var blockers = 0.0;
    var blocker_depth = 0.0;
    for (var i = 0; i < 12; i++) {
        let angle = f32(i) * 2.39996323 + turn;
        let offset = vec2<f32>(cos(angle), sin(angle)) * sqrt((f32(i) + 0.5) / 12.0) * search;
        let texel_pos = clamp(vec2<i32>((uv + offset) * size), vec2<i32>(0), vec2<i32>(i32(size) - 1));
        let z = textureLoad(spot_shadow_maps, texel_pos, layer, 0);
        if (z < ndc.z - length(offset) * slack) {
            blockers += 1.0;
            blocker_depth += near * far / (far - z * (far - near));
        }
    }
    if (blockers < 0.5) {
        return 1.0;
    }
    blocker_depth /= blockers;

    let penumbra = SPOT_LENS_RADIUS * (1.0 / blocker_depth - 1.0 / depth) / spot.cone_shadow.z;
    let radius = clamp(penumbra, 1.25 / size, 2.0 * search);
    var lit = 0.0;
    for (var i = 0; i < 16; i++) {
        let angle = f32(i) * 2.39996323 + turn;
        let offset = vec2<f32>(cos(angle), sin(angle)) * sqrt((f32(i) + 0.5) / 16.0) * radius;
        lit += textureSampleCompareLevel(
            spot_shadow_maps,
            shadow_sampler,
            uv + offset,
            layer,
            ndc.z - length(offset) * slack
        );
    }
    return lit / 16.0;
}

fn apply_height_fog(color: vec3<f32>, world_pos: vec3<f32>, cam_pos: vec3<f32>) -> vec3<f32> {
    if (is_classic()) {
        return classic_fog(color, world_pos, cam_pos);
    }
    if (frame.fog_params.w < 0.5 || frame.fog_color_density.w <= 0.00001) {
        return color;
    }
    let to_pixel = world_pos - cam_pos;
    let dist = length(to_pixel);
    let view_dir = to_pixel / max(dist, 1e-4);

    let falloff = max(frame.fog_sun_falloff.w, 0.001);
    let h0 = cam_pos.y - frame.fog_params.x;
    let h1 = world_pos.y - frame.fog_params.x;
    let dh = h1 - h0;

    let density_cam = frame.fog_color_density.w * exp(-falloff * clamp(h0, -200.0, 200.0));
    var optical_depth = density_cam * dist;
    if (abs(dh) > 0.001) {
        let t = falloff * dh;
        optical_depth = density_cam * dist * (1.0 - exp(-clamp(t, -40.0, 40.0))) / t;
    }

    let fog_amount = min(1.0 - exp(-max(optical_depth, 0.0)), frame.fog_params.y);
    let sun_dot = max(dot(view_dir, normalize(frame.sun_dir_intensity.xyz)), 0.0);
    let dir_inscatter = pow(sun_dot, max(frame.fog_params.z, 1.0));
    let day = smoothstep(-0.1, 0.3, frame.sun_dir_intensity.y);
    let fog_color = (frame.fog_color_density.rgb * (0.12 + 0.88 * day))
        + frame.fog_sun_falloff.rgb * dir_inscatter * 0.65 * day;

    var lit = mix(color, fog_color, fog_amount);
    if (frame.spot_params.w > 0.5 && frame.fog_params.w > 0.5) {
        let steps = 10;
        var shafts = 0.0;
        for (var i = 0; i < steps; i++) {
            let t = (f32(i) + 0.5) / f32(steps);
            let p = cam_pos + (world_pos - cam_pos) * t;
            shafts += sample_shadow_pcf(p, vec3<f32>(0.0, 1.0, 0.0), normalize(frame.sun_dir_intensity.xyz), 0.0);
        }
        let shaft = shafts / f32(steps);
        let glow = frame.fog_sun_falloff.rgb * dir_inscatter * shaft * fog_amount * 0.55 * day;
        lit += glow;
    }
    return lit;
}

fn sample_map(layer: f32, uv: vec2<f32>, crisp: bool) -> vec4<f32> {
    if (layer < 0.0) {
        return vec4<f32>(1.0);
    }
    if (crisp) {
        return textureSampleLevel(linear_material_textures, nearest_sampler, uv, i32(layer), 0.0);
    }
    return textureSample(linear_material_textures, material_sampler, uv, i32(layer));
}

fn parallax_uv(uv: vec2<f32>, view_ts: vec3<f32>, height_layer: f32, scale: f32, crisp: bool) -> vec2<f32> {
    if (height_layer < 0.0 || scale <= 0.0001) {
        return uv;
    }
    var current = uv;
    var layer_depth = 1.0;
    let steps = 8.0;
    let delta = (view_ts.xy / max(view_ts.z, 0.15)) * scale / steps;
    for (var i = 0; i < 8; i++) {
        let h = sample_map(height_layer, current, crisp).r;
        if (h > layer_depth) {
            break;
        }
        current -= delta;
        layer_depth -= 1.0 / steps;
    }
    return current;
}

// The face of a lamp's shadow map that lies in this direction: where on it, which one, and how long
// the way is straight ahead, which is what the map holds. See FACE_DIRS in point_shadows.rs.
fn cube_face(dir: vec3<f32>) -> vec4<f32> {
    let a = abs(dir);
    if (a.x >= a.y && a.x >= a.z) {
        return vec4<f32>(vec2<f32>(select(dir.z, -dir.z, dir.x > 0.0), dir.y) / a.x * 0.5 + 0.5, select(1.0, 0.0, dir.x > 0.0), a.x);
    }
    if (a.y >= a.z) {
        return vec4<f32>(vec2<f32>(dir.x, select(dir.z, -dir.z, dir.y > 0.0)) / a.y * 0.5 + 0.5, select(3.0, 2.0, dir.y > 0.0), a.y);
    }
    return vec4<f32>(vec2<f32>(select(-dir.x, dir.x, dir.z > 0.0), dir.y) / a.z * 0.5 + 0.5, select(5.0, 4.0, dir.z > 0.0), a.z);
}

fn sample_point_shadow(light: GpuPointLight, world_pos: vec3<f32>, normal: vec3<f32>) -> f32 {
    let first = i32(light.shadow_params.x);
    if (first < 0) {
        return 1.0;
    }
    // A surface would else throw the coarse steps of the map on itself.
    let away = length(world_pos - light.pos_radius.xyz);
    let face = cube_face(world_pos + normal * (0.015 + 0.012 * away) - light.pos_radius.xyz);
    let layer = first + i32(face.z);
    let near = 0.08;
    let far = max(light.shadow_params.y, near * 4.0);
    let ahead = max(face.w * 0.995 - 0.01, near);
    let ref_depth = far * (ahead - near) / (ahead * (far - near));
    var sum = 0.0;
    let texel = 1.0 / f32(textureDimensions(point_shadow_maps).x);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let uv = clamp(face.xy + vec2<f32>(f32(x), f32(y)) * texel, vec2<f32>(0.0), vec2<f32>(1.0));
            sum += textureSampleCompareLevel(point_shadow_maps, shadow_sampler, uv, layer, ref_depth);
        }
    }
    return sum / 9.0;
}

fn metres_away(depth: f32) -> f32 {
    let near = frame.screen_params.z;
    let far = frame.screen_params.w;
    return near * far / max(far - depth * (far - near), 1e-4);
}

fn contact_shadow(world_pos: vec3<f32>, light_dir: vec3<f32>, pixel: vec2<f32>) -> f32 {
    if (LEAN || frame.cascade_splits.w < 0.5) {
        return 1.0;
    }
    if (frame.classic_params.x > 0.5) {
        // What the shadow maps are too coarse for: the last centimetres under a foot or a stone.
        for (var i = 0; i < 6; i++) {
            let clip = frame.view_proj * vec4<f32>(world_pos + light_dir * 0.05 * (f32(i) + 0.4 + 0.6 * turn), 1.0);
            let uv = clip.xy / max(clip.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
            if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
                break;
            }
            let there = metres_away(textureLoad(scene_depth, vec2<i32>(uv * frame.screen_params.xy), 0));
            let behind = clip.w - there;
            if (behind > 0.015 + 0.002 * clip.w && behind < 0.25) {
                return 0.45;
            }
        }
        return 1.0;
    }
    var shadow = 1.0;
    var pos = world_pos;
    let step = light_dir * 0.045;
    for (var i = 0; i < 8; i++) {
        pos += step;
        let clip = frame.view_proj * vec4<f32>(pos, 1.0);
        let ndc = clip.xyz / max(abs(clip.w), 1e-5);
        let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
        if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
            break;
        }
        let dims = vec2<i32>(textureDimensions(scene_depth));
        let px = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
        let depth = textureLoad(scene_depth, px, 0);
        if (depth < 0.9999 && ndc.z > depth + 0.0015 && ndc.z < depth + 0.04) {
            shadow = 0.25;
            break;
        }
    }
    return shadow;
}

// Where a place is on the screen, how many metres it is behind what is seen there, and whether it
// is on the screen at all.
fn on_screen(place: vec3<f32>) -> vec4<f32> {
    let clip = frame.view_proj * vec4<f32>(place, 1.0);
    let uv = clip.xy / max(clip.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
    if (clip.w <= frame.screen_params.z || any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
        return vec4<f32>(0.0);
    }
    let dims = vec2<f32>(textureDimensions(scene_depth));
    let there = metres_away(textureLoad(scene_depth, vec2<i32>(uv * dims), 0));
    return vec4<f32>(uv, clip.w - there, 1.0);
}

fn screen_reflect(world_pos: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec4<f32> {
    if (LEAN || frame.spot_params.z < 0.5 || roughness > 0.55) {
        return vec4<f32>(0.0);
    }
    // What comes back towards the camera would show the wrong side of things.
    let away = smoothstep(-0.3, 0.1, dot(r, frame.camera_forward.xyz));
    if (away <= 0.0) {
        return vec4<f32>(0.0);
    }
    var near = 0.0;
    var step = 0.1;
    for (var i = 0; i < 16; i++) {
        let far = near + step;
        let at = on_screen(world_pos + r * far);
        if (at.w < 0.5) {
            break;
        }
        // It went behind something, and not far behind it: there it is.
        if (at.z > 0.0 && at.z < step * 1.5 + 0.1) {
            var before = near;
            var behind = far;
            for (var k = 0; k < 5; k++) {
                let middle = (before + behind) * 0.5;
                if (on_screen(world_pos + r * middle).z > 0.0) {
                    behind = middle;
                } else {
                    before = middle;
                }
            }
            let hit = on_screen(world_pos + r * behind);
            // The edge of a thing in front is no mirror image.
            if (hit.w > 0.5 && hit.z < 0.05 + 0.02 * far) {
                let edge = smoothstep(vec2<f32>(0.0), vec2<f32>(0.15), min(hit.xy, 1.0 - hit.xy));
                let seen = textureSampleLevel(scene_hdr, linear_sampler, hit.xy, 0.0).rgb;
                return vec4<f32>(seen, (1.0 - roughness / 0.55) * edge.x * edge.y * away);
            }
        }
        near = far;
        step *= 1.28;
    }
    return vec4<f32>(0.0);
}

fn hash_2d(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash_2d(i), hash_2d(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(hash_2d(i + vec2<f32>(0.0, 1.0)), hash_2d(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y
    );
}

// How much paint (x) and water (y) lies on a point of the floor, with ragged edges.
fn paint_at(world_pos: vec3<f32>, up: f32) -> vec2<f32> {
    if (LEAN || paint_layer.size.w < 0.5 || up < 0.7 || abs(world_pos.y - paint_layer.corner.y) > 0.05) {
        return vec2<f32>(0.0);
    }
    let cell = (world_pos.xz - paint_layer.corner.xz) * paint_layer.corner.w;
    if (any(cell < vec2<f32>(0.0)) || any(cell >= paint_layer.size.xy)) {
        return vec2<f32>(0.0);
    }
    let edge = clamp(cell, vec2<f32>(0.5), paint_layer.size.xy - 0.5);
    let sampled = textureSampleLevel(paint_tex, linear_sampler, edge / vec2<f32>(textureDimensions(paint_tex)), 0.0).rg;
    let ragged = value_noise(world_pos.xz * 5.0) * 0.6 + value_noise(world_pos.xz * 17.0) * 0.4;
    // Thin paint is left in spots, thick paint covers everything.
    let paint = smoothstep(ragged * 0.75, ragged * 0.75 + 0.22, sampled.r) * step(0.004, sampled.r);
    let water = smoothstep(0.0, 0.5, sampled.g - ragged * 0.35);
    return vec2<f32>(paint, water);
}

fn srgb_to_linear3(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn lava_cozy_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var a = 0.5;
    for (var k = 0; k < 3; k = k + 1) {
        v += a * value_noise(p);
        p = p * 2.07 + vec2<f32>(11.0, 7.0);
        a *= 0.5;
    }
    return v;
}

fn lava_flow_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var a = 0.5;
    for (var i = 0; i < 4; i = i + 1) {
        v += a * snow_vnoise(p);
        p = p * 2.03 + vec2<f32>(17.0, 9.0);
        a *= 0.5;
    }
    return v;
}

// --- What testers look at ---
// The finished picture turns light into the numbers of a screen; this turns it back.
fn as_shown(c: vec3<f32>) -> vec3<f32> {
    return srgb_to_linear3(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
}
fn own_color(id: u32) -> vec3<f32> {
    let hue = fract(f32(id) * 0.61803399);
    let full = clamp(abs(fract(hue + vec3<f32>(0.0, 2.0, 1.0) / 3.0) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(vec3<f32>(1.0), full, 0.55 + 0.35 * fract(f32(id) * 0.381966));
}
fn far_away(at: vec3<f32>) -> f32 {
    let deep = max(dot(at - frame.camera_pos_time.xyz, frame.camera_forward.xyz), 0.0);
    return log2(1.0 + deep) / log2(1.0 + frame.screen_params.w);
}
fn density_color(steps: f32) -> vec3<f32> {
    if (steps > 0.0) {
        return mix(vec3<f32>(0.3, 0.9, 0.35), vec3<f32>(0.2, 0.35, 1.0), clamp((steps - 0.5) / 2.5, 0.0, 1.0));
    }
    return mix(vec3<f32>(0.3, 0.9, 0.35), vec3<f32>(1.0, 0.25, 0.2), clamp((-steps - 0.5) / 2.5, 0.0, 1.0));
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front_facing: bool) -> FsOut {
    set_turn(in.clip_pos.xy);
    let inst = instances[in.instance_idx];
    let cam_pos = frame.camera_pos_time.xyz;
    let time_sec = frame.camera_pos_time.w;
    let v = normalize(cam_pos - in.world_pos);
    var n = normalize(in.world_normal);
    if (!front_facing) {
        n = -n;
    }
    let is_ground = SURFACE == 2u || (SURFACE == 0u && inst.texture_params.w <= -1.5);
    if (is_ground) {
        let t_idx = u32(round(-(inst.texture_params.w + 2.0)));
        if (terrain_materials[t_idx].ground.x >= 0.0) {
            n = ground_normal(t_idx, in.world_pos);
        }
    }
    let n_geom = n;

    // Derivatives taken in uniform control flow before any branch or discard.
    let pos_dx = dpdx(in.world_pos);
    let pos_dy = dpdy(in.world_pos);
    let ground_dx = pos_dx.xz;
    let ground_dy = pos_dy.xz;

    var density_dx = dpdx(in.uv) * inst.surface_params.x;
    var density_dy = dpdy(in.uv) * inst.surface_params.x;
    if (VIEW == 18u && is_ground) {
        let scale = terrain_materials[u32(round(-(inst.texture_params.w + 2.0)))].layer_params[0].z;
        density_dx = ground_dx * scale;
        density_dy = ground_dy * scale;
    }

    // Optional procedural surface pattern & normal perturbation (pattern_id 1..5 or custom shaders 6..9).
    let detail_scale = max(inst.coat_sss_params.w, 0.5);
    let detail_strength = clamp(inst.subsurface_color.a, 0.0, 1.0);
    var mat_uv = in.uv * max(inst.surface_params.x, 0.01);
    let fit = vec2<f32>(
        select(1.0, inst.filter_params.y, inst.filter_params.y > 0.0),
        select(1.0, inst.filter_params.z, inst.filter_params.z > 0.0)
    );
    mat_uv = vec2<f32>(fract(mat_uv.x) * fit.x, fract(mat_uv.y) * fit.y);
    let view_ts = vec3<f32>(
        dot(v, normalize(in.world_tangent)),
        dot(v, normalize(cross(n_geom, in.world_tangent) * in.tangent_sign)),
        max(dot(v, n_geom), 0.15)
    );
    if (SURFACE == 0u) { mat_uv = parallax_uv(mat_uv, view_ts, inst.texture_params2.y, inst.filter_params.w, inst.filter_params.x > 0.5); }
    let normal_strength = clamp(inst.surface_params.y, 0.0, 2.5);
    var sheen = 0.0;
    var pattern_id = 0;
    if (SURFACE == 0u) {
        sheen = clamp(inst.surface_params.z, 0.0, 1.0);
        pattern_id = i32(round(inst.surface_params.w));
        if (pattern_id == 0 && detail_strength > 0.001) {
            pattern_id = 1;
        }
    }

    var albedo_tint = vec3<f32>(1.0);
    var rough_offset = 0.0;
    if (SURFACE == 0u && pattern_id >= 1 && pattern_id <= 5 && detail_strength > 0.001) {
        let p = in.world_pos.xz * detail_scale * 0.25;
        let t = normalize(in.world_tangent - n * dot(in.world_tangent, n));
        let b = cross(n, t) * in.tangent_sign;
        var bump_x = 0.0;
        var bump_z = 0.0;

        if (pattern_id == 1) {
            // CheckerTiles
            let gx = abs(fract(p.x) - 0.5);
            let gz = abs(fract(p.y) - 0.5);
            let seam = smoothstep(0.46, 0.50, max(gx, gz));
            let checker = (floor(p.x) + floor(p.y)) - 2.0 * floor((floor(p.x) + floor(p.y)) * 0.5);
            albedo_tint = vec3<f32>(1.0 - seam * detail_strength * 0.45 - checker * detail_strength * 0.14);
            rough_offset = seam * 0.25 * detail_strength;
            bump_x = sin(in.world_pos.x * detail_scale * 4.0) * cos(in.world_pos.z * detail_scale * 4.0);
            bump_z = cos(in.world_pos.x * detail_scale * 4.0) * sin(in.world_pos.z * detail_scale * 4.0);
        } else if (pattern_id == 2) {
            // BrushedMetal
            let streak = sin(p.y * 42.0 + sin(p.x * 2.5) * 1.2) * 0.5 + 0.5;
            let fine = sin(p.y * 115.0) * 0.5 + 0.5;
            let band = mix(streak, fine, 0.4);
            albedo_tint = vec3<f32>(1.0 - (1.0 - band) * detail_strength * 0.16);
            rough_offset = (band - 0.5) * 0.14 * detail_strength;
            bump_z = cos(p.y * 65.0) * 0.35;
        } else if (pattern_id == 3) {
            // MarbleVeins
            let warp = sin(p.x * 2.1 + cos(p.y * 1.7)) + 0.5 * sin(in.world_pos.y * detail_scale * 0.8);
            let vein = pow(1.0 - abs(sin((p.x + p.y * 0.7 + warp * 0.55) * 3.14159)), 6.0);
            albedo_tint = mix(vec3<f32>(1.0), vec3<f32>(0.36, 0.37, 0.40), vein * detail_strength * 0.78);
            rough_offset = vein * 0.12 * detail_strength;
            bump_x = vein * 0.15;
        } else if (pattern_id == 4) {
            // WoodGrain
            let coord = p.x * 2.6 + sin(p.y * 0.7 + p.x * 0.4) * 1.4;
            let rings = sin(coord * 9.0) * 0.5 + 0.5;
            let fibers = sin(p.y * 55.0 + p.x * 8.0) * 0.5 + 0.5;
            let grain = mix(rings, fibers, 0.25);
            albedo_tint = mix(vec3<f32>(0.72, 0.58, 0.45), vec3<f32>(1.08, 1.02, 0.96), grain);
            albedo_tint = mix(vec3<f32>(1.0), albedo_tint, detail_strength);
            rough_offset = (0.5 - rings) * 0.18 * detail_strength;
            bump_x = cos(coord * 9.0) * 0.35;
        } else {
            // ConcreteNoise
            let n1 = sin(p.x * 13.0) * cos(p.y * 11.0);
            let n2 = sin(p.x * 31.0 + 1.3) * cos(p.y * 29.0 - 0.7);
            let n3 = sin(in.world_pos.y * detail_scale * 5.0 + p.x * 7.0);
            let grit = (n1 * 0.5 + n2 * 0.35 + n3 * 0.15);
            albedo_tint = vec3<f32>(1.0 + grit * detail_strength * 0.22);
            rough_offset = grit * 0.12 * detail_strength;
            bump_x = n1 * 0.45 + n2 * 0.35;
            bump_z = cos(p.x * 27.0) * sin(p.y * 23.0) * 0.45;
        }
        n = normalize(n + (t * bump_x + b * bump_z) * detail_strength * 0.25);
    }

    let crisp = inst.filter_params.x > 0.5;
    if (SURFACE != 2u && inst.texture_params.y >= 0.0) {
        var nm_raw: vec3<f32>;
        if (crisp) {
            nm_raw = textureSampleLevel(
                linear_material_textures,
                nearest_sampler,
                mat_uv,
                i32(inst.texture_params.y),
                0.0
            ).rgb;
        } else {
            nm_raw = textureSample(
                linear_material_textures,
                material_sampler,
                mat_uv,
                i32(inst.texture_params.y)
            ).rgb;
        }
        let nm_sample = nm_raw * 2.0 - vec3<f32>(1.0);
        let t_nm = normalize(in.world_tangent - n * dot(in.world_tangent, n));
        let b_nm = cross(n, t_nm) * in.tangent_sign;
        n = normalize(t_nm * (nm_sample.x * normal_strength) + b_nm * (nm_sample.y * normal_strength) + n * max(nm_sample.z, 1e-3));
    }

    var texture_color = vec3<f32>(1.0);
    if (SURFACE != 2u && inst.texture_params.x >= 0.0) {
        if (crisp) {
            texture_color = textureSampleLevel(
                base_color_textures,
                nearest_sampler,
                mat_uv,
                i32(inst.texture_params.x),
                0.0
            ).rgb;
        } else {
            texture_color = textureSample(
                base_color_textures,
                material_sampler,
                mat_uv,
                i32(inst.texture_params.x)
            ).rgb;
        }
    }
    var mr_sample = vec2<f32>(1.0, 1.0);
    if (SURFACE != 2u && inst.texture_params.z >= 0.0) {
        var mr_tex: vec3<f32>;
        if (crisp) {
            mr_tex = textureSampleLevel(
                linear_material_textures,
                nearest_sampler,
                mat_uv,
                i32(inst.texture_params.z),
                0.0
            ).rgb;
        } else {
            mr_tex = textureSample(
                linear_material_textures,
                material_sampler,
                mat_uv,
                i32(inst.texture_params.z)
            ).rgb;
        }
        mr_sample = vec2<f32>(mr_tex.g, mr_tex.b);
    }
    var base_color = inst.base_color.rgb * albedo_tint * texture_color;
    var metallic = clamp(inst.material_params.x * mr_sample.y, 0.0, 1.0);
    var roughness = clamp(inst.material_params.y * mr_sample.x + rough_offset, 0.045, 1.0);
    if (SURFACE != 2u && inst.texture_params2.w >= 0.0) {
        roughness = clamp(roughness * sample_map(inst.texture_params2.w, mat_uv, crisp).g, 0.045, 1.0);
    }
    var mapped_ao = 1.0;
    if (SURFACE != 2u && inst.texture_params2.x >= 0.0) {
        mapped_ao = sample_map(inst.texture_params2.x, mat_uv, crisp).r;
    }

    var custom_emissive = vec3<f32>(0.0);
    var has_custom_emissive = false;
    var disable_coat_sss = false;

    // Custom Godot spatial shaders (patterns 6..9), evaluated after uniform-control-flow textureSample calls.
    if (SURFACE != 0u) {
        // Nothing of the kind.
    } else if (pattern_id == 6) {
        // 1:1 lava_cozy.gdshader
        let flow_speed = select(0.22, inst.coat_sss_params.w, inst.coat_sss_params.w > 0.001);
        let uv_l = in.uv * (0.55 * max(inst.surface_params.x, 0.01));
        let nl1 = lava_cozy_fbm(uv_l * vec2<f32>(1.0, 0.7) + vec2<f32>(0.0, -time_sec * flow_speed));
        let nl2 = lava_cozy_fbm(uv_l * 2.2 + vec2<f32>(3.1, -time_sec * flow_speed * 1.8));
        let lv = nl1 * 0.7 + nl2 * 0.3;
        let col_dark = srgb_to_linear3(vec3<f32>(0.90, 0.30, 0.10));
        let col_mid = srgb_to_linear3(vec3<f32>(1.00, 0.50, 0.12));
        let col_hot = srgb_to_linear3(vec3<f32>(1.00, 0.84, 0.36));
        var lcol = mix(col_dark, col_mid, smoothstep(0.37, 0.43, lv));
        lcol = mix(lcol, col_hot, smoothstep(0.55, 0.61, lv));
        let pulse = 1.0 + 0.08 * sin(time_sec * 2.0 + lv * 6.0);
        let glow = select(1.3, inst.emissive_color.a, inst.emissive_color.a > 0.01);
        base_color = lcol;
        roughness = 0.50;
        metallic = 0.0;
        custom_emissive = lcol * glow * pulse * mix(0.55, 1.0, smoothstep(0.55, 0.62, lv));
        has_custom_emissive = true;
    } else if (pattern_id == 7) {
        // 1:1 lava_flow.gdshader
        let flow_speed = select(0.35, inst.coat_sss_params.w, inst.coat_sss_params.w > 0.001);
        let noise_scale = 0.6 * max(inst.surface_params.x, 0.01);
        let uv_f = vec2<f32>(in.uv.x * 3.0, in.uv.y) * (noise_scale * 4.0);
        let flow = vec2<f32>(0.0, -time_sec * flow_speed * 4.0);
        let warp = vec2<f32>(
            lava_flow_fbm(uv_f * 0.7 + flow * 0.6),
            lava_flow_fbm(uv_f * 0.7 + vec2<f32>(5.2, 1.3) + flow * 0.6)
        );
        let fn_val = lava_flow_fbm(uv_f + flow + warp * 1.6);
        let crack = smoothstep(0.42, 0.50, fn_val) * (1.0 - smoothstep(0.50, 0.58, fn_val));
        var heat = clamp(fn_val * 1.5 - 0.1 + crack * 0.25, 0.0, 1.0);
        let edge_crust = 0.28;
        let edge = min(in.uv.x, 1.0 - in.uv.x) * 2.0;
        let rag = edge + (lava_flow_fbm(vec2<f32>(in.uv.x * 6.0, in.uv.y * 2.0 * noise_scale * 4.0)) - 0.5) * 0.32;
        if (rag < 0.04) {
            discard;
        }
        let cool = 1.0 - smoothstep(0.0, edge_crust, edge);
        let rim_cool = 1.0 - smoothstep(0.02, 0.22, rag);
        heat = clamp(heat - max(cool * 0.78, rim_cool * 0.92), 0.0, 1.0);
        let crust_col = srgb_to_linear3(vec3<f32>(0.07, 0.02, 0.012));
        let red_col = srgb_to_linear3(vec3<f32>(0.75, 0.08, 0.0));
        let orange_col = srgb_to_linear3(vec3<f32>(1.00, 0.42, 0.04));
        let hot_col = srgb_to_linear3(vec3<f32>(1.00, 0.88, 0.45));
        var fcol = mix(crust_col, red_col, smoothstep(0.1, 0.4, heat));
        fcol = mix(fcol, orange_col, smoothstep(0.4, 0.7, heat));
        fcol = mix(fcol, hot_col, smoothstep(0.75, 1.0, heat));
        let pulse_k = 1.0 + sin(time_sec * 1.7 + in.uv.y * 0.5) * 0.125 + sin(time_sec * 4.3 + fn_val * 6.0) * 0.0625;
        let glow = select(2.4, inst.emissive_color.a, inst.emissive_color.a > 0.01);
        base_color = fcol * 0.35;
        roughness = mix(0.92, 0.72, heat);
        metallic = 0.0;
        custom_emissive = fcol * heat * glow * pulse_k;
        has_custom_emissive = true;
    } else if (pattern_id == 8) {
        // 1:1 island_clouds.gdshader (render_mode cull_back)
        if (!front_facing) {
            discard;
        }
        let reveal = clamp(inst.subsurface_color.a, 0.0, 1.0);
        let v_local_y = in.splat_weights.x;
        let v_radial_t = in.splat_weights.y;
        if (reveal > 0.001) {
            let local_reveal = clamp(reveal * 1.45 - v_radial_t * 0.45, 0.0, 1.0);
            if (local_reveal > 0.92) {
                discard;
            }
        }
        var flat_n = cross(pos_dx, pos_dy);
        if (dot(flat_n, flat_n) > 1e-12) {
            flat_n = normalize(flat_n);
            if (dot(flat_n, n) < 0.0) {
                flat_n = -flat_n;
            }
            n = flat_n;
        }
        let up_factor = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let height_t = clamp(v_local_y * 0.45 + 0.48, 0.0, 1.0);
        let shade_t = clamp(up_factor * 0.62 + height_t * 0.38, 0.0, 1.0);
        var ccol = mix(inst.subsurface_color.rgb, inst.base_color.rgb, shade_t);
        let fres = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 2.6);
        ccol = mix(ccol, inst.emissive_color.rgb, fres * 0.22);
        base_color = ccol * 0.68;
        roughness = 0.94;
        metallic = 0.0;
        custom_emissive = ccol * 0.34;
        has_custom_emissive = true;
        disable_coat_sss = true;
    } else if (pattern_id == 9) {
        // 1:1 snow_accumulation.gdshader
        let snow_amt = clamp(inst.subsurface_color.a, 0.0, 1.0);
        if (snow_amt > 0.01) {
            let up_mask = smoothstep(0.62, 0.78, n_geom.y);
            let sn = snow_fbm3(in.world_pos.xz * 1.6);
            let threshold = 1.0 - snow_amt * 1.25;
            let snow_mask = clamp(smoothstep(threshold - 0.15, threshold + 0.15, sn) * up_mask, 0.0, 1.0);
            if (snow_mask > 0.01) {
                let sparkle = step(0.965, snow_hash21(floor(in.world_pos.xz * 28.0))) * 0.35;
                let snow_shadow = srgb_to_linear3(vec3<f32>(0.76, 0.86, 0.96));
                let snow_alb = srgb_to_linear3(vec3<f32>(0.94, 0.97, 1.00));
                let scol = mix(snow_shadow, snow_alb, clamp(sn * 0.6 + 0.4, 0.0, 1.0)) + vec3<f32>(sparkle);
                base_color = mix(base_color, scol, snow_mask);
                roughness = mix(roughness, mix(0.85, 0.35, sparkle), snow_mask);
                metallic *= (1.0 - snow_mask);
            }
        }
    }

    var snow_falls = false;
    if (is_ground) {
        let t_idx = u32(round(-(inst.texture_params.w + 2.0)));
        let tm = terrain_materials[t_idx];

        var w = max(in.splat_weights, vec4<f32>(0.0));
        let w_sum = w.x + w.y + w.z + w.w;
        if (w_sum > 1e-4) {
            w = w / w_sum;
        } else {
            w = vec4<f32>(1.0, 0.0, 0.0, 0.0);
        }

        if (tm.slope_params.x > 0.5) {
            let slope = 1.0 - clamp(n_geom.y, 0.0, 1.0);
            let cliff = smoothstep(tm.slope_params.y, tm.slope_params.z, slope);
            w = mix(w, vec4<f32>(0.0, 1.0, 0.0, 0.0), cliff);
        }

        if (is_classic()) {
            // The ground changes along clear edges.
            w = pow(w, vec4<f32>(8.0));
            w = w / max(w.x + w.y + w.z + w.w, 1e-6);
        }

        var t_color = vec3<f32>(0.0);
        var t_rough = 0.0;
        var t_metal = 0.0;
        var t_normal_acc = vec3<f32>(0.0);
        var has_normal = 0.0;

        let t_tan = normalize(in.world_tangent - n_geom * dot(in.world_tangent, n_geom));
        let t_bit = cross(n_geom, t_tan) * in.tangent_sign;

        // Triplanar weights prevent vertical texture stretching on steep cliffs & hillsides.
        var tri_w = pow(abs(n_geom), vec3<f32>(4.0));
        tri_w /= max(tri_w.x + tri_w.y + tri_w.z, 1e-4);
        let use_triplanar = tri_w.y < 0.90 && !is_classic();
        // Then its colour is read further down.
        let has_points = tm.ground.x >= 0.0;

        for (var i = 0u; i < 4u; i = i + 1u) {
            let lw = w[i];
            if (lw <= 0.001) {
                continue;
            }
            let lp = tm.layer_params[i];
            let luv = in.world_pos.xz * lp.z;
            var col = tm.layer_colors[i].rgb;

            if (has_points) {
                col = vec3<f32>(0.0);
            } else if (lp.w >= 0.0) {
                let lay = i32(lp.w);
                var tex_c = textureSampleGrad(
                    base_color_textures,
                    material_sampler,
                    luv,
                    lay,
                    ground_dx * lp.z,
                    ground_dy * lp.z
                ).rgb;
                if (use_triplanar) {
                    let tx = textureSampleGrad(
                        base_color_textures,
                        material_sampler,
                        in.world_pos.zy * lp.z,
                        lay,
                        pos_dx.zy * lp.z,
                        pos_dy.zy * lp.z
                    ).rgb;
                    let tz = textureSampleGrad(
                        base_color_textures,
                        material_sampler,
                        in.world_pos.xy * lp.z,
                        lay,
                        pos_dx.xy * lp.z,
                        pos_dy.xy * lp.z
                    ).rgb;
                    tex_c = tx * tri_w.x + tex_c * tri_w.y + tz * tri_w.z;
                }
                col *= tex_c;
            } else {
                // Multi-scale procedural variation breaks up tiling only on untextured landscapes.
                let macro_var = 0.92 + 0.08 * sin(in.world_pos.x * 0.11 + f32(i)) * cos(in.world_pos.z * 0.11 - f32(i));
                let micro_var = 0.96 + 0.04 * sin(luv.x * 12.0) * cos(luv.y * 12.0);
                col *= macro_var * micro_var;
            }
            if (tm.layer_normal_tex[i] >= 0.0) {
                let nlay = i32(tm.layer_normal_tex[i]);
                var nm_raw_t = textureSampleGrad(
                    linear_material_textures,
                    material_sampler,
                    luv,
                    nlay,
                    ground_dx * lp.z,
                    ground_dy * lp.z
                ).rgb;
                if (use_triplanar) {
                    let nmx = textureSampleGrad(
                        linear_material_textures,
                        material_sampler,
                        in.world_pos.zy * lp.z,
                        nlay,
                        pos_dx.zy * lp.z,
                        pos_dy.zy * lp.z
                    ).rgb;
                    let nmz = textureSampleGrad(
                        linear_material_textures,
                        material_sampler,
                        in.world_pos.xy * lp.z,
                        nlay,
                        pos_dx.xy * lp.z,
                        pos_dy.xy * lp.z
                    ).rgb;
                    nm_raw_t = nmx * tri_w.x + nm_raw_t * tri_w.y + nmz * tri_w.z;
                }
                let nm = nm_raw_t * 2.0 - vec3<f32>(1.0);
                t_normal_acc = t_normal_acc + (t_tan * nm.x + t_bit * nm.y + n_geom * max(nm.z, 1e-3)) * lw;
                has_normal = has_normal + lw;
            }

            t_color = t_color + col * lw;
            t_rough = t_rough + lp.x * lw;
            t_metal = t_metal + lp.y * lw;
        }

        if (has_normal > 0.01) {
            n = normalize(mix(n_geom, normalize(t_normal_acc), clamp(has_normal * 0.85, 0.0, 0.85)));
        }
        base_color = t_color;
        if (has_points) {
            base_color = ground_color(t_idx, in.world_pos, ground_dx, ground_dy);
        }
        roughness = clamp(t_rough, 0.045, 1.0);
        metallic = clamp(t_metal, 0.0, 1.0);
        snow_falls = true;
    }
    if (pattern_id != 9 && fract(inst.filter_params.x) < 0.1) {
        snow_falls = true;
    }
    var snow_here = 0.0;
    {
        if (frame.snow.w > 0.001 && snow_falls) {
            // Snow lies around the player and is the thickest there.
            let at = (in.world_pos.xz - frame.snow.xz) / 40.0;
            let high = pow(clamp(1.0 - abs(in.world_pos.y - frame.snow.y) / 20.0, 0.0, 1.0), 0.3);
            let inside = f32(all(abs(at) < vec2<f32>(1.0)));
            let lies = snow_cover(at * 0.5 + 0.5) * inside * high * smoothstep(0.55, 1.0, n_geom.y * 0.5 + 0.5);
            base_color = mix(base_color, srgb_to_linear3(vec3<f32>(0.95, 0.98, 1.0)), lies * frame.snow.w * 0.88);
            snow_here = lies * frame.snow.w * 0.88;
        }
        if (is_ground) {
            let printed = boot_prints(base_color, n, n_geom, in.world_pos);
            base_color = printed.color;
            n = printed.normal;
        }
    }

    if (VIEW == 2u) {
        base_color = vec3<f32>(0.5);
        metallic = 0.0;
        custom_emissive = vec3<f32>(0.0);
    } else if (VIEW == 8u) {
        base_color = vec3<f32>(0.95);
        roughness = 0.045;
        metallic = 1.0;
    }

    let paint = paint_at(in.world_pos, n_geom.y);
    if (!LEAN && paint.x + paint.y > 0.001) {
        // Wet floor is darker and shines.
        let water = paint.y * (1.0 - paint.x);
        base_color *= 1.0 - 0.35 * water;
        roughness = mix(roughness, 0.10, water * 0.85);
        n = normalize(mix(n, n_geom, water * 0.8));
        let clumps = 0.65 + 0.7 * value_noise(in.world_pos.xz * 9.0) * value_noise(in.world_pos.xz * 2.3 + 7.0);
        base_color = mix(base_color, paint_layer.color.rgb * clumps, paint.x);
        roughness = mix(roughness, paint_layer.size.z, paint.x);
        metallic = metallic * (1.0 - paint.x);
    }

    var reflectance = select(clamp(inst.material_params.z, 0.0, 1.0), 0.28, pattern_id == 8);
    if (is_ground && is_classic()) {
        // Terrain3D gives rough ground no shine at all.
        reflectance *= 1.0 - roughness;
    }
    let mat_ao = clamp(inst.material_params.w * mapped_ao, 0.0, 1.0);

    let clearcoat = select(clamp(inst.coat_sss_params.x, 0.0, 1.0), 0.0, SURFACE != 0u || disable_coat_sss);
    let clearcoat_roughness = clamp(inst.coat_sss_params.y, 0.045, 1.0);
    let subsurface = select(clamp(inst.coat_sss_params.z, 0.0, 1.0), 0.0, SURFACE != 0u || disable_coat_sss);
    let sss_color = inst.subsurface_color.rgb;

    let dielectric_f0 = 0.16 * reflectance * reflectance;
    let f0 = mix(vec3<f32>(dielectric_f0), base_color, metallic);
    let diffuse_color = base_color * (1.0 - metallic);

    let ndotv = max(dot(n, v), 1e-4);
    let dfg = env_brdf_approx(roughness, ndotv);
    let energy_comp = 1.0 + f0 * (1.0 / max(dfg.x + dfg.y, 0.1) - 1.0);

    // 1. Directional Sun Light + 3x3 PCF Soft Shadow
    let sun_dir = normalize(frame.sun_dir_intensity.xyz);
    // What faces away gets no light either way.
    let lit_through = subsurface > 0.001 || sheen > 0.0;
    var shadow = 0.0;
    if (lit_through || dot(n, sun_dir) > 0.0) {
        shadow = sample_shadow_pcf(in.world_pos, n, sun_dir, select(0.0, 0.0016, is_ground));
    }
    let sun_vis = smoothstep(-0.08, 0.06, sun_dir.y);
    let contact = contact_shadow(in.world_pos, sun_dir, in.clip_pos.xy);
    let sun_radiance = frame.sun_color_bias.rgb * frame.sun_dir_intensity.w * shadow * sun_vis * contact;

    var color = eval_pbr_lobe(
        n,
        v,
        sun_dir,
        sun_radiance,
        diffuse_color,
        f0,
        roughness,
        clearcoat,
        clearcoat_roughness,
        subsurface,
        sss_color,
        energy_comp,
    );

    let from_sun = color;

    // 2. Dynamic Point Lights
    let num_lights = select(u32(frame.misc_params.y), 0u, pattern_id == 8);
    for (var i = 0u; i < num_lights; i++) {
        let pl = point_lights[i];
        let to_light = pl.pos_radius.xyz - in.world_pos;
        let dist2 = dot(to_light, to_light);
        let radius = max(pl.pos_radius.w, 0.01);
        let r2 = radius * radius;
        if (dist2 < r2) {
            let dist = sqrt(dist2);
            let l = to_light / max(dist, 1e-4);
            let factor = dist2 / r2;
            let smooth_window = pow(max(1.0 - factor * factor, 0.0), 2.0);
            let atten = select(smooth_window / (dist2 + 1.0), smooth_window / max(dist, 0.05), is_classic());
            if (!lit_through && dot(n, l) <= 0.0) {
                continue;
            }
            let pl_shadow = sample_point_shadow(pl, in.world_pos, n);
            let pl_radiance = pl.color_intensity.rgb * pl.color_intensity.w * atten * pl_shadow;
            color += eval_pbr_lobe(
                n,
                v,
                l,
                pl_radiance,
                diffuse_color,
                f0,
                roughness,
                clearcoat,
                clearcoat_roughness,
                subsurface,
                sss_color,
                energy_comp,
            );
        }
    }

    // 2b. Spot Lights with Soft Shadows
    let num_spots = select(u32(frame.spot_params.x), 0u, LEAN);
    for (var i = 0u; i < num_spots; i++) {
        let spot = spot_lights[i];
        let to_light = spot.pos_range.xyz - in.world_pos;
        let dist2 = dot(to_light, to_light);
        let r2 = spot.pos_range.w * spot.pos_range.w;
        if (dist2 >= r2) {
            continue;
        }
        let dist = sqrt(dist2);
        let l = to_light / max(dist, 1e-4);
        let cos_outer = spot.dir_cos_outer.w;
        let cone = clamp(
            (dot(-l, spot.dir_cos_outer.xyz) - cos_outer) / max(spot.cone_shadow.x - cos_outer, 1e-4),
            0.0,
            1.0
        );
        if (cone <= 0.0) {
            continue;
        }
        let factor = dist2 / r2;
        let smooth_window = pow(max(1.0 - factor * factor, 0.0), 2.0);
        let atten = smooth_window / (dist2 * spot.radiance_falloff.w + 1.0) * cone * cone;
        let lit = sample_spot_shadow(
            spot, in.world_pos, n_geom, l, dist, in.clip_pos.xy
        );
        color += eval_pbr_lobe(
            n,
            v,
            l,
            spot.radiance_falloff.rgb * atten * lit,
            diffuse_color,
            f0,
            roughness,
            clearcoat,
            clearcoat_roughness,
            subsurface,
            sss_color,
            energy_comp,
        );
    }

    let from_lamps = color - from_sun;

    // 3. Screen-Space Ambient Occlusion + Prefiltered HDR Cubemap IBL + Sky Hemisphere Wrap
    let screen_uv = in.clip_pos.xy / frame.screen_params.xy;
    var ssao_factor = 1.0;
    if (!LEAN && frame.misc_params.z > 0.5) {
        let ssao_sample = textureSampleLevel(ssao_tex, linear_sampler, screen_uv, 0.0).r;
        ssao_factor = mix(1.0, ssao_sample, clamp(frame.misc_params.w, 0.0, 2.0));
    }
    let ao = select(mat_ao * clamp(ssao_factor, 0.05, 1.0), 1.0, pattern_id == 8);

    let r = reflect(-v, n);
    let max_ibl_mip = 4.0;
    // Godot: what has no shine has none at the rim either.
    let rim = select(1.0, clamp(f0.g * 50.0, 0.0, 1.0), is_classic());
    let env_brdf = f0 * dfg.x + vec3<f32>(dfg.y * rim);
    var spec_env = textureSampleLevel(ibl_cubemap, linear_sampler, r, roughness * max_ibl_mip).rgb;
    if (!LEAN && frame.camera_forward.w > 0.5) {
        // Where nothing stands, its alpha is 0 and the sky stays.
        let probe = textureSampleLevel(probe_cubemap, linear_sampler, r, roughness * 5.0);
        spec_env = spec_env * (1.0 - 0.92 * probe.a) + probe.rgb * 0.92;
    }
    let ssr = screen_reflect(in.world_pos, r, roughness);
    spec_env = mix(spec_env, ssr.rgb, ssr.a);
    let indirect_spec = spec_env * env_brdf * energy_comp * ao;

    var indirect_cc = vec3<f32>(0.0);
    if (clearcoat > 0.0) {
        let dfg_cc = env_brdf_approx(clearcoat_roughness, ndotv);
        let spec_env_cc = textureSampleLevel(ibl_cubemap, linear_sampler, r, clearcoat_roughness * max_ibl_mip).rgb;
        indirect_cc = spec_env_cc * (0.04 * dfg_cc.x + dfg_cc.y) * clearcoat * ao;
    }

    var irr_diffuse: vec3<f32>;
    if (is_classic()) {
        irr_diffuse = classic_irradiance(n);
    } else {
        irr_diffuse = textureSampleLevel(ibl_cubemap, linear_sampler, n, max_ibl_mip).rgb * 0.62;
        let hemi_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let sky_top = mix(frame.sky_horizon_rayleigh.rgb, frame.sky_zenith_intensity.rgb, 0.42);
        let sky_bot = mix(frame.sky_ground_mie.rgb, frame.sky_horizon_rayleigh.rgb, 0.45);
        let sky_wrap = mix(sky_bot, sky_top, hemi_t) * max(frame.sky_zenith_intensity.w, 0.5) * 0.42;
        irr_diffuse = max(irr_diffuse, sky_wrap);
        if (frame.camera_forward.w > 0.5) {
            let probe_irr = textureSampleLevel(probe_cubemap, linear_sampler, n, 5.0);
            irr_diffuse = irr_diffuse * (1.0 - 0.65 * probe_irr.a) + probe_irr.rgb * 0.65;
        }
        var bounce = vec3<f32>(0.0);
        for (var i = 0u; i < num_lights; i++) {
            let pl = point_lights[i];
            let to_light = pl.pos_radius.xyz - in.world_pos;
            let dist = length(to_light);
            let reach = max(pl.pos_radius.w, 0.01);
            if (dist < reach) {
                let wrap = clamp(dot(n, to_light / max(dist, 1e-4)) * 0.5 + 0.5, 0.0, 1.0);
                bounce += pl.color_intensity.rgb * pl.color_intensity.w * wrap * (1.0 - dist / reach) * 0.035;
            }
        }
        irr_diffuse += bounce;
    }
    let indirect_diffuse = diffuse_color * (vec3<f32>(1.0) - env_brdf) * irr_diffuse * ao;

    // Soft grazing-angle velvet/cloth sheen lobe.
    let sheen_color = mix(base_color, vec3<f32>(1.0), 0.35);
    let sheen_grazing = pow(1.0 - ndotv, 4.0);
    let indirect_sheen = sheen_color * sheen * sheen_grazing * (irr_diffuse + sun_radiance * 0.35) * 0.65 * ao;

    color += indirect_diffuse + indirect_spec + indirect_cc + indirect_sheen;

    // 4. Emissive
    var emissive = custom_emissive;
    if (!has_custom_emissive) {
        emissive = inst.emissive_color.rgb * inst.emissive_color.a;
        if (inst.texture_params2.z >= 0.0) {
            emissive *= sample_map(inst.texture_params2.z, mat_uv, crisp).rgb;
        }
    }
    color += emissive;
    if (!LEAN && paint.x > 0.001) {
        // Breathes slowly, and brighter in its thick middle.
        let breath = 0.8 + 0.2 * sin(time_sec * 1.7 + in.world_pos.x * 0.7 + in.world_pos.z * 0.9);
        color += paint_layer.glow.rgb * paint.x * breath * (0.5 + 0.9 * value_noise(in.world_pos.xz * 3.1));
    }

    if (inst.veil.w > 0.5 && dot(in.world_pos.xz, inst.veil.xy) <= inst.veil.z) {
        color = mix(vec3<f32>(0.0100, 0.0732, 0.1470), srgb_to_linear3(vec3<f32>(0.95, 0.98, 1.0)), snow_here);
    }

    // 5. Exponential Height Fog + Mie In-scattering
    color = apply_height_fog(color, in.world_pos, cam_pos);

    var fs_out: FsOut;
    fs_out.color = vec4<f32>(color, inst.base_color.a);
    if (VIEW != 0u) {
        let id = u32(in.instance_idx);
        // Shapes stay readable where every surface has one colour.
        let shape = 0.45 + 0.55 * abs(dot(n_geom, v));
        var seen = vec3<f32>(0.0);
        if (VIEW == 1u) { seen = base_color + emissive; }
        else if (VIEW == 2u || VIEW == 8u) { seen = color; }
        else if (VIEW == 3u) { seen = as_shown(vec3<f32>(shadow * contact)); }
        else if (VIEW == 4u) { seen = from_sun; }
        else if (VIEW == 5u) { seen = from_lamps; }
        else if (VIEW == 6u) { seen = indirect_diffuse; }
        else if (VIEW == 7u) { seen = indirect_spec + indirect_cc; }
        else if (VIEW == 9u) { seen = emissive; }
        else if (VIEW == 10u) { seen = as_shown(vec3<f32>(ao)); }
        else if (VIEW == 11u) { seen = as_shown(n * 0.5 + 0.5); }
        else if (VIEW == 12u) { seen = as_shown(n_geom * 0.5 + 0.5); }
        else if (VIEW == 13u) {
            let flat_n = normalize(cross(pos_dx, pos_dy) + vec3<f32>(0.0, 1e-9, 0.0));
            seen = as_shown((flat_n * 0.5 + 0.5) * (0.35 + 0.65 * abs(dot(flat_n, v))));
        }
        else if (VIEW == 14u) { seen = as_shown(normalize(in.world_tangent + vec3<f32>(0.0, 1e-6, 0.0)) * 0.5 + 0.5); }
        else if (VIEW == 15u) { seen = as_shown(vec3<f32>(roughness)); }
        else if (VIEW == 16u) { seen = as_shown(vec3<f32>(metallic)); }
        else if (VIEW == 17u) {
            let at = select(in.uv * max(inst.surface_params.x, 0.01), in.world_pos.xz * 0.25, is_ground);
            let square = floor(at * 8.0);
            let odd = fract((square.x + square.y) * 0.5) * 2.0;
            seen = as_shown(vec3<f32>(fract(at), 0.35) * (0.55 + 0.45 * odd) * shape);
        }
        else if (VIEW == 18u) {
            // How many texels of the finest picture one pixel covers, in powers of two.
            let texels = f32(textureDimensions(base_color_textures).x);
            let covers = max(length(density_dx), length(density_dy)) * texels;
            seen = as_shown(density_color(log2(max(covers, 1e-4))) * shape);
            if (SURFACE != 2u && inst.texture_params.x < 0.0 && !is_ground) { seen = as_shown(vec3<f32>(0.25) * shape); }
        }
        else if (VIEW == 19u) { seen = as_shown(vec3<f32>(far_away(in.world_pos))); }
        else if (VIEW == 20u) { seen = as_shown(abs(fract(in.world_pos) * 2.0 - 1.0)); }
        else if (VIEW == 21u) {
            let now = in.curr_unjittered_clip.xy / max(abs(in.curr_unjittered_clip.w), 1e-5);
            let before = in.prev_unjittered_clip.xy / max(abs(in.prev_unjittered_clip.w), 1e-5);
            seen = as_shown(vec3<f32>(0.5 + (now - before) * 20.0, 0.5) * shape);
        }
        else if (VIEW == 22u) {
            let deep = dot(in.world_pos - cam_pos, frame.camera_forward.xyz);
            var tone = vec3<f32>(0.45);
            if (deep < frame.cascade_splits.x) { tone = vec3<f32>(1.0, 0.35, 0.3); }
            else if (deep < frame.cascade_splits.y) { tone = vec3<f32>(0.35, 0.95, 0.4); }
            else if (deep < frame.cascade_splits.z) { tone = vec3<f32>(0.35, 0.5, 1.0); }
            seen = as_shown(tone * (0.35 + 0.65 * shadow));
        }
        else if (VIEW == 23u) {
            var tone = vec3<f32>(0.3, 0.85, 0.35);
            if (inst.veil.x > 1.5) { tone = vec3<f32>(0.95, 0.3, 0.25); }
            else if (inst.veil.x > 0.5) { tone = vec3<f32>(0.95, 0.85, 0.25); }
            seen = as_shown(tone * shape);
        }
        else if (VIEW == 24u) { seen = as_shown(own_color(id) * shape); }
        else if (VIEW == 25u) { seen = as_shown(own_color(u32(inst.veil.y)) * shape); }
        else if (VIEW == 26u) {
            seen = as_shown(select(vec3<f32>(0.4), vec3<f32>(1.0, 0.35, 0.25), inst.texture_params.w >= 0.0) * shape);
        }
        else if (VIEW == 27u) {
            var tone = vec3<f32>(0.95, 0.3, 0.25);
            if (SURFACE == 1u) { tone = vec3<f32>(0.3, 0.85, 0.35); }
            else if (SURFACE == 2u) { tone = vec3<f32>(0.3, 0.5, 1.0); }
            seen = as_shown(tone * shape);
        }
        else if (VIEW == 28u) {
            var near = 0.0;
            for (var i = 0u; i < num_lights; i++) {
                near += f32(length(point_lights[i].pos_radius.xyz - in.world_pos) < point_lights[i].pos_radius.w);
            }
            for (var i = 0u; i < num_spots; i++) {
                near += f32(length(spot_lights[i].pos_range.xyz - in.world_pos) < spot_lights[i].pos_range.w);
            }
            seen = as_shown(clamp(vec3<f32>(near / 3.0, 1.0 - abs(near - 2.0) / 3.0, 1.0 - near / 2.0), vec3<f32>(0.0), vec3<f32>(1.0)) * shape);
        }
        else if (VIEW == 29u) { seen = apply_height_fog(vec3<f32>(0.0), in.world_pos, cam_pos); }
        else if (VIEW == 30u || VIEW == 31u) { seen = vec3<f32>(1.0); }
        else if (VIEW == 32u) { seen = select(inst.base_color.rgb, vec3<f32>(0.2), is_ground) * shape; }
        else if (VIEW == 33u) { seen = vec3<f32>(0.0, 0.9, 0.55); }
        fs_out.color = vec4<f32>(seen, 1.0);
    }
    if (MOTION) {
        let curr_ndc = in.curr_unjittered_clip.xy / max(abs(in.curr_unjittered_clip.w), 1e-5);
        let prev_ndc = in.prev_unjittered_clip.xy / max(abs(in.prev_unjittered_clip.w), 1e-5);
        let curr_uv = curr_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        let prev_uv = prev_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        fs_out.velocity = curr_uv - prev_uv;
    }
    return fs_out;
}
