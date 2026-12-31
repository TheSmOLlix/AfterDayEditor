// Snow on the ground and boot prints in it: shared by pbr.wgsl and ocean.wgsl,
// both of which bind `ground_points` and have `srgb_to_linear3`.

const SNOW_AT: u32 = 1056784u;      // 16 terrains of 257 x 257 points come first
const PRINTS_AT: u32 = 1060880u;
const PRINT_GROUPS_AT: u32 = 1062163u; // after 256 prints: a circle around them all, then one around every eight

fn snow_texel(p: vec2<i32>) -> f32 {
    let c = vec2<u32>(clamp(p, vec2<i32>(0), vec2<i32>(127)));
    let i = c.y * 128u + c.x;
    return f32((ground_points[SNOW_AT + i / 4u] >> (8u * (i % 4u))) & 255u) / 255.0;
}

fn snow_cover(uv: vec2<f32>) -> f32 {
    let at = uv * 128.0 - 0.5;
    let c = vec2<i32>(floor(at));
    let f = at - floor(at);
    return mix(mix(snow_texel(c), snow_texel(c + vec2<i32>(1, 0)), f.x),
        mix(snow_texel(c + vec2<i32>(0, 1)), snow_texel(c + vec2<i32>(1, 1)), f.x), f.y);
}

// A boot sole: below 0 inside, above 0 outside.
fn boot_edge(uv: vec2<f32>) -> f32 {
    let toe = length((uv - vec2<f32>(0.5, 0.63)) / vec2<f32>(0.24, 0.23)) - 1.0;
    let heel = length((uv - vec2<f32>(0.5, 0.28)) / vec2<f32>(0.20, 0.17)) - 1.0;
    let h = clamp(0.5 + 0.5 * (heel - toe) / 0.22, 0.0, 1.0);
    return mix(heel, toe, h) - 0.22 * h * (1.0 - h);
}

fn boot_height(uv: vec2<f32>) -> f32 {
    let d = boot_edge(uv);
    if (d < 0.0) {
        return -smoothstep(0.0, 0.30, -d);
    }
    return select(0.0, sin(d / 0.22 * 3.14159265) * 0.38, d < 0.22);
}

struct BootPrints {
    color: vec3<f32>,
    normal: vec3<f32>,
}

fn in_circle(at: vec2<f32>, k: u32) -> bool {
    let to = at - vec2<f32>(bitcast<f32>(ground_points[k]), bitcast<f32>(ground_points[k + 1u]));
    return dot(to, to) <= bitcast<f32>(ground_points[k + 2u]);
}

fn boot_prints(color: vec3<f32>, normal: vec3<f32>, n_geom: vec3<f32>, world: vec3<f32>) -> BootPrints {
    var out = BootPrints(color, normal);
    let count = ground_points[PRINTS_AT];
    if (count == 0u || !in_circle(world.xz, PRINT_GROUPS_AT)) {
        return out;
    }
    let size = vec2<f32>(bitcast<f32>(ground_points[PRINTS_AT + 1u]), bitcast<f32>(ground_points[PRINTS_AT + 2u]));
    for (var i = 0u; i < count; i++) {
        if (i % 8u == 0u && !in_circle(world.xz, PRINT_GROUPS_AT + 3u + i / 8u * 3u)) {
            i += 7u;
            continue;
        }
        let k = PRINTS_AT + 3u + i * 5u;
        let to = world - vec3<f32>(bitcast<f32>(ground_points[k]), bitcast<f32>(ground_points[k + 1u]), bitcast<f32>(ground_points[k + 2u]));
        if (dot(to.xz, to.xz) > dot(size, size) * 0.25 || abs(to.y) > 0.7) {
            continue;
        }
        let yaw = bitcast<f32>(ground_points[k + 3u]);
        let side = vec3<f32>(cos(yaw), 0.0, -sin(yaw));
        let ahead = vec3<f32>(sin(yaw), 0.0, cos(yaw));
        let uv = vec2<f32>(dot(to, side), dot(to, ahead)) / size + 0.5;
        if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
            continue;
        }
        let d = boot_edge(uv);
        var tint = vec4<f32>(0.0);
        if (d < 0.0) {
            let shade = mix(0.76, 0.54, smoothstep(0.0, 0.30, -d));
            tint = vec4<f32>(shade * 0.86, shade * 0.94, min(1.0, shade * 1.12), 0.88 * smoothstep(0.0, 0.06, -d + 0.04));
        } else if (d < 0.22) {
            tint = vec4<f32>(0.97, 0.99, 1.0, sin(d / 0.22 * 3.14159265) * 0.62);
        }
        let a = tint.a * bitcast<f32>(ground_points[k + 4u]) * pow(1.0 - abs(to.y) / 0.7, 0.3) * smoothstep(0.35, 1.0, n_geom.y * 0.5 + 0.5);
        let e = 1.0 / 64.0;
        let slope = vec2<f32>(boot_height(uv + vec2<f32>(e, 0.0)) - boot_height(uv - vec2<f32>(e, 0.0)),
            boot_height(uv + vec2<f32>(0.0, e)) - boot_height(uv - vec2<f32>(0.0, e))) * 2.6;
        let bent = normalize(vec3<f32>(-slope.x, 1.0, slope.y));
        out.color = mix(out.color, srgb_to_linear3(tint.rgb), a);
        out.normal = normalize(mix(out.normal, side * bent.x + vec3<f32>(0.0, bent.y, 0.0) + ahead * bent.z, a));
    }
    return out;
}
