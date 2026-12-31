// Brings a face of the reflection probe into its cube, and makes the smaller, softer copies that
// rough surfaces look at. Alpha says how much of a spot is covered: where there is none, the sky
// of `ibl_cubemap` stays.

@group(0) @binding(0) var from_tex: texture_2d<f32>;
@group(0) @binding(1) var from_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    let p = vec2<f32>(f32((vid << 1u) & 2u), f32(vid & 2u)) * 2.0 - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = p * vec2<f32>(0.5, -0.5) + 0.5;
    return out;
}

// A cube is seen from inside, so its faces are mirrored.
@fragment
fn fs_face(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(from_tex, from_sampler, vec2<f32>(in.uv.x, 1.0 - in.uv.y), 0.0);
    // One glittering spot must not light up a whole room.
    return vec4<f32>(min(c.rgb, vec3<f32>(16.0)), clamp(c.a, 0.0, 1.0));
}

// Between four pixels, this is their middle.
@fragment
fn fs_halve(in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(from_tex, from_sampler, in.uv, 0.0);
}
