//! The part of the glTF 2.0 JSON the reader uses. Unknown keys are ignored,
//! not refused: glTF lets every object carry `extensions` and `extras`, and
//! the reader decides what an extension means by name, not by shape. The
//! properties glTF requires have no default, so a file that leaves one out
//! does not follow glTF 2.0 rather than reading as index 0. Arrays and
//! objects are read as `List` and `Map`, which the read's budget counts.

use super::budget::{List, Map};
use super::json::{JsonError, JsonReader, claim_field, parse_str};

/// An object's extensions, each kept as its validated raw JSON text until read
/// by name.
pub(super) type Extensions = Map<Box<str>>;

fn parse_extensions(r: &mut JsonReader<'_>) -> Result<Extensions, JsonError> {
    r.read_map(JsonReader::read_raw_boxed)
}

fn parse_usize_map(r: &mut JsonReader<'_>) -> Result<Map<usize>, JsonError> {
    r.read_map(JsonReader::read_usize)
}

fn parse_f32_list(r: &mut JsonReader<'_>) -> Result<List<f32>, JsonError> {
    r.read_list(JsonReader::read_f32)
}

pub(super) trait FromJson: Sized {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError>;
}

/// Only the `asset`, read before the rest: a glTF 1.0 description keeps its
/// scenes, nodes and meshes in objects keyed by name, which the glTF 2.0
/// shape below would call damage before the version could be checked.
#[derive(Debug, Default)]
pub(super) struct Head {
    pub asset: Option<Asset>,
}

impl Head {
    pub(super) fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut head = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "asset" => {
                claim_field(&mut seen, 0)?;
                head.asset = r.read_opt(Asset::parse)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(head)
    }
}

#[derive(Debug, Default)]
pub(super) struct Document {
    pub extensions_required: List<String>,
    pub scene: Option<usize>,
    pub scenes: List<Scene>,
    pub nodes: List<Node>,
    pub meshes: List<Mesh>,
    pub accessors: List<Accessor>,
    pub buffer_views: List<BufferView>,
    pub buffers: List<Buffer>,
    pub materials: List<Material>,
    pub textures: List<Texture>,
    pub images: List<Image>,
    pub samplers: List<Sampler>,
    pub skins: List<Skin>,
    pub animations: List<Animation>,
}

impl Document {
    pub(super) fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut doc = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "extensionsRequired" => {
                claim_field(&mut seen, 0)?;
                doc.extensions_required = r.read_list(JsonReader::read_string)?;
                Ok(())
            }
            "scene" => {
                claim_field(&mut seen, 1)?;
                doc.scene = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "scenes" => {
                claim_field(&mut seen, 2)?;
                doc.scenes = r.read_list(Scene::parse)?;
                Ok(())
            }
            "nodes" => {
                claim_field(&mut seen, 3)?;
                doc.nodes = r.read_list(Node::parse)?;
                Ok(())
            }
            "meshes" => {
                claim_field(&mut seen, 4)?;
                doc.meshes = r.read_list(Mesh::parse)?;
                Ok(())
            }
            "accessors" => {
                claim_field(&mut seen, 5)?;
                doc.accessors = r.read_list(Accessor::parse)?;
                Ok(())
            }
            "bufferViews" => {
                claim_field(&mut seen, 6)?;
                doc.buffer_views = r.read_list(BufferView::parse)?;
                Ok(())
            }
            "buffers" => {
                claim_field(&mut seen, 7)?;
                doc.buffers = r.read_list(Buffer::parse)?;
                Ok(())
            }
            "materials" => {
                claim_field(&mut seen, 8)?;
                doc.materials = r.read_list(Material::parse)?;
                Ok(())
            }
            "textures" => {
                claim_field(&mut seen, 9)?;
                doc.textures = r.read_list(Texture::parse)?;
                Ok(())
            }
            "images" => {
                claim_field(&mut seen, 10)?;
                doc.images = r.read_list(Image::parse)?;
                Ok(())
            }
            "samplers" => {
                claim_field(&mut seen, 11)?;
                doc.samplers = r.read_list(Sampler::parse)?;
                Ok(())
            }
            "skins" => {
                claim_field(&mut seen, 12)?;
                doc.skins = r.read_list(Skin::parse)?;
                Ok(())
            }
            "animations" => {
                claim_field(&mut seen, 13)?;
                doc.animations = r.read_list(Animation::parse)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(doc)
    }
}

#[derive(Debug)]
pub(super) struct Asset {
    pub version: String,
    pub min_version: Option<String>,
}

impl Asset {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut version = None;
        let mut min_version = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "version" => {
                claim_field(&mut seen, 0)?;
                version = Some(r.read_string()?);
                Ok(())
            }
            "minVersion" => {
                claim_field(&mut seen, 1)?;
                min_version = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            version: version.ok_or(JsonError::Data)?,
            min_version,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Scene {
    pub nodes: List<usize>,
}

impl Scene {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut scene = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "nodes" => {
                claim_field(&mut seen, 0)?;
                scene.nodes = r.read_list(JsonReader::read_usize)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(scene)
    }
}

#[derive(Debug, Default)]
pub(super) struct Node {
    pub name: Option<String>,
    pub children: List<usize>,
    pub matrix: Option<[f32; 16]>,
    pub translation: Option<[f32; 3]>,
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<[f32; 3]>,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub weights: Option<List<f32>>,
}

impl Node {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut node = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                node.name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "children" => {
                claim_field(&mut seen, 1)?;
                node.children = r.read_list(JsonReader::read_usize)?;
                Ok(())
            }
            "matrix" => {
                claim_field(&mut seen, 2)?;
                node.matrix = r.read_opt(JsonReader::read_f32_array::<16>)?;
                Ok(())
            }
            "translation" => {
                claim_field(&mut seen, 3)?;
                node.translation = r.read_opt(JsonReader::read_f32_array::<3>)?;
                Ok(())
            }
            "rotation" => {
                claim_field(&mut seen, 4)?;
                node.rotation = r.read_opt(JsonReader::read_f32_array::<4>)?;
                Ok(())
            }
            "scale" => {
                claim_field(&mut seen, 5)?;
                node.scale = r.read_opt(JsonReader::read_f32_array::<3>)?;
                Ok(())
            }
            "mesh" => {
                claim_field(&mut seen, 6)?;
                node.mesh = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "skin" => {
                claim_field(&mut seen, 7)?;
                node.skin = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "weights" => {
                claim_field(&mut seen, 8)?;
                node.weights = r.read_opt(parse_f32_list)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(node)
    }
}

#[derive(Debug)]
pub(super) struct Mesh {
    pub name: Option<String>,
    pub primitives: List<Primitive>,
    pub weights: List<f32>,
    pub extras: Option<Box<str>>,
}

impl Mesh {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut name = None;
        let mut primitives = None;
        let mut weights = List::default();
        let mut extras = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "primitives" => {
                claim_field(&mut seen, 1)?;
                primitives = Some(r.read_list(Primitive::parse)?);
                Ok(())
            }
            "weights" => {
                claim_field(&mut seen, 2)?;
                weights = parse_f32_list(r)?;
                Ok(())
            }
            "extras" => {
                claim_field(&mut seen, 3)?;
                extras = r.read_opt(JsonReader::read_raw_boxed)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            name,
            primitives: primitives.ok_or(JsonError::Data)?,
            weights,
            extras,
        })
    }
}

#[derive(Debug)]
pub(super) struct Primitive {
    pub attributes: Map<usize>,
    pub indices: Option<usize>,
    pub material: Option<usize>,
    pub mode: u32,
    pub targets: List<Map<usize>>,
    pub extensions: Extensions,
}

impl Primitive {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut attributes = None;
        let mut indices = None;
        let mut material = None;
        let mut mode = 4u32;
        let mut targets = List::default();
        let mut extensions = Extensions::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "attributes" => {
                claim_field(&mut seen, 0)?;
                attributes = Some(parse_usize_map(r)?);
                Ok(())
            }
            "indices" => {
                claim_field(&mut seen, 1)?;
                indices = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "material" => {
                claim_field(&mut seen, 2)?;
                material = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "mode" => {
                claim_field(&mut seen, 3)?;
                mode = r.read_u32()?;
                Ok(())
            }
            "targets" => {
                claim_field(&mut seen, 4)?;
                targets = r.read_list(parse_usize_map)?;
                Ok(())
            }
            "extensions" => {
                claim_field(&mut seen, 5)?;
                extensions = parse_extensions(r)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            attributes: attributes.ok_or(JsonError::Data)?,
            indices,
            material,
            mode,
            targets,
            extensions,
        })
    }
}

#[derive(Debug)]
pub(super) struct Accessor {
    pub buffer_view: Option<usize>,
    pub byte_offset: usize,
    pub component_type: u32,
    pub normalized: bool,
    pub count: usize,
    pub kind: String,
    pub sparse: Option<Sparse>,
}

impl Accessor {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut buffer_view = None;
        let mut byte_offset = 0usize;
        let mut component_type = None;
        let mut normalized = false;
        let mut count = None;
        let mut kind = None;
        let mut sparse = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "bufferView" => {
                claim_field(&mut seen, 0)?;
                buffer_view = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "byteOffset" => {
                claim_field(&mut seen, 1)?;
                byte_offset = r.read_usize()?;
                Ok(())
            }
            "componentType" => {
                claim_field(&mut seen, 2)?;
                component_type = Some(r.read_u32()?);
                Ok(())
            }
            "normalized" => {
                claim_field(&mut seen, 3)?;
                normalized = r.read_bool()?;
                Ok(())
            }
            "count" => {
                claim_field(&mut seen, 4)?;
                count = Some(r.read_usize()?);
                Ok(())
            }
            "type" => {
                claim_field(&mut seen, 5)?;
                kind = Some(r.read_string()?);
                Ok(())
            }
            "sparse" => {
                claim_field(&mut seen, 6)?;
                sparse = r.read_opt(Sparse::parse)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            buffer_view,
            byte_offset,
            component_type: component_type.ok_or(JsonError::Data)?,
            normalized,
            count: count.ok_or(JsonError::Data)?,
            kind: kind.ok_or(JsonError::Data)?,
            sparse,
        })
    }
}

#[derive(Debug)]
pub(super) struct Sparse {
    pub count: usize,
    pub indices: SparseIndices,
    pub values: SparseValues,
}

impl Sparse {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut count = None;
        let mut indices = None;
        let mut values = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "count" => {
                claim_field(&mut seen, 0)?;
                count = Some(r.read_usize()?);
                Ok(())
            }
            "indices" => {
                claim_field(&mut seen, 1)?;
                indices = Some(SparseIndices::parse(r)?);
                Ok(())
            }
            "values" => {
                claim_field(&mut seen, 2)?;
                values = Some(SparseValues::parse(r)?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            count: count.ok_or(JsonError::Data)?,
            indices: indices.ok_or(JsonError::Data)?,
            values: values.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct SparseIndices {
    pub buffer_view: usize,
    pub byte_offset: usize,
    pub component_type: u32,
}

impl SparseIndices {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut buffer_view = None;
        let mut byte_offset = 0usize;
        let mut component_type = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "bufferView" => {
                claim_field(&mut seen, 0)?;
                buffer_view = Some(r.read_usize()?);
                Ok(())
            }
            "byteOffset" => {
                claim_field(&mut seen, 1)?;
                byte_offset = r.read_usize()?;
                Ok(())
            }
            "componentType" => {
                claim_field(&mut seen, 2)?;
                component_type = Some(r.read_u32()?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            buffer_view: buffer_view.ok_or(JsonError::Data)?,
            byte_offset,
            component_type: component_type.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct SparseValues {
    pub buffer_view: usize,
    pub byte_offset: usize,
}

impl SparseValues {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut buffer_view = None;
        let mut byte_offset = 0usize;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "bufferView" => {
                claim_field(&mut seen, 0)?;
                buffer_view = Some(r.read_usize()?);
                Ok(())
            }
            "byteOffset" => {
                claim_field(&mut seen, 1)?;
                byte_offset = r.read_usize()?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            buffer_view: buffer_view.ok_or(JsonError::Data)?,
            byte_offset,
        })
    }
}

#[derive(Debug)]
pub(super) struct BufferView {
    pub buffer: usize,
    pub byte_offset: usize,
    pub byte_length: usize,
    pub byte_stride: Option<usize>,
    pub extensions: Extensions,
}

impl BufferView {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut buffer = None;
        let mut byte_offset = 0usize;
        let mut byte_length = None;
        let mut byte_stride = None;
        let mut extensions = Extensions::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "buffer" => {
                claim_field(&mut seen, 0)?;
                buffer = Some(r.read_usize()?);
                Ok(())
            }
            "byteOffset" => {
                claim_field(&mut seen, 1)?;
                byte_offset = r.read_usize()?;
                Ok(())
            }
            "byteLength" => {
                claim_field(&mut seen, 2)?;
                byte_length = Some(r.read_usize()?);
                Ok(())
            }
            "byteStride" => {
                claim_field(&mut seen, 3)?;
                byte_stride = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "extensions" => {
                claim_field(&mut seen, 4)?;
                extensions = parse_extensions(r)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            buffer: buffer.ok_or(JsonError::Data)?,
            byte_offset,
            byte_length: byte_length.ok_or(JsonError::Data)?,
            byte_stride,
            extensions,
        })
    }
}

#[derive(Debug)]
pub(super) struct Buffer {
    pub uri: Option<String>,
    pub byte_length: usize,
}

impl Buffer {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut uri = None;
        let mut byte_length = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "uri" => {
                claim_field(&mut seen, 0)?;
                uri = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "byteLength" => {
                claim_field(&mut seen, 1)?;
                byte_length = Some(r.read_usize()?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            uri,
            byte_length: byte_length.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct Material {
    pub name: Option<String>,
    pub pbr_metallic_roughness: MetallicRoughness,
    pub normal_texture: Option<NormalTextureInfo>,
    pub occlusion_texture: Option<OcclusionTextureInfo>,
    pub emissive_texture: Option<TextureInfo>,
    pub emissive_factor: [f32; 3],
    pub alpha_mode: String,
    pub alpha_cutoff: f32,
    pub double_sided: bool,
    pub extensions: Extensions,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: None,
            pbr_metallic_roughness: MetallicRoughness::default(),
            normal_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            emissive_factor: [0.0; 3],
            alpha_mode: "OPAQUE".to_owned(),
            alpha_cutoff: 0.5,
            double_sided: false,
            extensions: Extensions::default(),
        }
    }
}

impl Material {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut mat = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                mat.name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "pbrMetallicRoughness" => {
                claim_field(&mut seen, 1)?;
                mat.pbr_metallic_roughness = MetallicRoughness::parse(r)?;
                Ok(())
            }
            "normalTexture" => {
                claim_field(&mut seen, 2)?;
                mat.normal_texture = r.read_opt(NormalTextureInfo::parse)?;
                Ok(())
            }
            "occlusionTexture" => {
                claim_field(&mut seen, 3)?;
                mat.occlusion_texture = r.read_opt(OcclusionTextureInfo::parse)?;
                Ok(())
            }
            "emissiveTexture" => {
                claim_field(&mut seen, 4)?;
                mat.emissive_texture = r.read_opt(TextureInfo::parse)?;
                Ok(())
            }
            "emissiveFactor" => {
                claim_field(&mut seen, 5)?;
                mat.emissive_factor = r.read_f32_array::<3>()?;
                Ok(())
            }
            "alphaMode" => {
                claim_field(&mut seen, 6)?;
                mat.alpha_mode = r.read_string()?;
                Ok(())
            }
            "alphaCutoff" => {
                claim_field(&mut seen, 7)?;
                mat.alpha_cutoff = r.read_f32()?;
                Ok(())
            }
            "doubleSided" => {
                claim_field(&mut seen, 8)?;
                mat.double_sided = r.read_bool()?;
                Ok(())
            }
            "extensions" => {
                claim_field(&mut seen, 9)?;
                mat.extensions = parse_extensions(r)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(mat)
    }
}

#[derive(Debug)]
pub(super) struct MetallicRoughness {
    pub base_color_factor: [f32; 4],
    pub base_color_texture: Option<TextureInfo>,
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    pub metallic_roughness_texture: Option<TextureInfo>,
}

impl Default for MetallicRoughness {
    fn default() -> Self {
        Self {
            base_color_factor: [1.0; 4],
            base_color_texture: None,
            metallic_factor: 1.0,
            roughness_factor: 1.0,
            metallic_roughness_texture: None,
        }
    }
}

impl MetallicRoughness {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut pbr = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "baseColorFactor" => {
                claim_field(&mut seen, 0)?;
                pbr.base_color_factor = r.read_f32_array::<4>()?;
                Ok(())
            }
            "baseColorTexture" => {
                claim_field(&mut seen, 1)?;
                pbr.base_color_texture = r.read_opt(TextureInfo::parse)?;
                Ok(())
            }
            "metallicFactor" => {
                claim_field(&mut seen, 2)?;
                pbr.metallic_factor = r.read_f32()?;
                Ok(())
            }
            "roughnessFactor" => {
                claim_field(&mut seen, 3)?;
                pbr.roughness_factor = r.read_f32()?;
                Ok(())
            }
            "metallicRoughnessTexture" => {
                claim_field(&mut seen, 4)?;
                pbr.metallic_roughness_texture = r.read_opt(TextureInfo::parse)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(pbr)
    }
}

#[derive(Debug)]
pub(super) struct TextureInfo {
    pub index: usize,
    pub tex_coord: u32,
    pub extensions: Extensions,
}

#[derive(Debug)]
pub(super) struct NormalTextureInfo {
    pub index: usize,
    pub tex_coord: u32,
    pub scale: f32,
    pub extensions: Extensions,
}

#[derive(Debug)]
pub(super) struct OcclusionTextureInfo {
    pub index: usize,
    pub tex_coord: u32,
    pub strength: f32,
    pub extensions: Extensions,
}

fn parse_texture_info_common(
    r: &mut JsonReader<'_>,
    extra_field: Option<&str>,
) -> Result<(usize, u32, f32, Extensions), JsonError> {
    let mut index = None;
    let mut tex_coord = 0u32;
    let mut factor = 1.0f32;
    let mut extensions = Extensions::default();
    let mut seen = 0u32;
    r.read_object(&mut |r, key| match key {
        "index" => {
            claim_field(&mut seen, 0)?;
            index = Some(r.read_usize()?);
            Ok(())
        }
        "texCoord" => {
            claim_field(&mut seen, 1)?;
            tex_coord = r.read_u32()?;
            Ok(())
        }
        "extensions" => {
            claim_field(&mut seen, 2)?;
            extensions = parse_extensions(r)?;
            Ok(())
        }
        other if extra_field == Some(other) => {
            claim_field(&mut seen, 3)?;
            factor = r.read_f32()?;
            Ok(())
        }
        _ => r.skip_value(),
    })?;
    Ok((index.ok_or(JsonError::Data)?, tex_coord, factor, extensions))
}

impl TextureInfo {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let (index, tex_coord, _, extensions) = parse_texture_info_common(r, None)?;
        Ok(Self {
            index,
            tex_coord,
            extensions,
        })
    }
}

impl NormalTextureInfo {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let (index, tex_coord, scale, extensions) = parse_texture_info_common(r, Some("scale"))?;
        Ok(Self {
            index,
            tex_coord,
            scale,
            extensions,
        })
    }
}

impl OcclusionTextureInfo {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let (index, tex_coord, strength, extensions) =
            parse_texture_info_common(r, Some("strength"))?;
        Ok(Self {
            index,
            tex_coord,
            strength,
            extensions,
        })
    }
}

#[derive(Debug)]
pub(super) struct TextureTransform {
    pub offset: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub tex_coord: Option<u32>,
}

impl Default for TextureTransform {
    fn default() -> Self {
        Self {
            offset: [0.0; 2],
            rotation: 0.0,
            scale: [1.0; 2],
            tex_coord: None,
        }
    }
}

impl FromJson for TextureTransform {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut t = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "offset" => {
                claim_field(&mut seen, 0)?;
                t.offset = r.read_f32_array::<2>()?;
                Ok(())
            }
            "rotation" => {
                claim_field(&mut seen, 1)?;
                t.rotation = r.read_f32()?;
                Ok(())
            }
            "scale" => {
                claim_field(&mut seen, 2)?;
                t.scale = r.read_f32_array::<2>()?;
                Ok(())
            }
            "texCoord" => {
                claim_field(&mut seen, 3)?;
                t.tex_coord = r.read_opt(JsonReader::read_u32)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(t)
    }
}

#[derive(Debug, Default)]
pub(super) struct EmissiveStrength {
    pub emissive_strength: Option<f32>,
}

impl FromJson for EmissiveStrength {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "emissiveStrength" => {
                claim_field(&mut seen, 0)?;
                out.emissive_strength = r.read_opt(JsonReader::read_f32)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

/// `KHR_materials_clearcoat`'s factors; its textures are not read.
#[derive(Debug, Default)]
pub(super) struct Clearcoat {
    pub clearcoat_factor: f32,
    pub clearcoat_roughness_factor: f32,
}

impl FromJson for Clearcoat {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "clearcoatFactor" => {
                claim_field(&mut seen, 0)?;
                out.clearcoat_factor = r.read_f32()?;
                Ok(())
            }
            "clearcoatRoughnessFactor" => {
                claim_field(&mut seen, 1)?;
                out.clearcoat_roughness_factor = r.read_f32()?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

/// `KHR_materials_specular`'s factors; its textures are not read.
#[derive(Debug)]
pub(super) struct Specular {
    pub specular_factor: f32,
    pub specular_color_factor: [f32; 3],
}

impl Default for Specular {
    fn default() -> Self {
        Self {
            specular_factor: 1.0,
            specular_color_factor: [1.0; 3],
        }
    }
}

impl FromJson for Specular {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "specularFactor" => {
                claim_field(&mut seen, 0)?;
                out.specular_factor = r.read_f32()?;
                Ok(())
            }
            "specularColorFactor" => {
                claim_field(&mut seen, 1)?;
                out.specular_color_factor = r.read_f32_array::<3>()?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

/// `KHR_materials_transmission`'s factor; its texture is not read.
#[derive(Debug, Default)]
pub(super) struct Transmission {
    pub transmission_factor: f32,
}

impl FromJson for Transmission {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "transmissionFactor" => {
                claim_field(&mut seen, 0)?;
                out.transmission_factor = r.read_f32()?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

/// `EXT_texture_webp` texture extension: names the WebP image in `images`.
#[derive(Debug, Default)]
pub(super) struct TextureWebp {
    pub source: Option<usize>,
}

impl FromJson for TextureWebp {
    fn from_json(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "source" => {
                claim_field(&mut seen, 0)?;
                out.source = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

#[derive(Debug, Default)]
pub(super) struct Texture {
    pub sampler: Option<usize>,
    pub source: Option<usize>,
    pub extensions: Extensions,
}

impl Texture {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "sampler" => {
                claim_field(&mut seen, 0)?;
                out.sampler = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "source" => {
                claim_field(&mut seen, 1)?;
                out.source = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "extensions" => {
                claim_field(&mut seen, 2)?;
                out.extensions = parse_extensions(r)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

#[derive(Debug, Default)]
pub(super) struct Image {
    pub name: Option<String>,
    pub uri: Option<String>,
    pub buffer_view: Option<usize>,
}

impl Image {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                out.name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "uri" => {
                claim_field(&mut seen, 1)?;
                out.uri = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "bufferView" => {
                claim_field(&mut seen, 2)?;
                out.buffer_view = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

#[derive(Debug)]
pub(super) struct Sampler {
    pub mag_filter: Option<u32>,
    pub min_filter: Option<u32>,
    pub wrap_s: u32,
    pub wrap_t: u32,
}

impl Default for Sampler {
    fn default() -> Self {
        Self {
            mag_filter: None,
            min_filter: None,
            wrap_s: 10497,
            wrap_t: 10497,
        }
    }
}

impl Sampler {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut out = Self::default();
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "magFilter" => {
                claim_field(&mut seen, 0)?;
                out.mag_filter = r.read_opt(JsonReader::read_u32)?;
                Ok(())
            }
            "minFilter" => {
                claim_field(&mut seen, 1)?;
                out.min_filter = r.read_opt(JsonReader::read_u32)?;
                Ok(())
            }
            "wrapS" => {
                claim_field(&mut seen, 2)?;
                out.wrap_s = r.read_u32()?;
                Ok(())
            }
            "wrapT" => {
                claim_field(&mut seen, 3)?;
                out.wrap_t = r.read_u32()?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(out)
    }
}

#[derive(Debug)]
pub(super) struct Skin {
    pub name: Option<String>,
    pub inverse_bind_matrices: Option<usize>,
    pub joints: List<usize>,
    pub skeleton: Option<usize>,
}

impl Skin {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut name = None;
        let mut inverse_bind_matrices = None;
        let mut joints = None;
        let mut skeleton = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "inverseBindMatrices" => {
                claim_field(&mut seen, 1)?;
                inverse_bind_matrices = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "joints" => {
                claim_field(&mut seen, 2)?;
                joints = Some(r.read_list(JsonReader::read_usize)?);
                Ok(())
            }
            "skeleton" => {
                claim_field(&mut seen, 3)?;
                skeleton = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            name,
            inverse_bind_matrices,
            joints: joints.ok_or(JsonError::Data)?,
            skeleton,
        })
    }
}

#[derive(Debug)]
pub(super) struct Animation {
    pub name: Option<String>,
    pub channels: List<Channel>,
    pub samplers: List<AnimationSampler>,
}

impl Animation {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut name = None;
        let mut channels = None;
        let mut samplers = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "name" => {
                claim_field(&mut seen, 0)?;
                name = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            "channels" => {
                claim_field(&mut seen, 1)?;
                channels = Some(r.read_list(Channel::parse)?);
                Ok(())
            }
            "samplers" => {
                claim_field(&mut seen, 2)?;
                samplers = Some(r.read_list(AnimationSampler::parse)?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            name,
            channels: channels.ok_or(JsonError::Data)?,
            samplers: samplers.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct Channel {
    pub sampler: usize,
    pub target: ChannelTarget,
}

impl Channel {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut sampler = None;
        let mut target = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "sampler" => {
                claim_field(&mut seen, 0)?;
                sampler = Some(r.read_usize()?);
                Ok(())
            }
            "target" => {
                claim_field(&mut seen, 1)?;
                target = Some(ChannelTarget::parse(r)?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            sampler: sampler.ok_or(JsonError::Data)?,
            target: target.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct ChannelTarget {
    pub node: Option<usize>,
    pub path: String,
}

impl ChannelTarget {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut node = None;
        let mut path = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "node" => {
                claim_field(&mut seen, 0)?;
                node = r.read_opt(JsonReader::read_usize)?;
                Ok(())
            }
            "path" => {
                claim_field(&mut seen, 1)?;
                path = Some(r.read_string()?);
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            node,
            path: path.ok_or(JsonError::Data)?,
        })
    }
}

#[derive(Debug)]
pub(super) struct AnimationSampler {
    pub input: usize,
    pub output: usize,
    /// `LINEAR` when absent.
    pub interpolation: Option<String>,
}

impl AnimationSampler {
    fn parse(r: &mut JsonReader<'_>) -> Result<Self, JsonError> {
        let mut input = None;
        let mut output = None;
        let mut interpolation = None;
        let mut seen = 0u32;
        r.read_object(&mut |r, key| match key {
            "input" => {
                claim_field(&mut seen, 0)?;
                input = Some(r.read_usize()?);
                Ok(())
            }
            "output" => {
                claim_field(&mut seen, 1)?;
                output = Some(r.read_usize()?);
                Ok(())
            }
            "interpolation" => {
                claim_field(&mut seen, 2)?;
                interpolation = r.read_opt(JsonReader::read_string)?;
                Ok(())
            }
            _ => r.skip_value(),
        })?;
        Ok(Self {
            input: input.ok_or(JsonError::Data)?,
            output: output.ok_or(JsonError::Data)?,
            interpolation,
        })
    }
}

/// An extension object by name, parsed into `T`; `None` when absent, and
/// when its shape is not what the extension defines (it is then ignored, as
/// an unknown extension would be).
pub(super) fn extension<T: FromJson>(extensions: &Extensions, name: &str) -> Option<T> {
    extensions
        .get(name)
        .and_then(|value| parse_str(value, None, T::from_json).ok())
}

/// An extension object by name, strictly parsed into `T`; `Ok(None)` when
/// absent, and `Err(JsonError)` when present with an invalid shape.
pub(super) fn extension_strict<T: FromJson>(
    extensions: &Extensions,
    name: &str,
) -> Result<Option<T>, JsonError> {
    extensions
        .get(name)
        .map(|value| parse_str(value, None, T::from_json))
        .transpose()
}
