// AfterDay Engine - Unshaded Alpha-Blended 3D Ribbon Line Shader (WGSL)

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
};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) card: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) curr_clip: vec4<f32>,
    @location(2) prev_clip: vec4<f32>,
    @location(3) card: vec4<f32>,
};

struct FsOut {
    @location(0) color: vec4<f32>,
    @location(1) velocity: vec2<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let wp = vec4<f32>(in.pos, 1.0);
    out.clip_pos = frame.unjittered_view_proj * wp;
    out.color = in.color;
    out.card = in.card;
    out.curr_clip = frame.unjittered_view_proj * wp;
    out.prev_clip = frame.prev_view_proj * wp;
    return out;
}

override VIEW: u32 = 0u; // what a tester wants to see instead, see debug.rs

@fragment
fn fs_main(in: VsOut) -> FsOut {
    let curr_ndc = in.curr_clip.xy / max(abs(in.curr_clip.w), 1e-5);
    let prev_ndc = in.prev_clip.xy / max(abs(in.prev_clip.w), 1e-5);
    let curr_uv = curr_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    let prev_uv = prev_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    var out: FsOut;
    var a = in.color.a;
    let from_middle = length(in.card.xy);
    if (in.card.z > 2.5) {
        // A puff: thick in the middle, then nothing.
        a *= select(mix(0.65, 0.0, clamp((from_middle - 0.55) / 0.45, 0.0, 1.0)), mix(0.9, 0.65, from_middle / 0.55), from_middle < 0.55);
    } else if (in.card.z > 1.5) {
        a *= 1.0 - smoothstep(0.15, 1.0, from_middle);
    }
    out.color = vec4<f32>(in.color.rgb * a, a * (1.0 - in.card.w));
    if (VIEW == 30u || VIEW == 31u) { out.color = vec4<f32>(1.0); }
    out.velocity = curr_uv - prev_uv;
    return out;
}
