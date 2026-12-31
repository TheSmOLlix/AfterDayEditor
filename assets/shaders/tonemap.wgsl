// AfterDay Engine - HDR Post-Process & Tonemapping Shader (ACES Filmic / AgX / Neutral) (WGSL)

override TOOLS: bool = false; // a build for testers, see debug.rs

struct TonemapUniforms {
    color_params: vec4<f32>,  // x=exposure_mul, y=contrast, z=saturation, w=tonemap_mode (0=ACES,1=AgX,2=Neutral)
    effect_params: vec4<f32>, // x=bloom_intensity, y=vignette, z=chromatic_aberration, w=film_grain
    misc: vec4<f32>,          // x=time_sec, y=bloom_enabled, z=sharpening, w=depth of the shades
    style: vec4<f32>,         // x=pixel rows (0=off), y=color levels (0=all), z=dithering, w=lens distortion
    edges: vec4<f32>,         // x=1 smooths the steps along edges in this one picture, for testers: y=filter, z=zoom
};

@group(0) @binding(0) var<uniform> params: TonemapUniforms;
@group(0) @binding(1) var hdr_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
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

// ACES RRT+ODT fitted curve (Stephen Hill / Narkowicz style).
fn tonemap_aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let m1 = mat3x3<f32>(
        vec3<f32>(0.59719, 0.07600, 0.02840),
        vec3<f32>(0.35458, 0.90834, 0.13383),
        vec3<f32>(0.04823, 0.01566, 0.83777)
    );
    let m2 = mat3x3<f32>(
        vec3<f32>(1.60475, -0.10208, -0.00327),
        vec3<f32>(-0.53108, 1.10813, -0.07276),
        vec3<f32>(-0.07367, -0.00605, 1.07602)
    );
    let v = m1 * x;
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return clamp(m2 * (a / b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// AgX approximation preserving highlight hue & desaturation cleanly.
fn agx_default_contrast(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

fn tonemap_agx(color: vec3<f32>) -> vec3<f32> {
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.84247906, 0.04232824, 0.04237565),
        vec3<f32>(0.07843360, 0.87846864, 0.07843360),
        vec3<f32>(0.07922375, 0.07916613, 0.87914297)
    );
    let agx_inv = mat3x3<f32>(
        vec3<f32>(1.19687900, -0.05289685, -0.05297163),
        vec3<f32>(-0.09802088, 1.15190313, -0.09804345),
        vec3<f32>(-0.09902974, -0.09896118, 1.15107367)
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;

    var v = agx_mat * max(color, vec3<f32>(1e-6));
    v = clamp(log2(v), vec3<f32>(min_ev), vec3<f32>(max_ev));
    v = (v - min_ev) / (max_ev - min_ev);
    v = agx_default_contrast(v);
    v = agx_inv * v;
    return clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_neutral(x: vec3<f32>) -> vec3<f32> {
    return x / (x + vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

// Threshold from 0 to 1 of a repeating 4x4 dot pattern.
fn bayer4(cell: vec2<f32>) -> f32 {
    let p = vec2<u32>(cell) & vec2<u32>(3u);
    let q = p.x ^ p.y;
    let v = ((q & 1u) << 3u) | ((p.y & 1u) << 2u) | (q & 2u) | ((p.y & 2u) >> 1u);
    return (f32(v) + 0.5) / 16.0;
}

// Where the picture is read for a screen point. The corners stay in place, so nothing is cut off.
fn through_lens(uv: vec2<f32>) -> vec2<f32> {
    let c = uv - vec2<f32>(0.5, 0.5);
    let k = params.style.w;
    return c * (1.0 + k * dot(c, c)) / (1.0 + k * 0.5) + vec2<f32>(0.5, 0.5);
}

fn read_scene(uv: vec2<f32>) -> vec3<f32> {
    let offset = (uv - vec2<f32>(0.5, 0.5)) * params.effect_params.z;
    return vec3<f32>(
        textureSampleLevel(hdr_tex, linear_sampler, uv + offset, 0.0).r,
        textureSampleLevel(hdr_tex, linear_sampler, uv, 0.0).g,
        textureSampleLevel(hdr_tex, linear_sampler, uv - offset, 0.0).b
    );
}

// How bright a point will look: what decides whether two of them form an edge.
fn shade(c: vec3<f32>) -> f32 {
    let l = dot(c, vec3<f32>(0.299, 0.587, 0.114)) * params.color_params.x;
    return sqrt(l / (l + 1.0));
}

// Averages along an edge where there is one (after FXAA, the kind for weak hardware). In w how
// much of an edge it was.
fn smooth_edge(uv: vec2<f32>, texel: vec2<f32>, middle: vec3<f32>) -> vec4<f32> {
    let h = 0.5 * texel;
    let nw = shade(textureSampleLevel(hdr_tex, linear_sampler, uv + vec2<f32>(-h.x, -h.y), 0.0).rgb);
    let ne = shade(textureSampleLevel(hdr_tex, linear_sampler, uv + vec2<f32>(h.x, -h.y), 0.0).rgb);
    let sw = shade(textureSampleLevel(hdr_tex, linear_sampler, uv + vec2<f32>(-h.x, h.y), 0.0).rgb);
    let se = shade(textureSampleLevel(hdr_tex, linear_sampler, uv + h, 0.0).rgb);
    let m = shade(middle);
    let low = min(m, min(min(nw, ne), min(sw, se)));
    let high = max(m, max(max(nw, ne), max(sw, se)));
    if (high - low < max(0.015, high * 0.05)) {
        return vec4<f32>(middle, 0.0);
    }
    var way = vec2<f32>((sw + se) - (nw + ne), (nw + sw) - (ne + se));
    let least = max((nw + ne + sw + se) * 0.03, 0.004);
    way = clamp(way / (min(abs(way.x), abs(way.y)) + least), vec2<f32>(-6.0), vec2<f32>(6.0)) * texel;
    // Bright lamps would win every average: they are weighed by how they will look.
    let a = weighed(uv + way * (1.0 / 3.0 - 0.5)) + weighed(uv + way * (2.0 / 3.0 - 0.5));
    let b = a + weighed(uv - way * 0.5) + weighed(uv + way * 0.5);
    let near = a.rgb / a.w;
    let far = b.rgb / b.w;
    let light = shade(far);
    return vec4<f32>(select(far, near, light < low || light > high), 1.0);
}
fn weighed(uv: vec2<f32>) -> vec4<f32> {
    let c = textureSampleLevel(hdr_tex, linear_sampler, uv, 0.0).rgb;
    let w = 1.0 / (1.0 + max(c.r, max(c.g, c.b)) * params.color_params.x);
    return vec4<f32>(c * w, w);
}

// Godot's "Filmic".
fn hable(x: vec3<f32>) -> vec3<f32> {
    return ((x * (0.22 * x + 0.03) + 0.002) / (x * (0.22 * x + 0.3) + 0.06)) - 0.0333333;
}
fn tonemap_hable(x: vec3<f32>) -> vec3<f32> {
    return clamp(hable(max(x, vec3<f32>(0.0)) * 2.0) / hable(vec3<f32>(2.0)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// --- For testers ---
// Black for nothing, then blue, green, yellow and red for 1.
fn heat(x: f32) -> vec3<f32> {
    let t = clamp(x, 0.0, 1.0) * 4.0;
    if (x <= 0.001) { return vec3<f32>(0.0); }
    if (t < 1.0) { return mix(vec3<f32>(0.05, 0.1, 0.5), vec3<f32>(0.0, 0.5, 1.0), t); }
    if (t < 2.0) { return mix(vec3<f32>(0.0, 0.5, 1.0), vec3<f32>(0.1, 0.85, 0.3), t - 1.0); }
    if (t < 3.0) { return mix(vec3<f32>(0.1, 0.85, 0.3), vec3<f32>(1.0, 0.85, 0.1), t - 2.0); }
    return mix(vec3<f32>(1.0, 0.85, 0.1), vec3<f32>(1.0, 0.1, 0.05), t - 3.0);
}
fn filtered(filter_id: u32, c: vec3<f32>, uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let light = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    if (filter_id == 3u) { return heat(light); }
    if (filter_id == 4u) {
        if (max(c.r, max(c.g, c.b)) > 0.985) { return vec3<f32>(1.0, 0.0, 0.0); }
        if (max(c.r, max(c.g, c.b)) < 0.03) { return vec3<f32>(0.0, 0.2, 1.0); }
        return vec3<f32>(light);
    }
    if (filter_id == 5u) { return vec3<f32>(light); }
    // How people see who lack one kind of cone (Machado, Oliveira and Fernandes 2009).
    if (filter_id == 6u) { return clamp(vec3<f32>(dot(c, vec3<f32>(0.152286, 1.052583, -0.204868)), dot(c, vec3<f32>(0.114503, 0.786281, 0.099216)), dot(c, vec3<f32>(-0.003882, -0.048116, 1.051998))), vec3<f32>(0.0), vec3<f32>(1.0)); }
    if (filter_id == 7u) { return clamp(vec3<f32>(dot(c, vec3<f32>(0.367322, 0.860646, -0.227968)), dot(c, vec3<f32>(0.280085, 0.672501, 0.047413)), dot(c, vec3<f32>(-0.011820, 0.042940, 0.968881))), vec3<f32>(0.0), vec3<f32>(1.0)); }
    if (filter_id == 8u) { return clamp(vec3<f32>(dot(c, vec3<f32>(1.255528, -0.076749, -0.178779)), dot(c, vec3<f32>(-0.078411, 0.930809, 0.147602)), dot(c, vec3<f32>(0.004733, 0.691367, 0.303900))), vec3<f32>(0.0), vec3<f32>(1.0)); }
    if (filter_id == 9u) {
        let d = 1.0 / size;
        let across = shade(read_scene(uv + vec2<f32>(d.x, 0.0))) - shade(read_scene(uv - vec2<f32>(d.x, 0.0)));
        let along = shade(read_scene(uv + vec2<f32>(0.0, d.y))) - shade(read_scene(uv - vec2<f32>(0.0, d.y)));
        return vec3<f32>(clamp(length(vec2<f32>(across, along)) * 4.0, 0.0, 1.0));
    }
    if (filter_id == 11u) { return 1.0 - c; }
    return c;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // One big pixel covers a whole number of screen pixels, so that all are the same size.
    let size = vec2<f32>(textureDimensions(hdr_tex));
    let pixelated = params.style.x > 0.5;
    let block = select(1.0, max(1.0, round(size.y / max(params.style.x, 1.0))), pixelated);
    let cell = floor(in.pos.xy / block);
    let screen_uv = select(in.uv, (cell + 0.5) * block / size, pixelated);
    var uv = through_lens(screen_uv);
    var filter_id = 0u;
    if (TOOLS) {
        filter_id = u32(params.edges.y + 0.5);
        if (params.edges.z > 1.0) {
            // Whole pixels, so that nothing is smoothed by looking closer.
            uv = (floor(((uv - 0.5) / params.edges.z + 0.5) * size) + 0.5) / size;
        }
        if (filter_id == 1u) {
            return vec4<f32>(linear_to_srgb(clamp(textureSampleLevel(hdr_tex, linear_sampler, uv, 0.0).rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
        }
        if (filter_id == 2u) {
            return vec4<f32>(heat(textureSampleLevel(hdr_tex, linear_sampler, uv, 0.0).r / 10.0), 1.0);
        }
        if (filter_id == 10u) {
            return vec4<f32>(linear_to_srgb(tonemap_neutral(textureSampleLevel(bloom_tex, linear_sampler, uv, 0.0).rgb * params.effect_params.x * 4.0)), 1.0);
        }
    }

    var hdr: vec3<f32>;
    if (block > 1.0) {
        // The mean of four points in the block flickers less in motion than its centre alone.
        let d = 0.25 * block / size;
        hdr = 0.25 * (read_scene(uv + vec2<f32>(-d.x, -d.y)) + read_scene(uv + vec2<f32>(d.x, -d.y))
            + read_scene(uv + vec2<f32>(-d.x, d.y)) + read_scene(uv + d));
    } else {
        hdr = read_scene(uv);
        var edge = 0.0;
        if (params.edges.x > 0.5) {
            let smoothed = smooth_edge(uv, 1.0 / size, hdr);
            hdr = smoothed.rgb;
            edge = smoothed.w;
        }
        if (params.misc.z > 0.0 && edge < 0.5) {
            // Never beyond the neighbours, so that no edge gets a bright rim.
            let d = 1.0 / size;
            let a = read_scene(uv + vec2<f32>(d.x, 0.0));
            let b = read_scene(uv - vec2<f32>(d.x, 0.0));
            let c = read_scene(uv + vec2<f32>(0.0, d.y));
            let e = read_scene(uv - vec2<f32>(0.0, d.y));
            let low = min(hdr, min(min(a, b), min(c, e)));
            let high = max(hdr, max(max(a, b), max(c, e)));
            hdr = clamp(hdr + (hdr - 0.25 * (a + b + c + e)) * params.misc.z, low, high);
        }
    }

    let bloom = textureSampleLevel(bloom_tex, linear_sampler, uv, 0.0).rgb;
    hdr += bloom * params.effect_params.x * step(0.5, params.misc.y);

    hdr *= params.color_params.x;

    let mode = u32(params.color_params.w + 0.5);
    var ldr: vec3<f32>;
    if (mode == 0u) {
        ldr = tonemap_aces_filmic(hdr);
    } else if (mode == 1u) {
        ldr = tonemap_agx(hdr);
    } else if (mode == 3u) {
        ldr = tonemap_hable(hdr);
    } else {
        ldr = tonemap_neutral(hdr);
    }

    // Contrast & saturation adjustment in linear-ish graded space.
    let luma = dot(ldr, vec3<f32>(0.2126, 0.7152, 0.0722));
    ldr = mix(vec3<f32>(luma), ldr, params.color_params.z);
    ldr = clamp((ldr - 0.5) * params.color_params.y + 0.5, vec3<f32>(0.0), vec3<f32>(1.0));

    // Vignette
    let dist_center = length(screen_uv - vec2<f32>(0.5, 0.5));
    let vig = 1.0 - smoothstep(0.32, 0.92, dist_center) * params.effect_params.y;
    ldr *= vig;

    // Film grain, one grain per pixel. Big pixels change 24 times a second like in a film.
    let grain_time = select(params.misc.x, floor(params.misc.x * 24.0) / 24.0, pixelated);
    let grain = (hash12(cell + vec2<f32>(grain_time * 61.3, grain_time * 37.7)) - 0.5) * params.effect_params.w;
    if (!pixelated) {
        ldr = clamp(ldr + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // AgX curve already includes perceptual sRGB transfer; ACES & Neutral encode to sRGB for Rgba8Unorm.
    var final_rgb = select(linear_to_srgb(ldr), ldr, mode == 1u);
    // Dark gets a little darker and bright brighter. Unlike the contrast above it leaves black and
    // white where they are, so that nothing drowns at night.
    final_rgb += params.misc.w * final_rgb * (1.0 - final_rgb) * (2.0 * final_rgb - 1.0) * smoothstep(vec3<f32>(0.0), vec3<f32>(0.35), final_rgb);
    if (pixelated) {
        // Big grains would turn darkness into snow, so they are added to the finished shades
        // and fade out towards black.
        let light = max(final_rgb.r, max(final_rgb.g, final_rgb.b));
        final_rgb = clamp(final_rgb + grain * smoothstep(0.0, 0.25, light), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (params.style.y > 1.5) {
        let steps = params.style.y - 1.0;
        let threshold = mix(0.5, bayer4(cell), params.style.z);
        final_rgb = min(floor(final_rgb * steps + threshold) / steps, vec3<f32>(1.0));
    }
    if (TOOLS && filter_id > 2u) {
        final_rgb = filtered(filter_id, final_rgb, uv, size);
    }
    return vec4<f32>(final_rgb, 1.0);
}
