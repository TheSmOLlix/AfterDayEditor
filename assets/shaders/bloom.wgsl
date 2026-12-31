// AfterDay Engine - Energy-Conserving HDR Bloom (Karis Downsample + Tent Upsample) (WGSL)

struct BloomUniforms {
    texel_size_threshold: vec4<f32>, // xy=src texel size, z=threshold, w=knee
    params: vec4<f32>,               // x=is_first_mip (1 or 0), y=upsample_radius, z=unused, w=unused
};

@group(0) @binding(0) var<uniform> bloom: BloomUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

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

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn karis_weight(c: vec3<f32>) -> f32 {
    return 1.0 / (1.0 + luma(c));
}

fn prefilter(c: vec3<f32>) -> vec3<f32> {
    let threshold = bloom.texel_size_threshold.z;
    let knee = max(bloom.texel_size_threshold.w, 0.001);
    let br = max(max(c.r, c.g), c.b);
    let soft = clamp(br - threshold + knee, 0.0, 2.0 * knee);
    let soft_curve = (soft * soft) / (4.0 * knee + 1e-5);
    let contribution = max(soft_curve, br - threshold) / max(br, 1e-5);
    return max(c * contribution, vec3<f32>(0.0));
}

@fragment
fn fs_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let t = bloom.texel_size_threshold.xy;
    let uv = in.uv;

    let a = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * t.x, 2.0 * t.y)).rgb;
    let b = textureSample(src_tex, linear_sampler, uv + vec2<f32>(0.0, 2.0 * t.y)).rgb;
    let c = textureSample(src_tex, linear_sampler, uv + vec2<f32>(2.0 * t.x, 2.0 * t.y)).rgb;

    let d = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-t.x, t.y)).rgb;
    let e = textureSample(src_tex, linear_sampler, uv + vec2<f32>(t.x, t.y)).rgb;

    let f = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * t.x, 0.0)).rgb;
    let g = textureSample(src_tex, linear_sampler, uv).rgb;
    let h = textureSample(src_tex, linear_sampler, uv + vec2<f32>(2.0 * t.x, 0.0)).rgb;

    let i = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-t.x, -t.y)).rgb;
    let j = textureSample(src_tex, linear_sampler, uv + vec2<f32>(t.x, -t.y)).rgb;

    let k = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * t.x, -2.0 * t.y)).rgb;
    let l = textureSample(src_tex, linear_sampler, uv + vec2<f32>(0.0, -2.0 * t.y)).rgb;
    let m = textureSample(src_tex, linear_sampler, uv + vec2<f32>(2.0 * t.x, -2.0 * t.y)).rgb;

    var res: vec3<f32>;
    if (bloom.params.x > 0.5) {
        let g0 = prefilter((a + b + f + g) * 0.25);
        let g1 = prefilter((b + c + g + h) * 0.25);
        let g2 = prefilter((f + g + k + l) * 0.25);
        let g3 = prefilter((g + h + l + m) * 0.25);
        let g4 = prefilter((d + e + i + j) * 0.25);

        let w0 = karis_weight(g0) * 0.125;
        let w1 = karis_weight(g1) * 0.125;
        let w2 = karis_weight(g2) * 0.125;
        let w3 = karis_weight(g3) * 0.125;
        let w4 = karis_weight(g4) * 0.5;
        res = (g0 * w0 + g1 * w1 + g2 * w2 + g3 * w3 + g4 * w4) / max(w0 + w1 + w2 + w3 + w4, 1e-5);
    } else {
        res = (d + e + i + j) * 0.125
            + (a + b + f + g) * 0.03125
            + (b + c + g + h) * 0.03125
            + (f + g + k + l) * 0.03125
            + (g + h + l + m) * 0.03125;
    }

    return vec4<f32>(max(res, vec3<f32>(0.0)), 1.0);
}

@fragment
fn fs_upsample(in: VsOut) -> @location(0) vec4<f32> {
    let r = bloom.texel_size_threshold.xy * bloom.params.y;
    let uv = in.uv;

    let a = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-r.x, r.y)).rgb;
    let b = textureSample(src_tex, linear_sampler, uv + vec2<f32>(0.0, r.y)).rgb;
    let c = textureSample(src_tex, linear_sampler, uv + vec2<f32>(r.x, r.y)).rgb;

    let d = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-r.x, 0.0)).rgb;
    let e = textureSample(src_tex, linear_sampler, uv).rgb;
    let f = textureSample(src_tex, linear_sampler, uv + vec2<f32>(r.x, 0.0)).rgb;

    let g = textureSample(src_tex, linear_sampler, uv + vec2<f32>(-r.x, -r.y)).rgb;
    let h = textureSample(src_tex, linear_sampler, uv + vec2<f32>(0.0, -r.y)).rgb;
    let i = textureSample(src_tex, linear_sampler, uv + vec2<f32>(r.x, -r.y)).rgb;

    let tent = (e * 4.0 + (b + d + f + h) * 2.0 + (a + c + g + i)) * (1.0 / 16.0);
    return vec4<f32>(tent, 1.0);
}
