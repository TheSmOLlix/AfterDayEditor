// AfterDay Engine - Procedural Rayleigh + Mie Sky Atmosphere Shader (WGSL)

struct FrameUniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    unjittered_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    sun_view_proj: array<mat4x4<f32>, 3>,
    cascade_splits: vec4<f32>,
    camera_forward: vec4<f32>,
    camera_pos_time: vec4<f32>,      // xyz=camera_pos, w=time_sec
    sun_dir_intensity: vec4<f32>,    // xyz=to_sun_dir, w=sun_intensity
    sun_color_bias: vec4<f32>,       // rgb=sun_color, w=shadow_bias
    sky_zenith_intensity: vec4<f32>, // rgb=zenith_tint, w=sky_intensity
    sky_horizon_rayleigh: vec4<f32>, // rgb=horizon_tint, w=rayleigh_scale
    sky_ground_mie: vec4<f32>,       // rgb=ground_albedo, w=mie_scale
    fog_color_density: vec4<f32>,    // rgb=fog_inscatter, w=fog_density
    fog_sun_falloff: vec4<f32>,      // rgb=fog_sun_color, w=height_falloff
    fog_params: vec4<f32>,           // x=base_height, y=max_opacity, z=dir_exp, w=enabled
    misc_params: vec4<f32>,          // x=mie_g, y=point_light_count, z=ssao_enabled, w=ssao_intensity
    screen_params: vec4<f32>,        // x=width, y=height, z=near, w=far
    spot_params: vec4<f32>,
    classic_params: vec4<f32>, // x=1 if Godot's formulas rule, y=ambient, z=aerial perspective, w=haze density
    haze: vec4<f32>,           // rgb, w=anisotropy
    mist_center: vec4<f32>,    // xyz, w=density
    mist_half: vec4<f32>,      // xyz, w=falloff
    mist_color: vec4<f32>,     // rgb, w=edge
    mist_glow: vec4<f32>,      // rgb, w=how much of the sky lights the haze
    snow: vec4<f32>,           // xyz=center, w=how much
};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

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
    let light = frame.sun_color_bias.rgb * frame.sun_dir_intensity.w * phase * frame.fog_params.z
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
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.99999, 1.0);
    out.ndc = p;
    return out;
}

fn eval_atmosphere(dir: vec3<f32>) -> vec3<f32> {
    let sun_dir = normalize(frame.sun_dir_intensity.xyz);
    let sun_y = sun_dir.y;
    let view_y = max(dir.y, 0.0);

    // Horizon-to-zenith gradient modulated by Rayleigh factor and sun elevation.
    let horizon_factor = pow(1.0 - clamp(view_y, 0.0, 1.0), 3.2);
    let day_factor = smoothstep(-0.12, 0.35, sun_y);
    let twilight_factor = exp(-abs(sun_y) * 9.0);

    let zenith = frame.sky_zenith_intensity.rgb * (0.04 + 0.96 * day_factor);
    let horizon_base = frame.sky_horizon_rayleigh.rgb * (0.08 + 0.92 * day_factor);
    let twilight_glow = vec3<f32>(0.98, 0.42, 0.18) * twilight_factor * 0.75;
    let rayleigh = mix(zenith, horizon_base + twilight_glow, horizon_factor) * frame.sky_horizon_rayleigh.w;

    // Henyey-Greenstein Mie forward scattering around the sun.
    let cos_theta = dot(dir, sun_dir);
    let g = clamp(frame.misc_params.x, 0.1, 0.94);
    let g2 = g * g;
    let phase_mie = (1.0 - g2) / (4.0 * 3.14159265 * pow(max(1.0 + g2 - 2.0 * g * cos_theta, 0.001), 1.5));
    let sun_tint = mix(vec3<f32>(1.0, 0.45, 0.16), frame.sun_color_bias.rgb, smoothstep(-0.02, 0.35, sun_y));
    let mie = sun_tint * phase_mie * frame.sky_ground_mie.w * (0.28 + 0.72 * day_factor);

    // Crisp HDR solar disc with limb softening.
    let sun_disc = smoothstep(0.99935, 0.99982, cos_theta);
    let sun_corona = pow(max(cos_theta, 0.0), 64.0) * 0.65;
    let solar = sun_tint * (sun_disc * 24.0 + sun_corona) * smoothstep(-0.08, 0.04, dir.y) * smoothstep(-0.10, 0.05, sun_y);

    var sky = (rayleigh + mie) * frame.sky_zenith_intensity.w + solar;

    // Ground hemisphere below horizon.
    if (dir.y < 0.0) {
        let ground_t = smoothstep(0.0, -0.35, dir.y);
        let ground_lit = frame.sky_ground_mie.rgb * (0.15 + 0.85 * day_factor);
        sky = mix(sky, ground_lit, ground_t);
    }

    return sky;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let world_far = frame.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let world_pos = world_far.xyz / max(abs(world_far.w), 1e-5);
    let dir = normalize(world_pos - frame.camera_pos_time.xyz);
    if (frame.classic_params.x > 0.5) {
        let sky = classic_sky(dir);
        let fog = mix(frame.fog_color_density.rgb, sky, frame.classic_params.z);
        return vec4<f32>(mix(sky, fog, 0.25 * frame.fog_params.w), 1.0);
    }
    let color = eval_atmosphere(dir);
    return vec4<f32>(color, 1.0);
}
