// AfterDay Engine - Temporal Anti-Aliasing (YCoCg neighborhood clamping + depth reprojection)

struct TaaUniforms {
    inv_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    params: vec4<f32>, // x=width, y=height, z=blend, w=history_valid
};

@group(0) @binding(0) var<uniform> taa: TaaUniforms;
@group(0) @binding(1) var current_hdr: texture_2d<f32>;
@group(0) @binding(2) var history_hdr: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var velocity_tex: texture_2d<f32>;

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

fn rgb_to_ycocg(c: vec3<f32>) -> vec3<f32> {
    let y = 0.25 * c.r + 0.5 * c.g + 0.25 * c.b;
    let co = 0.5 * c.r - 0.5 * c.b;
    let cg = -0.25 * c.r + 0.5 * c.g - 0.25 * c.b;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(c: vec3<f32>) -> vec3<f32> {
    let t = c.x - c.z;
    return vec3<f32>(t + c.y, c.x + c.z, t - c.y);
}

// The picture of before, read with a Catmull-Rom curve in five lookups: read plainly it gets a
// little softer in every frame of a moving view.
fn read_history(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let at = uv * size;
    let middle = floor(at - 0.5) + 0.5;
    let f = at - middle;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let near = (middle - 1.0) / size;
    let far = (middle + 2.0) / size;
    let mid = (middle + w2 / w12) / size;
    var sum = textureSampleLevel(history_hdr, linear_sampler, mid, 0.0).rgb * (w12.x * w12.y);
    sum += textureSampleLevel(history_hdr, linear_sampler, vec2<f32>(mid.x, near.y), 0.0).rgb * (w12.x * w0.y);
    sum += textureSampleLevel(history_hdr, linear_sampler, vec2<f32>(near.x, mid.y), 0.0).rgb * (w0.x * w12.y);
    sum += textureSampleLevel(history_hdr, linear_sampler, vec2<f32>(far.x, mid.y), 0.0).rgb * (w3.x * w12.y);
    sum += textureSampleLevel(history_hdr, linear_sampler, vec2<f32>(mid.x, far.y), 0.0).rgb * (w12.x * w3.y);
    let all = w12.x * w12.y + w12.x * w0.y + w0.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max(sum / all, vec3<f32>(0.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(current_hdr));
    let px = clamp(vec2<i32>(in.uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    let current = textureLoad(current_hdr, px, 0);

    var min_ycocg = vec3<f32>(1e9);
    var max_ycocg = vec3<f32>(-1e9);
    var best_depth = 1.0;
    var best_px = px;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let sp = clamp(px + vec2<i32>(dx, dy), vec2<i32>(0), dims - vec2<i32>(1));
            let c = rgb_to_ycocg(textureLoad(current_hdr, sp, 0).rgb);
            min_ycocg = min(min_ycocg, c);
            max_ycocg = max(max_ycocg, c);
            let d = textureLoad(depth_tex, sp, 0);
            if (d < best_depth) {
                best_depth = d;
                best_px = sp;
            }
        }
    }

    let depth = textureLoad(depth_tex, px, 0);
    let ndc = vec4<f32>(in.uv.x * 2.0 - 1.0, (1.0 - in.uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = taa.inv_view_proj * ndc;
    let world_pos = world_h.xyz / select(world_h.w, 1e-5, abs(world_h.w) < 1e-5);
    let prev_clip = taa.prev_view_proj * vec4<f32>(world_pos, 1.0);
    let prev_ndc = prev_clip.xy / select(prev_clip.w, 1e-5, abs(prev_clip.w) < 1e-5);
    let sky_prev_uv = prev_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);

    let sky_on_screen = prev_clip.w > 0.0
        && sky_prev_uv.x >= 0.0 && sky_prev_uv.x <= 1.0
        && sky_prev_uv.y >= 0.0 && sky_prev_uv.y <= 1.0;

    let vel = textureLoad(velocity_tex, best_px, 0).xy;
    let vel_prev_uv = in.uv - vel;
    let vel_on_screen = vel_prev_uv.x >= 0.0 && vel_prev_uv.x <= 1.0
        && vel_prev_uv.y >= 0.0 && vel_prev_uv.y <= 1.0;

    let has_geom = best_depth < 0.99999;
    let prev_uv = select(sky_prev_uv, vel_prev_uv, has_geom);
    let on_screen = select(sky_on_screen, vel_on_screen, has_geom);

    let hist_raw = read_history(clamp(prev_uv, vec2<f32>(0.0), vec2<f32>(1.0)), vec2<f32>(dims));
    let hist_clamped = ycocg_to_rgb(clamp(rgb_to_ycocg(hist_raw), min_ycocg, max_ycocg));
    let use_hist = (taa.params.w > 0.5) && on_screen;
    let blend = select(1.0, taa.params.z, use_hist);
    let resolved = mix(hist_clamped, current.rgb, blend);

    return vec4<f32>(max(resolved, vec3<f32>(0.0)), current.a);
}
