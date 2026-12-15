// Built-in 4-backend directional shadow depth-pack shader for `<scene3d>`.
// Supports non-instanced (`vs_main`) and GPU-instanced (`vs_main_instanced`)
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
