// Built-in 4-backend directional shadow depth-pack shader for `<scene3d>`.
// Supports non-instanced (`vs_main`), GPU-instanced (`vs_main_instanced`), and
// GPU-deformed skeletal skinning + morph target (`vs_main_deformed`)
// shadow casters, packing fragment depth (`clip_pos.z` in [0, 1]) into 24-bit
// base-255 RGB `rgba8unorm` (matching `dot(rgb, vec3(1.0, 1.0/255.0, 1.0/65025.0))`).
// Precompiled offline via `scripted-resource-compiler` into `scene3d_shadow.rstb`
// (WebGPU WGSL, WebGL2 GLSL, Apple Metal MSL, Android Vulkan SPIR-V).

struct ShadowGlobals {
    light_view_proj: mat4x4<f32>, //   0..64
    model: mat4x4<f32>,           //  64..128
    base_uv_xform: vec4<f32>,     // 128..144: xy = offset, zw = scale
    alpha_params: vec4<f32>,      // 144..160: x = alpha_mode (0/1/2), y = alpha_cutoff, z = base_alpha, w = uv_rot
    uv_meta: vec4<f32>,           // 160..176: x = base_tex_coord (0/1), yzw = 0
};

@group(0) @binding(0) var<uniform> u: ShadowGlobals;
@group(0) @binding(1) var nux_base_color_tex: texture_2d<f32>;
@group(0) @binding(2) var nux_base_color_sampler: sampler;

struct NuxDeform3d {
    deform_info: vec4<u32>,
    active_morphs: array<vec4<f32>, 64>,
    joints: array<vec4<f32>, 384>,
};

@group(0) @binding(13) var<uniform> nux_deform: NuxDeform3d;
@group(0) @binding(14) var nux_morph_tex: texture_2d<f32>;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv1: vec2<f32>,
};

struct InstanceIn {
    @location(5) inst_row0: vec4<f32>,
    @location(6) inst_row1: vec4<f32>,
    @location(7) inst_row2: vec4<f32>,
    @location(8) inst_color: vec4<f32>,
};

struct SkinIn {
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) color_alpha: f32,
};

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_pos = u.light_view_proj * (u.model * vec4<f32>(in.position, 1.0));
    out.uv = in.uv;
    out.uv1 = in.uv1;
    out.color_alpha = in.color.a;
    return out;
}

@vertex
fn vs_main_instanced(in: VertexIn, inst: InstanceIn) -> VertexOut {
    let inst_model = mat4x4<f32>(
        vec4<f32>(inst.inst_row0.x, inst.inst_row1.x, inst.inst_row2.x, 0.0),
        vec4<f32>(inst.inst_row0.y, inst.inst_row1.y, inst.inst_row2.y, 0.0),
        vec4<f32>(inst.inst_row0.z, inst.inst_row1.z, inst.inst_row2.z, 0.0),
        vec4<f32>(inst.inst_row0.w, inst.inst_row1.w, inst.inst_row2.w, 1.0),
    );
    let model = inst_model * u.model;
    var out: VertexOut;
    out.clip_pos = u.light_view_proj * (model * vec4<f32>(in.position, 1.0));
    out.uv = in.uv;
    out.uv1 = in.uv1;
    out.color_alpha = in.color.a * inst.inst_color.a;
    return out;
}

fn fetch_morph_delta(texel_idx: u32) -> vec3<f32> {
    let x = i32(texel_idx & nux_deform.deform_info.z);
    let y = i32(texel_idx >> nux_deform.deform_info.w);
    return textureLoad(nux_morph_tex, vec2<i32>(x, y), 0).xyz;
}

@vertex
fn vs_main_deformed(in: VertexIn, skin: SkinIn, @builtin(vertex_index) vid: u32) -> VertexOut {
    var pos = in.position;
    let morph_count = min(nux_deform.deform_info.x, 64u);
    for (var i: u32 = 0u; i < morph_count; i = i + 1u) {
        let m = nux_deform.active_morphs[i];
        if m.y >= 0.0 {
            pos += fetch_morph_delta(u32(m.y) + vid) * m.x;
        }
    }
    if nux_deform.deform_info.y != 0u {
        let w_sum = abs(skin.weights.x) + abs(skin.weights.y) + abs(skin.weights.z) + abs(skin.weights.w);
        if w_sum > 0.0 {
            let j0 = min(skin.joints.x, 127u) * 3u;
            let j1 = min(skin.joints.y, 127u) * 3u;
            let j2 = min(skin.joints.z, 127u) * 3u;
            let j3 = min(skin.joints.w, 127u) * 3u;
            let r0 = nux_deform.joints[j0] * skin.weights.x
                   + nux_deform.joints[j1] * skin.weights.y
                   + nux_deform.joints[j2] * skin.weights.z
                   + nux_deform.joints[j3] * skin.weights.w;
            let r1 = nux_deform.joints[j0 + 1u] * skin.weights.x
                   + nux_deform.joints[j1 + 1u] * skin.weights.y
                   + nux_deform.joints[j2 + 1u] * skin.weights.z
                   + nux_deform.joints[j3 + 1u] * skin.weights.w;
            let r2 = nux_deform.joints[j0 + 2u] * skin.weights.x
                   + nux_deform.joints[j1 + 2u] * skin.weights.y
                   + nux_deform.joints[j2 + 2u] * skin.weights.z
                   + nux_deform.joints[j3 + 2u] * skin.weights.w;
            let skin_mat = mat4x4<f32>(
                vec4<f32>(r0.x, r1.x, r2.x, 0.0),
                vec4<f32>(r0.y, r1.y, r2.y, 0.0),
                vec4<f32>(r0.z, r1.z, r2.z, 0.0),
                vec4<f32>(r0.w, r1.w, r2.w, 1.0),
            );
            pos = (skin_mat * vec4<f32>(pos, 1.0)).xyz;
        }
    }
    var out: VertexOut;
    out.clip_pos = u.light_view_proj * (u.model * vec4<f32>(pos, 1.0));
    out.uv = in.uv;
    out.uv1 = in.uv1;
    out.color_alpha = in.color.a;
    return out;
}

fn pack_depth_rgba8(depth: f32) -> vec4<f32> {
    let d = clamp(depth, 0.0, 1.0);
    let s0 = d * 255.0;
    let r = floor(s0);
    let s1 = (s0 - r) * 255.0;
    let g = floor(s1);
    let s2 = (s1 - g) * 255.0;
    let b = clamp(floor(s2 + 0.5), 0.0, 255.0);
    return vec4<f32>(r / 255.0, g / 255.0, b / 255.0, 1.0);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let sel_uv = select(in.uv, in.uv1, u.uv_meta.x > 0.5);
    let s = sel_uv * u.base_uv_xform.zw;
    let c = cos(u.alpha_params.w);
    let sn = sin(u.alpha_params.w);
    let base_uv = vec2<f32>(s.x * c - s.y * sn, s.x * sn + s.y * c) + u.base_uv_xform.xy;
    let tex_alpha = textureSample(nux_base_color_tex, nux_base_color_sampler, base_uv).a;
    let alpha = tex_alpha * u.alpha_params.z * in.color_alpha;
    if u.alpha_params.x > 0.5 && u.alpha_params.x < 1.5 && alpha < u.alpha_params.y {
        discard;
    }
    return pack_depth_rgba8(in.clip_pos.z);
}
