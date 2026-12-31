// AfterDay Engine - GPU Prefiltered HDR Cubemap IBL Baker (GGX Importance Sampling)

const PI: f32 = 3.14159265359;
const SAMPLE_COUNT: u32 = 24u;

struct IblBakeUniforms {
    sun_dir_intensity: vec4<f32>,
    sun_color: vec4<f32>,
    sky_zenith_intensity: vec4<f32>,
    sky_horizon_rayleigh: vec4<f32>,
    sky_ground_mie: vec4<f32>,
    face_roughness: vec4<f32>, // x=face (0..5), y=roughness (0..1), z=mie_g, w=0
};

@group(0) @binding(0) var<uniform> bake: IblBakeUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = p * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    return out;
}

fn cube_dir(face: u32, uv: vec2<f32>) -> vec3<f32> {
    let u = uv.x * 2.0 - 1.0;
    let v = 1.0 - uv.y * 2.0;
    switch (face) {
        case 0u: { return normalize(vec3<f32>(1.0, v, -u)); }
        case 1u: { return normalize(vec3<f32>(-1.0, v, u)); }
        case 2u: { return normalize(vec3<f32>(u, 1.0, -v)); }
        case 3u: { return normalize(vec3<f32>(u, -1.0, v)); }
        case 4u: { return normalize(vec3<f32>(u, v, 1.0)); }
        default: { return normalize(vec3<f32>(-u, v, -1.0)); }
    }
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

fn eval_sky_and_ground(dir: vec3<f32>) -> vec3<f32> {
    if (bake.face_roughness.w > 0.5) {
        return classic_gradient(dir, bake.sky_zenith_intensity.rgb, bake.sky_horizon_rayleigh.rgb, bake.sky_ground_mie.rgb,
            normalize(bake.sun_dir_intensity.xyz), bake.sun_color.rgb * bake.sun_dir_intensity.w / PI);
    }
    let sun_dir = normalize(bake.sun_dir_intensity.xyz);
    let sun_y = sun_dir.y;
    let view_y = max(dir.y, 0.0);

    let horizon_factor = pow(1.0 - clamp(view_y, 0.0, 1.0), 3.2);
    let day_factor = smoothstep(-0.12, 0.35, sun_y);
    let twilight_factor = exp(-abs(sun_y) * 9.0);

    let zenith = bake.sky_zenith_intensity.rgb * (0.04 + 0.96 * day_factor);
    let horizon_base = bake.sky_horizon_rayleigh.rgb * (0.08 + 0.92 * day_factor);
    let twilight_glow = vec3<f32>(0.98, 0.42, 0.18) * twilight_factor * 0.75;
    let rayleigh = mix(zenith, horizon_base + twilight_glow, horizon_factor) * bake.sky_horizon_rayleigh.w;

    let cos_theta = dot(dir, sun_dir);
    let g = clamp(bake.face_roughness.z, 0.1, 0.94);
    let g2 = g * g;
    let phase_mie = (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * cos_theta, 0.001), 1.5));
    let sun_tint = mix(vec3<f32>(1.0, 0.45, 0.16), bake.sun_color.rgb, smoothstep(-0.02, 0.35, sun_y));
    let mie = sun_tint * phase_mie * bake.sky_ground_mie.w * (0.28 + 0.72 * day_factor);

    let sun_disc = smoothstep(0.99935, 0.99982, cos_theta);
    let sun_corona = pow(max(cos_theta, 0.0), 64.0) * 0.65;
    let solar = sun_tint * (sun_disc * 24.0 + sun_corona) * smoothstep(-0.08, 0.04, dir.y) * smoothstep(-0.10, 0.05, sun_y);

    var sky = (rayleigh + mie) * bake.sky_zenith_intensity.w + solar;
    if (dir.y < 0.0) {
        let ground_t = smoothstep(0.0, -0.35, dir.y);
        let ground_lit = bake.sky_ground_mie.rgb * bake.sky_zenith_intensity.w * (0.15 + 0.85 * max(sun_y, 0.0));
        sky = mix(sky, ground_lit, ground_t);
    }

    return min(sky, vec3<f32>(16.0));
}

fn radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = (bits_in << 16u) | (bits_in >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(n), radical_inverse_vdc(i));
}

fn importance_sample_ggx(xi: vec2<f32>, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = sqrt((1.0 - xi.y) / max(1.0 + (a * a - 1.0) * xi.y, 1e-5));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));

    let h = vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.999);
    let tangent = normalize(cross(up, n));
    let bitangent = cross(n, tangent);
    return normalize(tangent * h.x + bitangent * h.y + n * h.z);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let face = u32(bake.face_roughness.x + 0.5);
    let roughness = clamp(bake.face_roughness.y, 0.0, 1.0);
    let n = cube_dir(face, in.uv);

    if (roughness < 0.02) {
        return vec4<f32>(eval_sky_and_ground(n), 1.0);
    }

    let v = n;
    var prefiltered = vec3<f32>(0.0);
    var total_weight = 0.0;
    for (var i = 0u; i < SAMPLE_COUNT; i++) {
        let xi = hammersley(i, SAMPLE_COUNT);
        let h = importance_sample_ggx(xi, n, roughness);
        let l = normalize(2.0 * dot(v, h) * h - v);
        let ndotl = max(dot(n, l), 0.0);
        if (ndotl > 0.0) {
            prefiltered += eval_sky_and_ground(l) * ndotl;
            total_weight += ndotl;
        }
    }

    let result = prefiltered / max(total_weight, 1e-4);
    return vec4<f32>(result, 1.0);
}
