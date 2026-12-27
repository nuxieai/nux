// Built-in 4-backend CSS filter & backdrop-filter ORE shader pipeline.
// Precompiled offline via `scripted-resource-compiler` into `css_filter.rstb`
// (WebGPU WGSL, WebGL2 GLSL, Apple Metal MSL, Android Vulkan SPIR-V).
//
// Pipeline follows iOS Core Animation (`CAFilter`) architecture:
//   1. `fs_downsample`: 2x hardware-bilinear tent/box decimation (1/2 -> 1/4 -> 1/8)
//      with `uv_bounds` clamping to prevent border darkening and pool bleed.
//   2. `fs_gaussian`: Separable hardware-bilinear Gaussian (H then V, up to 11 taps)
//      with optional fused 5x4 straight-alpha color matrix on the vertical pass.
//   3. `fs_color_matrix`: Single-pass 5x4 straight-alpha CSS color matrix composite
//      when blur radius is 0.
//   4. `fs_drop_shadow`: Shifts blurred alpha mask by `(dx, dy)`, tints with
//      shadow color, and composites sharp source (`aux_tex`) over the shadow.

struct FilterParams {
    // xy = ROI UV origin in source texture, zw = ROI UV extent in source texture.
    uv_rect: vec4<f32>,
    // xy = min valid UV clamp (min + 0.5*texel), zw = max valid UV clamp (max - 0.5*texel).
    uv_bounds: vec4<f32>,
    // xy = step vector in UV space (e.g. (1/w, 0) for H, (0, 1/h) for V, or (0.5/w, 0.5/h) for downsample),
    // z  = pair_count (number of symmetric bilinear tap pairs 0..=5),
    // w  = apply_color_matrix (> 0.5 applies 5x4 color matrix to output).
    pass_info: vec4<f32>,
    // Center weight `w0` + symmetric pair weights `w1..w3`
    // (for `fs_drop_shadow`: shadow source `src_tex` active `uv_rect`).
    tap_weights_a: vec4<f32>,
    // Symmetric pair weights `w4..w5` + unused `zw`
    // (for `fs_drop_shadow`: shadow source `src_tex` active `uv_bounds`).
    tap_weights_b: vec4<f32>,
    // Symmetric bilinear tap offsets `o1..o4` (in texel units along `pass_info.xy`).
    tap_offsets_a: vec4<f32>,
    // Symmetric bilinear tap offset `o5` + unused `yzw`.
    tap_offsets_b: vec4<f32>,
    // Row-major 5x4 CSS color matrix applied in straight-alpha RGBA space.
    cm_r: vec4<f32>,
    cm_g: vec4<f32>,
    cm_b: vec4<f32>,
    cm_a: vec4<f32>,
    cm_offset: vec4<f32>,
    // Drop-shadow straight RGBA tint color (rgb in 0..1, a in 0..1).
    shadow_color: vec4<f32>,
    // Drop-shadow active-logical UV shift `(dx_px / active_w, dy_px / active_h)` + unused `zw`.
    shadow_params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: FilterParams;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var aux_tex: texture_2d<f32>;
@group(0) @binding(3) var src_sampler: sampler;
@group(0) @binding(4) var aux_sampler: sampler;

struct VertOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertOut {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32((idx >> 1u) & 1u) * 4 - 1);
    var out: VertOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    // Top-left UV origin (0,0) -> (1,1) matching CSS/Nuxie layout space.
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn clamp_uv(uv: vec2<f32>) -> vec2<f32> {
    return clamp(uv, u.uv_bounds.xy, u.uv_bounds.zw);
}

fn apply_color_matrix_premul(c: vec4<f32>) -> vec4<f32> {
    let straight_rgb = select(vec3<f32>(0.0), c.rgb / c.a, c.a > 1e-5);
    let s = vec4<f32>(straight_rgb, c.a);
    let out_s = clamp(
        vec4<f32>(
            dot(u.cm_r, s),
            dot(u.cm_g, s),
            dot(u.cm_b, s),
            dot(u.cm_a, s),
        ) + u.cm_offset,
        vec4<f32>(0.0),
        vec4<f32>(1.0),
    );
    return vec4<f32>(out_s.rgb * out_s.a, out_s.a);
}

@fragment
fn fs_downsample(in: VertOut) -> @location(0) vec4<f32> {
    let base_uv = u.uv_rect.xy + in.uv * u.uv_rect.zw;
    let d = u.pass_info.xy;
    let c0 = textureSample(src_tex, src_sampler, clamp_uv(base_uv + vec2<f32>(-d.x, -d.y)));
    let c1 = textureSample(src_tex, src_sampler, clamp_uv(base_uv + vec2<f32>(d.x, -d.y)));
    let c2 = textureSample(src_tex, src_sampler, clamp_uv(base_uv + vec2<f32>(-d.x, d.y)));
    let c3 = textureSample(src_tex, src_sampler, clamp_uv(base_uv + vec2<f32>(d.x, d.y)));
    return (c0 + c1 + c2 + c3) * 0.25;
}

@fragment
fn fs_gaussian(in: VertOut) -> @location(0) vec4<f32> {
    let base_uv = u.uv_rect.xy + in.uv * u.uv_rect.zw;
    let step_uv = u.pass_info.xy;
    let pairs = i32(u.pass_info.z + 0.5);

    var acc = textureSample(src_tex, src_sampler, clamp_uv(base_uv)) * u.tap_weights_a.x;

    if (pairs >= 1) {
        let d1 = step_uv * u.tap_offsets_a.x;
        acc += (textureSample(src_tex, src_sampler, clamp_uv(base_uv + d1))
            + textureSample(src_tex, src_sampler, clamp_uv(base_uv - d1))) * u.tap_weights_a.y;
    }
    if (pairs >= 2) {
        let d2 = step_uv * u.tap_offsets_a.y;
        acc += (textureSample(src_tex, src_sampler, clamp_uv(base_uv + d2))
            + textureSample(src_tex, src_sampler, clamp_uv(base_uv - d2))) * u.tap_weights_a.z;
    }
    if (pairs >= 3) {
        let d3 = step_uv * u.tap_offsets_a.z;
        acc += (textureSample(src_tex, src_sampler, clamp_uv(base_uv + d3))
            + textureSample(src_tex, src_sampler, clamp_uv(base_uv - d3))) * u.tap_weights_a.w;
    }
    if (pairs >= 4) {
        let d4 = step_uv * u.tap_offsets_a.w;
        acc += (textureSample(src_tex, src_sampler, clamp_uv(base_uv + d4))
            + textureSample(src_tex, src_sampler, clamp_uv(base_uv - d4))) * u.tap_weights_b.x;
    }
    if (pairs >= 5) {
        let d5 = step_uv * u.tap_offsets_b.x;
        acc += (textureSample(src_tex, src_sampler, clamp_uv(base_uv + d5))
            + textureSample(src_tex, src_sampler, clamp_uv(base_uv - d5))) * u.tap_weights_b.y;
    }

    if (u.pass_info.w > 0.5) {
        return apply_color_matrix_premul(acc);
    }
    return acc;
}

@fragment
fn fs_color_matrix(in: VertOut) -> @location(0) vec4<f32> {
    let base_uv = u.uv_rect.xy + in.uv * u.uv_rect.zw;
    let c = textureSample(src_tex, src_sampler, clamp_uv(base_uv));
    return apply_color_matrix_premul(c);
}

@fragment
fn fs_drop_shadow(in: VertOut) -> @location(0) vec4<f32> {
    let base_uv = u.uv_rect.xy + in.uv * u.uv_rect.zw;
    let sharp = textureSample(aux_tex, aux_sampler, clamp_uv(base_uv));

    // Shadow source (`src_tex`) may have independent bucketed capacity dimensions
    // from sharp source (`aux_tex`), so its active UV rect and clamp bounds are
    // supplied in `u.tap_weights_a` / `u.tap_weights_b`, while `u.shadow_params.xy`
    // is the shift in normalized active-region coordinates (`dx_px / active_w`).
    let sh_logical_uv = in.uv - u.shadow_params.xy;
    let sh_inside = sh_logical_uv.x >= 0.0
        && sh_logical_uv.x <= 1.0
        && sh_logical_uv.y >= 0.0
        && sh_logical_uv.y <= 1.0;
    let sh_uv = u.tap_weights_a.xy + sh_logical_uv * u.tap_weights_a.zw;
    let sh_clamped = clamp(sh_uv, u.tap_weights_b.xy, u.tap_weights_b.zw);
    let sh_sample = textureSample(src_tex, src_sampler, sh_clamped);
    let shadow_a = select(0.0, sh_sample.a, sh_inside) * u.shadow_color.a;
    let shadow = vec4<f32>(u.shadow_color.rgb * shadow_a, shadow_a);

    let composed = sharp + shadow * (1.0 - sharp.a);
    if (u.pass_info.w > 0.5) {
        return apply_color_matrix_premul(composed);
    }
    return composed;
}
