// Built-in 4-backend glTF 2.0 metallic-roughness PBR shader for `<scene3d>`.
// Supports non-instanced (`vs_main`), GPU-instanced (`vs_main_instanced`), and
// GPU-deformed skeletal skinning + morph target (`vs_main_deformed`) rendering,
// 3-point studio rig + 4 dynamic lights (directional/point/spot),
// 24-bit RGBA8 directional shadow map 2x2 PCF, and AgX/ACES/Linear tone mapping.
// Precompiled offline via `scripted-resource-compiler` into `scene3d_pbr.rstb`
// (WebGPU WGSL, WebGL2 GLSL, Apple Metal MSL, Android Vulkan SPIR-V).

struct NuxLight3d {
    pos_type: vec4<f32>,    // xyz = pos, w = kind (0=off, 1=dir, 2=point, 3=spot)
    dir_range: vec4<f32>,   // xyz = normalized dir (from light into scene), w = range
    color_int: vec4<f32>,   // xyz = linear rgb, w = intensity
    spot_params: vec4<f32>, // x = cos(outer), y = cos(inner), z = cast_shadow (0/1), w = 0
};

struct NuxScene3d {
    view_proj: mat4x4<f32>,        //   0..64
    model: mat4x4<f32>,            //  64..128
    shadow_view_proj: mat4x4<f32>, // 128..192
    camera_pos: vec4<f32>,         // 192..208: xyz = eye, w = exposure
    time: f32,                     // 208..212
    dt: f32,                       // 212..216
    width: f32,                    // 216..220
    height: f32,                   // 220..224
    base_color: vec4<f32>,         // 224..240: rgba factor * entity tint
    emissive_mr: vec4<f32>,        // 240..256: xyz = emissive, w = metallic
    surface: vec4<f32>,            // 256..272: x = roughness, y = alpha_cutoff, z = tone_map (0=AgX,1=ACES,2=Linear), w = alpha_mode (0=Opaque,1=Mask,2=Blend)
    key_color: vec4<f32>,          // 272..288: xyz = key rgb, w = key intensity
    fill_color: vec4<f32>,         // 288..304: xyz = fill rgb, w = fill intensity
    rim_color: vec4<f32>,          // 304..320: xyz = rim/sky rgb, w = ambient intensity
    base_uv_xform: vec4<f32>,      // 320..336: xy = offset, zw = scale
    mr_uv_xform: vec4<f32>,        // 336..352: xy = offset, zw = scale
    emissive_uv_xform: vec4<f32>,  // 352..368: xy = offset, zw = scale
    normal_uv_xform: vec4<f32>,    // 368..384: xy = offset, zw = scale
    occlusion_uv_xform: vec4<f32>, // 384..400: xy = offset, zw = scale
    uv_rotations: vec4<f32>,       // 400..416: x = base_rot, y = mr_rot, z = emissive_rot, w = normal_rot
    pbr_extra: vec4<f32>,          // 416..432: x = occ_rot, y = normal_scale, z = occ_strength, w = occ_tc
    uv_sets: vec4<f32>,            // 432..448: x = base_tc, y = mr_tc, z = emissive_tc, w = normal_tc
    shadow_params: vec4<f32>,      // 448..464: x = shadow_enabled (0/1), y = shadow_bias, z = texel_size, w = receive_shadow (0/1)
    lights: array<NuxLight3d, 4>,  // 464..720 (4 * 64 = 256 bytes)
};

@group(0) @binding(0) var<uniform> nux: NuxScene3d;
@group(0) @binding(1) var nux_base_color_tex: texture_2d<f32>;
@group(0) @binding(2) var nux_mr_tex: texture_2d<f32>;
@group(0) @binding(3) var nux_emissive_tex: texture_2d<f32>;
@group(0) @binding(4) var nux_normal_tex: texture_2d<f32>;
@group(0) @binding(5) var nux_occlusion_tex: texture_2d<f32>;
@group(0) @binding(6) var nux_shadow_tex: texture_2d<f32>;
@group(0) @binding(7) var nux_base_color_sampler: sampler;
@group(0) @binding(8) var nux_mr_sampler: sampler;
@group(0) @binding(9) var nux_emissive_sampler: sampler;
@group(0) @binding(10) var nux_normal_sampler: sampler;
@group(0) @binding(11) var nux_occlusion_sampler: sampler;
@group(0) @binding(12) var nux_shadow_sampler: sampler;

// GPU deformation UBO (7184 bytes: fits under the 16 KiB WebGL2/Vulkan UBO floor).
// Used exclusively by `vs_main_deformed`; `vs_main` and `vs_main_instanced` never
// reference bindings 13 or 14 so static draws keep their original Group 0 layout.
struct NuxDeform3d {
    deform_info: vec4<u32>,                     //    0..16: x = active_morph_count, y = skin_enabled, z = tex_width_mask, w = tex_width_shift
    active_morphs: array<vec4<f32>, 64>, //   16..1040: x = weight, y = pos_base (or -1), z = norm_base (or -1), w = 0
    joints: array<vec4<f32>, 384>,       // 1040..7184: 128 affine joint matrices x 3 rows (r0, r1, r2)
};

@group(0) @binding(13) var<uniform> nux_deform: NuxDeform3d;
@group(0) @binding(14) var nux_morph_tex: texture_2d<f32>;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv1: vec2<f32>,
};

struct InstanceIn {
    @location(5) inst_row0: vec4<f32>,
    @location(6) inst_row1: vec4<f32>,
    @location(7) inst_row2: vec4<f32>,
    @location(8) inst_color: vec4<f32>,
    @location(9) inst_custom: vec4<f32>,
};

struct SkinIn {
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv1: vec2<f32>,
    @location(5) instance_color: vec4<f32>,
    @location(6) instance_custom: vec4<f32>,
};

fn reconstruct_instance_model(
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(row0.x, row1.x, row2.x, 0.0),
        vec4<f32>(row0.y, row1.y, row2.y, 0.0),
        vec4<f32>(row0.z, row1.z, row2.z, 0.0),
        vec4<f32>(row0.w, row1.w, row2.w, 1.0),
    );
}

fn transform_normal(model: mat4x4<f32>, local_normal: vec3<f32>) -> vec3<f32> {
    let raw_c0 = model[0].xyz;
    let raw_c1 = model[1].xyz;
    let raw_c2 = model[2].xyz;
    // Normalize the upper-left 3x3 scale before forming the cofactor matrix so
    // models authored in large (e.g. mm) or tiny units keep unit-magnitude normals.
    let basis_scale = max(max(length(raw_c0), length(raw_c1)), length(raw_c2));
    let inv_scale = select(1.0, 1.0 / basis_scale, basis_scale > 1e-20);
    let c0 = raw_c0 * inv_scale;
    let c1 = raw_c1 * inv_scale;
    let c2 = raw_c2 * inv_scale;
    let n0 = cross(c1, c2);
    let n1 = cross(c2, c0);
    let n2 = cross(c0, c1);
    let det = dot(c0, n0);
    let sign_det = select(-1.0, 1.0, det >= 0.0);
    let wn = (n0 * local_normal.x + n1 * local_normal.y + n2 * local_normal.z) * sign_det;
    let wn_len = length(wn);
    return select(vec3<f32>(0.0, 1.0, 0.0), wn / wn_len, wn_len > 1e-6);
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    let wp = nux.model * vec4<f32>(in.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = transform_normal(nux.model, in.normal);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    out.instance_custom = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return out;
}

@vertex
fn vs_main_instanced(in: VertexIn, inst: InstanceIn) -> VertexOut {
    let inst_model = reconstruct_instance_model(inst.inst_row0, inst.inst_row1, inst.inst_row2);
    let model = inst_model * nux.model;
    var out: VertexOut;
    let wp = model * vec4<f32>(in.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = transform_normal(model, in.normal);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = inst.inst_color;
    out.instance_custom = inst.inst_custom;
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
    var norm = in.normal;
    let base_norm = in.normal;
    var norm_modified: bool = false;
    let morph_count = min(nux_deform.deform_info.x, 64u);
    for (var i: u32 = 0u; i < morph_count; i = i + 1u) {
        let m = nux_deform.active_morphs[i];
        let w = m.x;
        if m.y >= 0.0 {
            pos += fetch_morph_delta(u32(m.y) + vid) * w;
        }
        if m.z >= 0.0 {
            norm += fetch_morph_delta(u32(m.z) + vid) * w;
            norm_modified = true;
        }
    }
    if norm_modified {
        let nlen = length(norm);
        if nlen > 1e-6 {
            norm = norm / nlen;
        } else {
            let blen = length(base_norm);
            norm = select(vec3<f32>(0.0, 1.0, 0.0), base_norm, blen > 1e-6);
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
            let skin_mat = reconstruct_instance_model(r0, r1, r2);
            pos = (skin_mat * vec4<f32>(pos, 1.0)).xyz;
            norm = transform_normal(skin_mat, norm);
        }
    }
    var out: VertexOut;
    let wp = nux.model * vec4<f32>(pos, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = transform_normal(nux.model, norm);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    out.instance_custom = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return out;
}

fn select_uv(uv0: vec2<f32>, uv1: vec2<f32>, set_idx: f32) -> vec2<f32> {
    return select(uv0, uv1, set_idx > 0.5);
}

fn transform_uv(uv: vec2<f32>, xform: vec4<f32>, rot: f32) -> vec2<f32> {
    let s = uv * xform.zw;
    let c = cos(rot);
    let sn = sin(rot);
    let r = vec2<f32>(s.x * c - s.y * sn, s.x * sn + s.y * c);
    return r + xform.xy;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn decode_normal_map(tex_sample: vec3<f32>, scale: f32) -> vec3<f32> {
    if abs(scale) < 1e-6 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    let map_n_raw = vec3<f32>(
        (tex_sample.xy * 2.0 - vec2<f32>(1.0)) * scale,
        tex_sample.z * 2.0 - 1.0,
    );
    let map_len = length(map_n_raw);
    return select(vec3<f32>(0.0, 0.0, 1.0), map_n_raw / map_len, map_len > 1e-6);
}

// Returns `vec4(shading_normal, applied)` where `applied` is `1.0` iff a valid
// cotangent frame perturbed `n`, and `0.0` when falling back to geometric `n`.
fn perturb_normal(
    n: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
    map_n: vec3<f32>,
    scale: f32,
) -> vec4<f32> {
    if abs(scale) < 1e-6 {
        return vec4<f32>(n, 0.0);
    }
    let det = duv1.x * duv2.y - duv2.x * duv1.y;
    if abs(det) <= 1e-20 {
        return vec4<f32>(n, 0.0);
    }
    let s = select(-1.0, 1.0, det > 0.0);
    let t_raw = (dp1 * duv2.y - dp2 * duv1.y) * s;
    let b_raw = (dp2 * duv1.x - dp1 * duv2.x) * s;
    let t_ortho = t_raw - n * dot(n, t_raw);
    let b_ortho = b_raw - n * dot(n, b_raw);
    let t_len = length(t_ortho);
    let b_len = length(b_ortho);
    if t_len <= 1e-12 || b_len <= 1e-12 {
        return vec4<f32>(n, 0.0);
    }
    let t = t_ortho / t_len;
    let b = b_ortho / b_len;
    let perturbed = t * map_n.x + b * map_n.y + n * map_n.z;
    let plen = length(perturbed);
    if plen <= 1e-6 {
        return vec4<f32>(n, 0.0);
    }
    return vec4<f32>(perturbed / plen, 1.0);
}

fn unpack_depth(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(1.0, 1.0 / 255.0, 1.0 / 65025.0));
}

fn sample_shadow(world_pos: vec3<f32>) -> f32 {
    if nux.shadow_params.x <= 0.5 || nux.shadow_params.w <= 0.5 {
        return 1.0;
    }
    let light_clip = nux.shadow_view_proj * vec4<f32>(world_pos, 1.0);
    let inv_w = select(1.0, 1.0 / light_clip.w, abs(light_clip.w) > 1e-6);
    let ndc = light_clip.xyz * inv_w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let half_t = nux.shadow_params.z * 0.5;
    let uv0 = clamp(uv + vec2<f32>(-half_t, -half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv1 = clamp(uv + vec2<f32>(half_t, -half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv2 = clamp(uv + vec2<f32>(-half_t, half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv3 = clamp(uv + vec2<f32>(half_t, half_t), vec2<f32>(0.0), vec2<f32>(1.0));

    let d0 = unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv0, 0.0).rgb);
    let d1 = unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv1, 0.0).rgb);
    let d2 = unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv2, 0.0).rgb);
    let d3 = unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv3, 0.0).rgb);

    let in_bounds = uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0 && ndc.z >= 0.0 && ndc.z <= 1.0;
    let cmp_depth = ndc.z - nux.shadow_params.y;
    let lit0 = select(0.0, 1.0, cmp_depth <= d0);
    let lit1 = select(0.0, 1.0, cmp_depth <= d1);
    let lit2 = select(0.0, 1.0, cmp_depth <= d2);
    let lit3 = select(0.0, 1.0, cmp_depth <= d3);
    let pcf = (lit0 + lit1 + lit2 + lit3) * 0.25;
    return select(1.0, pcf, in_bounds);
}

fn ggx_distribution(ndoth: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let d = (ndoth * ndoth) * (a2 - 1.0) + 1.0;
    return a2 / max(3.14159265 * d * d, 1e-12);
}

// Kaplanyan & Hill / Tokuyoshi & Kaplanyan (2019) "Improved Geometric Specular
// Antialiasing" (Filament defaults: variance = 0.15, threshold = 0.18).
// Combines first-order screen-space variance of the geometric normal and
// tangent-space normal map (avoiding undefined higher-order derivatives of
// cotangent-frame TBN) directly in GGX alpha^2 space so sub-pixel curvature
// and normal-map spikes widen the specular lobe cleanly without altering flat
// or already-rough surfaces.
fn filter_roughness(
    base_roughness: f32,
    dndu: vec3<f32>,
    dndv: vec3<f32>,
    dmn_du: vec3<f32>,
    dmn_dv: vec3<f32>,
    normal_map_applied: bool,
) -> f32 {
    let geom_var = dot(dndu, dndu) + dot(dndv, dndv);
    let map_var = select(0.0, dot(dmn_du, dmn_du) + dot(dmn_dv, dmn_dv), normal_map_applied);
    let variance = max(0.15 * (geom_var + map_var), 0.0);
    let kernel_roughness2 = clamp(2.0 * variance, 0.0, 0.18);
    let r = clamp(base_roughness, 0.05, 1.0);
    let alpha = r * r;
    let filtered_alpha2 = clamp(alpha * alpha + kernel_roughness2, 6.25e-6, 1.0);
    return sqrt(sqrt(filtered_alpha2));
}

fn schlick_fresnel(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let t = clamp(1.0 - cos_theta, 0.0, 1.0);
    let t2 = t * t;
    return f0 + (vec3<f32>(1.0) - f0) * (t2 * t2 * t);
}

fn schlick_fresnel_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let t = clamp(1.0 - cos_theta, 0.0, 1.0);
    let t2 = t * t;
    let f90 = max(vec3<f32>(1.0 - roughness), f0);
    return f0 + (f90 - f0) * (t2 * t2 * t);
}

fn smith_g1(ndotx: f32, k: f32) -> f32 {
    return ndotx / (ndotx * (1.0 - k) + k + 0.0001);
}

fn eval_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    radiance: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    f0: vec3<f32>,
) -> vec3<f32> {
    let ndotl = max(dot(n, l), 0.0);
    if ndotl <= 0.0 {
        return vec3<f32>(0.0);
    }
    let h = normalize(v + l);
    let ndotv = max(dot(n, v), 0.001);
    let ndoth = max(dot(n, h), 0.0);
    let vdoth = max(dot(v, h), 0.0);

    let d = ggx_distribution(ndoth, roughness);
    let f = schlick_fresnel(vdoth, f0);
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    let g = smith_g1(ndotv, k) * smith_g1(ndotl, k);

    let spec = (d * g * f) / (4.0 * ndotv * ndotl + 0.001);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    let diff = kd * albedo / 3.14159265;
    return (diff + spec) * radiance * ndotl;
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_agx(color: vec3<f32>) -> vec3<f32> {
    // Blender AgX minimal log2 + 6th-order polynomial contrast approximation
    // (returns linear display-referred RGB for the shared 1/2.2 sRGB output stage).
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    var v = agx_mat * max(color, vec3<f32>(0.0));
    v = clamp(log2(max(v, vec3<f32>(1e-10))), vec3<f32>(min_ev), vec3<f32>(max_ev));
    let x = (v - vec3<f32>(min_ev)) / (max_ev - min_ev);
    let x2 = x * x;
    let x4 = x2 * x2;
    let poly = 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - vec3<f32>(0.00232);
    let srgb_out = clamp(agx_mat_inv * poly, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(
        vec3<f32>(0.0),
        pow(max(srgb_out, vec3<f32>(1e-6)), vec3<f32>(2.2)),
        srgb_out > vec3<f32>(0.0),
    );
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    let base_uv = transform_uv(select_uv(in.uv, in.uv1, nux.uv_sets.x), nux.base_uv_xform, nux.uv_rotations.x);
    let mr_uv = transform_uv(select_uv(in.uv, in.uv1, nux.uv_sets.y), nux.mr_uv_xform, nux.uv_rotations.y);
    let em_uv = transform_uv(select_uv(in.uv, in.uv1, nux.uv_sets.z), nux.emissive_uv_xform, nux.uv_rotations.z);
    let normal_uv = transform_uv(select_uv(in.uv, in.uv1, nux.uv_sets.w), nux.normal_uv_xform, nux.uv_rotations.w);
    let occ_uv = transform_uv(select_uv(in.uv, in.uv1, nux.pbr_extra.w), nux.occlusion_uv_xform, nux.pbr_extra.x);

    // Sample all textures and compute screen-space derivatives in uniform control
    // flow before any AlphaMode::Mask discard.
    let base_sample = textureSample(nux_base_color_tex, nux_base_color_sampler, base_uv);
    let mr_sample = textureSample(nux_mr_tex, nux_mr_sampler, mr_uv);
    let em_sample = textureSample(nux_emissive_tex, nux_emissive_sampler, em_uv);
    let normal_sample = textureSample(nux_normal_tex, nux_normal_sampler, normal_uv);
    let occ_sample = textureSample(nux_occlusion_tex, nux_occlusion_sampler, occ_uv);

    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(normal_uv);
    let duv2 = dpdy(normal_uv);

    // Compute first-order derivatives of the geometric normal and decoded
    // tangent-space normal map independently in uniform control flow (never
    // differentiating the derivative-derived TBN output of `perturb_normal`).
    let wn_len = length(in.world_normal);
    let n_geom = select(vec3<f32>(0.0, 1.0, 0.0), in.world_normal / wn_len, wn_len > 1e-6);
    let n_geom_sided = select(-n_geom, n_geom, is_front);
    let dndu = dpdx(n_geom_sided);
    let dndv = dpdy(n_geom_sided);
    let map_n = decode_normal_map(normal_sample.rgb, nux.pbr_extra.y);
    let dmn_du = dpdx(map_n);
    let dmn_dv = dpdy(map_n);

    let shadow_vis = sample_shadow(in.world_pos);

    let base = vec4<f32>(srgb_to_linear(base_sample.rgb), base_sample.a)
        * nux.base_color * in.color * in.instance_color;

    let cutoff = nux.surface.y;
    let alpha_mode = nux.surface.w;
    if alpha_mode > 0.5 && alpha_mode < 1.5 && base.a < cutoff {
        discard;
    }

    let perturbed = perturb_normal(n_geom, dp1, dp2, duv1, duv2, map_n, nux.pbr_extra.y);
    let n = select(-perturbed.xyz, perturbed.xyz, is_front);
    let normal_map_applied = perturbed.w > 0.5;

    let to_eye = nux.camera_pos.xyz - in.world_pos;
    let v_len = length(to_eye);
    let v = select(vec3<f32>(0.0, 0.0, 1.0), to_eye / v_len, v_len > 1e-6);
    let metallic = clamp(nux.emissive_mr.w * mr_sample.b, 0.0, 1.0);
    let roughness = filter_roughness(
        nux.surface.x * mr_sample.g,
        dndu,
        dndv,
        dmn_du,
        dmn_dv,
        normal_map_applied,
    );
    let albedo = base.rgb;
    let f0 = mix(vec3<f32>(0.04), albedo, metallic);

    var color = vec3<f32>(0.0);
    var has_shadow_light: bool = false;
    for (var i: i32 = 0; i < 4; i = i + 1) {
        let light = nux.lights[i];
        let kind = light.pos_type.w;
        if kind > 0.5 && kind < 1.5 {
            // Directional light
            let d_len = length(light.dir_range.xyz);
            let l = select(vec3<f32>(0.0, 1.0, 0.0), -light.dir_range.xyz / d_len, d_len > 1e-6);
            let casts = light.spot_params.z > 0.5;
            if casts {
                has_shadow_light = true;
            }
            let vis = select(1.0, shadow_vis, casts);
            color += eval_light(n, v, l, light.color_int.rgb * light.color_int.w, albedo, metallic, roughness, f0) * vis;
        } else if kind >= 1.5 && kind < 2.5 {
            // Point light with smooth windowed inverse-square range falloff
            let to_l = light.pos_type.xyz - in.world_pos;
            let dist = length(to_l);
            let range = max(light.dir_range.w, 0.001);
            if dist < range {
                let l = select(vec3<f32>(0.0, 1.0, 0.0), to_l / dist, dist > 1e-5);
                let d_over_r = clamp(dist / range, 0.0, 1.0);
                let d2 = d_over_r * d_over_r;
                let win = max(1.0 - d2 * d2, 0.0);
                let atten = (win * win) / (dist * dist + 1.0);
                color += eval_light(n, v, l, light.color_int.rgb * light.color_int.w * atten, albedo, metallic, roughness, f0);
            }
        } else if kind >= 2.5 && kind < 3.5 {
            // Spot light with smooth windowed inverse-square falloff + cone falloff
            let to_l = light.pos_type.xyz - in.world_pos;
            let dist = length(to_l);
            let range = max(light.dir_range.w, 0.001);
            if dist < range {
                let l = select(vec3<f32>(0.0, 1.0, 0.0), to_l / dist, dist > 1e-5);
                let d_over_r = clamp(dist / range, 0.0, 1.0);
                let d2 = d_over_r * d_over_r;
                let win = max(1.0 - d2 * d2, 0.0);
                let atten = (win * win) / (dist * dist + 1.0);
                let dir_len = length(light.dir_range.xyz);
                let spot_dir = select(vec3<f32>(0.0, -1.0, 0.0), light.dir_range.xyz / dir_len, dir_len > 1e-6);
                let cos_theta = dot(-l, spot_dir);
                let cos_outer = light.spot_params.x;
                let cos_inner = max(light.spot_params.y, cos_outer + 0.0001);
                let cone = clamp((cos_theta - cos_outer) / (cos_inner - cos_outer), 0.0, 1.0);
                let cone_smooth = cone * cone * (3.0 - 2.0 * cone);
                let casts = light.spot_params.z > 0.5;
                if casts {
                    has_shadow_light = true;
                }
                let vis = select(1.0, shadow_vis, casts);
                color += eval_light(n, v, l, light.color_int.rgb * light.color_int.w * atten * cone_smooth, albedo, metallic, roughness, f0) * vis;
            }
        }
    }

    // 3-point studio rig: key (front-top-right), fill (front-left), rim (back-top).
    let l_key = normalize(vec3<f32>(0.6, 0.85, 0.7));
    let l_fill = normalize(vec3<f32>(-0.8, 0.25, 0.5));
    let l_rim = normalize(vec3<f32>(0.0, 0.7, -0.85));
    let key_vis = select(shadow_vis, 1.0, has_shadow_light);
    color += eval_light(n, v, l_key, nux.key_color.rgb * nux.key_color.w, albedo, metallic, roughness, f0) * key_vis;
    color += eval_light(n, v, l_fill, nux.fill_color.rgb * nux.fill_color.w, albedo, metallic, roughness, f0);
    color += eval_light(n, v, l_rim, nux.rim_color.rgb * nux.rim_color.w, albedo, metallic, roughness, f0);

    // Hemisphere studio ambient + roughness-attenuated Fresnel grazing reflection modulated by AO.
    let up = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    let hemi = mix(nux.fill_color.rgb * 0.16, nux.rim_color.rgb * 0.34, up);
    let fresnel = schlick_fresnel_roughness(max(dot(n, v), 0.0), f0, roughness);
    let env_spec = fresnel * hemi * (1.0 - roughness * 0.65);
    let env_diff = (1.0 - metallic) * albedo * hemi * 0.55;
    let ao = mix(1.0, occ_sample.r, clamp(nux.pbr_extra.z, 0.0, 1.0));
    let emissive = srgb_to_linear(em_sample.rgb) * nux.emissive_mr.xyz;
    color += (env_diff + env_spec) * ao + emissive;

    let exposed = color * nux.camera_pos.w;
    let tm = nux.surface.z;
    var mapped: vec3<f32>;
    if tm < 0.5 {
        mapped = tonemap_agx(exposed);
    } else if tm < 1.5 {
        mapped = tonemap_aces(exposed);
    } else {
        mapped = clamp(exposed, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let srgb = pow(max(mapped, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let out_alpha = select(1.0, base.a, alpha_mode >= 1.5);
    return vec4<f32>(srgb, out_alpha);
}
