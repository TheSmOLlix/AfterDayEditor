// AfterDay Engine - 1:1 WGSL port of a Godot game's ocean.gdshader + OceanWaves.gd

const MAX_VOLUMES: u32 = 32u;
const PI: f32 = 3.14159265359;

// As in pbr.wgsl.
override MOTION: bool = true;
override LEAN: bool = false;
override VIEW: u32 = 0u; // what a tester wants to see instead, see debug.rs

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
    spot_params: vec4<f32>,
    classic_params: vec4<f32>, // x=1 if Godot's formulas rule, y=ambient, z=aerial perspective, w=haze density
    haze: vec4<f32>,           // rgb, w=anisotropy
    mist_center: vec4<f32>,    // xyz, w=density
    mist_half: vec4<f32>,      // xyz, w=falloff
    mist_color: vec4<f32>,     // rgb, w=edge
    mist_glow: vec4<f32>,      // rgb, w=how much of the sky lights the haze
    snow: vec4<f32>,           // xyz=center, w=how much
};

struct OceanVolume {
    pos_shape: vec4<f32>,     // xyz = center, w = 0 box / 1 sphere
    extents_fade: vec4<f32>,  // xyz = half_extents, w = edge_fade
    inv_rot: vec4<f32>,       // xyzw = inverse quaternion
    shallow_col: vec4<f32>,   // rgb = shallow (sRGB source_color), a = col blend strength
    deep_col: vec4<f32>,      // rgb = deep (sRGB source_color), a = foam blend strength
    foam_col: vec4<f32>,      // rgb = foam (sRGB source_color)
    lava: vec4<f32>,          // x = lava amount, yz = flow dir xz, w = speed
    obsidian: vec4<f32>,      // x = obsidian amount
};

struct OceanUniforms {
    shallow_color_opacity: vec4<f32>, // rgb=shallow (sRGB), a=opacity
    deep_color_scale: vec4<f32>,      // rgb=deep (sRGB), a=wave_scale
    foam_color_strength: vec4<f32>,   // rgb=foam (sRGB), a=foam_strength
    params: vec4<f32>,                // x=water_y, y=wave_amp, z=wave_speed, w=caustic_strength
    shore_params: vec4<f32>,          // xy=mask_center_xz, z=foam_width, w=patch_half (120m)
    depth_params: vec4<f32>,          // x=max_depth, y=lava_glow, z=lava_noise_scale, w=obsidian_scale
    vol_meta: vec4<f32>,              // x=volume_count, y=patch_center_x, z=patch_center_z, w=has_depth_tex
    volumes: array<OceanVolume, 32>,
    hulls: array<vec4<f32>, 8>,       // x, z, cos and sin of the heading; no boat when both are 0
};

// Half the width of the inside of a hull at a place along it (the sections of boat.gd's water mask).
fn hull_half_width(z: f32) -> f32 {
    if (z > 1.74 || z < -1.78) { return 0.0; }
    if (z > 1.0) { return mix(0.547, 0.486, (z - 1.0) / 0.74); }
    if (z > 0.0) { return mix(0.602, 0.547, z); }
    if (z > -1.0) { return mix(0.488, 0.602, z + 1.0); }
    if (z > -1.55) { return mix(0.216, 0.488, (z + 1.55) / 0.55); }
    return 0.216 * (z + 1.78) / 0.23;
}

fn inside_hull(p: vec2<f32>) -> bool {
    for (var i = 0; i < 8; i++) {
        let h = ocean.hulls[i];
        if (h.z == 0.0 && h.w == 0.0) { continue; }
        let d = p - h.xy;
        let local = vec2<f32>(d.x * h.z - d.y * h.w, d.x * h.w + d.y * h.z);
        if (abs(local.x) < hull_half_width(local.y)) { return true; }
    }
    return false;
}

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(2) var shadow_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(12) var scene_before: texture_2d<f32>;
@group(1) @binding(0) var<uniform> ocean: OceanUniforms;
@group(1) @binding(1) var scene_depth_tex: texture_depth_2d;
@group(1) @binding(2) var shore_mask_tex: texture_2d<f32>;
@group(1) @binding(3) var shore_sampler: sampler;
@group(1) @binding(4) var<storage, read> ground_points: array<u32>;

struct VsIn {
    @location(0) pos: vec3<f32>, // metric XZ offset around patch_center (1m inner [-120..120], outer skirt [-2200..2200])
    @location(1) uv: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) curr_unjittered_clip: vec4<f32>,
    @location(3) prev_unjittered_clip: vec4<f32>,
};

struct FsOut {
    @location(0) color: vec4<f32>,
    @location(1) velocity: vec2<f32>,
};

fn srgb_to_linear3(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// Exact formula from ocean_waves.gd / Ocan.gdshader
fn wave_h(p: vec2<f32>, t: f32) -> f32 {
    let h = sin(p.x * 0.35 + p.y * 0.2 + t * 0.9)
        + 0.6 * sin(p.y * 0.5 - p.x * 0.3 + t * 1.1)
        + 0.25 * sin((p.x + p.y) * 0.9 + t * 1.6)
        + 0.1 * sin(p.x * 1.7 - p.y * 1.3 + t * 2.3);
    return h / 1.95;
}

fn hash22(q: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(q.x, q.y, q.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn lv_hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn lv_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(lv_hash(i), lv_hash(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(lv_hash(i + vec2<f32>(0.0, 1.0)), lv_hash(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y
    );
}

fn lv_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var a = 0.5;
    for (var k = 0; k < 4; k = k + 1) {
        v += a * lv_noise(p);
        p = p * 2.03 + vec2<f32>(17.0, 9.0);
        a *= 0.5;
    }
    return v;
}

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    if (dot(q, q) < 0.001) {
        return v;
    }
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn volume_mask_at(i: u32, wp: vec3<f32>) -> f32 {
    let v_center = ocean.volumes[i].pos_shape.xyz;
    let v_ext = max(ocean.volumes[i].extents_fade.xyz, vec3<f32>(0.001));
    let v_fade = max(ocean.volumes[i].extents_fade.w, 0.001);
    let max_reach = max(v_ext.x, max(v_ext.y, v_ext.z)) + v_fade * 1.5;
    let raw_d = wp - v_center;
    if (abs(raw_d.x) > max_reach || abs(raw_d.y) > max_reach || abs(raw_d.z) > max_reach) {
        return 0.0;
    }
    let v_shape = ocean.volumes[i].pos_shape.w;
    let d = abs(quat_rotate(ocean.volumes[i].inv_rot, raw_d));
    var sdf = 0.0;
    if (v_shape > 0.5) {
        let norm_d = d / v_ext;
        let ellip = length(norm_d) - 1.0;
        sdf = ellip * min(v_ext.x, v_ext.z);
    } else {
        let q = d - v_ext;
        sdf = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
    }
    return 1.0 - smoothstep(-v_fade, v_fade * 0.25, sdf);
}

fn reconstruct_world_pos(uv: vec2<f32>, depth_raw: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth_raw, 1.0);
    let world = frame.inv_view_proj * ndc;
    return world.xyz / max(world.w, 1e-6);
}

// The same as in pbr.wgsl.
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

fn metres_away(depth: f32) -> f32 {
    let near = frame.screen_params.z;
    let far = frame.screen_params.w;
    return near * far / max(far - depth * (far - near), 1e-4);
}

// What stands on the shore, seen in the water: rgb from the frame before, a=how surely.
fn mirrored(from_pos: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    var before = 0.0;
    var way = 0.15 + 0.35 * turn;
    for (var i = 0; i < 22; i++) {
        let clip = frame.view_proj * vec4<f32>(from_pos + dir * way, 1.0);
        let uv = clip.xy / max(clip.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
        if (clip.w <= 0.0 || any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
            return vec4<f32>(0.0);
        }
        let behind = clip.w - metres_away(textureLoad(scene_depth_tex, vec2<i32>(uv * frame.screen_params.xy), 0));
        if (behind > 0.0 && behind < 0.6 + (way - before) * 1.5) {
            // Between the last step and this one.
            var near = before;
            var far = way;
            for (var k = 0; k < 5; k++) {
                let mid = 0.5 * (near + far);
                let c = frame.view_proj * vec4<f32>(from_pos + dir * mid, 1.0);
                let at = c.xy / max(c.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
                if (c.w > metres_away(textureLoad(scene_depth_tex, vec2<i32>(at * frame.screen_params.xy), 0))) {
                    far = mid;
                } else {
                    near = mid;
                }
            }
            let hit = from_pos + dir * far;
            let c = frame.prev_view_proj * vec4<f32>(hit, 1.0);
            let at = c.xy / max(c.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
            let edge = smoothstep(vec2<f32>(0.0), vec2<f32>(0.08), at) * smoothstep(vec2<f32>(0.0), vec2<f32>(0.08), 1.0 - at);
            return vec4<f32>(textureSampleLevel(scene_before, linear_sampler, at, 0.0).rgb, edge.x * edge.y * smoothstep(45.0, 25.0, way));
        }
        before = way;
        way = way * 1.24 + 0.12;
    }
    return vec4<f32>(0.0);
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

fn sample_shadow_pcf(world_pos: vec3<f32>, world_normal: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    let view_depth = dot(world_pos - frame.camera_pos_time.xyz, frame.camera_forward.xyz);
    let c0 = select(1, 0, view_depth < frame.cascade_splits.x);
    let cascade = select(2, c0, view_depth < frame.cascade_splits.y);

    let ndotl = max(dot(world_normal, sun_dir), 0.0);
    let normal_offset = world_normal * (0.025 * (1.0 - ndotl) + 0.006) * (1.0 + f32(cascade));
    let light_space = frame.sun_view_proj[cascade] * vec4<f32>(world_pos + normal_offset, 1.0);
    let proj = light_space.xyz / max(abs(light_space.w), 1e-5);
    let uv = proj.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    let bias = frame.sun_color_bias.w * (1.0 + 1.5 * (1.0 - ndotl)) * (1.0 + 0.5 * f32(cascade));
    let ref_depth = proj.z - bias;

    let tex_dims = vec2<f32>(textureDimensions(shadow_map));
    let texel = 1.0 / tex_dims;

    var shadow = 0.0;
    if (!LEAN && frame.classic_params.x > 0.5 && frame.cascade_splits.w > 0.5) {
        shadow = soft_shadow(uv, cascade, ref_depth);
    } else if (LEAN || frame.classic_params.x > 0.5) {
        // As on the ground, in pbr.wgsl.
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

// --- Godot's ProceduralSkyMaterial, its ambient light and its fog ---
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

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let now_time = frame.camera_pos_time.w;
    let t = now_time * ocean.params.z;
    let prev_t = max(now_time - 0.016, 0.0) * ocean.params.z;
    let wave_amp = max(ocean.params.y, 0.0);
    let patch_half = max(ocean.shore_params.w, 32.0);
    let patch_center = vec2<f32>(ocean.vol_meta.y, ocean.vol_meta.z);
    let world_xz = patch_center + in.pos.xz;

    var world_y = ocean.params.x;
    var prev_world_y = ocean.params.x;
    var nrm = vec3<f32>(0.0, 1.0, 0.0);

    // Exact Ocan.gdshader vertex() wave patch + shore_mask + lava/obsidian damping
    let d = abs(world_xz - patch_center);
    let edge = 1.0 - smoothstep(patch_half * 0.6, patch_half, max(d.x, d.y));
    if (wave_amp > 0.0 && edge > 0.0001) {
        let mask_center = ocean.shore_params.xy;
        let muv = clamp(
            (world_xz - mask_center + vec2<f32>(patch_half)) / (2.0 * patch_half),
            vec2<f32>(0.0),
            vec2<f32>(1.0)
        );
        let mask = textureSampleLevel(shore_mask_tex, shore_sampler, muv, 0.0).r;
        var lava_v_mask = 0.0;
        let vcount = min(u32(max(ocean.vol_meta.x, 0.0)), MAX_VOLUMES);
        let wp_flat = vec3<f32>(world_xz.x, ocean.params.x, world_xz.y);
        for (var i = 0u; i < vcount; i = i + 1u) {
            let lv = ocean.volumes[i].lava.x;
            let ob = ocean.volumes[i].obsidian.x;
            if (lv > 0.001 || ob > 0.001) {
                let m = volume_mask_at(i, wp_flat);
                if (lv > 0.001) {
                    lava_v_mask = max(lava_v_mask, clamp(m * lv, 0.0, 1.0));
                }
                if (ob > 0.001) {
                    lava_v_mask = max(lava_v_mask, clamp(m * ob / 0.88, 0.0, 1.0 / 0.88));
                }
            }
        }
        let amp = wave_amp * edge * mask * max(0.0, 1.0 - lava_v_mask * 0.88);
        world_y += amp * (1.0 + wave_h(world_xz, t));
        if (MOTION) { prev_world_y += amp * (1.0 + wave_h(world_xz, prev_t)); }
        let e = 0.2;
        let hx = amp * (wave_h(world_xz + vec2<f32>(e, 0.0), t) - wave_h(world_xz - vec2<f32>(e, 0.0), t)) / (2.0 * e);
        let hz = amp * (wave_h(world_xz + vec2<f32>(0.0, e), t) - wave_h(world_xz - vec2<f32>(0.0, e), t)) / (2.0 * e);
        nrm = normalize(vec3<f32>(-hx, 1.0, -hz));
    }

    let wp4 = vec4<f32>(world_xz.x, world_y, world_xz.y, 1.0);
    let prev_wp4 = vec4<f32>(world_xz.x, prev_world_y, world_xz.y, 1.0);

    var out: VsOut;
    out.world_pos = wp4.xyz;
    out.world_normal = nrm;
    out.clip_pos = frame.view_proj * wp4;
    if (MOTION) {
        out.curr_unjittered_clip = frame.unjittered_view_proj * wp4;
        out.prev_unjittered_clip = frame.prev_view_proj * prev_wp4;
    }
    return out;
}

@fragment
fn fs_main(in: VsOut) -> FsOut {
    set_turn(in.clip_pos.xy);
    let time = frame.camera_pos_time.w;
    let t = time * ocean.params.z;
    let wp = in.world_pos;
    let cam_pos = frame.camera_pos_time.xyz;
    let max_depth = max(ocean.depth_params.x, 0.001);
    let foam_width = max(ocean.shore_params.z, 0.02);

    // Compute caustics UV + fwidth derivative in uniform control flow (exact Ocan.gdshader line 276).
    let p = wp.xz * max(ocean.deep_color_scale.a, 0.001);
    var uv_c = p * 0.85;
    uv_c.x += sin(p.y * 1.8 + t) * 0.12;
    uv_c.y += cos(p.x * 1.6 - t) * 0.12;
    let caustics_aa = 1.0 - smoothstep(0.3, 0.8, length(fwidth(uv_c)));
    if (inside_hull(wp.xz)) { discard; }

    // 1. View-Z DepthFade (exact Ocan.gdshader lines 177-184: scene_depth - water_depth along camera view Z)
    var depth_meters = max_depth * 4.0;
    if (ocean.vol_meta.w > 0.5) {
        let dims = textureDimensions(scene_depth_tex);
        let px = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
        let depth_raw = textureLoad(scene_depth_tex, px, 0);
        if (depth_raw < 0.99999) {
            let uv = (vec2<f32>(px) + 0.5) / vec2<f32>(dims);
            let scene_wp = reconstruct_world_pos(uv, depth_raw);
            let cam_fwd = normalize(frame.camera_forward.xyz);
            let scene_vz = dot(scene_wp - cam_pos, cam_fwd);
            let water_vz = dot(wp - cam_pos, cam_fwd);
            depth_meters = max(scene_vz - water_vz, 0.0);
        }
    }
    let depth = clamp(depth_meters / max_depth, 0.0, 1.0);

    // 2. Waves (exact Ocan.gdshader lines 192-196)
    let wave1 = sin(p.x * 2.0 + p.y * 0.8 + t);
    let wave2 = sin(p.y * 2.6 - p.x * 0.6 - t * 1.2);
    let wave3 = sin((p.x + p.y) * 1.4 + t * 0.7);
    let waves = (wave1 + wave2 + wave3) / 3.0;

    let classic = LEAN || frame.classic_params.x > 0.5;

    // 3. Water colors + all Water/Swamp/Lava/Obsidian Color Volumes (sRGB : source_color -> linear)
    var cur_shallow = srgb_to_linear3(ocean.shallow_color_opacity.rgb);
    var cur_deep = srgb_to_linear3(ocean.deep_color_scale.rgb);
    var cur_foam = srgb_to_linear3(ocean.foam_color_strength.rgb);
    var lava_amt = 0.0;
    var obs_amt = 0.0;
    var lava_vel_sum = vec2<f32>(0.0);
    var lava_w_sum = 0.0;

    let vcount = min(u32(max(ocean.vol_meta.x, 0.0)), MAX_VOLUMES);
    for (var i = 0u; i < vcount; i = i + 1u) {
        let mask = volume_mask_at(i, wp);
        if (mask <= 0.0005) {
            continue;
        }
        let col_w = clamp(mask * ocean.volumes[i].shallow_col.a, 0.0, 1.0);
        let foam_w = clamp(mask * ocean.volumes[i].deep_col.a, 0.0, 1.0);
        // Godot hands the colours of the volumes over as plain numbers, so there they are linear.
        cur_shallow = mix(cur_shallow, select(srgb_to_linear3(ocean.volumes[i].shallow_col.rgb), ocean.volumes[i].shallow_col.rgb, classic), col_w);
        cur_deep = mix(cur_deep, select(srgb_to_linear3(ocean.volumes[i].deep_col.rgb), ocean.volumes[i].deep_col.rgb, classic), col_w);
        cur_foam = mix(cur_foam, select(srgb_to_linear3(ocean.volumes[i].foam_col.rgb), ocean.volumes[i].foam_col.rgb, classic), foam_w);
        obs_amt = max(obs_amt, clamp(mask * ocean.volumes[i].obsidian.x, 0.0, 1.0));
        let lw = clamp(mask * ocean.volumes[i].lava.x, 0.0, 1.0);
        if (lw > 0.0001) {
            lava_amt = max(lava_amt, lw);
            let vd = ocean.volumes[i].lava.yz;
            let vd_len = length(vd);
            let vdir = select(vec2<f32>(0.0, -1.0), vd / vd_len, vd_len > 0.0001);
            lava_vel_sum += vdir * ocean.volumes[i].lava.w * lw;
            lava_w_sum += lw;
        }
    }

    var water = mix(cur_shallow, cur_deep, smoothstep(0.0, 1.0, depth));
    water += vec3<f32>(waves * select(0.015, 0.025, classic));

    // 4. Procedural Voronoi caustics with derivative AA (exact Ocan.gdshader lines 243-281)
    let caustic_fade = (1.0 - depth * 0.75) * caustics_aa;
    if (caustic_fade > 0.005 && lava_amt < 0.99 && obs_amt < 0.99) {
        let cell_id = floor(uv_c);
        let cell_uv = fract(uv_c);
        var d1 = 100.0;
        var d2 = 100.0;
        for (var y = -1; y <= 1; y = y + 1) {
            for (var x = -1; x <= 1; x = x + 1) {
                let cell_offset = vec2<f32>(f32(x), f32(y));
                let id = cell_id + cell_offset;
                let mid = id - floor(id / 1024.0) * 1024.0;
                let rand_value = hash22(mid);
                let cell_point = 0.5 + 0.32 * sin(rand_value * 6.283185 + t * 0.6);
                let delta = cell_offset + cell_point - cell_uv;
                let dist = dot(delta, delta);
                if (dist < d1) {
                    d2 = d1;
                    d1 = dist;
                } else {
                    d2 = min(d2, dist);
                }
            }
        }
        let cell_edge = sqrt(d2) - sqrt(d1);
        let caustics = (1.0 - smoothstep(0.025, 0.09, cell_edge)) * caustic_fade;
        let caustic_col = select(srgb_to_linear3(vec3<f32>(0.65, 1.0, 0.9)) * 0.55, vec3<f32>(0.65, 1.0, 0.9), classic);
        water += caustic_col * caustics * ocean.params.w * (1.0 - lava_amt) * (1.0 - obs_amt);
    }

    // 5. Shoreline foam + outer foam ring (exact Ocan.gdshader lines 285-301)
    let foam_noise = sin(p.x * 4.0 + t * 1.5) * cos(p.y * 3.5 - t);
    let foam_size = max(0.001, foam_width * (1.0 + foam_noise * 0.2));
    var foam = 1.0 - smoothstep(foam_size * 0.35, foam_size, depth);
    let foam_ring = 1.0 - smoothstep(foam_size * 0.08, foam_size * 0.20, abs(depth - foam_size * 1.5));
    foam = clamp(foam + foam_ring * 0.4, 0.0, 1.0);
    water = mix(
        water,
        cur_foam,
        clamp(foam * ocean.foam_color_strength.a * (1.0 - lava_amt) * (1.0 - obs_amt), 0.0, 1.0)
    );

    // 6. Lava zones (exact Ocan.gdshader lines 306-324)
    var lava_emit = vec3<f32>(0.0);
    if (lava_amt > 0.001) {
        let lava_vel = lava_vel_sum / max(lava_w_sum, 0.0001);
        let lp = wp.xz * (ocean.depth_params.z * 4.0);
        let lflow = -lava_vel * (time * 3.0);
        let lwarp = vec2<f32>(lv_fbm(lp * 0.6 + lflow * 0.5), lv_fbm(lp * 0.6 + vec2<f32>(5.2, 1.3) + lflow * 0.5));
        let ln = lv_fbm(lp + lflow + lwarp * 2.2);
        let lcrack = smoothstep(0.42, 0.5, ln) * (1.0 - smoothstep(0.5, 0.58, ln));
        var heat = clamp((ln - 0.22) * 2.4 + lcrack * 0.15, 0.0, 1.0);
        let shore_cool = 1.0 - smoothstep(0.0, 0.12, depth);
        heat = clamp(heat - shore_cool * 0.55, 0.0, 1.0);
        let c_crust = srgb_to_linear3(vec3<f32>(0.07, 0.02, 0.012));
        let c_red = srgb_to_linear3(vec3<f32>(0.75, 0.08, 0.0));
        let c_orange = srgb_to_linear3(vec3<f32>(1.0, 0.42, 0.04));
        let c_hot = srgb_to_linear3(vec3<f32>(1.0, 0.88, 0.45));
        var lcol = mix(c_crust, c_red, smoothstep(0.1, 0.4, heat));
        lcol = mix(lcol, c_orange, smoothstep(0.4, 0.7, heat));
        lcol = mix(lcol, c_hot, smoothstep(0.75, 1.0, heat));
        let lpulse = 1.0 + sin(time * 1.7 + ln * 5.0) * 0.12;
        water = mix(water, lcol * 0.35, lava_amt);
        lava_emit = lcol * heat * ocean.depth_params.y * lava_amt * lpulse;
    }

    // 7. Obsidian zones (exact Ocan.gdshader lines 329-361 & 375-378)
    var N = normalize(in.world_normal);
    if (obs_amt > 0.001) {
        let op = wp.xz * ocean.depth_params.w;
        let oc = floor(op);
        let of_ = fract(op);
        var od1 = 8.0;
        var od2 = 8.0;
        var oid = vec2<f32>(0.0);
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                let o = vec2<f32>(f32(ox), f32(oy));
                let cid = oc + o;
                let mcid = cid - floor(cid / 1024.0) * 1024.0;
                let pt = o + 0.15 + 0.7 * hash22(mcid) - of_;
                let dd = dot(pt, pt);
                if (dd < od1) {
                    od2 = od1;
                    od1 = dd;
                    oid = cid;
                } else {
                    od2 = min(od2, dd);
                }
            }
        }
        let oedge = sqrt(od2) - sqrt(od1);
        let moid = (oid + vec2<f32>(37.0, 11.0)) - floor((oid + vec2<f32>(37.0, 11.0)) / 1024.0) * 1024.0;
        let ph = hash22(moid);
        let crack = 1.0 - smoothstep(0.015, 0.06, oedge);
        let obs_dark = srgb_to_linear3(vec3<f32>(0.035, 0.03, 0.05));
        let obs_tint = srgb_to_linear3(vec3<f32>(0.16, 0.09, 0.24));
        let obs_edge = srgb_to_linear3(vec3<f32>(0.42, 0.36, 0.58));
        var ocol = mix(obs_dark, obs_tint, ph.x * 0.75);
        ocol = mix(ocol, obs_edge, crack * 0.7);
        water = mix(water, ocol, obs_amt);
        let obs_tilt = normalize(vec3<f32>((ph.x - 0.5) * 0.45, 1.0, (ph.y - 0.5) * 0.45));
        N = normalize(mix(N, obs_tilt, obs_amt));
    }

    // 8. Physically conserved Godot Forward+ Spatial PBR lighting
    // Ocan.gdshader: ALBEDO = clamp(water, 0.0, 1.0); SPECULAR = mix(0.5, 0.8, obs_amt);
    // ROUGHNESS = mix(mix(0.15, 0.95, lava_amt), 0.07, obs_amt);
    var albedo = clamp(water, vec3<f32>(0.0), vec3<f32>(1.0));
    if (classic && frame.snow.w > 0.001) {
        // Snow and boot prints lie on the waves as they do on the land around the player.
        let at = (wp.xz - frame.snow.xz) / 40.0;
        let high = pow(clamp(1.0 - abs(wp.y - frame.snow.y) / 20.0, 0.0, 1.0), 0.3);
        let lies = snow_cover(at * 0.5 + 0.5) * f32(all(abs(at) < vec2<f32>(1.0))) * high * smoothstep(0.55, 1.0, N.y * 0.5 + 0.5);
        albedo = mix(albedo, srgb_to_linear3(vec3<f32>(0.95, 0.98, 1.0)), lies * frame.snow.w * 0.88);
        let printed = boot_prints(albedo, N, N, wp);
        albedo = printed.color;
        N = printed.normal;
    }
    if (VIEW == 2u) { albedo = vec3<f32>(0.5); }
    let rich = !LEAN && classic && frame.cascade_splits.w > 0.5;
    if (rich) {
        // Small ripples, only in how the water shines; far away they would flicker.
        let q = wp.xz;
        let ripple = vec2<f32>(
            sin(q.x * 5.1 + q.y * 2.3 + t * 2.1) + 0.7 * sin(q.x * 9.7 - q.y * 6.1 - t * 2.9) + 0.5 * sin(q.x * 17.3 + q.y * 11.9 + t * 4.3),
            sin(q.y * 4.7 - q.x * 1.9 - t * 1.8) + 0.7 * sin(q.y * 10.3 + q.x * 7.3 + t * 3.1) + 0.5 * sin(q.y * 15.1 - q.x * 13.7 - t * 3.7)
        );
        let calm = (1.0 - lava_amt) * (1.0 - obs_amt) * smoothstep(60.0, 12.0, length(wp - cam_pos));
        N = normalize(N + vec3<f32>(ripple.x, 0.0, ripple.y) * 0.022 * calm);
    }
    let roughness = mix(mix(0.15, 0.95, lava_amt), 0.07, obs_amt);
    let specular_param = mix(0.5, 0.8, obs_amt);
    let f0 = select(0.08 * specular_param, 0.16 * specular_param * specular_param, classic);

    let V = normalize(cam_pos - wp);
    let L = normalize(frame.sun_dir_intensity.xyz);
    let H = normalize(L + V);
    let ndotv = max(dot(N, V), 1e-4);
    let ndotl = max(dot(N, L), 0.0);
    let ndoth = max(dot(N, H), 0.0);
    let vdoth = max(dot(V, H), 0.0);

    let fresnel = f0 + (1.0 - f0) * pow(1.0 - ndotv, 5.0);
    let sun_rad = frame.sun_color_bias.rgb * max(frame.sun_dir_intensity.w, 0.35);

    var sun_seen = 1.0;
    if (classic) {
        sun_seen = sample_shadow_pcf(wp, vec3<f32>(0.0, 1.0, 0.0), L);
    }
    // Diffuse: sun Lambert + sky ambient irradiance (Godot AMBIENT_SOURCE_SKY)
    var sky_irr = mix(frame.sky_horizon_rayleigh.rgb, frame.sky_zenith_intensity.rgb, 0.45)
        * max(frame.sky_zenith_intensity.w, 0.5) * 0.48;
    if (classic) {
        sky_irr = classic_irradiance(N);
    }
    let diffuse = albedo * select(1.0 - fresnel, 1.0, classic) * (sun_rad * (sun_seen * ndotl / PI) + sky_irr);

    // GGX specular sun glint (tight & energy-conserved — never creates white blobs across waves)
    let alpha_r = max(roughness * roughness, 0.002);
    let a2 = alpha_r * alpha_r;
    let denom = (ndoth * a2 - ndoth) * ndoth + 1.0;
    let d_term = a2 / max(PI * denom * denom, 1e-5);
    let ggxv = ndotl * sqrt(ndotv * ndotv * (1.0 - a2) + a2);
    let ggxl = ndotv * sqrt(ndotl * ndotl * (1.0 - a2) + a2);
    let v_term = 0.5 / max(ggxv + ggxl, 1e-4);
    let f_sun = f0 + (1.0 - f0) * pow(1.0 - vdoth, 5.0);
    let glint = d_term * v_term * f_sun * ndotl;
    var spec_sun = frame.sun_color_bias.rgb * min(frame.sun_dir_intensity.w, 1.15) * min(glint, 0.30);
    if (classic) {
        spec_sun = frame.sun_color_bias.rgb * frame.sun_dir_intensity.w * glint * sun_seen;
    }

    // Subtle grazing sky reflection
    let refl_y = clamp(reflect(-V, N).y, 0.0, 1.0);
    var sky_refl = mix(frame.sky_horizon_rayleigh.rgb, frame.sky_zenith_intensity.rgb, pow(refl_y, 0.6))
        * max(frame.sky_zenith_intensity.w, 0.5) * 0.55;
    if (classic) {
        sky_refl = classic_sky(reflect(-V, N));
    }
    var spec_env = sky_refl * fresnel * (1.0 - roughness * 0.85) * (1.0 - lava_amt);
    if (classic) {
        let r = roughness * vec4<f32>(-1.0, -0.0275, -0.572, 0.022) + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
        let a004 = min(r.x * r.x, exp2(-9.28 * ndotv)) * r.x + r.y;
        let env = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
        spec_env = sky_refl * frame.classic_params.y * (env.x * f0 + env.y * clamp(50.0 * f0, 0.0, 1.0));
    }

    var color = diffuse + spec_sun + spec_env + lava_emit;
    if (!LEAN && frame.spot_params.z > 0.5 && classic && lava_amt < 0.5) {
        var up = reflect(-V, N);
        up.y = max(up.y, 0.02);
        let seen = mirrored(wp, normalize(up));
        let much = 0.16 + 0.6 * pow(1.0 - ndotv, 3.0);
        color = mix(color, seen.rgb, seen.a * much * (1.0 - lava_amt) * (1.0 - foam));
    }

    var water_opacity = mix(0.78, 1.0, smoothstep(0.0, 0.45, depth));
    water_opacity = max(water_opacity, foam * 0.95);
    water_opacity *= smoothstep(0.0, 0.006, depth);
    let lava_opacity = smoothstep(0.0, 0.0015, depth);
    let alpha = clamp(mix(water_opacity, lava_opacity, max(lava_amt, obs_amt)), 0.0, 1.0);

    // 9. Atmospheric distance fog
    let cam_dist = length(wp - cam_pos);
    if (classic) {
        color = classic_fog(color, wp, cam_pos);
    } else if (frame.fog_params.w > 0.5 && frame.fog_color_density.w > 0.0) {
        let fog_factor = clamp(1.0 - exp(-cam_dist * frame.fog_color_density.w * 0.55), 0.0, frame.fog_params.y);
        let sun_amt = pow(max(dot(-V, L), 0.0), max(frame.fog_params.z, 1.0));
        let fog_col = mix(frame.fog_color_density.rgb, frame.fog_sun_falloff.rgb, sun_amt * 0.35);
        color = mix(color, fog_col, fog_factor);
    }

    var out: FsOut;
    out.color = vec4<f32>(color, alpha);
    if (VIEW != 0u && VIEW != 2u && VIEW != 8u) {
        let shape = 0.6 + 0.4 * clamp(dot(N, V), 0.0, 1.0);
        var seen = srgb_to_linear3(vec3<f32>(0.12, 0.2, 0.3) * shape);
        if (VIEW == 1u) { seen = albedo + lava_emit; }
        else if (VIEW == 3u) { seen = vec3<f32>(sun_seen); }
        else if (VIEW == 4u) { seen = albedo * sun_rad * (sun_seen * ndotl / PI) + spec_sun; }
        else if (VIEW == 5u) { seen = vec3<f32>(0.0); }
        else if (VIEW == 6u) { seen = albedo * sky_irr; }
        else if (VIEW == 7u) { seen = spec_env; }
        else if (VIEW == 9u) { seen = lava_emit; }
        else if (VIEW == 10u) { seen = vec3<f32>(1.0); }
        else if (VIEW == 11u) { seen = srgb_to_linear3(N * 0.5 + 0.5); }
        else if (VIEW == 12u) { seen = srgb_to_linear3(normalize(in.world_normal) * 0.5 + 0.5); }
        else if (VIEW == 15u) { seen = srgb_to_linear3(vec3<f32>(roughness)); }
        else if (VIEW == 19u) {
            let deep = max(dot(wp - cam_pos, frame.camera_forward.xyz), 0.0);
            seen = srgb_to_linear3(vec3<f32>(log2(1.0 + deep) / log2(1.0 + frame.screen_params.w)));
        }
        else if (VIEW == 20u) { seen = srgb_to_linear3(abs(fract(wp) * 2.0 - 1.0)); }
        else if (VIEW == 30u || VIEW == 31u) { seen = vec3<f32>(1.0); }
        out.color = vec4<f32>(seen, 1.0);
    }
    if (MOTION) {
        let curr_ndc = in.curr_unjittered_clip.xy / max(abs(in.curr_unjittered_clip.w), 1e-5);
        let prev_ndc = in.prev_unjittered_clip.xy / max(abs(in.prev_unjittered_clip.w), 1e-5);
        let curr_uv = curr_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        let prev_uv = prev_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        out.velocity = curr_uv - prev_uv;
    }
    return out;
}
