//! Pure-Rust, zero-FFI, memory-budgeted glTF 2.0 / GLB parser, scene
//! flattener, pose evaluator, and orbit math shared by `nux-engine` and the
//! Primer editor.

#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::unwrap_in_result
    )
)]

mod accessor;
pub mod bake;
mod budget;
mod container;
mod draw_list;
mod error;
pub mod math;
mod model;
pub mod orbit;
pub mod pose;
pub mod primitive;
pub mod quat;
#[cfg(test)]
mod rstb_slice;
mod schema;
pub mod spatial;

use budget::Budget;
pub use error::ReadError;
pub use model::{
    AlphaMode, Animation, AnimationPath, AnimationSampler, Bounds, Channel, DEFAULT_MATERIAL,
    DEFAULT_SAMPLER, Draw, Filter, Image, ImageFormat, Influences, Interpolation,
    MAX_MORPH_TARGETS_PER_PRIMITIVE, Material, Mesh, Model, MorphTarget, Node, Primitive, Sampler,
    Skin, SkipReason, SkippedPrimitive, Texture, TextureRef, TextureTransform, Transform, Wrap,
};
pub use pose::{MorphWeightOverride, Pose, evaluate_with_morph_overrides, evaluate_with_overrides};
pub use primitive::{
    MAX_PROCEDURAL_INDICES, MAX_PROCEDURAL_VERTICES, build_box, build_capsule, build_cylinder,
    build_from_data, build_plane, build_sphere, compute_mesh_bounds, pack_baked_mesh_bytes,
    recompute_mesh_normals,
};
pub use quat::Quat;
pub use spatial::{
    aabb_overlap, invert_mat4, look_at_matrix, ortho_matrix, perspective_matrix, ray_aabb,
    ray_obb_local, ray_sphere, ray_triangle_mt, screen_to_ray, sphere_aabb_overlap, transform_aabb,
    world_to_screen,
};

const PBR_SHADER_RSTB_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/model3d_pbr.rstb.deflate"));
const SCENE3D_PBR_SHADER_RSTB_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/scene3d_pbr.rstb.deflate"));
const SCENE3D_SHADOW_SHADER_RSTB_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/scene3d_shadow.rstb.deflate"));

#[cfg(any(test, feature = "raw-shader-fixtures"))]
#[doc(hidden)]
pub const RAW_MODEL3D_PBR_RSTB: &[u8] = include_bytes!("../shaders/model3d_pbr.rstb");
#[cfg(any(test, feature = "raw-shader-fixtures"))]
#[doc(hidden)]
pub const RAW_SCENE3D_PBR_RSTB: &[u8] = include_bytes!("../shaders/scene3d_pbr.rstb");
#[cfg(any(test, feature = "raw-shader-fixtures"))]
#[doc(hidden)]
pub const RAW_SCENE3D_SHADOW_RSTB: &[u8] = include_bytes!("../shaders/scene3d_shadow.rstb");

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    any(
        feature = "builtin-shaders-all",
        all(
            not(target_arch = "wasm32"),
            any(
                feature = "builtin-shaders-wgsl",
                all(target_os = "ios", feature = "builtin-shaders-spirv"),
                all(not(target_os = "ios"), not(target_os = "android"))
            )
        )
    )
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "all";

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    feature = "builtin-shaders-wgsl",
    not(feature = "builtin-shaders-glsl")
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "web_wgsl";

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    feature = "builtin-shaders-glsl",
    not(feature = "builtin-shaders-wgsl")
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "web_glsl";

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    any(
        all(feature = "builtin-shaders-wgsl", feature = "builtin-shaders-glsl"),
        all(
            not(feature = "builtin-shaders-wgsl"),
            not(feature = "builtin-shaders-glsl")
        )
    )
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "web";

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    not(feature = "builtin-shaders-all"),
    not(feature = "builtin-shaders-wgsl"),
    not(feature = "builtin-shaders-spirv"),
    not(target_arch = "wasm32"),
    target_os = "ios"
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "apple_metal";

#[cfg(all(
    any(test, feature = "raw-shader-fixtures"),
    not(feature = "builtin-shaders-all"),
    not(feature = "builtin-shaders-wgsl"),
    not(target_arch = "wasm32"),
    target_os = "android"
))]
#[doc(hidden)]
pub const EMBEDDED_SHADER_PROFILE: &str = "android_vulkan";

fn inflate_builtin_rstb(
    cache: &'static std::sync::OnceLock<Box<[u8]>>,
    compressed: &[u8],
) -> &'static [u8] {
    cache
        .get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec(compressed)
                .map(Vec::into_boxed_slice)
                .unwrap_or_default()
        })
        .as_ref()
}

/// Built-in 4-backend glTF 2.0 metallic-roughness PBR shader precompiled into
/// RSTB v4 (WebGPU WGSL, WebGL2 GLSL, Apple Metal MSL, Android Vulkan SPIR-V).
pub fn pbr_shader_rstb() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    inflate_builtin_rstb(&BYTES, PBR_SHADER_RSTB_DEFLATE)
}

/// Built-in 4-backend `<scene3d>` PBR shader (supports `vs_main` + GPU-instanced
/// `vs_main_instanced`, 4 dynamic lights, and 24-bit directional shadow map PCF).
pub fn scene3d_pbr_shader_rstb() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    inflate_builtin_rstb(&BYTES, SCENE3D_PBR_SHADER_RSTB_DEFLATE)
}

/// Built-in 4-backend `<scene3d>` directional shadow depth-pack shader
/// (supports `vs_main` + GPU-instanced `vs_main_instanced`).
pub fn scene3d_shadow_shader_rstb() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    inflate_builtin_rstb(&BYTES, SCENE3D_SHADOW_SHADER_RSTB_DEFLATE)
}

/// Reads a binary glTF (`.glb`) or self-contained `.gltf` (with embedded `data:` URIs).
pub fn read(bytes: &[u8]) -> Result<Model, ReadError> {
    read_within(bytes, &Budget::for_file(bytes.len()))
}

/// Extracts the deduplicated raw encoded texture images (`PNG` / `JPEG`)
/// referenced by a binary glTF (`.glb`) or self-contained `.gltf` payload in
/// the exact index order used by [`Model::images`] and
/// [`bake::try_bake_model_with_images`], without decoding pixel data or
/// unpacking mesh geometry/animation accessors.
///
/// Browser WASM hosts can pass each returned [`Image::bytes`] slice to
/// `createImageBitmap`, then supply the resulting straight-alpha RGBA8
/// [`bake::DecodedTextureImage`] list to [`bake::try_bake_model_with_images`]
/// or `BakedModel3d::from_glb_with_images` even when `software-decoders` is
/// disabled.
pub fn extract_encoded_images(bytes: &[u8]) -> Result<Vec<Image>, ReadError> {
    extract_encoded_images_within(bytes, &Budget::for_file(bytes.len()))
}

fn extract_encoded_images_within(bytes: &[u8], budget: &Budget) -> Result<Vec<Image>, ReadError> {
    let container = container::open(bytes)?;
    let head: schema::Head = parse(container.json, budget)?;
    model::check_asset(head.asset.as_ref())?;
    budget.charge(Some(container.json.len()))?;
    let document: schema::Document = parse(container.json, budget)?;
    model::check_required_extensions(&document)?;
    let buffers = container::buffers(&document, container.bin, budget)?;
    let accessors = accessor::Accessors::new(&document, &buffers, budget);
    let (_textures, images) = model::textures(&document, &accessors)?;
    Ok(images)
}

fn read_within(bytes: &[u8], budget: &Budget) -> Result<Model, ReadError> {
    let container = container::open(bytes)?;
    let head: schema::Head = parse(container.json, budget)?;
    model::check_asset(head.asset.as_ref())?;
    budget.charge(Some(container.json.len()))?;
    let document: schema::Document = parse(container.json, budget)?;
    model::check_required_extensions(&document)?;
    let buffers = container::buffers(&document, container.bin, budget)?;
    let accessors = accessor::Accessors::new(&document, &buffers, budget);
    let built = model::build(&document, &accessors)?;
    let mut model = Model {
        meshes: built.meshes,
        materials: built.materials,
        textures: built.textures,
        images: built.images,
        nodes: built.nodes,
        scene: built.scene,
        skins: built.skins,
        animations: built.animations,
        draws: Vec::new(),
        bounds: Bounds::EMPTY,
        skipped: built.skipped,
        order: built.order,
    };
    (model.draws, model.bounds) = draw_list::flatten(&model, budget)?;
    Ok(model)
}

fn parse<T: serde::de::DeserializeOwned>(json: &[u8], budget: &Budget) -> Result<T, ReadError> {
    let text = std::str::from_utf8(json)
        .map_err(|_| ReadError::damaged("its description is not valid JSON"))?;
    budget
        .parsing(|| serde_json::from_str(text))?
        .map_err(|error| match error.classify() {
            serde_json::error::Category::Data => {
                ReadError::damaged("its description does not follow glTF 2.0")
            }
            _ => ReadError::damaged("its description is not valid JSON"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_rstb_bundles_inflate_losslessly() {
        let bundles = [
            ("model3d_pbr.rstb", pbr_shader_rstb(), RAW_MODEL3D_PBR_RSTB),
            (
                "scene3d_pbr.rstb",
                scene3d_pbr_shader_rstb(),
                RAW_SCENE3D_PBR_RSTB,
            ),
            (
                "scene3d_shadow.rstb",
                scene3d_shadow_shader_rstb(),
                RAW_SCENE3D_SHADOW_RSTB,
            ),
        ];
        for (name, embedded, raw) in bundles {
            if EMBEDDED_SHADER_PROFILE == "all" {
                assert_eq!(
                    embedded, raw,
                    "{name} should inflate identically to raw RSTB"
                );
            } else {
                let profile = match EMBEDDED_SHADER_PROFILE {
                    "web" => rstb_slice::TargetProfile::Web,
                    "web_wgsl" => rstb_slice::TargetProfile::WebWgsl,
                    "web_glsl" => rstb_slice::TargetProfile::WebGlsl,
                    "apple_metal" => rstb_slice::TargetProfile::AppleMetal,
                    "android_vulkan" => rstb_slice::TargetProfile::AndroidVulkan,
                    other => panic!("unexpected EMBEDDED_SHADER_PROFILE {other}"),
                };
                assert_eq!(
                    embedded,
                    rstb_slice::slice_enveloped_rstb(raw, profile, name).as_slice(),
                    "{name} should match build-time target slice"
                );
            }
            // Exercise build-time slicing across all profiles on every host.
            assert_eq!(
                rstb_slice::slice_enveloped_rstb(raw, rstb_slice::TargetProfile::All, name),
                raw
            );
            for (profile, expected_targets) in [
                (
                    rstb_slice::TargetProfile::Web,
                    &[0u8, 16, 1, 11, 14, 15][..],
                ),
                (rstb_slice::TargetProfile::WebWgsl, &[0u8, 16][..]),
                (rstb_slice::TargetProfile::WebGlsl, &[1u8, 11, 14, 15][..]),
                (rstb_slice::TargetProfile::AppleMetal, &[2u8, 10][..]),
                (rstb_slice::TargetProfile::AndroidVulkan, &[5u8, 13][..]),
            ] {
                let sliced = rstb_slice::slice_enveloped_rstb(raw, profile, name);
                assert!(sliced.len() >= 9 && sliced.len() < raw.len());
                assert_eq!(sliced[0], 0);
                let vcnt = usize::from(sliced[7]);
                let targets: Vec<u8> = (0..vcnt).map(|i| sliced[9 + i * 9]).collect();
                assert_eq!(
                    targets.as_slice(),
                    expected_targets,
                    "{name} {profile:?} targets mismatch"
                );
            }
        }
    }

    fn build_minimal_triangle_glb() -> Vec<u8> {
        // 3 vertices (f32x3 = 36 bytes)
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes()); // JSON
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes()); // BIN
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn parses_minimal_triangle_glb_and_computes_bounds() {
        let glb = build_minimal_triangle_glb();
        let model = read(&glb).expect("valid GLB");
        assert_eq!(model.meshes.len(), 1);
        assert_eq!(model.draws.len(), 1);
        assert!(!model.bounds.is_empty());
        assert_eq!(model.bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(model.bounds.max, [1.0, 1.0, 0.0]);
    }

    #[test]
    fn rejects_non_gltf_garbage() {
        assert!(read(b"not a glb").is_err());
    }

    #[test]
    fn morph_target_deltas_are_charged_against_read_budget() {
        // 63 vertices (21 triangles, 63 * 12 = 756 bytes per VEC3) + 8 morph targets.
        let vertex_count = 63usize;
        let mut bin = Vec::new();
        for i in 0..vertex_count {
            for f in [i as f32, 0.0f32, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        let pos_len = bin.len();
        let mut bv_entries = vec![format!(
            r#"{{"buffer":0,"byteOffset":0,"byteLength":{pos_len}}}"#
        )];
        let mut acc_entries = vec![format!(
            r#"{{"bufferView":0,"componentType":5126,"count":{vertex_count},"type":"VEC3"}}"#
        )];
        let mut target_entries = Vec::new();
        for t in 0..8 {
            let off_p = bin.len();
            for _ in 0..vertex_count {
                for f in [0.0f32, 1.0 + t as f32 * 0.1, 0.0] {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            let bv_p = bv_entries.len();
            bv_entries.push(format!(
                r#"{{"buffer":0,"byteOffset":{off_p},"byteLength":{pos_len}}}"#
            ));
            let acc_p = acc_entries.len();
            acc_entries.push(format!(
                r#"{{"bufferView":{bv_p},"componentType":5126,"count":{vertex_count},"type":"VEC3"}}"#
            ));
            target_entries.push(format!(r#"{{"POSITION":{acc_p}}}"#));
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{}]}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len(),
            bv_entries.join(","),
            acc_entries.join(","),
            target_entries.join(","),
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

        // Measure exact budget cost of the morphed GLB, then verify 1 byte less fails with TooLarge.
        let probe_limit = 1 << 20;
        let probe = Budget::new(probe_limit);
        let model = read_within(&glb, &probe).expect("generous budget succeeds");
        assert_eq!(model.meshes[0].primitives[0].morph_target_count(), 8);
        let exact_cost = probe_limit - probe.remaining();
        assert!(
            exact_cost >= 8 * pos_len,
            "morph target delta buffers must be charged against Budget (cost={exact_cost})"
        );
        let short = Budget::new(exact_cost - 1);
        assert_eq!(read_within(&glb, &short), Err(ReadError::TooLarge));
    }
}
