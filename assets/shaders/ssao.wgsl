// AfterDay Engine - Screen-Space Ambient Occlusion + Bilateral Blur Shader (WGSL)

struct SsaoUniforms {
    inv_proj: mat4x4<f32>,
    proj: mat4x4<f32>,
    screen_params: vec4<f32>, // x=width, y=height, z=radius, w=power
};

@group(0) @binding(0) var<uniform> params: SsaoUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var ssao_input: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;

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

fn load_depth(pixel: vec2<i32>, dims: vec2<i32>) -> f32 {
    let clamped = clamp(pixel, vec2<i32>(0, 0), dims - vec2<i32>(1, 1));
    return textureLoad(depth_tex, clamped, 0);
}

fn view_pos_from_uv_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let view_pos = params.inv_proj * ndc;
    return view_pos.xyz / max(abs(view_pos.w), 1e-5);
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn view_normal(uv: vec2<f32>, px: vec2<i32>, dims: vec2<i32>, origin: vec3<f32>) -> vec3<f32> {
    let uv_step = 1.0 / vec2<f32>(dims);
    let pos_r = view_pos_from_uv_depth(uv + vec2<f32>(uv_step.x, 0.0), load_depth(px + vec2<i32>(1, 0), dims));
    let pos_l = view_pos_from_uv_depth(uv - vec2<f32>(uv_step.x, 0.0), load_depth(px - vec2<i32>(1, 0), dims));
    let pos_u = view_pos_from_uv_depth(uv + vec2<f32>(0.0, uv_step.y), load_depth(px + vec2<i32>(0, 1), dims));
    let pos_d = view_pos_from_uv_depth(uv - vec2<f32>(0.0, uv_step.y), load_depth(px - vec2<i32>(0, 1), dims));
    let dx = select(origin - pos_l, pos_r - origin, abs(pos_r.z - origin.z) < abs(pos_l.z - origin.z));
    let dy = select(origin - pos_d, pos_u - origin, abs(pos_u.z - origin.z) < abs(pos_d.z - origin.z));
    return normalize(cross(dy, dx));
}

@fragment
fn fs_ssao(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(depth_tex));
    let px = vec2<i32>(in.uv * vec2<f32>(dims));
    let center_depth = load_depth(px, dims);
    if (center_depth >= 0.9999) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }

    let origin = view_pos_from_uv_depth(in.uv, center_depth);
    let normal = view_normal(in.uv, px, dims, origin);
    let view_dir = normalize(-origin);
    let radius = max(params.screen_params.z, 0.1);
    let noise = hash12(vec2<f32>(px));
    let slices = 4;
    let steps = 4;
    var visibility = 0.0;

    for (var slice = 0; slice < slices; slice++) {
        let phi = (f32(slice) + noise) * 3.14159265 / f32(slices);
        let omega = vec3<f32>(cos(phi), sin(phi), 0.0);
        let ortho = omega - view_dir * dot(omega, view_dir);
        let axis = normalize(cross(view_dir, ortho));
        let proj_n = normal - axis * dot(normal, axis);
        let proj_n_len = max(length(proj_n), 1e-4);
        let sign_n = sign(dot(ortho, proj_n));
        let cos_n = clamp(dot(proj_n, view_dir) / proj_n_len, -1.0, 1.0);
        let n_angle = sign_n * acos(cos_n);

        var h1 = -1.0;
        var h2 = -1.0;
        for (var step = 0; step < steps; step++) {
            let t = (f32(step) + noise) / f32(steps);
            let offset = ortho * radius * t;
            let sample_view = origin + offset;
            let clip = params.proj * vec4<f32>(sample_view, 1.0);
            let ndc = clip.xy / max(abs(clip.w), 1e-5);
            let sample_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            let sample_px = vec2<i32>(sample_uv * vec2<f32>(dims));
            let hit = view_pos_from_uv_depth(sample_uv, load_depth(sample_px, dims));
            let delta = hit - origin;
            let dist = length(delta);
            let fall = clamp(1.0 - dist / radius, 0.0, 1.0);
            let horizon = dot(normalize(delta), view_dir) * fall;
            h1 = max(h1, horizon);

            let sample_view_b = origin - offset;
            let clip_b = params.proj * vec4<f32>(sample_view_b, 1.0);
            let ndc_b = clip_b.xy / max(abs(clip_b.w), 1e-5);
            let sample_uv_b = vec2<f32>(ndc_b.x * 0.5 + 0.5, 0.5 - ndc_b.y * 0.5);
            let sample_px_b = vec2<i32>(sample_uv_b * vec2<f32>(dims));
            let hit_b = view_pos_from_uv_depth(sample_uv_b, load_depth(sample_px_b, dims));
            let delta_b = hit_b - origin;
            let dist_b = length(delta_b);
            let fall_b = clamp(1.0 - dist_b / radius, 0.0, 1.0);
            h2 = max(h2, dot(normalize(delta_b), view_dir) * fall_b);
        }

        let h1_angle = n_angle + clamp(acos(clamp(h1, -1.0, 1.0)) - n_angle, -1.5708, 1.5708);
        let h2_angle = n_angle + clamp(-acos(clamp(h2, -1.0, 1.0)) - n_angle, -1.5708, 1.5708);
        let arc = 0.25 * (-cos(2.0 * h1_angle - n_angle) + cos_n + 2.0 * h1_angle * sin(n_angle))
            + 0.25 * (-cos(2.0 * h2_angle - n_angle) + cos_n + 2.0 * h2_angle * sin(n_angle));
        visibility += proj_n_len * arc;
    }

    let ao = pow(clamp(visibility / f32(slices), 0.0, 1.0), 1.2);
    return vec4<f32>(ao, ao, ao, 1.0);
}

@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let texel = 1.0 / params.screen_params.xy;
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let offset = vec2<f32>(f32(x), f32(y)) * texel * 1.5;
            sum += textureSample(ssao_input, linear_sampler, in.uv + offset).r;
        }
    }
    let ao = sum / 9.0;
    return vec4<f32>(ao, ao, ao, 1.0);
}
