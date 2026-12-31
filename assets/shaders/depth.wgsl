// AfterDay Engine - Directional Shadow & Depth Pre-Pass Shader (WGSL)

struct PassUniforms {
    view_proj: mat4x4<f32>,
    params: vec4<f32>, // x = time_sec
};

struct InstanceData {
    model: mat4x4<f32>,
    prev_model: mat4x4<f32>,
    normal_matrix: mat4x4<f32>,
    base_color: vec4<f32>,
    material_params: vec4<f32>,   // x=metallic, y=roughness, z=reflectance, w=ao
    coat_sss_params: vec4<f32>,   // x=clearcoat, y=clearcoat_roughness, z=subsurface, w=detail_scale
    subsurface_color: vec4<f32>,  // rgb=sss color, a=detail_strength
    emissive_color: vec4<f32>,    // rgb=emissive, a=emissive_strength
    texture_params: vec4<f32>,    // Keep storage-array stride aligned with the PBR shader.
    surface_params: vec4<f32>,    // x=uv_scale, y=normal_strength, z=sheen, w=pattern_id
    filter_params: vec4<f32>,     // Keep storage-array stride aligned with the PBR shader.
    texture_params2: vec4<f32>,   // Keep storage-array stride aligned with the PBR shader.
    veil: vec4<f32>,              // xy=direction (xz world), z=reach, w=1 when there is one
};

@group(0) @binding(0) var<uniform> pass_data: PassUniforms;
@group(1) @binding(0) var<storage, read> instances: array<InstanceData>;
@group(1) @binding(4) var<storage, read> skin_matrices: array<mat4x4<f32>>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) instance_id: u32,
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

fn snow_hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn snow_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(snow_hash21(i), snow_hash21(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(snow_hash21(i + vec2<f32>(0.0, 1.0)), snow_hash21(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y
    );
}

fn snow_fbm3(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 3; i = i + 1) {
        v += amp * snow_vnoise(p);
        p *= 2.05;
        amp *= 0.5;
    }
    return v;
}

fn displace_pattern_local(
    pos_in: vec3<f32>,
    local_normal: vec3<f32>,
    uv: vec2<f32>,
    inst: InstanceData,
    time_sec: f32,
) -> vec3<f32> {
    let pid = i32(round(inst.surface_params.w));
    var p = pos_in;
    if (pid == 6) {
        // LavaCozy (lava_cozy.gdshader)
        p += local_normal * (sin(time_sec * 1.4 + p.x * 0.6 + p.z * 0.45) * 0.035);
    } else if (pid == 7) {
        // LavaFlow (lava_flow.gdshader)
        let edge_f = max(0.0, 1.0 - abs(uv.x - 0.5) * 2.0);
        p += local_normal * (sin(uv.y * 3.0 + time_sec * 0.8) * 0.025 * edge_f);
    } else if (pid == 8) {
        // IslandClouds (island_clouds.gdshader, scaled for r=0.5 unit sphere)
        let world_base = (inst.model * vec4<f32>(p, 1.0)).xyz;
        let center_xz = vec2<f32>(inst.coat_sss_params.x, inst.coat_sss_params.z);
        let radius = max(inst.coat_sss_params.w, 1.0);
        let radial_t = clamp(length(world_base.xz - center_xz) / radius, 0.0, 1.5);
        let reveal = clamp(inst.subsurface_color.a, 0.0, 1.0);
        let t = time_sec * 0.40;
        let wave_a = sin(world_base.x * 0.08 + t * 1.3 + world_base.z * 0.06);
        let wave_b = cos(world_base.z * 0.09 - t * 1.1 + world_base.x * 0.05);
        let eq = sqrt(max(1.0 - (p.y * 1.92) * (p.y * 1.92), 0.10));
        let puff = (wave_a * 0.6 + wave_b * 0.4) * 0.11 * eq;
        p += vec3<f32>(local_normal.x * eq, local_normal.y * 0.45, local_normal.z * eq) * puff;
        p.x += sin(time_sec * 0.30 + world_base.z * 0.04) * 0.045;
        p.z += cos(time_sec * 0.30 * 0.85 + world_base.x * 0.04) * 0.035;
        if (reveal > 0.001) {
            let local_reveal = clamp(reveal * 1.45 - radial_t * 0.45, 0.0, 1.0);
            if (local_reveal > 0.92) {
                p = vec3<f32>(0.0);
            } else {
                let shrink = max(0.0, 1.0 - pow(local_reveal, 1.25));
                p *= shrink;
                p.y += local_reveal * 2.5;
            }
        }
    } else if (pid == 9) {
        // SnowAccumulation (snow_accumulation.gdshader)
        let snow_amt = clamp(inst.subsurface_color.a, 0.0, 1.0);
        if (snow_amt > 0.001) {
            let wp = (inst.model * vec4<f32>(p, 1.0)).xyz;
            let wn = normalize((inst.model * vec4<f32>(local_normal, 0.0)).xyz);
            let up_mask = smoothstep(0.62, 0.78, wn.y);
            let n = snow_fbm3(wp.xz * 1.6);
            let cover = clamp((snow_amt * 1.35 - (1.0 - n) * 0.55) * up_mask, 0.0, 1.0);
            p += local_normal * (cover * 0.05);
        }
    }
    return p;
}

@vertex
fn vs_main(input: VertexInput) -> @builtin(position) vec4<f32> {
    let inst = instances[input.instance_id];
    var local_pos = vec4<f32>(input.position, 1.0);
    var local_normal = input.normal;
    if (inst.texture_params.w >= 0.0) {
        let base = u32(inst.texture_params.w);
        let skin_mat =
            skin_matrices[base + input.joints.x] * input.weights.x +
            skin_matrices[base + input.joints.y] * input.weights.y +
            skin_matrices[base + input.joints.z] * input.weights.z +
            skin_matrices[base + input.joints.w] * input.weights.w;
        local_pos = skin_mat * local_pos;
        let skin3 = mat3x3<f32>(skin_mat[0].xyz, skin_mat[1].xyz, skin_mat[2].xyz);
        local_normal = skin3 * local_normal;
    } else if (inst.surface_params.w >= 5.5) {
        local_pos = vec4<f32>(
            displace_pattern_local(local_pos.xyz, local_normal, input.uv, inst, pass_data.params.x),
            1.0
        );
    }
    let world_pos = inst.model * local_pos;
    return pass_data.view_proj * world_pos;
}
