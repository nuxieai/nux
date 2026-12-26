//! The model as plain data, built from the glTF JSON and its accessors, in
//! the shapes the stage uploads: 32-bit float attributes, 16-bit joints and
//! 32-bit indices.
use std::sync::Arc;

use super::accessor::Accessors;
use super::budget::Budget;
use super::container;
use super::error::{ReadError, ReadResult};
use super::json::JsonError;
use super::math::{self, Matrix};
use super::schema::{self, Document};

/// Extensions a file may require that the reader fully reads.
const READ_EXTENSIONS: [&str; 4] = [
    // Integer and normalized attributes, which every accessor read handles.
    "KHR_mesh_quantization",
    "KHR_texture_transform",
    "KHR_materials_emissive_strength",
    WEBP,
];
/// The glTF primitive modes the editor draws; the others are points and
/// lines.
const TRIANGLES: u32 = 4;
const TRIANGLE_STRIP: u32 = 5;
const TRIANGLE_FAN: u32 = 6;

const DRACO: &str = "KHR_draco_mesh_compression";
/// meshopt under its vendor name and its Khronos name.
pub(super) const MESHOPT: [&str; 2] = ["EXT_meshopt_compression", "KHR_meshopt_compression"];
const BASISU: &str = "KHR_texture_basisu";
const WEBP: &str = "EXT_texture_webp";

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    /// Only the images a texture uses, each PNG, JPEG, or WebP.
    pub images: Vec<Image>,
    pub nodes: Vec<Node>,
    /// The default scene's top nodes: the file's `scene`, else its first
    /// scene, else every node without a parent.
    pub scene: Vec<usize>,
    pub skins: Vec<Skin>,
    pub animations: Vec<Animation>,
    /// Every primitive the default scene draws, in scene order.
    pub draws: Vec<Draw>,
    /// The rest box that frames the saved view (spec section 4): the box
    /// around every drawn vertex at rest, in the model's own units, each
    /// placed by its node, or when skinned by its joints.
    pub bounds: Bounds,
    /// Primitives left out because the editor does not draw them.
    pub skipped: Vec<SkippedPrimitive>,
    /// Nodes ordered parent before child.
    pub(super) order: Vec<usize>,
}

/// Maximum number of glTF 2.0 morph targets permitted per primitive/mesh.
pub const MAX_MORPH_TARGETS_PER_PRIMITIVE: usize = 64;

/// One glTF 2.0 morph target carrying per-vertex position, normal, and/or tangent deltas.
#[derive(Clone, Debug, PartialEq)]
pub struct MorphTarget {
    pub positions: Option<Arc<[[f32; 3]]>>,
    pub normals: Option<Arc<[[f32; 3]]>>,
    pub tangents: Option<Arc<[[f32; 3]]>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub name: Option<String>,
    /// The triangle primitives; others are listed in `Model::skipped`, so
    /// a primitive's place here can differ from its place in the file.
    pub primitives: Vec<Primitive>,
    /// Default morph target weights declared on the mesh (empty when omitted).
    pub weights: Vec<f32>,
    /// Cached maximum morph target count across this mesh's primitives.
    pub morph_target_count: usize,
    /// Optional morph target names parsed from glTF `mesh.extras.targetNames`.
    pub morph_target_names: Vec<String>,
}

/// One primitive's vertices and triangles. Primitives that share an
/// accessor share its array (`Arc::ptr_eq`), so the stage can upload it once.
#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    /// Its place among the file mesh's primitives, counting those left out.
    pub index_in_file: usize,
    pub positions: Arc<[[f32; 3]]>,
    pub normals: Option<Arc<[[f32; 3]]>>,
    pub tangents: Option<Arc<[[f32; 4]]>>,
    /// Every set of texture coordinates, `TEXCOORD_0` first.
    pub tex_coords: Vec<Arc<[[f32; 2]]>>,
    /// Vertex colors; a color without alpha reads as opaque.
    pub colors: Option<Arc<[[f32; 4]]>>,
    /// The joints that move each vertex, four to a set. A rig that moves a
    /// vertex by more than four writes more sets (`JOINTS_1` and
    /// `WEIGHTS_1`, and so on); a mesh that is not skinned has none.
    pub influences: Vec<Influences>,
    /// Three per triangle, counter-clockwise front faces; a primitive
    /// without indices gets 0 to n, and strips and fans are unrolled.
    pub indices: Arc<[u32]>,
    pub material: Option<usize>,
    /// Its positions' box, computed from the data rather than trusted from
    /// the accessor's `min` and `max`.
    pub bounds: Bounds,
    /// Decoded glTF 2.0 morph targets (blend shapes) in declaration order.
    pub morph_targets: Vec<MorphTarget>,
}

/// One set of up to four joints per vertex, each with its weight.
#[derive(Clone, Debug, PartialEq)]
pub struct Influences {
    pub joints: Arc<[[u16; 4]]>,
    pub weights: Arc<[[f32; 4]]>,
}

impl Primitive {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn morph_target_count(&self) -> usize {
        self.morph_targets.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkippedPrimitive {
    pub mesh: usize,
    /// Its place among the file mesh's primitives.
    pub index_in_file: usize,
    pub reason: SkipReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Points or lines, by glTF mode number.
    Mode(u32),
    NoPositions,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shape = match self {
            Self::NoPositions => return formatter.write_str("It has no vertex positions."),
            Self::Mode(0) => "points",
            Self::Mode(1 | 2 | 3) => "lines",
            Self::Mode(_) => "an unknown shape",
        };
        write!(
            formatter,
            "It draws {shape}; the editor draws only triangles."
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: Option<String>,
    pub base_color_factor: [f32; 4],
    pub base_color_texture: Option<TextureRef>,
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    /// Roughness in green, metalness in blue.
    pub metallic_roughness_texture: Option<TextureRef>,
    pub normal_texture: Option<TextureRef>,
    pub normal_scale: f32,
    /// Occlusion in red.
    pub occlusion_texture: Option<TextureRef>,
    pub occlusion_strength: f32,
    /// Linear emitted light, with `KHR_materials_emissive_strength` applied.
    pub emissive_factor: [f32; 3],
    pub emissive_texture: Option<TextureRef>,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    /// `KHR_materials_clearcoat`: how strongly a clear coat covers the
    /// surface, and its own roughness.
    pub clearcoat_factor: f32,
    pub clearcoat_roughness_factor: f32,
    /// `KHR_materials_specular`: the strength of a dielectric's reflection
    /// and the color of its reflection face on.
    pub specular_factor: f32,
    pub specular_color_factor: [f32; 3],
    /// `KHR_materials_transmission`: the share of light that passes through
    /// rather than scattering in the surface.
    pub transmission_factor: f32,
}

/// glTF's material for a primitive that names none.
pub const DEFAULT_MATERIAL: Material = Material {
    name: None,
    base_color_factor: [1.0; 4],
    base_color_texture: None,
    metallic_factor: 1.0,
    roughness_factor: 1.0,
    metallic_roughness_texture: None,
    normal_texture: None,
    normal_scale: 1.0,
    occlusion_texture: None,
    occlusion_strength: 1.0,
    emissive_factor: [0.0; 3],
    emissive_texture: None,
    alpha_mode: AlphaMode::Opaque,
    double_sided: false,
    clearcoat_factor: 0.0,
    clearcoat_roughness_factor: 0.0,
    specular_factor: 1.0,
    specular_color_factor: [1.0; 3],
    transmission_factor: 0.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlphaMode {
    Opaque,
    /// Fully opaque at or above `cutoff`, fully clear below.
    Mask {
        cutoff: f32,
    },
    Blend,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureRef {
    pub texture: usize,
    /// Which of a primitive's `tex_coords` it samples. glTF requires every
    /// primitive that uses the material to have that set; one without it
    /// reads coordinate (0, 0) at every vertex, as three.js reads a set the
    /// mesh lacks.
    pub tex_coord: u32,
    pub transform: Option<TextureTransform>,
}

/// `KHR_texture_transform`: coordinates are scaled, then rotated, then
/// offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureTransform {
    pub offset: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Texture {
    pub image: usize,
    pub sampler: Sampler,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub name: Option<String>,
    pub format: ImageFormat,
    /// The encoded file, as stored.
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    WebP,
}

impl ImageFormat {
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::WebP => "image/webp",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sampler {
    pub mag_filter: Filter,
    pub min_filter: Filter,
    /// How to blend between mip levels; `None` samples the full image only.
    pub mipmap_filter: Option<Filter>,
    pub wrap_s: Wrap,
    pub wrap_t: Wrap,
}

/// A texture with no sampler, or a sampler that leaves filtering out, gets
/// repeat wrapping and smooth, mipmapped filtering.
pub const DEFAULT_SAMPLER: Sampler = Sampler {
    mag_filter: Filter::Linear,
    min_filter: Filter::Linear,
    mipmap_filter: Some(Filter::Linear),
    wrap_s: Wrap::Repeat,
    wrap_t: Wrap::Repeat,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    Repeat,
    MirroredRepeat,
    ClampToEdge,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Bone names for poses come from here.
    pub name: Option<String>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub transform: Transform,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    /// Optional per-node morph target weights overriding `Mesh::weights` (glTF 2.0).
    pub weights: Option<Vec<f32>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    Trs {
        translation: [f32; 3],
        /// `[x, y, z, w]`.
        rotation: [f32; 4],
        scale: [f32; 3],
    },
    /// Column-major. glTF forbids animating a node written this way, and
    /// the reader refuses a file that does.
    Matrix(Matrix),
}

impl Transform {
    pub fn matrix(&self) -> Matrix {
        match *self {
            Self::Trs {
                translation,
                rotation,
                scale,
            } => math::trs(translation, rotation, scale),
            Self::Matrix(matrix) => matrix,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: Option<String>,
    /// The joint nodes, in the order a primitive's joint sets count them.
    pub joints: Vec<usize>,
    /// One per joint; identity when the file gives none.
    pub inverse_bind_matrices: Vec<Matrix>,
    /// The skeleton's top node: the file's, or when it names none (Blender
    /// never does), the nearest node above or at every joint.
    pub skeleton: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: Option<String>,
    pub channels: Vec<Channel>,
    pub samplers: Vec<AnimationSampler>,
    /// Seconds to its last key.
    pub duration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    pub sampler: usize,
    pub node: usize,
    pub path: AnimationPath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationPath {
    Translation,
    Rotation,
    Scale,
    /// Morph target weights.
    Weights,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationSampler {
    /// Key times in seconds, never decreasing. Samplers keyed at the same
    /// times share the array.
    pub times: Arc<[f32]>,
    /// `components` values per key; cubic spline keys hold an in-tangent,
    /// the value and an out-tangent, in that order.
    pub values: Arc<[f32]>,
    pub components: usize,
    pub interpolation: Interpolation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Linear,
    Step,
    CubicSpline,
}

/// One primitive as the default scene draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    pub node: usize,
    pub mesh: usize,
    /// Its place in `Mesh::primitives`, which leaves out the skipped ones;
    /// the file's own numbering is `Primitive::index_in_file`.
    pub primitive: usize,
    pub material: Option<usize>,
    /// Where the primitive stands. A skinned draw's is identity: glTF moves
    /// skinned vertices by their joints alone.
    pub world: Matrix,
    pub skin: Option<usize>,
    /// Front faces wind clockwise: the world transform mirrors, or for a
    /// skinned draw, what places most of its vertices at rest (the blend of
    /// their joints' skinning matrices) does.
    pub mirrored: bool,
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds {
    pub const EMPTY: Self = Self {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    pub fn is_empty(&self) -> bool {
        (0..3).any(|axis| self.min[axis] > self.max[axis])
    }

    pub fn include(&mut self, point: [f32; 3]) {
        for axis in 0..3 {
            self.min[axis] = self.min[axis].min(point[axis]);
            self.max[axis] = self.max[axis].max(point[axis]);
        }
    }

    pub fn union(&mut self, other: &Self) {
        if !other.is_empty() {
            self.include(other.min);
            self.include(other.max);
        }
    }

    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|axis| (self.min[axis] + self.max[axis]) * 0.5)
    }

    /// Half the diagonal: the radius of the sphere around the box.
    pub fn radius(&self) -> f32 {
        (0..3)
            .map(|axis| (self.max[axis] - self.min[axis]) * 0.5)
            .map(|half| half * half)
            .sum::<f32>()
            .sqrt()
    }

    pub fn corners(&self) -> [[f32; 3]; 8] {
        std::array::from_fn(|corner| {
            std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    self.min[axis]
                } else {
                    self.max[axis]
                }
            })
        })
    }
}

impl Model {
    pub fn primitive(&self, draw: &Draw) -> &Primitive {
        &self.meshes[draw.mesh].primitives[draw.primitive]
    }

    pub fn material(&self, index: Option<usize>) -> &Material {
        index
            .and_then(|index| self.materials.get(index))
            .unwrap_or(&DEFAULT_MATERIAL)
    }

    /// Each node's placement in the model, from each node's own transform.
    /// Passing the rest transforms gives the model at rest; an animation
    /// passes its posed ones.
    pub fn world_matrices(&self, locals: &[Matrix]) -> Vec<Matrix> {
        let mut worlds = vec![math::IDENTITY; self.nodes.len()];
        for &node in &self.order {
            let local = locals.get(node).copied().unwrap_or(math::IDENTITY);
            worlds[node] = match self.nodes[node].parent {
                Some(parent) => math::multiply(&worlds[parent], &local),
                None => local,
            };
        }
        worlds
    }

    pub fn rest_locals(&self) -> Vec<Matrix> {
        self.nodes
            .iter()
            .map(|node| node.transform.matrix())
            .collect()
    }

    /// Returns the resting morph target weights for `node_index` per glTF 2.0:
    /// `node.weights` overrides `mesh.weights`, padded/truncated with `0.0` to
    /// the mesh's morph target count. Returns an empty `Vec` when the node has
    /// no mesh or its mesh has no morph targets.
    pub fn rest_morph_weights(&self, node_index: usize) -> Vec<f32> {
        let Some(node) = self.nodes.get(node_index) else {
            return Vec::new();
        };
        let Some(mesh) = node.mesh.and_then(|m| self.meshes.get(m)) else {
            return Vec::new();
        };
        let target_count = mesh.morph_target_count;
        if target_count == 0 {
            return Vec::new();
        }
        let source = node.weights.as_deref().unwrap_or(mesh.weights.as_slice());
        let mut out = vec![0.0f32; target_count];
        for (dst, &src) in out.iter_mut().zip(source.iter()) {
            *dst = if src.is_finite() { src } else { 0.0 };
        }
        out
    }

    /// Returns the raw rest morph weight slice for `node_index` (`node.weights`
    /// overriding `mesh.weights`) without allocating.
    pub(super) fn rest_morph_weights_slice(&self, node_index: usize) -> &[f32] {
        let Some(node) = self.nodes.get(node_index) else {
            return &[];
        };
        if let Some(ref w) = node.weights {
            return w.as_slice();
        }
        node.mesh
            .and_then(|m| self.meshes.get(m))
            .map_or(&[], |mesh| mesh.weights.as_slice())
    }

    /// Finds the first node index whose `name` matches `name` exactly.
    pub fn find_node_by_name(&self, name: &str) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
    }

    /// Returns all unique joint node indices referenced across the model's skins
    /// in deterministic `skin.joints` encounter order (including unnamed and
    /// duplicate-named joints, unlike [`Model::bone_names`] which only lists
    /// unique authored joint names).
    pub fn unique_joint_nodes(&self) -> Vec<usize> {
        if self.skins.is_empty() {
            return Vec::new();
        }
        let node_count = self.nodes.len();
        let mut joints = Vec::new();
        if node_count <= 256 {
            let mut seen = [0u64; 4];
            for skin in &self.skins {
                for &joint_idx in &skin.joints {
                    if joint_idx >= node_count {
                        continue;
                    }
                    let word = joint_idx >> 6;
                    let bit = 1u64 << (joint_idx & 63);
                    if let Some(slot) = seen.get_mut(word) {
                        if (*slot & bit) != 0 {
                            continue;
                        }
                        *slot |= bit;
                    }
                    joints.push(joint_idx);
                }
            }
            return joints;
        }
        let mut seen = vec![false; node_count];
        for skin in &self.skins {
            for &joint_idx in &skin.joints {
                let Some(flag) = seen.get_mut(joint_idx) else {
                    continue;
                };
                if *flag {
                    continue;
                }
                *flag = true;
                joints.push(joint_idx);
            }
        }
        joints
    }

    /// Resolves the `index`-th unique joint node index across the model's skins
    /// in deterministic `skin.joints` encounter order (matching
    /// [`Model::unique_joint_nodes`]; numeric indices cover all skin joints
    /// including unnamed or duplicate-named joints, independent of
    /// [`Model::bone_names`]). Returns `None` when the model has no skins or
    /// `index` is out of bounds.
    pub fn joint_node_at(&self, index: usize) -> Option<usize> {
        if self.skins.is_empty() {
            return None;
        }
        let node_count = self.nodes.len();
        let mut count = 0usize;
        if node_count <= 256 {
            let mut seen = [0u64; 4];
            for skin in &self.skins {
                for &joint_idx in &skin.joints {
                    if joint_idx >= node_count {
                        continue;
                    }
                    let word = joint_idx >> 6;
                    let bit = 1u64 << (joint_idx & 63);
                    if let Some(slot) = seen.get_mut(word) {
                        if (*slot & bit) != 0 {
                            continue;
                        }
                        *slot |= bit;
                    }
                    if count == index {
                        return Some(joint_idx);
                    }
                    count = count.saturating_add(1);
                }
            }
            return None;
        }
        let mut seen = vec![false; node_count];
        for skin in &self.skins {
            for &joint_idx in &skin.joints {
                let Some(flag) = seen.get_mut(joint_idx) else {
                    continue;
                };
                if *flag {
                    continue;
                }
                *flag = true;
                if count == index {
                    return Some(joint_idx);
                }
                count = count.saturating_add(1);
            }
        }
        None
    }

    /// Resolves a bone/node name, preferring skin joint nodes first when
    /// multiple nodes share the same name and falling back to any named node
    /// (supporting socket helper nodes and non-skinned hierarchical rigs).
    pub fn find_bone_node_by_name(&self, name: &str) -> Option<usize> {
        for skin in &self.skins {
            for &joint_idx in &skin.joints {
                if self
                    .nodes
                    .get(joint_idx)
                    .and_then(|node| node.name.as_deref())
                    == Some(name)
                {
                    return Some(joint_idx);
                }
            }
        }
        self.find_node_by_name(name)
    }

    /// Returns the unique names of all joint nodes referenced by the model's
    /// skins in deterministic encounter order (empty for unskinned models).
    pub fn bone_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
        for skin in &self.skins {
            for &joint_idx in &skin.joints {
                if let Some(name) = self
                    .nodes
                    .get(joint_idx)
                    .and_then(|node| node.name.as_deref())
                    && !seen.contains_key(name)
                {
                    seen.insert(name.to_owned(), 0);
                    names.push(name.to_owned());
                }
            }
        }
        names
    }

    /// Returns the unique non-empty morph target names across all meshes in
    /// deterministic encounter order (clamped to each mesh's `morph_target_count`).
    pub fn morph_target_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
        for mesh in &self.meshes {
            for name in mesh
                .morph_target_names
                .iter()
                .take(mesh.morph_target_count)
            {
                if !name.is_empty() && !seen.contains_key(name) {
                    seen.insert(name.clone(), 0);
                    names.push(name.clone());
                }
            }
        }
        names
    }

    /// Returns `(mesh_name, morph_target_count)` for every mesh in the model
    /// that declares at least one morph target.
    pub fn morph_target_counts(&self) -> Vec<(Option<String>, usize)> {
        self.meshes
            .iter()
            .filter(|mesh| mesh.morph_target_count > 0)
            .map(|mesh| (mesh.name.clone(), mesh.morph_target_count))
            .collect()
    }

    /// Resolves a morph target name (from glTF `mesh.extras.targetNames`) to its
    /// target index in deterministic mesh order.
    pub fn find_morph_target_by_name(&self, name: &str) -> Option<usize> {
        for mesh in &self.meshes {
            if let Some(pos) = mesh.morph_target_names.iter().position(|n| n == name)
                && pos < mesh.morph_target_count
            {
                return Some(pos);
            }
        }
        None
    }
}

pub(super) fn check_asset(asset: Option<&schema::Asset>) -> ReadResult<()> {
    // Every glTF file says which version it is; JSON that does not is some
    // other file.
    let asset = asset.ok_or_else(ReadError::not_gltf)?;
    let major = |version: &str| {
        version
            .split('.')
            .next()
            .and_then(|major| major.parse::<u32>().ok())
    };
    let readable = match &asset.min_version {
        // A file that asks for at least 2.x reads when x is 0.
        Some(min_version) => min_version == "2.0",
        None => major(&asset.version) == Some(2),
    };
    if readable {
        return Ok(());
    }
    Err(ReadError::UnsupportedVersion {
        version: asset
            .min_version
            .clone()
            .unwrap_or_else(|| asset.version.clone()),
    }
    .boxed())
}

/// Refuses a file that needs an extension the reader does not read. The
/// compressions the converter decodes get their own reasons.
pub(super) fn check_required_extensions(document: &Document) -> ReadResult<()> {
    for name in &document.extensions_required {
        match name.as_str() {
            DRACO => return Err(ReadError::Draco.boxed()),
            name if MESHOPT.contains(&name) => return Err(ReadError::Meshopt.boxed()),
            BASISU => return Err(ReadError::Basis.boxed()),
            name if READ_EXTENSIONS.contains(&name) => {}
            name => {
                return Err(ReadError::UnsupportedExtension {
                    name: name.to_owned(),
                }
                .boxed());
            }
        }
    }
    Ok(())
}

pub(super) struct Built {
    pub meshes: Vec<Mesh>,
    pub skipped: Vec<SkippedPrimitive>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub images: Vec<Image>,
    pub nodes: Vec<Node>,
    pub order: Vec<usize>,
    pub skins: Vec<Skin>,
    pub animations: Vec<Animation>,
    pub scene: Vec<usize>,
}

pub(super) fn build(document: &Document, accessors: &Accessors<'_, '_>) -> ReadResult<Built> {
    let budget = accessors.budget();
    let (textures, images) = textures(document, accessors)?;
    let mut materials = budget.vec(document.materials.len())?;
    for material in document.materials.iter() {
        materials.push(self::material(material, textures.len())?);
    }
    let (meshes, skipped) = meshes(document, accessors, materials.len())?;
    let (nodes, order) = nodes(document, meshes.len(), budget)?;
    let skins = skins(document, accessors, &nodes, &order)?;
    if nodes
        .iter()
        .any(|node| node.skin.is_some_and(|skin| skin >= skins.len()))
    {
        return Err(ReadError::damaged_box(
            "a node uses a skin that does not exist",
        ));
    }
    let animations = animations(document, accessors, &nodes)?;
    let scene = scene(document, &nodes, budget)?;
    Ok(Built {
        meshes,
        skipped,
        materials,
        textures,
        images,
        nodes,
        order,
        skins,
        animations,
        scene,
    })
}

/// Every texture with its image and sampler. Images no texture uses are not
/// read, and the kept ones are renumbered in the order textures use them.
pub(super) fn textures(
    document: &Document,
    accessors: &Accessors<'_, '_>,
) -> ReadResult<(Vec<Texture>, Vec<Image>)> {
    let budget = accessors.budget();
    let mut used = budget.vec(document.textures.len())?;
    let mut textures = budget.vec(document.textures.len())?;
    // Each file image's number among the kept ones, once a texture uses it.
    budget.charge_for::<Option<usize>>(document.images.len())?;
    let mut kept = vec![None; document.images.len()];
    for (index, texture) in document.textures.iter().enumerate() {
        // `EXT_texture_webp` names the WebP image in `extensions.EXT_texture_webp.source`;
        // prefer it over any PNG/JPEG fallback in `texture.source`, and fall back to
        // `texture.source` when the extension is absent or omits `source`.
        let webp_source =
            schema::extension_strict::<schema::TextureWebp>(&texture.extensions, WEBP)
                .map_err(JsonError::into_read_error)?
                .and_then(|ext| ext.source);
        if let Some(fallback) = texture.source
            && fallback >= document.images.len()
        {
            return Err(ReadError::damaged_fmt(format_args!(
                "texture {index} uses an image that does not exist"
            )));
        }
        let source = match webp_source.or(texture.source) {
            Some(source) => source,
            None if texture.extensions.contains_key(BASISU) => {
                return Err(ReadError::Basis.boxed());
            }
            None => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "texture {index} has no image"
                )));
            }
        };
        if source >= document.images.len() {
            return Err(ReadError::damaged_fmt(format_args!(
                "texture {index} uses an image that does not exist"
            )));
        }
        let sampler = match texture.sampler {
            Some(sampler) => document
                .samplers
                .get(sampler)
                .map(self::sampler)
                .ok_or_else(|| {
                    ReadError::damaged_fmt(format_args!(
                        "texture {index} uses a sampler that does not exist"
                    ))
                })?,
            None => DEFAULT_SAMPLER,
        };
        let image = *kept[source].get_or_insert_with(|| {
            used.push(source);
            used.len() - 1
        });
        textures.push(Texture { image, sampler });
    }
    budget.charge_for::<Image>(used.len())?;
    let images = used
        .into_iter()
        .map(|source| image(document, accessors, source))
        .collect::<ReadResult<Vec<_>>>()?;
    Ok((textures, images))
}

fn image(
    document: &Document,
    accessors: &Accessors<'_, '_>,
    index: usize,
) -> ReadResult<Image> {
    let image = &document.images[index];
    let bytes = match (&image.uri, image.buffer_view) {
        (_, Some(view)) => {
            let bytes = accessors.view(view)?.0;
            accessors.budget().charge(Some(bytes.len()))?;
            bytes.to_vec()
        }
        (Some(uri), None) => match container::decode_data_uri(uri, accessors.budget())? {
            Some(bytes) => bytes,
            None => return Err(ReadError::OutsideFile { uri: uri.clone() }.boxed()),
        },
        (None, None) => {
            return Err(ReadError::damaged_fmt(format_args!(
                "image {index} has no data"
            )));
        }
    };
    // The bytes decide, not the declared type: a mislabelled PNG still reads.
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"\xABKTX 20\xBB\r\n\x1A\n") {
        return Err(ReadError::Basis.boxed());
    } else if bytes.get(..4) == Some(b"RIFF".as_slice())
        && bytes.get(8..12) == Some(b"WEBP".as_slice())
    {
        if nux_image_codec::peek_encoded_image_dimensions(&bytes).is_none() {
            return Err(ReadError::damaged_fmt(format_args!(
                "image {index} is not a valid WebP image"
            )));
        }
        ImageFormat::WebP
    } else {
        return Err(ReadError::UnsupportedImage.boxed());
    };
    Ok(Image {
        name: image.name.clone(),
        format,
        bytes,
    })
}

fn sampler(sampler: &schema::Sampler) -> Sampler {
    let (min_filter, mipmap_filter) = match sampler.min_filter {
        Some(9728) => (Filter::Nearest, None),
        Some(9729) => (Filter::Linear, None),
        Some(9984) => (Filter::Nearest, Some(Filter::Nearest)),
        Some(9985) => (Filter::Linear, Some(Filter::Nearest)),
        Some(9986) => (Filter::Nearest, Some(Filter::Linear)),
        Some(9987) => (Filter::Linear, Some(Filter::Linear)),
        _ => (DEFAULT_SAMPLER.min_filter, DEFAULT_SAMPLER.mipmap_filter),
    };
    let wrap = |mode| match mode {
        33071 => Wrap::ClampToEdge,
        33648 => Wrap::MirroredRepeat,
        _ => Wrap::Repeat,
    };
    Sampler {
        mag_filter: match sampler.mag_filter {
            Some(9728) => Filter::Nearest,
            _ => Filter::Linear,
        },
        min_filter,
        mipmap_filter,
        wrap_s: wrap(sampler.wrap_s),
        wrap_t: wrap(sampler.wrap_t),
    }
}

fn material(material: &schema::Material, textures: usize) -> ReadResult<Material> {
    let reference = |index: usize, tex_coord: u32, extensions: &schema::Extensions| {
        if index >= textures {
            return Err(ReadError::damaged_fmt(format_args!(
                "a material uses texture {index}, which does not exist"
            )));
        }
        let transform =
            schema::extension::<schema::TextureTransform>(extensions, "KHR_texture_transform");
        Ok(TextureRef {
            texture: index,
            tex_coord: transform
                .as_ref()
                .and_then(|transform| transform.tex_coord)
                .unwrap_or(tex_coord),
            transform: transform.map(|transform| TextureTransform {
                offset: transform.offset,
                rotation: transform.rotation,
                scale: transform.scale,
            }),
        })
    };
    let info = |info: &Option<schema::TextureInfo>| {
        info.as_ref()
            .map(|info| reference(info.index, info.tex_coord, &info.extensions))
            .transpose()
    };
    let pbr = &material.pbr_metallic_roughness;
    let normal = material
        .normal_texture
        .as_ref()
        .map(|info| {
            reference(info.index, info.tex_coord, &info.extensions)
                .map(|texture| (texture, info.scale))
        })
        .transpose()?;
    let occlusion = material
        .occlusion_texture
        .as_ref()
        .map(|info| {
            reference(info.index, info.tex_coord, &info.extensions)
                .map(|texture| (texture, info.strength))
        })
        .transpose()?;
    let strength = schema::extension::<schema::EmissiveStrength>(
        &material.extensions,
        "KHR_materials_emissive_strength",
    )
    .and_then(|extension| extension.emissive_strength)
    .unwrap_or(1.0);
    let clearcoat =
        schema::extension::<schema::Clearcoat>(&material.extensions, "KHR_materials_clearcoat")
            .unwrap_or_default();
    let specular =
        schema::extension::<schema::Specular>(&material.extensions, "KHR_materials_specular")
            .unwrap_or_default();
    let transmission = schema::extension::<schema::Transmission>(
        &material.extensions,
        "KHR_materials_transmission",
    )
    .unwrap_or_default();
    Ok(Material {
        name: material.name.clone(),
        base_color_factor: pbr.base_color_factor,
        base_color_texture: info(&pbr.base_color_texture)?,
        metallic_factor: pbr.metallic_factor,
        roughness_factor: pbr.roughness_factor,
        metallic_roughness_texture: info(&pbr.metallic_roughness_texture)?,
        normal_texture: normal.map(|(texture, _)| texture),
        normal_scale: normal.map_or(1.0, |(_, scale)| scale),
        occlusion_texture: occlusion.map(|(texture, _)| texture),
        occlusion_strength: occlusion.map_or(1.0, |(_, strength)| strength),
        emissive_factor: material.emissive_factor.map(|value| value * strength),
        emissive_texture: info(&material.emissive_texture)?,
        alpha_mode: match material.alpha_mode.as_str() {
            "MASK" => AlphaMode::Mask {
                cutoff: material.alpha_cutoff,
            },
            "BLEND" => AlphaMode::Blend,
            _ => AlphaMode::Opaque,
        },
        double_sided: material.double_sided,
        clearcoat_factor: clearcoat.clearcoat_factor.clamp(0.0, 1.0),
        clearcoat_roughness_factor: clearcoat.clearcoat_roughness_factor.clamp(0.0, 1.0),
        specular_factor: specular.specular_factor.clamp(0.0, 1.0),
        specular_color_factor: specular.specular_color_factor.map(|value| value.max(0.0)),
        transmission_factor: transmission.transmission_factor.clamp(0.0, 1.0),
    })
}

fn meshes(
    document: &Document,
    accessors: &Accessors<'_, '_>,
    materials: usize,
) -> ReadResult<(Vec<Mesh>, Vec<SkippedPrimitive>)> {
    let budget = accessors.budget();
    let mut shared = Shared::new(document.accessors.len(), budget)?;
    let mut skipped = Vec::new();
    let mut meshes = budget.vec(document.meshes.len())?;
    for (mesh_index, mesh) in document.meshes.iter().enumerate() {
        let mut primitives = budget.vec(mesh.primitives.len())?;
        for (primitive_index, primitive) in mesh.primitives.iter().enumerate() {
            let reason = if !matches!(primitive.mode, TRIANGLES | TRIANGLE_STRIP | TRIANGLE_FAN) {
                Some(SkipReason::Mode(primitive.mode))
            } else if !primitive.attributes.contains_key("POSITION") {
                Some(SkipReason::NoPositions)
            } else {
                None
            };
            if let Some(reason) = reason {
                budget.charge_for::<SkippedPrimitive>(1)?;
                skipped.push(SkippedPrimitive {
                    mesh: mesh_index,
                    index_in_file: primitive_index,
                    reason,
                });
                continue;
            }
            if primitive
                .material
                .is_some_and(|material| material >= materials)
            {
                return Err(ReadError::damaged_fmt(format_args!(
                    "mesh {mesh_index} uses a material that does not exist"
                )));
            }
            primitives.push(self::primitive(
                primitive,
                primitive_index,
                accessors,
                &mut shared,
            )?);
        }
        if mesh.weights.len() > MAX_MORPH_TARGETS_PER_PRIMITIVE {
            return Err(ReadError::too_large());
        }
        if mesh.weights.iter().any(|w| !w.is_finite()) {
            return Err(ReadError::damaged_fmt(format_args!(
                "mesh {mesh_index} has a morph weight that is not a number"
            )));
        }
        let mut weights = budget.vec(mesh.weights.len())?;
        weights.extend_from_slice(&mesh.weights);
        let morph_target_count = primitives
            .iter()
            .map(|p| p.morph_targets.len())
            .max()
            .unwrap_or(0);
        let mut morph_target_names = Vec::new();
        if morph_target_count > 0
            && let Some(raw_extras) = mesh.extras.as_ref()
        {
            let cap = morph_target_count.min(MAX_MORPH_TARGETS_PER_PRIMITIVE);
            morph_target_names = parse_bounded_morph_target_names(raw_extras, cap, budget)?;
        }
        meshes.push(Mesh {
            name: mesh.name.clone(),
            primitives,
            weights,
            morph_target_count,
            morph_target_names,
        });
    }
    Ok((meshes, skipped))
}

/// Parses `extras.targetNames` from raw glTF mesh extras JSON with strict element
/// count and [`Budget`] enforcement BEFORE retaining strings, skipping any trailing
/// entries beyond `cap` without allocating.
fn parse_bounded_morph_target_names(
    raw_json: &str,
    cap: usize,
    budget: &Budget,
) -> ReadResult<Vec<String>> {
    use super::json::{JsonError, JsonReader};

    if cap == 0 {
        return Ok(Vec::new());
    }

    let mut reader = JsonReader::new(raw_json, None);
    let mut result: Option<Vec<String>> = None;
    let parsed = reader.read_object(&mut |r, key| {
        if key == "targetNames" && result.is_none() {
            let mut names = Vec::new();
            r.read_array(&mut |r| {
                if names.len() < cap {
                    let name = r.read_string_cow()?;
                    let bytes = name.len().checked_add(size_of::<String>());
                    budget.charge(bytes).map_err(|_| JsonError::TooLarge)?;
                    names.try_reserve(1).map_err(|_| JsonError::TooLarge)?;
                    names.push(name.into_owned());
                } else {
                    // Skip any excess names beyond `cap` without allocating.
                    r.skip_value()?;
                }
                Ok(())
            })?;
            result = Some(names);
            Ok(())
        } else {
            r.skip_value()
        }
    });
    match parsed {
        Ok(()) => Ok(result.unwrap_or_default()),
        Err(JsonError::TooLarge) => Err(ReadError::too_large()),
        Err(_) => Ok(Vec::new()),
    }
}

/// What a primitive checks of an accessor, worked out once for every
/// primitive that shares it: exporters write one primitive per material
/// over the same vertices, and a small file can make thousands share one
/// large accessor.
struct Shared {
    /// A position accessor's box, once its values are known to be numbers.
    bounds: Vec<Option<Bounds>>,
    /// An index accessor's largest index, `None` when it holds none.
    largest_index: Vec<Option<Option<u32>>>,
    /// Whether a weight accessor is known to hold numbers.
    finite_weights: Vec<bool>,
    /// Whether a VEC3 morph-target delta accessor is known to hold finite numbers.
    finite_vec3: Vec<bool>,
}

impl Shared {
    fn new(accessors: usize, budget: &Budget) -> ReadResult<Self> {
        budget.charge(accessors.checked_mul(
            size_of::<Option<Bounds>>() + size_of::<Option<Option<u32>>>() + 2 * size_of::<bool>(),
        ))?;
        Ok(Self {
            bounds: vec![None; accessors],
            largest_index: vec![None; accessors],
            finite_weights: vec![false; accessors],
            finite_vec3: vec![false; accessors],
        })
    }
}

fn primitive(
    primitive: &schema::Primitive,
    index_in_file: usize,
    accessors: &Accessors<'_, '_>,
    shared: &mut Shared,
) -> ReadResult<Primitive> {
    // A Draco primitive may keep uncompressed accessors as a fallback; when
    // it does not, its accessors have no data and would read as zeros.
    if primitive.extensions.contains_key(DRACO) {
        for accessor in primitive
            .attributes
            .values()
            .chain(primitive.indices.iter())
        {
            if !accessors.has_data(*accessor)? {
                return Err(ReadError::Draco.boxed());
            }
        }
    }
    let position_accessor = *primitive
        .attributes
        .get("POSITION")
        .ok_or_else(|| ReadError::damaged_box("a primitive has no positions"))?;
    let vertex_count = accessors.count(position_accessor)?;
    // The accessor named `name`, if the primitive has it, checked to hold
    // one of `components` per vertex.
    let attribute = |name: &str, components: &[usize]| -> ReadResult<Option<usize>> {
        let Some(&accessor) = primitive.attributes.get(name) else {
            return Ok(None);
        };
        if !components.contains(&accessors.components(accessor)?)
            || accessors.count(accessor)? != vertex_count
        {
            return Err(ReadError::damaged_fmt(format_args!(
                "its {name} does not match its positions"
            )));
        }
        Ok(Some(accessor))
    };

    attribute("POSITION", &[3])?;
    let positions = accessors.vectors::<3>(position_accessor)?;
    let bounds = match shared.bounds[position_accessor] {
        Some(bounds) => bounds,
        None => {
            let mut bounds = Bounds::EMPTY;
            for position in positions.iter() {
                if position.iter().any(|value| !value.is_finite()) {
                    return Err(ReadError::damaged_box("a vertex position is not a number"));
                }
                bounds.include(*position);
            }
            *shared.bounds[position_accessor].insert(bounds)
        }
    };
    let normals = attribute("NORMAL", &[3])?
        .map(|accessor| accessors.vectors::<3>(accessor))
        .transpose()?;
    let tangents = attribute("TANGENT", &[4])?
        .map(|accessor| accessors.vectors::<4>(accessor))
        .transpose()?;
    // A VEC3 color reads alpha 1.
    let colors = attribute("COLOR_0", &[3, 4])?
        .map(|accessor| accessors.vectors::<4>(accessor))
        .transpose()?;
    let sets = |prefix: &str| {
        primitive
            .attributes
            .keys()
            .filter(|name| {
                name.strip_prefix(prefix)
                    .is_some_and(|set| set.parse::<u32>().is_ok())
            })
            .count()
    };
    let tex_coord_sets = sets("TEXCOORD_");
    accessors
        .budget()
        .charge_for::<Arc<[[f32; 2]]>>(tex_coord_sets)?;
    let tex_coords = (0..tex_coord_sets)
        .map(|set| {
            let accessor = attribute(&format!("TEXCOORD_{set}"), &[2])?
                .ok_or_else(|| ReadError::damaged_box("its texture coordinate sets skip a number"))?;
            accessors.vectors::<2>(accessor)
        })
        .collect::<ReadResult<Vec<_>>>()?;
    let influence_sets = sets("JOINTS_");
    if sets("WEIGHTS_") != influence_sets {
        return Err(ReadError::damaged_box(
            "its joint and weight sets do not come in pairs",
        ));
    }
    accessors
        .budget()
        .charge_for::<Influences>(influence_sets)?;
    let influences = (0..influence_sets)
        .map(|set| {
            let (Some(joints), Some(weights)) = (
                attribute(&format!("JOINTS_{set}"), &[4])?,
                attribute(&format!("WEIGHTS_{set}"), &[4])?,
            ) else {
                return Err(ReadError::damaged_box("its joint sets skip a number"));
            };
            let weights_accessor = weights;
            let weights = accessors.vectors::<4>(weights_accessor)?;
            if !shared.finite_weights[weights_accessor] {
                if weights.iter().flatten().any(|weight| !weight.is_finite()) {
                    return Err(ReadError::damaged_box("a vertex weight is not a number"));
                }
                shared.finite_weights[weights_accessor] = true;
            }
            Ok(Influences {
                joints: accessors.joints(joints)?,
                weights,
            })
        })
        .collect::<ReadResult<Vec<_>>>()?;

    let indices = match primitive.indices {
        Some(accessor) => {
            let indices = accessors.indices(accessor)?;
            let largest = *shared.largest_index[accessor]
                .get_or_insert_with(|| indices.iter().copied().max());
            if largest.is_some_and(|largest| largest as usize >= vertex_count) {
                return Err(ReadError::damaged_box("an index points past its vertices"));
            }
            indices
        }
        None => accessors.sequence(vertex_count)?,
    };
    let indices = match primitive.mode {
        // glTF's strip triangle i is v(i), v(i + 1 + i % 2), v(i + 2 - i % 2):
        // every other one swaps its last two corners to keep the winding.
        TRIANGLE_STRIP => unroll(accessors, &indices, |i| [i, i + 1 + i % 2, i + 2 - i % 2])?,
        // A fan's triangle i is v(i + 1), v(i + 2), v(0).
        TRIANGLE_FAN => unroll(accessors, &indices, |i| [i + 1, i + 2, 0])?,
        _ if indices.len() % 3 != 0 => {
            return Err(ReadError::damaged_box("its triangles do not come in threes"));
        }
        _ => indices,
    };

    if primitive.targets.len() > MAX_MORPH_TARGETS_PER_PRIMITIVE {
        return Err(ReadError::too_large());
    }
    let mut morph_targets = accessors.budget().vec(primitive.targets.len())?;
    for target in &primitive.targets {
        let mut read_target_vec3 = |name: &str| -> ReadResult<Option<Arc<[[f32; 3]]>>> {
            let Some(&accessor) = target.get(name) else {
                return Ok(None);
            };
            if accessors.components(accessor)? != 3 || accessors.count(accessor)? != vertex_count {
                return Err(ReadError::damaged_fmt(format_args!(
                    "morph target {name} does not match its positions"
                )));
            }
            let deltas = accessors.vectors::<3>(accessor)?;
            if !shared.finite_vec3[accessor] {
                if deltas.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(ReadError::damaged_fmt(format_args!(
                        "a morph target {name} delta is not a number"
                    )));
                }
                shared.finite_vec3[accessor] = true;
            }
            Ok(Some(deltas))
        };
        let target_positions = read_target_vec3("POSITION")?;
        let target_normals = read_target_vec3("NORMAL")?;
        let target_tangents = read_target_vec3("TANGENT")?;
        morph_targets.push(MorphTarget {
            positions: target_positions,
            normals: target_normals,
            tangents: target_tangents,
        });
    }

    Ok(Primitive {
        index_in_file,
        positions,
        normals,
        tangents,
        tex_coords,
        colors,
        influences,
        indices,
        material: primitive.material,
        bounds,
        morph_targets,
    })
}

/// A strip's or fan's triangles as a list: triangle `i` takes the vertices
/// `corners(i)` names, by their position in `indices`.
#[inline(never)]
fn unroll(
    accessors: &Accessors<'_, '_>,
    indices: &[u32],
    corners: fn(usize) -> [usize; 3],
) -> ReadResult<Arc<[u32]>> {
    let triangles = indices.len().saturating_sub(2);
    let count = triangles.checked_mul(3).ok_or_else(ReadError::too_large)?;
    accessors.budget().charge_for::<u32>(count)?;
    Ok((0..count)
        .map(|corner| indices[corners(corner / 3)[corner % 3]])
        .collect())
}

/// Nodes with their parents, and an order that visits every parent before
/// its children. A node listed as a child twice, or a loop, is refused: the
/// node hierarchy must be a set of trees.
fn nodes(
    document: &Document,
    meshes: usize,
    budget: &Budget,
) -> ReadResult<(Vec<Node>, Vec<usize>)> {
    let count = document.nodes.len();
    // Each node's parent, its place in the order and on the stack, and
    // itself.
    budget.charge(
        count.checked_mul(size_of::<Option<usize>>() + 2 * size_of::<usize>() + size_of::<Node>()),
    )?;
    let mut parents = vec![None; count];
    for (index, node) in document.nodes.iter().enumerate() {
        budget.charge_for::<usize>(node.children.len())?;
        for &child in &node.children {
            let parent = parents.get_mut(child).ok_or_else(|| {
                ReadError::damaged_fmt(format_args!("node {index} has a child that does not exist"))
            })?;
            if parent.is_some() || child == index {
                return Err(ReadError::node_tree());
            }
            *parent = Some(index);
        }
        if node.mesh.is_some_and(|mesh| mesh >= meshes) {
            return Err(ReadError::damaged_fmt(format_args!(
                "node {index} uses a mesh that does not exist"
            )));
        }
        if let Some(ref weights) = node.weights {
            if weights.len() > MAX_MORPH_TARGETS_PER_PRIMITIVE {
                return Err(ReadError::too_large());
            }
            if weights.iter().any(|w| !w.is_finite()) {
                return Err(ReadError::damaged_fmt(format_args!(
                    "node {index} has a morph weight that is not a number"
                )));
            }
            budget.charge_for::<f32>(weights.len())?;
        }
    }
    let mut order = Vec::with_capacity(count);
    let mut stack: Vec<usize> = (0..count)
        .rev()
        .filter(|node| parents[*node].is_none())
        .collect();
    while let Some(node) = stack.pop() {
        order.push(node);
        stack.extend(document.nodes[node].children.iter().rev());
    }
    // With one parent each, a node no top node reaches sits on a loop.
    if order.len() != count {
        return Err(ReadError::node_tree());
    }
    let nodes = document
        .nodes
        .iter()
        .zip(parents)
        .map(|(node, parent)| Node {
            name: node.name.clone(),
            parent,
            children: node.children.to_vec(),
            transform: match node.matrix {
                // glTF forbids a matrix beside TRS parts; the matrix wins,
                // as three.js, Babylon and the gltf crate read it.
                Some(matrix) => Transform::Matrix(matrix),
                None => Transform::Trs {
                    translation: node.translation.unwrap_or([0.0; 3]),
                    rotation: node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]),
                    scale: node.scale.unwrap_or([1.0; 3]),
                },
            },
            mesh: node.mesh,
            skin: node.skin,
            weights: node.weights.as_ref().map(|w| w.to_vec()),
        })
        .collect();
    Ok((nodes, order))
}

fn skins(
    document: &Document,
    accessors: &Accessors<'_, '_>,
    nodes: &[Node],
    order: &[usize],
) -> ReadResult<Vec<Skin>> {
    let budget = accessors.budget();
    let mut skins = budget.vec(document.skins.len())?;
    let mut ancestry = None;
    for (index, skin) in document.skins.iter().enumerate() {
        if skin.joints.is_empty() || skin.joints.iter().any(|joint| *joint >= nodes.len()) {
            return Err(ReadError::damaged_fmt(format_args!(
                "skin {index} has a joint that does not exist"
            )));
        }
        // Its joints, and an inverse bind matrix for each.
        budget.charge(
            skin.joints
                .len()
                .checked_mul(size_of::<usize>() + size_of::<Matrix>()),
        )?;
        let inverse_bind_matrices = match skin.inverse_bind_matrices {
            Some(accessor) => {
                if accessors.components(accessor)? != 16 {
                    return Err(ReadError::damaged_fmt(format_args!(
                        "skin {index} has inverse bind matrices that are not 4 x 4"
                    )));
                }
                let matrices = accessors.vectors::<16>(accessor)?;
                let matrices = matrices.get(..skin.joints.len()).ok_or_else(|| {
                    ReadError::damaged_fmt(format_args!(
                        "skin {index} has too few inverse bind matrices"
                    ))
                })?;
                matrices.to_vec()
            }
            None => vec![math::IDENTITY; skin.joints.len()],
        };
        let skeleton = match skin.skeleton {
            Some(skeleton) if skeleton >= nodes.len() => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "skin {index} names a skeleton that does not exist"
                )));
            }
            Some(skeleton) => Some(skeleton),
            None => {
                if ancestry.is_none() {
                    ancestry = Some(Ancestry::new(nodes, order, budget)?);
                }
                ancestry
                    .as_ref()
                    .and_then(|ancestry| ancestry.common(&skin.joints))
            }
        };
        skins.push(Skin {
            name: skin.name.clone(),
            joints: skin.joints.to_vec(),
            inverse_bind_matrices,
            skeleton,
        });
    }
    Ok(skins)
}

/// Where each node sits in its tree, for finding the deepest node at or
/// above a set of joints by jumps of a power of two: a deep tree and many
/// joints then cost a logarithm per joint, not a walk up the tree.
struct Ancestry {
    depth: Vec<usize>,
    /// The top of each node's tree.
    root: Vec<usize>,
    /// `jumps[level][node]`: the node 2^level steps above, or its root.
    jumps: Vec<Vec<usize>>,
}

impl Ancestry {
    fn new(nodes: &[Node], order: &[usize], budget: &Budget) -> ReadResult<Self> {
        let count = nodes.len();
        // Enough levels to rise from the deepest node, fewer than `count`
        // below its root, to the root.
        let levels = (usize::BITS - count.leading_zeros()) as usize;
        budget.charge(count.checked_mul((levels + 2) * size_of::<usize>()))?;
        let mut depth = vec![0; count];
        let mut root: Vec<usize> = (0..count).collect();
        let mut parent: Vec<usize> = (0..count).collect();
        for &node in order {
            if let Some(above) = nodes[node].parent {
                depth[node] = depth[above] + 1;
                root[node] = root[above];
                parent[node] = above;
            }
        }
        let mut jumps = Vec::with_capacity(levels);
        jumps.push(parent);
        while jumps.len() < levels {
            let last: &Vec<usize> = &jumps[jumps.len() - 1];
            let next = last.iter().map(|&above| last[above]).collect();
            jumps.push(next);
        }
        Ok(Self { depth, root, jumps })
    }

    /// The deepest node at or above every one of `joints`, if they share a
    /// tree.
    fn common(&self, joints: &[usize]) -> Option<usize> {
        let (&first, rest) = joints.split_first()?;
        rest.iter()
            .try_fold(first, |common, &joint| self.pair(common, joint))
    }

    fn pair(&self, mut a: usize, mut b: usize) -> Option<usize> {
        if self.root[a] != self.root[b] {
            return None;
        }
        if self.depth[a] < self.depth[b] {
            std::mem::swap(&mut a, &mut b);
        }
        let rise = self.depth[a] - self.depth[b];
        for (level, jump) in self.jumps.iter().enumerate() {
            if rise >> level & 1 == 1 {
                a = jump[a];
            }
        }
        if a == b {
            return Some(a);
        }
        // The highest jumps that keep them apart leave both just below the
        // node they share.
        for jump in self.jumps.iter().rev() {
            if jump[a] != jump[b] {
                a = jump[a];
                b = jump[b];
            }
        }
        Some(self.jumps[0][a])
    }
}

fn animations(
    document: &Document,
    accessors: &Accessors<'_, '_>,
    nodes: &[Node],
) -> ReadResult<Vec<Animation>> {
    let budget = accessors.budget();
    let mut animations = budget.vec(document.animations.len())?;
    // Whether an accessor is known to hold key times in order.
    budget.charge_for::<bool>(document.accessors.len())?;
    let mut ordered_times = vec![false; document.accessors.len()];
    for (index, animation) in document.animations.iter().enumerate() {
        let damaged = |detail: &str| {
            ReadError::damaged_fmt(format_args!("animation {index} {detail}"))
        };
        let mut samplers = budget.vec(animation.samplers.len())?;
        let mut duration = 0.0_f32;
        for sampler in &animation.samplers {
            let (_, times) = accessors.floats(sampler.input)?;
            let Some(&last) = times.last() else {
                return Err(damaged("has a sampler with no keys"));
            };
            // Samplers share key times, so each set is checked once.
            if !ordered_times[sampler.input] {
                if times.iter().any(|time| !time.is_finite()) {
                    return Err(damaged("has key times that are not numbers"));
                }
                if times.windows(2).any(|pair| pair[1] < pair[0]) {
                    return Err(damaged("has key times out of order"));
                }
                ordered_times[sampler.input] = true;
            }
            duration = duration.max(last);
            let interpolation = match sampler.interpolation.as_deref() {
                Some("STEP") => Interpolation::Step,
                Some("CUBICSPLINE") => Interpolation::CubicSpline,
                _ => Interpolation::Linear,
            };
            let (components, values) = accessors.floats(sampler.output)?;
            let per_key = if interpolation == Interpolation::CubicSpline {
                3
            } else {
                1
            };
            let keys = times
                .len()
                .checked_mul(per_key)
                .ok_or_else(ReadError::too_large)?;
            // Weights come as one scalar per morph target per key.
            let components = if components == 1 {
                values.len() / keys
            } else {
                components
            };
            if components == 0
                || keys
                    .checked_mul(components)
                    .is_none_or(|expected| values.len() != expected)
            {
                return Err(damaged("has values that do not match its key times"));
            }
            samplers.push(AnimationSampler {
                times,
                values,
                components,
                interpolation,
            });
        }
        let mut channels = budget.vec(animation.channels.len())?;
        for channel in &animation.channels {
            let path = match channel.target.path.as_str() {
                "translation" => AnimationPath::Translation,
                "rotation" => AnimationPath::Rotation,
                "scale" => AnimationPath::Scale,
                "weights" => AnimationPath::Weights,
                // Paths from extensions such as KHR_animation_pointer.
                _ => continue,
            };
            let Some(node) = channel.target.node else {
                continue;
            };
            match nodes.get(node) {
                None => return Err(damaged("moves a node that does not exist")),
                Some(Node {
                    transform: Transform::Matrix(_),
                    ..
                }) => return Err(damaged("animates a node written as a matrix")),
                Some(_) => {}
            }
            let sampler = samplers
                .get(channel.sampler)
                .ok_or_else(|| damaged("uses a sampler that does not exist"))?;
            let expected = match path {
                AnimationPath::Translation | AnimationPath::Scale => Some(3),
                AnimationPath::Rotation => Some(4),
                AnimationPath::Weights => None,
            };
            if expected.is_some_and(|expected| expected != sampler.components) {
                return Err(damaged("has values of the wrong size"));
            }
            channels.push(Channel {
                sampler: channel.sampler,
                node,
                path,
            });
        }
        animations.push(Animation {
            name: animation.name.clone(),
            channels,
            samplers,
            duration,
        });
    }
    Ok(animations)
}

fn scene(document: &Document, nodes: &[Node], budget: &Budget) -> ReadResult<Vec<usize>> {
    let listed = match document.scene.map(|scene| document.scenes.get(scene)) {
        Some(Some(scene)) => Some(&scene.nodes),
        Some(None) => {
            return Err(ReadError::damaged_box("its default scene does not exist"));
        }
        None => document.scenes.first().map(|scene| &scene.nodes),
    };
    let roots = match listed {
        Some(listed) => {
            budget.charge_for::<usize>(listed.len())?;
            listed.to_vec()
        }
        None => {
            budget.charge_for::<usize>(nodes.len())?;
            (0..nodes.len())
                .filter(|node| nodes[*node].parent.is_none())
                .collect()
        }
    };
    if roots.iter().any(|node| *node >= nodes.len()) {
        return Err(ReadError::damaged_box(
            "its scene lists a node that does not exist",
        ));
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_introspection_helpers_find_nodes_bones_and_morph_counts() {
        let make_node = |name: Option<&str>| Node {
            name: name.map(str::to_owned),
            parent: None,
            children: Vec::new(),
            transform: Transform::Trs {
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
            },
            mesh: None,
            skin: None,
            weights: None,
        };
        let model = Model {
            meshes: vec![
                Mesh {
                    name: Some("Body".to_owned()),
                    primitives: Vec::new(),
                    weights: Vec::new(),
                    morph_target_count: 0,
                    morph_target_names: Vec::new(),
                },
                Mesh {
                    name: Some("Face".to_owned()),
                    primitives: Vec::new(),
                    weights: vec![0.0; 4],
                    morph_target_count: 4,
                    morph_target_names: Vec::new(),
                },
                Mesh {
                    name: None,
                    primitives: Vec::new(),
                    weights: vec![0.0; 2],
                    morph_target_count: 2,
                    morph_target_names: Vec::new(),
                },
            ],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![
                make_node(Some("RootMesh")),
                make_node(Some("Spine")),
                make_node(Some("Head")),
                make_node(None),
            ],
            scene: vec![0],
            skins: vec![
                Skin {
                    name: Some("Main".to_owned()),
                    joints: vec![1, 2, 3],
                    inverse_bind_matrices: vec![math::IDENTITY; 3],
                    skeleton: Some(1),
                },
                Skin {
                    name: Some("Secondary".to_owned()),
                    joints: vec![2, 99], // duplicate + out-of-bounds ignored safely
                    inverse_bind_matrices: vec![math::IDENTITY; 2],
                    skeleton: Some(2),
                },
            ],
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0, 1, 2, 3],
        };

        assert_eq!(model.find_node_by_name("RootMesh"), Some(0));
        assert_eq!(model.find_node_by_name("Head"), Some(2));
        assert_eq!(model.find_node_by_name("Missing"), None);

        assert_eq!(
            model.bone_names(),
            vec!["Spine".to_owned(), "Head".to_owned()]
        );
        assert_eq!(
            model.morph_target_counts(),
            vec![(Some("Face".to_owned()), 4), (None, 2)]
        );
    }

    #[test]
    fn find_morph_target_by_name_ignores_names_past_actual_target_count() {
        let model = Model {
            images: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            meshes: vec![
                Mesh {
                    name: Some("ExtraNames".to_owned()),
                    primitives: Vec::new(),
                    weights: vec![0.0; 3],
                    morph_target_count: 1,
                    morph_target_names: vec![
                        "Valid".to_owned(),
                        "Ghost".to_owned(),
                        "Smile".to_owned(),
                    ],
                },
                Mesh {
                    name: Some("RealSmile".to_owned()),
                    primitives: Vec::new(),
                    weights: vec![0.0; 2],
                    morph_target_count: 2,
                    morph_target_names: vec!["Blink".to_owned(), "Smile".to_owned()],
                },
            ],
            nodes: Vec::new(),
            scene: Vec::new(),
            skins: Vec::new(),
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: Vec::new(),
        };
        assert_eq!(model.find_morph_target_by_name("Valid"), Some(0));
        assert_eq!(model.find_morph_target_by_name("Ghost"), None);
        // Must skip out-of-range `"Smile"` at index 2 on mesh 0 and resolve mesh 1's valid index 1.
        assert_eq!(model.find_morph_target_by_name("Smile"), Some(1));
        assert_eq!(
            model.morph_target_names(),
            vec!["Valid".to_owned(), "Blink".to_owned(), "Smile".to_owned()]
        );
    }

    #[test]
    fn joint_node_at_and_find_bone_node_prefer_skin_joints() {
        let node = |name: &str| Node {
            name: Some(name.to_owned()),
            parent: None,
            children: Vec::new(),
            transform: Transform::Matrix(math::IDENTITY),
            mesh: None,
            skin: None,
            weights: None,
        };
        let model = Model {
            images: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            meshes: Vec::new(),
            nodes: vec![node("Head"), node("Root"), node("Head"), node("HatSocket")],
            scene: vec![0, 1, 2, 3],
            skins: vec![Skin {
                name: None,
                joints: vec![1, 2, 1],
                inverse_bind_matrices: vec![math::IDENTITY; 3],
                skeleton: Some(1),
            }],
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0, 1, 2, 3],
        };
        assert_eq!(model.joint_node_at(0), Some(1));
        assert_eq!(model.joint_node_at(1), Some(2));
        assert_eq!(model.joint_node_at(2), None);
        // Prefers joint node 2 over non-joint node 0 when both are named "Head".
        assert_eq!(model.find_bone_node_by_name("Head"), Some(2));
        // Falls back to non-joint helper socket nodes by name.
        assert_eq!(model.find_bone_node_by_name("HatSocket"), Some(3));
        assert_eq!(model.find_bone_node_by_name("Missing"), None);

        // Large rig (> 256 nodes) exercises the Vec<bool> linear-time path cleanly.
        let large_nodes: Vec<Node> = (0..300).map(|i| node(&format!("J{i}"))).collect();
        let large_model = Model {
            images: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            meshes: Vec::new(),
            nodes: large_nodes,
            scene: vec![0],
            skins: vec![Skin {
                name: None,
                joints: vec![299, 10, 299, 270],
                inverse_bind_matrices: vec![math::IDENTITY; 4],
                skeleton: Some(0),
            }],
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: (0..300).collect(),
        };
        assert_eq!(large_model.joint_node_at(0), Some(299));
        assert_eq!(large_model.joint_node_at(1), Some(10));
        assert_eq!(large_model.joint_node_at(2), Some(270));
        assert_eq!(large_model.joint_node_at(3), None);
    }

    #[test]
    fn parse_bounded_morph_target_names_caps_excess_and_enforces_budget() {
        // 1000 excess trailing names are ignored without allocating or charging budget.
        let mut json = String::from(r#"{"targetNames":["A","B""#);
        for _ in 0..1000 {
            json.push_str(r#","excess_name_ignored""#);
        }
        json.push_str("]}");
        let small_budget = Budget::new(256);
        let parsed = parse_bounded_morph_target_names(&json, 2, &small_budget)
            .expect("capped targetNames should fit within small budget");
        assert_eq!(parsed, vec!["A".to_owned(), "B".to_owned()]);

        // Tight budget rejects oversized retained names before cloning them.
        let tiny_budget = Budget::new(16);
        let big = format!(r#"{{"targetNames":["{}"]}}"#, "x".repeat(64));
        assert!(matches!(
            parse_bounded_morph_target_names(&big, 1, &tiny_budget).map_err(|e| *e),
            Err(ReadError::TooLarge)
        ));
    }
}
