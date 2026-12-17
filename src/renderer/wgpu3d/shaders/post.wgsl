struct PostUniforms {
    // x = texel_x, y = texel_y, z = ink_enabled (0/1), w = ink_threshold
    ink_params: vec4<f32>,
    // rgb = ink_color (sRGB), w = bloom_enabled (0/1)
    ink_color_bloom: vec4<f32>,
    // x = bloom_threshold, y = bloom_strength, z = aces_enabled (0/1), w = alpha_mode (0/1)
    tone_params: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> p: PostUniforms;
@group(0) @binding(1)
var scene_color: texture_2d<f32>;
@group(0) @binding(2)
var scene_depth: texture_2d<f32>;
@group(0) @binding(3)
var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_post(@builtin(vertex_index) vi: u32) -> VsOut {
    var pts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>( 3.0,  1.0),
        vec2<f32>(-1.0,  1.0)
    );
    var out: VsOut;
    let xy = pts[vi];
    out.pos = vec4<f32>(xy, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return out;
}

fn aces_tonemap(x: vec3<f32>) -> vec3<f32> {
    return (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
}

@fragment
fn fs_post(in: VsOut) -> @location(0) vec4<f32> {
    let tx = p.ink_params.xy;
    let center = textureSample(scene_color, samp, in.uv);
    let dm = textureSample(scene_depth, samp, in.uv);

    var hdr = center.rgb;
    var alpha = center.a;

    // 1. Bright-Pass Bloom Halo (12-tap radial HDR kernel)
    if (p.ink_color_bloom.w > 0.5) {
        let thresh = p.tone_params.x;
        let strength = p.tone_params.y;
        var bloom_acc = vec3<f32>(0.0);
        var offsets = array<vec2<f32>, 12>(
            vec2<f32>( 1.5,  0.0), vec2<f32>(-1.5,  0.0),
            vec2<f32>( 0.0,  1.5), vec2<f32>( 0.0, -1.5),
            vec2<f32>( 2.5,  2.5), vec2<f32>(-2.5,  2.5),
            vec2<f32>( 2.5, -2.5), vec2<f32>(-2.5, -2.5),
            vec2<f32>( 4.5,  0.0), vec2<f32>(-4.5,  0.0),
            vec2<f32>( 0.0,  4.5), vec2<f32>( 0.0, -4.5)
        );
        for (var i = 0; i < 12; i = i + 1) {
            let s = textureSample(scene_color, samp, in.uv + offsets[i] * tx);
            let lum = dot(s.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
            let excess = max(lum - thresh, 0.0);
            bloom_acc = bloom_acc + s.rgb * excess * s.a;
        }
        let bloom = (bloom_acc / 12.0) * strength;
        hdr = hdr + bloom;
        if (p.tone_params.w > 0.5) {
            let b_lum = dot(bloom, vec3<f32>(0.333, 0.333, 0.333));
            alpha = clamp(alpha + b_lum * 1.4, 0.0, 1.0);
        }
    }

    // 2. ACES Filmic Tonemap + sRGB Gamma
    var out_rgb = hdr;
    if (p.tone_params.z > 0.5) {
        out_rgb = aces_tonemap(max(out_rgb, vec3<f32>(0.0)));
    }
    out_rgb = pow(clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));

    // 3. Depth-Discontinuity Comic Ink Outline
    if (p.ink_params.z > 0.5) {
        let d0 = dm.r;
        let m0 = dm.g;
        let step_px = tx * 1.5;
        let dL = textureSample(scene_depth, samp, in.uv + vec2<f32>(-step_px.x, 0.0));
        let dR = textureSample(scene_depth, samp, in.uv + vec2<f32>( step_px.x, 0.0));
        let dU = textureSample(scene_depth, samp, in.uv + vec2<f32>(0.0, -step_px.y));
        let dD = textureSample(scene_depth, samp, in.uv + vec2<f32>(0.0,  step_px.y));

        let max_depth_diff = max(
            max(abs(d0 - dL.r), abs(d0 - dR.r)),
            max(abs(d0 - dU.r), abs(d0 - dD.r))
        );
        let max_mask_diff = max(
            max(abs(m0 - dL.g), abs(m0 - dR.g)),
            max(abs(m0 - dU.g), abs(m0 - dD.g))
        );

        let is_edge = (max_depth_diff > p.ink_params.w && m0 > 0.5)
            || (max_mask_diff > 0.45 && (m0 > 0.5 || dL.g > 0.5 || dR.g > 0.5 || dU.g > 0.5 || dD.g > 0.5));
        if (is_edge) {
            out_rgb = p.ink_color_bloom.rgb;
            alpha = 1.0;
        }
    }

    let final_alpha = select(1.0, alpha, p.tone_params.w > 0.5);
    return vec4<f32>(out_rgb, final_alpha);
}
