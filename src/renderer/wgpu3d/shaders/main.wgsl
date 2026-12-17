struct FrameUniforms {
    vp: mat4x4<f32>,
    cam_pos: vec4<f32>,
    // x = time, y = cel_blend, z = is_floor, w = has_texture
    params: vec4<f32>,
    // rgb = grid_color, w = unused
    extra: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: FrameUniforms;

@group(1) @binding(0)
var base_tex: texture_2d<f32>;
@group(1) @binding(1)
var base_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) mat: vec2<f32>,
};

struct InstanceIn {
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) tint: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_norm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) base_color: vec4<f32>,
    @location(4) mat: vec2<f32>,
    @location(5) view_dist: f32,
};

struct FragOut {
    @location(0) color: vec4<f32>,
    // r = normalized view distance (for depth-discontinuity ink outline), g = object mask (1.0 = mesh, 0.0 = floor/bg)
    @location(1) depth_mask: vec4<f32>,
};

@vertex
fn vs_main(in: VertexIn, inst: InstanceIn) -> VertexOut {
    let model = mat4x4<f32>(inst.m0, inst.m1, inst.m2, inst.m3);
    var out: VertexOut;
    let wp = model * vec4<f32>(in.pos, 1.0);
    out.world_pos = wp.xyz;
    out.world_norm = normalize((model * vec4<f32>(in.normal, 0.0)).xyz);
    out.clip_pos = u.vp * wp;
    out.uv = in.uv;
    out.base_color = in.color * inst.tint;
    out.mat = in.mat;
    out.view_dist = length(u.cam_pos.xyz - wp.xyz);
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> FragOut {
    var out: FragOut;
    let N = normalize(in.world_norm);
    let V = normalize(u.cam_pos.xyz - in.world_pos);
    let cel = u.params.y;
    let is_floor = u.params.z;
    let has_tex = u.params.w;

    // Wireframe edge rendering
    if (u.extra.w > 0.5) {
        out.color = vec4<f32>(in.base_color.rgb, in.base_color.a);
        out.depth_mask = vec4<f32>(clamp(in.view_dist / 40.0, 0.0, 1.0), 1.0, 0.0, 1.0);
        return out;
    }

    // Stylized studio turntable floor
    if (is_floor > 0.5) {
        let p = in.world_pos.xz;
        let r = length(p);
        let grid_x = abs(fract(p.x * 0.8 + 0.5) - 0.5);
        let grid_z = abs(fract(p.y * 0.8 + 0.5) - 0.5);
        let line = 1.0 - smoothstep(0.015, 0.035, min(grid_x, grid_z));
        let ring = 1.0 - smoothstep(0.02, 0.06, abs(r - 1.55));
        let fade = 1.0 - smoothstep(1.8, 7.5, r);
        let base_bg = vec3<f32>(0.025, 0.042, 0.080);
        let shadow = smoothstep(0.35, 1.25, r);
        let col = base_bg * (0.45 + 0.55 * shadow) + u.extra.rgb * (line * 0.30 + ring * 0.85) * fade;
        out.color = vec4<f32>(col, 1.0);
        out.depth_mask = vec4<f32>(clamp(in.view_dist / 40.0, 0.0, 1.0), 0.0, 0.0, 1.0);
        return out;
    }

    var albedo = in.base_color.rgb;
    if (has_tex > 0.5) {
        let tex_col = textureSample(base_tex, base_sampler, in.uv);
        albedo = albedo * tex_col.rgb;
    }

    let metallic = clamp(in.mat.x, 0.0, 1.0);
    let roughness = clamp(in.mat.y, 0.08, 1.0);

    // 3-Point Studio Lighting
    let L_key  = normalize(vec3<f32>(3.5, 5.2, 4.0));
    let L_fill = normalize(vec3<f32>(-4.0, 2.0, 2.5));
    let L_rim  = normalize(vec3<f32>(-1.5, 3.2, -5.0));

    let ndl_key = max(dot(N, L_key), 0.0);
    let ndl_fill = max(dot(N, L_fill), 0.0);
    let H = normalize(L_key + V);
    let ndh = max(dot(N, H), 0.0);
    let ndv = max(dot(N, V), 0.0);

    // 1. HDR 3-Point PBR Shading
    let spec_pow = mix(128.0, 8.0, roughness);
    let spec = pow(ndh, spec_pow) * mix(0.28, 1.35, 1.0 - roughness);
    let fresnel = pow(1.0 - ndv, 3.0);
    let ambient = albedo * vec3<f32>(0.15, 0.18, 0.25);
    let diff_pbr = albedo * (1.0 - metallic * 0.45) * (
        ndl_key * vec3<f32>(1.10, 1.04, 0.96) +
        ndl_fill * vec3<f32>(0.30, 0.44, 0.65)
    );
    let spec_col = mix(vec3<f32>(1.0, 0.98, 0.95), albedo, metallic);
    let rim_pbr = vec3<f32>(0.50, 0.78, 1.15) * fresnel * max(dot(N, L_rim) * 0.5 + 0.5, 0.0) * 0.85;
    let pbr_hdr = ambient + diff_pbr + spec_col * spec + rim_pbr;

    // 2. 3-Band Anime Cel-Shading
    let cel_band = select(
        select(0.32, 0.70, ndl_key > 0.20),
        1.12,
        ndl_key > 0.58
    );
    let cel_spec = select(0.0, 0.85, ndh > 0.93);
    let anime_rim = select(0.0, 0.95, (1.0 - ndv) > 0.66 && ndl_key > 0.08);
    let anime_hdr = albedo * cel_band
        + vec3<f32>(1.20, 1.16, 1.08) * cel_spec
        + vec3<f32>(0.45, 0.95, 1.35) * anime_rim;

    let final_hdr = mix(pbr_hdr, anime_hdr, cel);

    out.color = vec4<f32>(final_hdr, in.base_color.a);
    out.depth_mask = vec4<f32>(clamp(in.view_dist / 40.0, 0.0, 1.0), 1.0, 0.0, 1.0);
    return out;
}
