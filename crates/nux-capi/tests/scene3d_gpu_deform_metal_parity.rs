#![cfg(all(target_os = "macos", feature = "apple-metal"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
//! Real Apple Metal GPU render parity tests for Scene3D GPU vertex-shader
//! skeletal skinning + morph-target deformation (`vs_main_deformed`).
//!
//! Renders an animated 4-bone skinned + 3-morph-target `.glb` (GPU `vs_main_deformed`)
//! and an identical-geometry 130-joint `.glb` (`> MAX_GPU_SKIN_JOINTS = 128`, forced onto
//! the CPU `bake_deformed_stream` + `vs_main` path) on a live Apple Metal GPU via
//! `NativeMetalFactory` and compares RGBA8 readback pixels across:
//! 1. Built-in PBR + directional shadow pass (`scene3d_pbr.rstb` + `scene3d_shadow.rstb`),
//!    verifying both deformed mesh shading and deformed cast shadow on a ground plane.
//! 2. Custom `Material3D` WITHOUT `vs_material` (thermal-hand-3d heatmap/rim pattern).
//! 3. Custom `Material3D` WITH `vs_material` (verifying morph + skinning precede `vs_material`).

use nux::NativeMetalFactory;
use nux::engine::id::ObjectRef;
use nux::engine::nxcb::NxcbBuilder;
use nux::engine::scene::{Scene, TYPE_LAYOUT_COMPONENT};
use nux::engine::scene3d::{
    PROP_SCENE3D_EXPOSURE, PROP_SCENE3D_SCRIPT_ASSET_ID, PROP_SCENE3D_SHADOW_MODE, TYPE_SCENE3D,
};
use nux::kernels::css_layout::keys as css_keys;
use nux_render_api::GpuCanvasShaderProvenance;
use primer_folder::{
    ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset, compile_script_asset,
};

const THERMAL_NO_VS_WGSL: &str = r#"/// @material3d

fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let n = normalize(f.world_normal);
    let v = normalize(nux.camera_pos.xyz - f.world_pos);
    let ndotv = clamp(dot(n, v), 0.0, 1.0);
    let rim = pow(1.0 - ndotv, 1.5);
    let heat = clamp(0.2 + 0.5 * (n.y * 0.5 + 0.5) + 0.4 * rim, 0.0, 1.0);
    return nux_unlit(vec3<f32>(heat, 0.25 + 0.5 * ndotv, 1.0 - heat), 1.0);
}
"#;

const DISPLACED_WITH_VS_WGSL: &str = r#"/// @material3d

fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position = v.position + v.normal * 0.08;
    return out;
}

fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let n = normalize(f.world_normal) * 0.5 + vec3<f32>(0.5);
    return nux_unlit(n, 1.0);
}
"#;

/// Builds a binary glTF 2.0 `.glb` containing a 4x4 subdivided quad with
/// normals, 3 morph targets (position + normal deltas), and a `joint_count`-bone
/// skin whose active influences are identical on joints `0, 1, 2`.
///
/// With `joint_count = 4`, the primitive uses GPU `vs_main_deformed`.
/// With `joint_count = 130` (`> MAX_GPU_SKIN_JOINTS = 128`), the primitive takes
/// the CPU `bake_deformed_stream` + `vs_main` fallback path — producing an exact
/// CPU reference oracle on the same Metal GPU!
fn build_skinned_morphed_glb(joint_count: usize) -> Vec<u8> {
    build_skinned_morphed_glb_ex(joint_count, false)
}

fn build_skinned_morphed_glb_ex(joint_count: usize, add_second_rest_variant: bool) -> Vec<u8> {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut joints: Vec<[u16; 4]> = Vec::new();
    let mut weights: Vec<[f32; 4]> = Vec::new();
    for iy in 0..4usize {
        for ix in 0..4usize {
            let x = (ix as f32 / 3.0) * 1.4 - 0.7;
            let y = (iy as f32 / 3.0) * 1.4 - 0.2;
            positions.push([x, y, 0.0]);
            normals.push([0.0, 0.0, 1.0]);
            let t = iy as f32 / 3.0;
            joints.push([0, 1, 2, 0]);
            weights.push([(1.0 - t) * 0.8 + 0.1, t * 0.6, t * 0.3, 0.0]);
        }
    }
    let mut indices: Vec<u16> = Vec::new();
    for iy in 0..3u16 {
        for ix in 0..3u16 {
            let a = iy * 4 + ix;
            let b = a + 1;
            let c = a + 4;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    let vcount = positions.len();
    let mut morph_pos: Vec<Vec<[f32; 3]>> = Vec::new();
    let mut morph_norm: Vec<Vec<[f32; 3]>> = Vec::new();
    for t in 0..3usize {
        let mut dp = Vec::with_capacity(vcount);
        let mut dn = Vec::with_capacity(vcount);
        for p in &positions {
            match t {
                0 => {
                    dp.push([0.0, 0.0, 0.25 * (1.0 - p[0] * p[0])]);
                    dn.push([-0.35 * p[0], 0.15, 0.0]);
                }
                1 => {
                    dp.push([0.18 * p[1], 0.12, 0.05]);
                    dn.push([0.1, -0.25, 0.05]);
                }
                _ => {
                    dp.push([-0.1 * p[0], 0.15 * p[0], 0.1]);
                    dn.push([0.2, 0.2, -0.1]);
                }
            }
        }
        morph_pos.push(dp);
        morph_norm.push(dn);
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut views: Vec<(usize, usize)> = Vec::new();
    let push_slice = |bin: &mut Vec<u8>, views: &mut Vec<(usize, usize)>, bytes: &[u8]| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let off = bin.len();
        bin.extend_from_slice(bytes);
        let idx = views.len();
        views.push((off, bytes.len()));
        idx
    };
    let f32_bytes = |xs: &[[f32; 3]]| -> Vec<u8> {
        let mut b = Vec::with_capacity(xs.len() * 12);
        for p in xs {
            for f in p {
                b.extend_from_slice(&f.to_le_bytes());
            }
        }
        b
    };
    let f32x4_bytes = |xs: &[[f32; 4]]| -> Vec<u8> {
        let mut b = Vec::with_capacity(xs.len() * 16);
        for p in xs {
            for f in p {
                b.extend_from_slice(&f.to_le_bytes());
            }
        }
        b
    };
    let u16x4_bytes = |xs: &[[u16; 4]]| -> Vec<u8> {
        let mut b = Vec::with_capacity(xs.len() * 8);
        for p in xs {
            for u in p {
                b.extend_from_slice(&u.to_le_bytes());
            }
        }
        b
    };
    let u16_bytes = |xs: &[u16]| -> Vec<u8> {
        let mut b = Vec::with_capacity(xs.len() * 2);
        for u in xs {
            b.extend_from_slice(&u.to_le_bytes());
        }
        b
    };

    let bv_pos = push_slice(&mut bin, &mut views, &f32_bytes(&positions));
    let bv_norm = push_slice(&mut bin, &mut views, &f32_bytes(&normals));
    let bv_joints = push_slice(&mut bin, &mut views, &u16x4_bytes(&joints));
    let bv_weights = push_slice(&mut bin, &mut views, &f32x4_bytes(&weights));
    let bv_idx = push_slice(&mut bin, &mut views, &u16_bytes(&indices));

    let mut ibms = Vec::with_capacity(joint_count * 64);
    for _ in 0..joint_count {
        for f in [
            1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            ibms.extend_from_slice(&f.to_le_bytes());
        }
    }
    let bv_ibm = push_slice(&mut bin, &mut views, &ibms);

    let mut morph_bvs = Vec::new();
    for t in 0..3 {
        let bp = push_slice(&mut bin, &mut views, &f32_bytes(&morph_pos[t]));
        let bn = push_slice(&mut bin, &mut views, &f32_bytes(&morph_norm[t]));
        morph_bvs.push((bp, bn));
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let bv_json: Vec<String> = views
        .iter()
        .map(|(off, len)| format!(r#"{{"buffer":0,"byteOffset":{off},"byteLength":{len}}}"#))
        .collect();
    let mut accs = vec![
        format!(
            r#"{{"bufferView":{bv_pos},"componentType":5126,"count":{vcount},"type":"VEC3","min":[-0.7,-0.2,0],"max":[0.7,1.2,0]}}"#
        ),
        format!(r#"{{"bufferView":{bv_norm},"componentType":5126,"count":{vcount},"type":"VEC3"}}"#),
        format!(
            r#"{{"bufferView":{bv_joints},"componentType":5123,"count":{vcount},"type":"VEC4"}}"#
        ),
        format!(
            r#"{{"bufferView":{bv_weights},"componentType":5126,"count":{vcount},"type":"VEC4"}}"#
        ),
        format!(
            r#"{{"bufferView":{bv_idx},"componentType":5123,"count":{},"type":"SCALAR"}}"#,
            indices.len()
        ),
        format!(
            r#"{{"bufferView":{bv_ibm},"componentType":5126,"count":{joint_count},"type":"MAT4"}}"#
        ),
    ];
    let mut targets_json = Vec::new();
    for (bp, bn) in morph_bvs {
        let ap = accs.len();
        accs.push(format!(
            r#"{{"bufferView":{bp},"componentType":5126,"count":{vcount},"type":"VEC3"}}"#
        ));
        let an = accs.len();
        accs.push(format!(
            r#"{{"bufferView":{bn},"componentType":5126,"count":{vcount},"type":"VEC3"}}"#
        ));
        targets_json.push(format!(r#"{{"POSITION":{ap},"NORMAL":{an}}}"#));
    }

    let mut nodes_json = vec![r#"{"name":"mesh","mesh":0,"skin":0}"#.to_owned()];
    let mut scene_nodes = vec!["0".to_owned()];
    if add_second_rest_variant {
        // Second node shares mesh 0 + skin 0 with DISTINCT non-zero rest weights
        // so `bake_scene` emits a second `BakedMesh` (`mesh_index = 1`) that
        // receives identical sampled morph weights via `setMorphWeight`.
        nodes_json.push(
            r#"{"name":"mesh_var","mesh":0,"skin":0,"weights":[0.6,-0.3,0.2],"translation":[0.35,0.0,0.0]}"#
                .to_owned(),
        );
        scene_nodes.push("1".to_owned());
    }
    let joint_base = nodes_json.len();
    let mut joint_indices = Vec::new();
    for j in 0..joint_count {
        let node_idx = joint_base + j;
        joint_indices.push(node_idx.to_string());
        nodes_json.push(format!(r#"{{"name":"j{j}"}}"#));
    }

    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.85,0.45,0.25,1.0],"metallicFactor":0.15,"roughnessFactor":0.55}}}}],"meshes":[{{"weights":[0,0,0],"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"JOINTS_0":2,"WEIGHTS_0":3}},"indices":4,"material":0,"targets":[{}]}}]}}],"skins":[{{"joints":[{}],"inverseBindMatrices":5}}],"nodes":[{}],"scenes":[{{"nodes":[{}]}}],"scene":0}}"#,
        bin.len(),
        bv_json.join(","),
        accs.join(","),
        targets_json.join(","),
        joint_indices.join(","),
        nodes_json.join(","),
        scene_nodes.join(","),
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

fn render_deformed_scene_on_metal(
    glb_bytes: &[u8],
    apply_deform: bool,
    custom_wgsl: Option<&str>,
    with_shadow_ground: bool,
) -> (Vec<u8>, bool) {
    const W: u32 = 128;
    const H: u32 = 128;

    let script_src = format!(
        r#"
return function(scene)
    scene.camera:setPosition(vector.create(0.0, 0.7, 3.2))
    scene.camera:lookAt(vector.create(0.0, 0.35, 0.0))
    scene.camera:perspective(45, 0.1, 50)
    scene:addLight({{
        kind = "directional",
        direction = vector.create(-0.25, -0.85, -0.5),
        intensity = 2.0,
        castShadow = {cast_shadow},
    }})
    local subject = scene:spawn(scene:model("subject.glb"), {{
        normalize = false,
        castShadow = {cast_shadow},
        receiveShadow = {cast_shadow},
    }})
    {mat_line}
    {deform_lines}
    {ground_lines}
    return {{
        advance = function() return false end,
    }}
end
"#,
        cast_shadow = if with_shadow_ground { "true" } else { "false" },
        mat_line = if custom_wgsl.is_some() {
            r#"subject:setMaterial(scene:material("custom.wgsl"))"#
        } else {
            ""
        },
        deform_lines = if apply_deform {
            r#"
    subject:setMorphWeight(0, 0.85)
    subject:setMorphWeight(1, 0.55)
    subject:setMorphWeight(2, -0.35)
    subject:setBoneRotation("j1", Quat.fromAxisAngle(vector.create(0, 0, 1), 0.45))
    subject:setBoneRotation("j2", Quat.fromAxisAngle(vector.create(1, 0, 0), 0.55))
"#
        } else {
            ""
        },
        ground_lines = if with_shadow_ground {
            r#"
    local ground = scene:spawn(Mesh3D.plane(6.0, 6.0), {{
        position = vector.create(0.0, -0.55, 0.0),
        castShadow = false,
        receiveShadow = true,
    }})
"#
        } else {
            ""
        },
    );

    let bc = compile_script_asset(&script_src).expect("compile Luau scene script");
    let mut scene = Scene::with_size(W as f32, H as f32);
    scene.register_script_bytecode(1, "scene.luau", bc);
    let model_id = 10u32;
    scene
        .register_model3d_asset(model_id, "subject.glb", glb_bytes)
        .expect("register subject.glb");
    if let Some(wgsl) = custom_wgsl {
        let rstb = compile_hook_shader_asset(
            wgsl,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Quad,
        )
        .expect("compile Material3D shader");
        #[allow(unsafe_code)]
        let prov = unsafe {
            GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(&rstb)
                .expect("verified provenance")
        };
        scene
            .register_shader_asset_with_provenance(20, "custom.wgsl", rstb, Some(prov))
            .expect("register custom.wgsl");
    }

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, W as f32);
    b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, H as f32);
    b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
    b.set_number(ObjectRef::Id(3), PROP_SCENE3D_EXPOSURE, 1.0);
    b.set_unsigned(
        ObjectRef::Id(3),
        PROP_SCENE3D_SHADOW_MODE,
        if with_shadow_ground { 2 } else { 0 },
    );
    b.create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None);
    b.set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1);
    b.set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, W as f32);
    b.set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1);
    b.set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, H as f32);
    scene.apply_command_buffer(&b.finish()).expect("apply nxcb");

    let mut factory = NativeMetalFactory::new(W, H).expect("live Apple Metal factory");
    let _ = scene.step(1.0 / 60.0);

    factory.begin_frame_command_batch();
    let ore_open = factory
        .begin_batch_ore_frame()
        .expect("begin ORE frame batch");
    let mut frame = factory.begin_frame(0xff14_1924).expect("begin Metal frame");
    let _ = scene.draw(&mut frame, &mut factory);
    if ore_open {
        factory.end_batch_ore_frame();
    }
    let pixels = frame
        .finish()
        .expect("Metal GPU render + RGBA8 pixel readback");
    if let Some(entry) = scene.scene3d.entry(nux::engine::id::Scene3dId(0)) {
        assert!(
            entry.last_error.is_none(),
            "Scene3D runtime/GPU error: {:?}",
            entry.last_error
        );
        assert!(entry.draw_count >= 1, "Scene3D must have drawn at least once");
    }

    let used_gpu_deform = scene
        .scene3d
        .debug_model_prim_gpu_deform_cached(model_id, 0);
    (pixels, used_gpu_deform)
}

fn assert_metal_pixel_parity(
    label: &str,
    gpu: &[u8],
    cpu_ref: &[u8],
    max_mean_diff: f64,
    min_within_2_pct: f64,
) {
    assert_eq!(gpu.len(), cpu_ref.len(), "{label}: buffer length mismatch");
    let mut total_abs: u64 = 0;
    let mut close_pixels: usize = 0;
    let mut non_bg_pixels: usize = 0;
    let pixel_count = gpu.len() / 4;
    for (gp, cp) in gpu.as_chunks::<4>().0.iter().zip(cpu_ref.as_chunks::<4>().0.iter()) {
        let max_ch_diff = (0..4)
            .map(|c| (gp[c] as i32 - cp[c] as i32).unsigned_abs())
            .max()
            .unwrap();
        for c in 0..4 {
            total_abs += (gp[c] as i32 - cp[c] as i32).unsigned_abs() as u64;
        }
        if max_ch_diff <= 2 {
            close_pixels += 1;
        }
        if gp[0] > 30 || gp[1] > 35 || gp[2] > 45 {
            non_bg_pixels += 1;
        }
    }
    let mean_diff = total_abs as f64 / (gpu.len() as f64);
    let close_pct = (close_pixels as f64 / pixel_count as f64) * 100.0;
    eprintln!(
        "METAL PARITY [{label}]: non_bg={non_bg_pixels}, mean_abs_diff={mean_diff:.4}/255, within_2={close_pct:.2}%"
    );
    assert!(
        non_bg_pixels > 200,
        "{label}: rendered frame appears blank (only {non_bg_pixels} non-background pixels)"
    );
    assert!(
        mean_diff <= max_mean_diff && close_pct >= min_within_2_pct,
        "{label}: GPU vs CPU-baked pixel mismatch (mean_abs_diff={mean_diff:.4}/255, within_2={close_pct:.2}%)"
    );
}

#[test]
fn metal_gpu_skinning_and_morph_render_parity_pbr_shadow_and_custom_material3d() {
    let glb_gpu = build_skinned_morphed_glb(4);
    let glb_cpu_oracle = build_skinned_morphed_glb(130); // > MAX_GPU_SKIN_JOINTS -> CPU bake_deformed_stream

    // 1a. Built-in PBR (no shadow): GPU vertices & cofactor normals must match CPU reference ~100%!
    let (pbr_ns_gpu, gpu_ns_flag) = render_deformed_scene_on_metal(&glb_gpu, true, None, false);
    let (pbr_ns_cpu, cpu_ns_flag) =
        render_deformed_scene_on_metal(&glb_cpu_oracle, true, None, false);
    assert!(gpu_ns_flag, "4-joint GLB must execute on GPU vs_main_deformed");
    assert!(!cpu_ns_flag, "130-joint GLB must fall back to CPU bake_deformed_stream");
    assert_metal_pixel_parity("Builtin PBR (no shadow)", &pbr_ns_gpu, &pbr_ns_cpu, 0.05, 99.8);

    // 1b. Built-in PBR + Directional Shadow (`vs_main_deformed` in BOTH color + shadow passes!).
    //     Conservative O(joints+morphs) shadow-frustum bounds slightly shift the 2x2 PCF
    //     shadow-map texel grid along the silhouette boundary (~1.5% boundary pixels).
    let (pbr_gpu, gpu_flag) = render_deformed_scene_on_metal(&glb_gpu, true, None, true);
    let (pbr_cpu, cpu_flag) = render_deformed_scene_on_metal(&glb_cpu_oracle, true, None, true);
    assert!(gpu_flag, "4-joint GLB must execute on GPU vs_main_deformed");
    assert!(!cpu_flag, "130-joint GLB must fall back to CPU bake_deformed_stream");
    assert_metal_pixel_parity("Builtin PBR + Directional Shadow", &pbr_gpu, &pbr_cpu, 0.25, 97.5);

    // Prove deformation visibly moved geometry & shadow vs undeformed rest pose!
    let (pbr_rest, rest_gpu_flag) = render_deformed_scene_on_metal(&glb_gpu, false, None, true);
    assert!(!rest_gpu_flag, "rest-pose static model must not allocate GPU deform buffers");
    let rest_diff_pixels = pbr_gpu
        .as_chunks::<4>()
        .0
        .iter()
        .zip(pbr_rest.as_chunks::<4>().0.iter())
        .filter(|(a, b)| (0..3).any(|c| (a[c] as i32 - b[c] as i32).abs() > 12))
        .count();
    assert!(
        rest_diff_pixels > 250,
        "GPU-deformed render must visibly differ from rest pose (changed pixels={rest_diff_pixels})"
    );

    // 2. Custom Material3D WITHOUT `vs_material` (thermal-hand-3d pattern)
    let (thermal_gpu, t_gpu_flag) =
        render_deformed_scene_on_metal(&glb_gpu, true, Some(THERMAL_NO_VS_WGSL), false);
    let (thermal_cpu, t_cpu_flag) =
        render_deformed_scene_on_metal(&glb_cpu_oracle, true, Some(THERMAL_NO_VS_WGSL), false);
    assert!(t_gpu_flag, "custom Material3D without vs_material must use GPU vs_main_deformed");
    assert!(!t_cpu_flag);
    assert_metal_pixel_parity(
        "Custom Material3D (no vs_material)",
        &thermal_gpu,
        &thermal_cpu,
        0.05,
        99.8,
    );

    // 3. Custom Material3D WITH `vs_material` (morph + skinning run BEFORE user `vs_material`!)
    let (disp_gpu, d_gpu_flag) =
        render_deformed_scene_on_metal(&glb_gpu, true, Some(DISPLACED_WITH_VS_WGSL), false);
    let (disp_cpu, d_cpu_flag) =
        render_deformed_scene_on_metal(&glb_cpu_oracle, true, Some(DISPLACED_WITH_VS_WGSL), false);
    assert!(d_gpu_flag, "custom Material3D with vs_material must use GPU vs_main_deformed");
    assert!(!d_cpu_flag);
    assert_metal_pixel_parity(
        "Custom Material3D (with vs_material)",
        &disp_gpu,
        &disp_cpu,
        0.05,
        99.8,
    );

    // 4. Shared mesh with TWO nodes having distinct rest morph weights receiving
    //    identical sampled morph overrides: BOTH baked mesh variants must initialize
    //    GPU deformation resources and match CPU oracle 100%!
    let glb_two_var_gpu = build_skinned_morphed_glb_ex(4, true);
    let glb_two_var_cpu = build_skinned_morphed_glb_ex(130, true);
    let (tv_gpu, tv_gpu_flag) =
        render_deformed_scene_on_metal(&glb_two_var_gpu, true, None, false);
    let (tv_cpu, tv_cpu_flag) =
        render_deformed_scene_on_metal(&glb_two_var_cpu, true, None, false);
    assert!(tv_gpu_flag, "shared multi-variant GLB must execute on GPU vs_main_deformed");
    assert!(!tv_cpu_flag);
    assert_metal_pixel_parity(
        "Shared Mesh Multi-Rest-Weight Variants",
        &tv_gpu,
        &tv_cpu,
        0.05,
        99.8,
    );
}
