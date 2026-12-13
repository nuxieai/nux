//! Pure-Rust, zero-FFI, memory-budgeted glTF 2.0 / GLB parser, scene
//! flattener, pose evaluator, and orbit math shared by `nux-engine` and the
//! Primer editor.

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
mod schema;

use budget::Budget;
pub use error::ReadError;
pub use model::{
    AlphaMode, Animation, AnimationPath, AnimationSampler, Bounds, Channel, DEFAULT_MATERIAL,
    DEFAULT_SAMPLER, Draw, Filter, Image, ImageFormat, Influences, Interpolation, Material, Mesh,
    Model, Node, Primitive, Sampler, Skin, SkipReason, SkippedPrimitive, Texture, TextureRef,
    TextureTransform, Transform, Wrap,
};

/// Built-in 4-backend glTF 2.0 metallic-roughness PBR shader precompiled into
/// RSTB v4 (WebGPU WGSL, WebGL2 GLSL, Apple Metal MSL, Android Vulkan SPIR-V).
pub const PBR_SHADER_RSTB: &[u8] = include_bytes!("../shaders/model3d_pbr.rstb");

/// Reads a binary glTF (`.glb`) or self-contained `.gltf` (with embedded `data:` URIs).
pub fn read(bytes: &[u8]) -> Result<Model, ReadError> {
    read_within(bytes, &Budget::for_file(bytes.len()))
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
    budget
        .parsing(|| serde_json::from_slice(json))?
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
}
