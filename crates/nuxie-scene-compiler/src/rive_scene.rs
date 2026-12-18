use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::animation_lowering::SceneDataConverter;
use crate::image_box::{ImageBoxFit, NormalizedImageCrop};
use crate::ordinary_view_rule::OrdinaryViewAxisBinding;

pub const RIVE_DEFAULT_FONT_FAMILY: &str = "System";
pub const RIVE_DEFAULT_FONT_WEIGHT: &str = "400";
pub const RIVE_DEFAULT_FONT_STYLE: &str = "normal";
pub const RIVE_DEFAULT_TEXT_WRAP: u32 = 0;
pub const RIVE_DEFAULT_SCENE_VIEW_COLOR: u32 = 0xff2a5fff;
pub const RIVE_DEFAULT_TEXT_COLOR: u32 = 0xffffffff;
pub const RIVE_TRANSPARENT_COLOR: u32 = 0x00000000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SceneComponentPropKind {
    String,
    Number,
    Boolean,
    Color,
    Enum,
    Image,
    List,
    Trigger,
    Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneComponentPropDeclaration {
    #[serde(rename = "type")]
    pub kind: SceneComponentPropKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiple: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default)]
    pub engine_owned: bool,
    /// A files component's prop it may change (file format decision 78):
    /// each copy binds it two-way. The scene reads it like any other prop.
    #[serde(default, rename = "output", skip_serializing_if = "std::ops::Not::not")]
    pub writable: bool,
    /// The tag must hand in this input; enforced by the files compiler.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// A writable prop a copy may leave unbound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

pub type SceneComponentPropDeclarations = BTreeMap<String, SceneComponentPropDeclaration>;

/// The picture a view draws, named once. The key its bytes are read under
/// and the address they are fetched from are worked out from this, so they
/// cannot disagree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScenePicture {
    /// A picture in the workspace, `asset:<id>`.
    Workspace(String),
    /// A picture at its own address: http(s) or a `data:image` URI. Its
    /// bytes are kept under that address.
    Outside(String),
    /// A named icon.
    Icon(String),
    /// A picture card's picture: its asset, and the address the card gives
    /// for it.
    Card { asset: String, address: String },
    /// A `source` that could not be read: the view draws its stand-in,
    /// marked as failed.
    Unreadable,
}

impl ScenePicture {
    /// The key that identifies this picture and names its bytes.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Workspace(key) | Self::Outside(key) | Self::Icon(key) => Some(key),
            Self::Card { asset, .. } => Some(asset),
            Self::Unreadable => None,
        }
    }

    /// The address this picture's bytes are fetched from.
    pub fn address(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::Workspace(id) => Some(Cow::Owned(format!("asset:{id}"))),
            Self::Outside(address) | Self::Icon(address) => Some(Cow::Borrowed(address)),
            Self::Card { address, .. } => Some(Cow::Borrowed(address)),
            Self::Unreadable => None,
        }
    }
}

/// Nonserialized classification of the authored layout behavior that produced
/// one resolved View axis. Retained editor chrome consumes this metadata;
/// compiler JSON and published Rive records remain unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SceneViewAxisSizing {
    #[default]
    Fixed,
    Fill,
    Hug,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StackingSegment {
    pub z: f64,
    /// Paint order of the context-root view that authored this z level.
    /// Disambiguates equal-z sibling contexts so they stay atomic.
    pub seq: usize,
}

pub trait SceneViewLike {
    fn node_id(&self) -> &str;
    fn artboard_id(&self) -> &str;
    fn component_type(&self) -> Option<&str>;
    fn text_value(&self) -> Option<&str> {
        None
    }
    fn text_transform(&self) -> Option<&str> {
        None
    }
    fn text_align(&self) -> Option<&str> {
        None
    }
    fn text_white_space(&self) -> Option<&str> {
        None
    }
    fn text_wrap(&self) -> Option<&str> {
        None
    }
    fn text_overflow(&self) -> Option<&str> {
        None
    }
    fn overflow(&self) -> Option<&str> {
        None
    }
    fn overflow_x(&self) -> Option<&str> {
        None
    }
    fn overflow_y(&self) -> Option<&str> {
        None
    }
    fn font_family(&self) -> Option<&str> {
        None
    }
    fn font_weight(&self) -> Option<&Value> {
        None
    }
    fn font_style(&self) -> Option<&str> {
        None
    }
    fn font_asset_object_key(&self) -> Option<&str> {
        None
    }
    fn font_asset_unique_name(&self) -> Option<&str> {
        None
    }
    fn picture(&self) -> Option<&ScenePicture> {
        None
    }
    fn image_asset_unique_name(&self) -> Option<&str> {
        None
    }
    fn image_tint_color(&self) -> Option<u32> {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewBoxEdges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<f32>,
}

/// Resolved local-space inset from a compound control's outer box to the box
/// occupied by its editable text. This is transient lowering metadata: Rive
/// records still describe the field shape and text objects independently.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SceneViewTextContentInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SceneViewTextContentBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewBoxColors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<u32>,
}

/// One CSS dash pattern attached to an individual border side. Solid sides
/// omit the value; dotted sides use the same lengths with a round stroke cap.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewDashPattern {
    pub target_on: f32,
    pub target_off: f32,
    #[serde(default)]
    pub round_cap: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewBoxPatterns {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<SceneViewDashPattern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<SceneViewDashPattern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<SceneViewDashPattern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<SceneViewDashPattern>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewCornerRadii {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_left: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_right: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_right: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_left: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewTextRun {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_object_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_unique_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    /// The token the run's own color names whole (`var(--accent)`), so a
    /// themed one follows the theme (UNIV-3502).
    #[serde(skip)]
    pub color_token: Option<String>,
    /// CSS `text-decoration`: `none`, `underline` or `line-through`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_decoration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_size_adjust: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<SceneViewTextRunBinding>,
}

/// One Rive text modifier group on a text view, as `view.props.textModifiers`
/// holds it: Rive's own numbers at rest, with rotation in radians.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneTextModifier {
    pub name: String,
    pub modifier_flags: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub opacity: f32,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub ranges: Vec<SceneTextModifierRange>,
}

/// An `<svg>`'s bones, as `view.props.rig` holds them (file format
/// decision 136). When they are shown (`view.props.rigShowsBones`) the
/// `<svg>` draws them itself, in the drawing's points, over all its
/// artwork.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRig {
    /// The drawing's points per viewBox number: the files write a bone's
    /// numbers in the viewBox's, and its tracks' lengths too.
    pub scale: f32,
    pub bones: Vec<SceneRigBone>,
    /// The constraints on its bones (file format decision 139), in the
    /// order their tags are written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<SceneRigConstraint>,
}

/// One Rive constraint on a bone of an `<svg>`'s rig (file format decision
/// 139): its kind and its fields in Rive's own units, worked out from the
/// tag by the compiler. Every copy of the bone carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigConstraint {
    /// The bone it moves, by position in the rig: for IK, the chain's tip.
    pub bone: usize,
    pub kind: SceneRigConstraintKind,
    /// The element it follows, as that element's `view.props.rigTarget`
    /// names it: a follow path its shape, one in local space the shape's
    /// box, any other the node at the middle of its box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub strength: f32,
    /// Rive's transform space for what it reads from its target and what it
    /// writes: 0 world, 1 local.
    #[serde(default)]
    pub space: u32,
    /// The share of the target's number it copies, per axis (rotation reads
    /// the first); `None` keeps the bone's own.
    #[serde(default)]
    pub copy: [Option<f32>; 2],
    /// Whether the copied number adds to the bone's own.
    #[serde(default)]
    pub offset: bool,
    /// Its limits per axis in the bone's parent frame: radians for a
    /// rotation, the drawing's points for a translation, factors for a
    /// scale.
    #[serde(default)]
    pub min: [Option<f32>; 2],
    #[serde(default)]
    pub max: [Option<f32>; 2],
    /// IK: how many bones above its tip the chain bends.
    #[serde(default)]
    pub parent_bones: u32,
    /// IK: whether the chain bends the other way.
    #[serde(default)]
    pub invert: bool,
    /// Distance: its reach in the drawing's points. Follow path: how far
    /// along the path, 0 to 1.
    #[serde(default)]
    pub distance: f32,
    /// Distance: 0 stays closer, 1 further, 2 exactly at its reach.
    #[serde(default)]
    pub mode: u32,
    /// Follow path: whether the bone turns with the path.
    #[serde(default)]
    pub orient: bool,
}

/// Which of Rive's constraints a [`SceneRigConstraint`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneRigConstraintKind {
    Ik,
    Distance,
    Rotation,
    Translation,
    Scale,
    Transform,
    FollowPath,
}

/// One Rive bone of an `<svg>`'s rig: its rest pose in the drawing's own
/// points, with rotation in radians, each in its parent bone's frame (the
/// drawing's, for a bone at the top). A Rive `RootBone` (`root`) stands at
/// `x`, `y`; a `Bone` starts at its parent's tip, which `x`, `y` repeat as
/// the parent's length and 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigBone {
    pub name: String,
    /// The bone it hangs from, by position in the rig.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub root: bool,
    pub x: f32,
    pub y: f32,
    /// Its turn from its parent bone's, or from the drawing's x axis for a
    /// root bone.
    pub rotation: f32,
    pub length: f32,
}

/// A part of an `<svg>` that follows one of its bones, as
/// `view.props.rigHold` holds it: where the part's own box stands in the
/// drawing, and the bones from the rig's root down to the one it follows.
/// The part carries its own copy of those bones, as each part is mounted on
/// its own; every copy rests and moves as the drawing's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigHold {
    pub x: f32,
    pub y: f32,
    pub chain: Vec<SceneRigLink>,
    /// Bones the part does not follow that its copy still needs: the tip
    /// of an IK chain that bends a bone of `chain`, with the bones between,
    /// each naming the bone it hangs from. A copy carries every constraint
    /// on its bones, so it rests and moves as the drawing's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reach: Vec<SceneRigLink>,
}

/// One bone of a [`SceneRigHold`]'s chain: its position in the drawing's
/// rig and its rest pose there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigLink {
    pub index: usize,
    /// The bone it hangs from, by position in the rig: written on a
    /// [`SceneRigSkin`]'s bones, whose chains branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub root: bool,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub length: f32,
}

/// A shape of an `<svg>` that bends across its bones, as
/// `view.props.rigSkin` holds it (file format decision 137): Rive's `Skin`
/// on each of its paths, one `Tendon` per bone, and a `CubicWeight` on each
/// point. The shape carries its own copy of the bones it bends with, from
/// the rig's root down, as a part that follows one bone does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigSkin {
    /// Where the shape's first point stands in the drawing's points, which
    /// ties the bones' frame to its paint.
    pub first: [f32; 2],
    /// Every bone from the rig's root down to each bone it bends with, a
    /// bone before the bones that hang from it.
    pub bones: Vec<SceneRigLink>,
    /// The bones it bends with, by position in the rig, in tendon order:
    /// a weight's bone 1 is the first.
    pub tendons: Vec<usize>,
    /// Each fill contour's points' weights, in the drawing's order.
    pub contours: Vec<Vec<SceneSkinWeight>>,
    /// The same for the stroke's own contours, when it has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_contours: Option<Vec<Vec<SceneSkinWeight>>>,
}

/// A mesh laid over a component copy or a picture, as `view.props.rigMesh`
/// holds it (file format decision 140): Rive's `Mesh` under the host, a
/// `MeshVertex` with a plain `Weight` at each point, and a `Skin` with one
/// `Tendon` per bone. The host's bones are its own rig (`view.props.rig`).
/// Points are in the host's own points from its top-left corner: a
/// component's, or the picture's pixels. The mount lays the grid and works
/// out the weights no point states, as only it knows a picture's size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRigMesh {
    /// The bones it bends with, by position in the host's rig, in tendon
    /// order: a weight's bone 1 is the first.
    pub tendons: Vec<usize>,
    /// Columns and rows of cells over the whole host, its points read row
    /// by row from the top-left; `None` with stated `points`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<[u32; 2]>,
    /// Stated points, in the host's points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 2]>,
    /// Stated triangles, each by its corners' places in `points`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triangles: Vec<[u16; 3]>,
    /// Each point's weights as the file states them: a bone by its place
    /// in `tendons`, with its pull. `None` is a point the mount weighs.
    /// Empty when the file states none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<Option<Vec<(usize, f32)>>>,
    /// A component copy's cached picture's pixels per point, which its
    /// component's `BitmapCache` holds for every copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<f32>,
}

/// One point's pull on up to four bones, as Rive's `CubicWeight` packs it:
/// each byte of `values` a pull out of 255 and the same byte of `indices`
/// its tendon, counted from 1; the point, then its in and out handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneSkinWeight {
    pub values: u32,
    pub indices: u32,
    pub in_values: u32,
    pub in_indices: u32,
    pub out_values: u32,
    pub out_indices: u32,
}

/// One Rive text modifier range inside a [`SceneTextModifier`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneTextModifierRange {
    pub name: String,
    pub units_value: u32,
    pub modify_from: f32,
    pub modify_to: f32,
    pub strength: f32,
    pub falloff_from: f32,
    pub falloff_to: f32,
    pub offset: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewTextRunBinding {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    /// Authored list-alias identity for relative/name-based bindings.
    ///
    /// This must survive lowering independently of the property name so the
    /// editor can prove that `alias.property` belongs to the Projection.List
    /// body that owns the text run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_name: Option<String>,
    /// Authored semantic property name for relative/name-based bindings.
    ///
    /// ProjectDO's relative `pathIds` are stable name hashes, not the Rive
    /// ViewModel property's numeric schema id. Retaining the name keeps that
    /// distinction explicit until the runtime-local mount resolves the typed
    /// string property.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub once: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_to_target_runs_first: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub converter_id: Option<String>,
    /// Ordered source-to-target converter chain carried by a
    /// `Projection.Value` expression.
    ///
    /// A nested `conv(outer, conv(inner, path))` expression is represented as
    /// `[inner, outer]`. The older singular `converter_id` above remains the
    /// authored text-run binding field; the editor combines the two forms at
    /// its runtime-local mount boundary.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub converter_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_based: Option<bool>,
    /// Optional reactive equality which supplies this relative boolean source.
    ///
    /// Like ordinary conditional visibility, this is retained only by the
    /// native editor/runtime authoring path. The published record graph sees
    /// the resulting typed boolean property and converter data bind, not this
    /// document-side expression description.
    #[serde(skip)]
    pub string_match_relation: Option<SceneViewStringMatchBooleanRelation>,
    /// Generated string-output map owned by this exact Text expression.
    /// Shared document lowering promotes it into the same converter catalog as
    /// durable converter rows before either retained mounting or publication.
    #[serde(skip)]
    pub generated_map_converter: Option<SceneViewGeneratedTextMapConverter>,
}

/// Mount-only description of one converter generated from a supported Text
/// conditional. Keeping the expression provenance beside the binding avoids a
/// second View-AST walk while leaving the public/published SceneView JSON shape
/// unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewGeneratedTextMapConverter {
    pub node_id: String,
    pub cases: std::collections::BTreeMap<String, String>,
    pub predicate: Option<SceneViewGeneratedStringMismatchConverter>,
}

/// Authored image-box semantics retained until the runtime-local projection seam.
///
/// The SceneView's `width`/`height` remain the authored destination box. This
/// metadata supplies the source dimensions and fit/crop operation needed to
/// project either intrinsic Image geometry or a normalized crop mesh into it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneImageBox {
    pub intrinsic_width: f32,
    pub intrinsic_height: f32,
    #[serde(default)]
    pub fit: ImageBoxFit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<NormalizedImageCrop>,
    #[serde(default)]
    pub alignment_x: f32,
    #[serde(default)]
    pub alignment_y: f32,
}

/// One exact authored or token input retained by a consumer-owned color edge.
///
/// These values are mount-time dependency provenance only. A literal color may
/// change without changing the dependency graph; missing/present transitions
/// and alias rewrites require the consumer's lowering rule to remount and
/// install a new closure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewColorDependency {
    pub input: crate::DocumentInput,
    pub expectation: SceneViewColorDependencyExpectation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneViewColorDependencyExpectation {
    Missing,
    Alias(String),
    Color,
    /// The body does not own viewport paint until it resolves to an opaque
    /// color. `clear` is whether it paints nothing (`transparent`, `none` or
    /// zero alpha), which decides the backing's fallback (UNIV-5679).
    NonOpaque { clear: bool },
}

/// Typed equality relation retained by one relative list-item boolean.
///
/// The item side remains semantic because relative list paths use authored
/// names; the comparison side retains its absolute document identity path.
/// Runtime property ordinals are still resolved only by the mounted catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewStringMatchBooleanRelation {
    pub item_string_property_name: String,
    pub match_view_model_path_ids: Vec<u32>,
    pub match_child_property_names: Vec<String>,
    pub match_property_id: u32,
    pub match_property_name: String,
}

/// Which of a view's paints follows the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SceneViewThemeSlot {
    /// The view's fill (its background, or a vector's fill).
    Fill,
    /// The view's border stroke, every side.
    Border,
    /// A text run's color, by its index among the text's drawn runs: a run
    /// in the text's own color, or in a themed token of its own.
    TextRun(usize),
    /// A named icon's color, which its picture is tinted in: the icon
    /// follows the theme by picture ([`scene_view_theme_icon`]).
    IconTint,
}

/// A paint whose color comes whole from a token the screen gives a
/// different dark color (spec decision 39). It is bound to the `Theme`
/// global's color property `property`, so it follows whichever `Theme`
/// instance the host binds. `light` is the color it draws with the
/// default instance, `dark` the one it draws with the `dark` instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewThemeColor {
    pub slot: SceneViewThemeSlot,
    pub property: String,
    pub light: u32,
    pub dark: u32,
}

impl SceneViewThemeColor {
    /// Opaque in both appearances, as a screen's backing must be.
    pub fn opaque(&self) -> bool {
        self.light >> 24 == 0xff && self.dark >> 24 == 0xff
    }
}

/// One style longhand the lowering only copied into the view's CSS record
/// (UNIV-6292): its literal authored value, read from the row's own style,
/// that no token, expression, breakpoint or split owns. The editor mount
/// turns it into a value edge that writes the record in place; the
/// lowering leaves out every longhand it read for anything else.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneViewRecordInput {
    pub longhand: String,
    pub value: serde_json::Value,
}

/// Mount-time literal or transitive token closure for one resolved scene color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewColorBinding {
    pub dependencies: Vec<SceneViewColorDependency>,
    pub terminal: crate::DocumentInput,
}

/// Direct semantic boolean visibility source for one authored branch root.
///
/// This mount-only value keeps durable ViewModel identities at the document
/// seam. Runtime property keys and converter records remain private to the
/// typed authoring layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewVisibilityBinding {
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    /// ProjectDO ViewModel node owning a relative list-item property.
    /// Absolute bindings leave both semantic fields absent and carry their
    /// complete root-to-property identity path above.
    pub semantic_view_model_node_id: Option<String>,
    /// ProjectDO property name for a relative list-item source. Relative
    /// `pathIds` are name hashes, not Rive schema property identities, so the
    /// mount resolves this name against the list item's typed model.
    pub semantic_property_name: Option<String>,
    /// Optional reactive source for the relative boolean above. Ordinary
    /// boolean bindings leave this absent.
    pub string_match_relation: Option<SceneViewStringMatchBooleanRelation>,
    /// Generated string-mismatch stage for a canonical relative
    /// `alias.property ===/!== "literal"` predicate.
    pub generated_string_mismatch_converter: Option<SceneViewGeneratedStringMismatchConverter>,
    /// Ordered source-to-target converter chain from the ProjectDO
    /// expression. Visibility inversion for the alternate branch is applied
    /// after this authored chain.
    pub converter_ids: Vec<String>,
    pub condition: SceneViewVisibilityCondition,
    /// Hide a false branch from authored flex layout as well as paint.
    /// Ordinary `visibility` conditionals leave this false so both branches
    /// continue to share their authored slot.
    pub collapse_layout: bool,
}

/// Native transform field a view-model number drives (UNIV-3470).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SceneViewTransformProperty {
    /// Degrees in the document; lowering appends a degrees-to-radians
    /// converter so the runtime field receives radians.
    Rotation,
    ScaleX,
    ScaleY,
}

/// A view-model number bound to one native transform field of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewTransformBinding {
    pub property: SceneViewTransformProperty,
    pub binding: SceneViewNumberBinding,
}

/// Direct numeric source for one authored scalar runtime property.
///
/// The first supported target is world opacity. Keeping this source typed and
/// mount-only prevents arbitrary document expressions from leaking into Rive
/// records or becoming an implicit converter language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewNumberBinding {
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    pub semantic_view_model_node_id: Option<String>,
    pub semantic_property_name: Option<String>,
    /// Ordered source-to-target converter chain from the ProjectDO
    /// expression.
    pub converter_ids: Vec<String>,
    pub direction: Option<String>,
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
}

/// An image asset read directly from a view model into a native Image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewImageBinding {
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    pub semantic_view_model_node_id: Option<String>,
    pub semantic_property_name: Option<String>,
    pub once: bool,
}

/// Semantic style leaf targeted by one runtime ViewModel binding.
///
/// These names intentionally remain ProjectDO/CSS vocabulary. The editor
/// mount owns expansion onto the concrete Rive paint and geometry records
/// created by the view rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneViewStyleProperty {
    BackgroundColor,
    BorderColor,
    BorderWidth,
    FontSize,
    LineHeight,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    PositionTop,
    PositionRight,
    PositionBottom,
    PositionLeft,
    /// The view's transform rotation, in radians (UNIV-3538), and scale
    /// (UNIV-3580). They target the same transform carrier and pivot as a
    /// bound or static rotation and scale.
    Rotation,
    ScaleX,
    ScaleY,
    /// A scroll view's ScrollConstraint values (UNIV-4728): where it is, how
    /// far along, which item leads, how fast it moves and whether it moves.
    ScrollOffsetX,
    ScrollOffsetY,
    ScrollPercentX,
    ScrollPercentY,
    ScrollIndex,
    ScrollVelocityX,
    ScrollVelocityY,
    ScrollActive,
}

impl SceneViewStyleProperty {
    /// The transform field this style leaf drives, if it drives one.
    pub fn transform_property(self) -> Option<SceneViewTransformProperty> {
        match self {
            Self::Rotation => Some(SceneViewTransformProperty::Rotation),
            Self::ScaleX => Some(SceneViewTransformProperty::ScaleX),
            Self::ScaleY => Some(SceneViewTransformProperty::ScaleY),
            _ => None,
        }
    }
}

/// Typed source for a dynamic style expression.
///
/// This carries only durable ProjectDO/ViewModel identity. Visibility
/// polarity, Rive records, and raw runtime property keys are deliberately not
/// part of the style seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewStyleSource {
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    pub semantic_view_model_node_id: Option<String>,
    pub semantic_property_name: Option<String>,
    pub string_match_relation: Option<SceneViewStringMatchBooleanRelation>,
    /// Generated string-mismatch stage for a canonical relative
    /// `alias.property ===/!== "literal"` style predicate.
    ///
    /// The Map deliberately produces `false` for the literal and truthy for
    /// every other string. Predicate polarity remains in the conditional
    /// branch normalization, while this mount-only descriptor pins the exact
    /// generated converter definition and its position in the source chain.
    pub generated_string_mismatch_converter: Option<SceneViewGeneratedStringMismatchConverter>,
    pub converter_ids: Vec<String>,
}

/// Mount-only ProjectDO Map generated for a relative string predicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewGeneratedStringMismatchConverter {
    pub node_id: String,
    pub literal: String,
}

/// Conditional numeric style value driven by one typed boolean source.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneViewNumberStyleBinding {
    pub property: SceneViewStyleProperty,
    pub source: SceneViewStyleSource,
    /// Value when the typed source boolean is true.
    pub true_value: f32,
    /// Value when the typed source boolean is false.
    pub false_value: f32,
    /// Compiler-generated converter definitions for a declared Match output.
    /// Empty retains the established two-branch conditional mount path.
    pub generated_converters: Vec<SceneDataConverter>,
}

/// Numeric style value driven directly by a typed source and converters.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneViewDirectNumberStyleBinding {
    pub property: SceneViewStyleProperty,
    pub source: SceneViewStyleSource,
    pub direction: Option<String>,
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
}

/// Color style value driven by a typed source and optional converter chain.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneViewColorStyleBinding {
    pub property: SceneViewStyleProperty,
    pub source: SceneViewStyleSource,
    pub generated_converters: Vec<SceneDataConverter>,
    pub direction: Option<String>,
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
}

/// One supported dynamic style leaf retained only to the editor mount seam.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneViewStyleBinding {
    Number(SceneViewNumberStyleBinding),
    DirectNumber(SceneViewDirectNumberStyleBinding),
    Color(SceneViewColorStyleBinding),
}

impl SceneViewStyleBinding {
    pub const fn property(&self) -> SceneViewStyleProperty {
        match self {
            Self::Number(binding) => binding.property,
            Self::DirectNumber(binding) => binding.property,
            Self::Color(binding) => binding.property,
        }
    }

    pub const fn source(&self) -> &SceneViewStyleSource {
        match self {
            Self::Number(binding) => &binding.source,
            Self::DirectNumber(binding) => &binding.source,
            Self::Color(binding) => &binding.source,
        }
    }
}

/// Semantic source for a `Projection.List` empty fallback.
///
/// The editor mount turns list cardinality into visibility with native typed
/// converter records. The document seam retains only the resolved list path;
/// no Rive property key or converter object identity leaks into lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewListEmptyBinding {
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
    pub converter_ids: Vec<String>,
    pub view_model_path_ids: Vec<u32>,
    pub child_property_names: Vec<String>,
    pub property_id: u32,
    pub property_name: Option<String>,
    /// Editor-mount decoration, false at lowering: this fallback swaps a
    /// flex flow slot with its list's adopted layout Item, so the mount
    /// drives its Item's displayValue from the list length in addition to
    /// the opacity toggle.
    pub slot_display: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneViewVisibilityCondition {
    WhenTrue,
    WhenFalse,
}

/// Exact durable owner and JSON path for a View AST node embedded inside a
/// ProjectDO row (for example a Conditional branch or List body item).
///
/// The semantic node id remains the runtime-facing identity. This mount-only
/// source is the editor binding graph's durable identity and is never emitted
/// into compiler compatibility JSON or published records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewEmbeddedSource {
    pub owner_node_id: String,
    pub path: Vec<String>,
}

/// Token-resolved CSS `linear-gradient(...)` or `radial-gradient(...)`
/// background carried on a view.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewGradient {
    /// Linear only. CSS gradient angle in degrees: 0 = to top, 90 = to
    /// right, 180 = to bottom, 270 = to left.
    pub angle_deg: f32,
    /// A radial gradient's ending shape and center; `None` for a linear one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radial: Option<crate::CssRadialGradient>,
    /// Estimated laid-out box the gradient line spans, resolved top-down from
    /// the artboard (percent against the parent box; fill/hug approximate to
    /// the available box). Zero means unresolved — consumers fall back to the
    /// view's static dimensions.
    #[serde(default)]
    pub box_width: f32,
    #[serde(default)]
    pub box_height: f32,
    pub stops: Vec<SceneViewGradientStop>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewGradientStop {
    pub color: u32,
    /// Normalized position along the gradient line (0..1).
    pub position: f32,
}

/// Canonical outer or inset box shadow carried across document-shaped scene
/// lowering. Color alpha and shape opacity remain distinct so React-Native's
/// `shadowOpacity` contract does not destroy the authored color value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneViewBoxShadow {
    pub color: u32,
    #[serde(default = "default_shadow_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub offset_x: f32,
    #[serde(default)]
    pub offset_y: f32,
    #[serde(default)]
    pub blur_radius: f32,
    #[serde(default)]
    pub spread_distance: f32,
    #[serde(default)]
    pub inset: bool,
}

/// One durable ProjectDO binding carried by a component-instance host.
///
/// Paths remain semantic strings at this seam. The editor resolves them
/// against its typed ViewModel catalog when mounting; compiler ordinals and
/// runtime property keys never enter the document-shaped scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneComponentDataBinding {
    pub from_path: String,
    pub to_path: String,
    pub direction: SceneComponentDataBindingDirection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub converter_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<SceneComponentBindingFlags>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneComponentBindingFlags {
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneComponentDataBindingDirection {
    ToTarget,
    ToSource,
    TwoWay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneComponentInputBinding {
    pub target_kind: SceneComponentInputTargetKind,
    pub input_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_machine_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneComponentInputTargetKind {
    StateMachine,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneComponentInitialOverride {
    pub to_path: String,
    pub value: Value,
}

/// Authoritative durable metadata for one component View row.
///
/// The row owns these values even when its embedded View payload contains a
/// stale `componentInstance` object. `view_node_id` is normalized to the
/// durable row identity during document lowering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneComponentInstance {
    #[serde(default)]
    pub sizing: SceneComponentSizing,
    #[serde(default)]
    pub component_artboard_id: String,
    #[serde(default)]
    pub view_node_id: String,
    #[serde(default)]
    pub child_vm_ref_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_bindings: Vec<SceneComponentDataBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_bindings: Vec<SceneComponentInputBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initial_overrides: Vec<SceneComponentInitialOverride>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneComponentSizing {
    /// Existing documents retain their authored independent-axis scaling.
    #[default]
    Scale,
    /// Preserve artwork aspect ratio inside the authored box.
    Fit,
    /// Resize the mounted layout, independently of the reusable definition.
    Layout,
}

const fn default_shadow_opacity() -> f32 {
    1.0
}

impl Default for SceneViewBoxShadow {
    fn default() -> Self {
        Self {
            color: 0xff00_0000,
            opacity: default_shadow_opacity(),
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_distance: 0.0,
            inset: false,
        }
    }
}

/// Incoming text context actually consumed by an ordinary view. Extraction
/// carries this fact separately from bindable scalar appearance inputs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneInheritedTextContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size_adjust: Option<String>,
}
impl SceneInheritedTextContext {
    pub fn is_empty(&self) -> bool {
        self.font_size.is_none() && self.text_size_adjust.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneView<
    BoxEdges = SceneViewBoxEdges,
    CornerRadii = SceneViewCornerRadii,
> {
    /// Mount-time dependency provenance. This is deliberately absent from
    /// compiler JSON and published records.
    #[serde(skip)]
    pub document_inputs: Vec<crate::DocumentInput>,
    #[serde(skip)]
    pub semantics: Option<crate::semantics::SceneSemantics>,
    #[serde(skip)]
    pub focusable: bool,
    /// Direct token closure for the ordinary view's fill color. This is kept
    /// separate from `document_inputs` so editor mounts can promote only this
    /// field to a retained value edge without weakening unrelated structural
    /// dependencies.
    #[serde(skip)]
    pub background_color_binding: Option<SceneViewColorBinding>,
    /// Style longhands copied unchanged into the view's CSS record, which an
    /// editor mount writes in place. Kept apart from `document_inputs` as the
    /// color binding is.
    #[serde(skip)]
    pub record_inputs: Vec<SceneViewRecordInput>,
    /// Whether something besides the record reads this view's record
    /// values (a geometry track baked from its box, a script that draws its
    /// Screen), so none of them is written in place.
    #[serde(skip)]
    pub record_edges_withheld: bool,
    /// Direct boolean visibility source. This is consumed only by the typed
    /// editor/runtime authoring path and deliberately omitted from compiler
    /// compatibility JSON.
    #[serde(skip)]
    pub visibility_binding: Option<SceneViewVisibilityBinding>,
    /// Layout-membership predicate retained separately when a layout
    /// Conditional directly contains another visibility Conditional.
    #[serde(skip)]
    pub layout_visibility_binding: Option<SceneViewVisibilityBinding>,
    /// Direct numeric opacity source. This is consumed only by the typed
    /// editor/runtime authoring path and omitted from compiler JSON.
    #[serde(skip)]
    pub opacity_binding: Option<SceneViewNumberBinding>,
    #[serde(skip)]
    pub image_binding: Option<SceneViewImageBinding>,
    #[serde(skip)]
    pub video_bindings: Vec<crate::video::VideoBinding>,
    /// Bound rotation and scale, mounted on the view's transform carrier so
    /// they pivot like static and animated transforms.
    #[serde(skip)]
    pub transform_bindings: Vec<SceneViewTransformBinding>,
    /// Typed dynamic style leaves. ProjectDO semantics stop here; the editor
    /// mount expands each leaf onto the ordinary view's retained physical
    /// records without exposing Rive property keys to document lowering.
    #[serde(skip)]
    pub style_bindings: Vec<SceneViewStyleBinding>,
    /// Paints that follow the theme, bound to the `Theme` global (spec
    /// decision 39).
    #[serde(skip)]
    pub theme_colors: Vec<SceneViewThemeColor>,
    /// List-cardinality visibility for an authored empty fallback.
    #[serde(skip)]
    pub list_empty_binding: Option<SceneViewListEmptyBinding>,
    /// Durable ProjectDO address for an inline View AST node. Ordinary row-
    /// backed Views leave this absent and own their row directly.
    #[serde(skip)]
    pub embedded_source: Option<SceneViewEmbeddedSource>,
    /// Durable node identities whose authored layout was consumed while this
    /// view's flattened geometry was resolved. The identities remain
    /// address-neutral so editor mounts can translate them into their own
    /// structural input space without leaking editor types into lowering.
    #[serde(skip)]
    pub layout_dependency_node_ids: Vec<String>,
    /// Durable siblings which do not currently contribute to this view's
    /// flattened geometry, but can enter the containing flow after changing
    /// their layout membership (`position`, `display`, or `hidden`).
    ///
    /// Keeping this distinct from [`Self::layout_dependency_node_ids`] lets
    /// retained editors invalidate on membership transitions without treating
    /// unrelated hot transform/value leaves on an absolute sibling as layout
    /// dependencies. This provenance is likewise absent from compiler JSON
    /// and published records.
    #[serde(skip)]
    pub layout_membership_dependency_node_ids: Vec<String>,
    /// Exact design-token provenance for this view's own layout-membership
    /// fields (`display` and `position`).
    ///
    /// Consumers which currently exclude this view from flex geometry retain
    /// these inputs separately from its broader [`Self::document_inputs`], so
    /// token-driven membership changes invalidate flow without promoting
    /// unrelated token-backed geometry or paint fields.
    #[serde(skip)]
    pub layout_membership_document_inputs: Vec<crate::DocumentInput>,
    /// Durable descendants consumed as inline runs by this Text view.
    ///
    /// These nodes do not materialize their own runtime objects, so retained
    /// editor mounts subscribe the parent text unit to their content, style,
    /// and topology instead.
    #[serde(skip)]
    pub inline_text_dependency_node_ids: Vec<String>,
    /// Preorder paint rank from the truthful ProjectDO view tree. Flattened
    /// descendants are runtime siblings, so this preserves CSS parent-before-
    /// child paint order without leaking another serialized source of truth.
    #[serde(skip)]
    pub paint_order: Option<usize>,
    /// Effective authored stacking-context path used with `paint_order`.
    /// `z_index` retains its compatibility JSON shape, including historical
    /// sibling defaults.
    #[serde(skip)]
    pub stacking_path: Vec<StackingSegment>,
    /// Transient proof that the flattened x coordinate is still carried by
    /// the durable node's direct `style.x` leaf.
    #[serde(skip)]
    pub x_binding: OrdinaryViewAxisBinding,
    /// Transient proof that the flattened y coordinate is still carried by
    /// the durable node's direct `style.y` leaf.
    #[serde(skip)]
    pub y_binding: OrdinaryViewAxisBinding,
    #[serde(skip)]
    pub width_sizing: SceneViewAxisSizing,
    #[serde(skip)]
    pub height_sizing: SceneViewAxisSizing,
    /// Resolved border + padding inset for a compound TextInput's editable
    /// text box. Ordinary Text and View nodes leave this absent.
    #[serde(skip)]
    pub text_content_insets: Option<SceneViewTextContentInsets>,
    #[serde(skip)]
    pub inherited_text_context: SceneInheritedTextContext,
    pub node_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rendered_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_path: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_path: Option<Vec<String>>,
    pub artboard_id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_parent_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_parent_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_y: Option<f32>,
    pub width: f32,
    pub height: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_fallback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<u32>,
    /// A picture's or video's `background_color` is paint the file wrote, not
    /// the `color` fallback.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picture_background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_gradient: Option<SceneViewGradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_geometry: Option<crate::vector_geometry::VectorGeometry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub box_shadows: Vec<SceneViewBoxShadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<BoxEdges>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_colors: Option<SceneViewBoxColors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_patterns: Option<SceneViewBoxPatterns>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_radius: Option<CornerRadii>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow_x: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow_y: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component_artboard_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component_instance: Option<SceneComponentInstance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_runs: Vec<SceneViewTextRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_modifiers: Vec<SceneTextModifier>,
    /// An `<svg>`'s bones (file format decision 136), or a component
    /// copy's or a picture's that a mesh bends (decision 140).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig: Option<SceneRig>,
    /// A part of an `<svg>` that follows one of its bones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig_hold: Option<SceneRigHold>,
    /// A shape of an `<svg>` that bends across its bones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig_skin: Option<SceneRigSkin>,
    /// A component copy or a picture a mesh bends (decision 140).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig_mesh: Option<SceneRigMesh>,
    /// Whether the rig's bones draw, as the screenshot tool asks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rig_shows_bones: bool,
    /// Whether the rig's bones carry their bars even while they do not
    /// draw: on the editor canvas they are always there, hidden, so a
    /// selection shows them in place
    /// ([UNIV-6791](https://universe.basis.dev/issue/UNIV-6791)). A
    /// published file has bars only where it shows bones.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rig_bone_bars: bool,
    /// A shape a bone constraint follows (file format decision 139): it
    /// carries a node at the middle of its box for the constraint to follow.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rig_target: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_edit_target: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_transform: Option<String>,
    /// CSS `text-decoration`: `none`, `underline` or `line-through`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_decoration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_size_adjust: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_dashed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_dash_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_dash_gap: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_dash_round_cap: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_object_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_asset_unique_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_white_space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_wrap: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_overflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_overflow_wrap: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_word_break: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_line_clamp: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_editable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secure_text_entry: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<crate::video::AuthoredVideo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_asset_id: Option<u32>,
    /// The picture this view draws.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<ScenePicture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_asset_unique_name: Option<String>,
    /// Effective object-fit semantics for an ordinary Image system component.
    ///
    /// The encoded resource supplies intrinsic dimensions at the editor
    /// resource boundary, so document lowering retains only the authored fit.
    /// Icons and non-image Views leave this absent.
    #[serde(skip)]
    pub ordinary_image_fit: Option<ImageBoxFit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_box: Option<SceneImageBox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_clip_radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressable: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z_index: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrollable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_constraint_object_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_content_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_content_height: Option<f32>,
    /// Extent along Y contributed by absolutely-positioned direct children of
    /// a ScrollView. Absolute children never grow the content owner's flex
    /// hug, so this is the only extent the content min-height must floor for
    /// the runtime ScrollConstraint clamp to reach them; flow children grow
    /// (and shrink) the solve naturally. Lowering-internal provenance.
    #[serde(skip)]
    pub scroll_absolute_extent_y: Option<f32>,
    /// Whether this view is absolutely positioned in its parent's flow.
    /// Lowering-internal provenance for scroll-extent classification.
    #[serde(skip)]
    pub absolute_in_parent_flow: bool,
    /// Whether the parent's flow cannot change this view's authored width:
    /// it is out of flow, the cross axis of a column, or a row item that
    /// neither grows nor shrinks. Lowering-internal provenance (UNIV-6292).
    #[serde(skip)]
    pub width_is_its_own: bool,
    /// The same for the authored height: out of flow, the cross axis of a
    /// row, or a column item that neither grows nor shrinks (UNIV-6292).
    #[serde(skip)]
    pub height_is_its_own: bool,
    /// Whether the authored width and height are literal pixels that no
    /// flex basis, growth, minimum, maximum or aspect ratio changes.
    /// Lowering-internal provenance (UNIV-6292).
    #[serde(skip)]
    pub size_is_fixed: bool,
    /// Whether any length in the view's resolved record (sizes, limits,
    /// flex basis, gaps, padding, margin, insets, border) is other than
    /// pixels or auto, after tokens resolve: a percentage or `calc()` that
    /// reads the parent. Lowering-internal provenance (UNIV-6292).
    #[serde(skip)]
    pub record_reads_parent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_content_inset_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_content_inset_y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_offset_y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_max_offset_y: Option<f32>,
}

impl<BoxEdges, CornerRadii> Default
    for SceneView<BoxEdges, CornerRadii>
{
    fn default() -> Self {
        Self {
            document_inputs: Vec::new(),
            semantics: None,
            focusable: false,
            background_color_binding: None,
            record_inputs: Vec::new(),
            record_edges_withheld: false,
            visibility_binding: None,
            layout_visibility_binding: None,
            opacity_binding: None,
            image_binding: None,
            video_bindings: Vec::new(),
            transform_bindings: Vec::new(),
            style_bindings: Vec::new(),
            theme_colors: Vec::new(),
            list_empty_binding: None,
            embedded_source: None,
            layout_dependency_node_ids: Vec::new(),
            layout_membership_dependency_node_ids: Vec::new(),
            layout_membership_document_inputs: Vec::new(),
            inline_text_dependency_node_ids: Vec::new(),
            paint_order: None,
            stacking_path: Vec::new(),
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width_sizing: SceneViewAxisSizing::Fixed,
            height_sizing: SceneViewAxisSizing::Fixed,
            text_content_insets: None,
            inherited_text_context: SceneInheritedTextContext::default(),
            node_id: String::new(),
            view_node_id: None,
            rendered_node_id: None,
            instance_path: None,
            repeat_path: None,
            artboard_id: String::new(),
            name: String::new(),
            x: 0.0,
            y: 0.0,
            runtime_parent_node_id: None,
            clip_parent_node_id: None,
            runtime_x: None,
            runtime_y: None,
            rotation: None,
            scale_x: None,
            scale_y: None,
            width: 0.0,
            height: 0.0,
            color: None,
            color_fallback: None,
            background_color: None,
            picture_background: false,
            background_gradient: None,
            vector_geometry: None,
            box_shadows: Vec::new(),
            text_color: None,
            border_color: None,
            border_width: None,
            border_colors: None,
            border_patterns: None,
            border_radius: None,
            opacity: None,
            overflow: None,
            overflow_x: None,
            overflow_y: None,
            component_type: None,
            component_artboard_id: None,
            component_instance: None,
            text_value: None,
            text_runs: Vec::new(),
            text_modifiers: Vec::new(),
            rig: None,
            rig_hold: None,
            rig_skin: None,
            rig_mesh: None,
            rig_shows_bones: false,
            rig_bone_bars: false,
            rig_target: false,
            text_edit_target: None,
            text_transform: None,
            text_decoration: None,
            text_size_adjust: None,
            font_size: None,
            line_height: None,
            letter_spacing: None,
            stroke_width: None,
            stroke_dashed: None,
            stroke_dash_length: None,
            stroke_dash_gap: None,
            stroke_dash_round_cap: None,
            font_asset_id: None,
            font_asset_object_key: None,
            font_asset_unique_name: None,
            font_family: None,
            font_weight: None,
            font_style: None,
            text_align: None,
            text_white_space: None,
            text_wrap: None,
            text_overflow: None,
            text_overflow_wrap: None,
            text_word_break: None,
            text_line_clamp: None,
            max_lines: None,
            input_value: None,
            input_placeholder: None,
            input_editable: None,
            keyboard_type: None,
            secure_text_entry: None,
            multiline: None,
            max_length: None,
            video: None,
            image_asset_id: None,
            picture: None,
            image_asset_unique_name: None,
            ordinary_image_fit: None,
            image_box: None,
            screen_clip_radius: None,
            pressable: None,
            z_index: None,
            visible: None,
            scrollable: None,
            scroll_constraint_object_key: None,
            scroll_content_width: None,
            scroll_content_height: None,
            scroll_absolute_extent_y: None,
            absolute_in_parent_flow: false,
            width_is_its_own: false,
            height_is_its_own: false,
            size_is_fixed: false,
            record_reads_parent: false,
            scroll_content_inset_x: None,
            scroll_content_inset_y: None,
            scroll_offset_y: None,
            scroll_max_offset_y: None,
        }
    }
}

impl<BoxEdges, CornerRadii>
    SceneView<BoxEdges, CornerRadii>
{
    /// The authored padding defines the editable viewport. Native TextInput
    /// aligns its glyphs within that viewport; do not collapse it to one line.
    pub fn text_layout_insets(&self) -> SceneViewTextContentInsets {
        self.text_content_insets.unwrap_or_default()
    }

    /// Return the stable editable text box without changing the outer field
    /// geometry used for hit testing and shape rendering.
    pub fn text_content_box(&self) -> SceneViewTextContentBox {
        let insets = self.text_layout_insets();
        SceneViewTextContentBox {
            x: self.x + insets.left,
            y: self.y + insets.top,
            width: (self.width - insets.left - insets.right).max(0.0),
            height: (self.height - insets.top - insets.bottom).max(0.0),
        }
    }

    /// The record inputs an editor mount writes in place (UNIV-6292): a
    /// plain box's only (see [`Self::lays_out_from_record`]), and none for a
    /// view the lowering withheld them from (an animated or scripted one).
    /// Other views split or measure their style beside the record, so their
    /// values stay structural. The view's own
    /// value edges and its layout consumers' structural inputs both read
    /// this, so they agree on which inputs left the rebuild.
    pub fn record_edge_inputs(&self) -> &[SceneViewRecordInput] {
        if self.lays_out_from_record() && !self.record_edges_withheld {
            &self.record_inputs
        } else {
            &[]
        }
    }

    /// Whether what this view measures from its own box cannot change with
    /// the record values of the boxes around it, with no percentage anywhere
    /// in its record: for a text, its wrap width, a literal pixel width the
    /// parent's flow cannot grow or shrink ([`Self::width_is_its_own`]); for
    /// any other view (a vector's geometry), an absolutely positioned box with
    /// literal pixel width and height. Such a view then reads nothing of its
    /// neighbours (UNIV-6292).
    pub fn box_is_its_own(&self) -> bool {
        let pixels = |value: &serde_json::Value| match value {
            serde_json::Value::Number(_) => true,
            serde_json::Value::String(text) => {
                let number = text.trim().strip_suffix("px").unwrap_or(text.trim());
                number.parse::<f64>().is_ok_and(f64::is_finite)
            }
            _ => false,
        };
        let sized = |longhand: &str| {
            self.record_inputs
                .iter()
                .any(|input| input.longhand == longhand && pixels(&input.value))
        };
        let no_percent = !self.record_reads_parent;
        // A text measures only its wrap width from its box.
        if rive_scene_is_text_component(self.component_type.as_deref()) {
            return self.width_is_its_own && sized("width") && no_percent;
        }
        self.absolute_in_parent_flow && sized("width") && sized("height") && no_percent
    }

    /// Whether this view keeps its literal pixel size when a neighbour's
    /// width or height changes: fixed on both axes, with no flex basis,
    /// growth, minimum, maximum or aspect ratio, and on each axis out of
    /// the parent's flow, its cross axis, or an item that cannot shrink (a
    /// flex item shrinks by default once its line overflows) (UNIV-6292).
    pub fn size_is_its_own(&self) -> bool {
        self.size_is_fixed
            && self.width_is_its_own
            && self.height_is_its_own
            && !self.record_reads_parent
    }

    /// Whether this view is a box the runtime lays out from its CSS record
    /// alone, the one proven kind (UNIV-6292): a plain `View` or `Pressable`
    /// box, not a component instance; unrotated and unscaled, with no
    /// picture or video fit, vector geometry, scrolling, gradient background,
    /// and not a generated list item. Any other view (a text, a text input,
    /// a picture, an icon, a component sized by Layout, Scale or Fit)
    /// measures something from the record values around it when it lowers
    /// (a wrap width, a fit, a scale, a gradient's end points, which layout
    /// cannot move at runtime), so a dependency's record values stay in its
    /// structural inputs and its own values stay structural, main's path.
    pub fn lays_out_from_record(&self) -> bool {
        let instance = self.component_artboard_id.is_some() || self.component_instance.is_some();
        matches!(self.component_type.as_deref(), Some("View" | "Pressable"))
            && !instance
            && self.rotation.unwrap_or(0.0) == 0.0
            && self.scale_x.unwrap_or(1.0) == 1.0
            && self.scale_y.unwrap_or(1.0) == 1.0
            && self.video.is_none()
            && self.ordinary_image_fit.is_none()
            && self.vector_geometry.is_none()
            && self.scrollable != Some(true)
            && self.background_gradient.is_none()
            && !self.artboard_id.starts_with("nuxie_list_item_")
    }
}

impl<BoxEdges, CornerRadii> SceneViewLike
    for SceneView<BoxEdges, CornerRadii>
{
    fn node_id(&self) -> &str {
        &self.node_id
    }

    fn artboard_id(&self) -> &str {
        &self.artboard_id
    }

    fn component_type(&self) -> Option<&str> {
        self.component_type.as_deref()
    }

    fn text_value(&self) -> Option<&str> {
        self.text_value.as_deref()
    }

    fn text_transform(&self) -> Option<&str> {
        self.text_transform.as_deref()
    }

    fn text_align(&self) -> Option<&str> {
        self.text_align.as_deref()
    }

    fn text_white_space(&self) -> Option<&str> {
        self.text_white_space.as_deref()
    }

    fn text_wrap(&self) -> Option<&str> {
        self.text_wrap.as_deref()
    }

    fn text_overflow(&self) -> Option<&str> {
        self.text_overflow.as_deref()
    }

    fn overflow(&self) -> Option<&str> {
        self.overflow.as_deref()
    }

    fn overflow_x(&self) -> Option<&str> {
        self.overflow_x.as_deref()
    }

    fn overflow_y(&self) -> Option<&str> {
        self.overflow_y.as_deref()
    }

    fn font_family(&self) -> Option<&str> {
        self.font_family.as_deref()
    }

    fn font_weight(&self) -> Option<&Value> {
        self.font_weight.as_ref()
    }

    fn font_style(&self) -> Option<&str> {
        self.font_style.as_deref()
    }

    fn font_asset_object_key(&self) -> Option<&str> {
        self.font_asset_object_key.as_deref()
    }

    fn font_asset_unique_name(&self) -> Option<&str> {
        self.font_asset_unique_name.as_deref()
    }

    fn picture(&self) -> Option<&ScenePicture> {
        self.picture.as_ref()
    }

    fn image_asset_unique_name(&self) -> Option<&str> {
        self.image_asset_unique_name.as_deref()
    }

    fn image_tint_color(&self) -> Option<u32> {
        rive_scene_is_icon_component(self.component_type()).then(|| scene_view_text_color(self))
    }
}

pub fn scene_view_base_color(color: Option<u32>, color_fallback: Option<&str>) -> u32 {
    if let Some(color) = color {
        return color;
    }
    match color_fallback {
        Some("text") => RIVE_DEFAULT_TEXT_COLOR,
        Some("transparent") => RIVE_TRANSPARENT_COLOR,
        _ => RIVE_DEFAULT_SCENE_VIEW_COLOR,
    }
}

pub fn scene_view_text_color<BoxEdges, CornerRadii>(
    scene_view: &SceneView<BoxEdges, CornerRadii>,
) -> u32 {
    scene_view.text_color.unwrap_or_else(|| {
        scene_view_base_color(scene_view.color, scene_view.color_fallback.as_deref())
    })
}

pub fn rive_scene_component_type_eq(component_type: Option<&str>, expected: &str) -> bool {
    component_type
        .map(|value| value.eq_ignore_ascii_case(expected))
        .unwrap_or(false)
}

pub fn rive_scene_is_icon_component(component_type: Option<&str>) -> bool {
    rive_scene_component_type_eq(component_type, "icon")
}

pub fn rive_scene_is_image_component(component_type: Option<&str>) -> bool {
    component_type
        .map(|value| value.eq_ignore_ascii_case("image") || value.eq_ignore_ascii_case("icon"))
        .unwrap_or(false)
}

pub fn rive_scene_is_text_component(component_type: Option<&str>) -> bool {
    rive_scene_component_type_eq(component_type, "text")
}

pub fn rive_scene_is_text_input_component(component_type: Option<&str>) -> bool {
    rive_scene_component_type_eq(component_type, "textinput")
}

pub fn rive_scene_is_text_or_text_input_component(component_type: Option<&str>) -> bool {
    rive_scene_is_text_component(component_type)
        || rive_scene_is_text_input_component(component_type)
}

/// Whether a lowered View owns a stable runtime component that can serve as
/// its semantic Shape animation target. Ordinary views and TextInput use an
/// ordinary runtime root; Text uses its upstream Text Component root. Keep
/// command admission and mounted validation on this one predicate so a durable
/// command cannot author a target the runtime will reject later.
/// Whether `component_type` is a component's copy, which a timeline keys
/// only as a whole: its position, rotation, scale and opacity.
pub fn rive_scene_is_component_instance(component_type: Option<&str>) -> bool {
    component_type.is_some_and(|component_type| {
        component_type.trim().eq_ignore_ascii_case("ComponentInstance")
    })
}

pub fn rive_scene_is_animation_target_component(
    component_type: Option<&str>,
    is_typed_image_artboard: bool,
) -> bool {
    let component_type = component_type.unwrap_or("View").trim();
    !component_type.eq_ignore_ascii_case("ComponentInstance")
        && !(is_typed_image_artboard && rive_scene_is_image_component(Some(component_type)))
}

pub fn rive_scene_object_key_node_id(node_id: &str) -> String {
    node_id
        .strip_prefix("__editor/")
        .map(|suffix| format!("zz_editor/{}", suffix))
        .unwrap_or_else(|| node_id.to_string())
}

pub fn rive_scene_view_prefix(artboard_id: &str, node_id: &str) -> String {
    format!(
        "artboard/{}/{}",
        artboard_id,
        rive_scene_object_key_node_id(node_id)
    )
}

pub fn rive_scene_view_prefix_for(view: &impl SceneViewLike) -> String {
    rive_scene_view_prefix(view.artboard_id(), view.node_id())
}

pub fn rive_scene_text_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/text", rive_scene_view_prefix_for(view))
}

pub fn rive_scene_text_run_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/text-run", rive_scene_view_prefix_for(view))
}

pub fn rive_scene_text_style_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/text-style", rive_scene_view_prefix_for(view))
}

pub fn rive_scene_text_fill_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/text-fill", rive_scene_view_prefix_for(view))
}

pub fn rive_scene_text_fill_color_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/text-fill-color", rive_scene_view_prefix_for(view))
}

pub fn rive_scene_image_object_key(view: &impl SceneViewLike) -> String {
    format!("{}/image", rive_scene_view_prefix_for(view))
}

pub fn rive_hash_string_fnv1a(input: &str) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in input.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn rive_stable_asset_id(identity: &str) -> u32 {
    (rive_hash_string_fnv1a(identity) % 0x7fff_fffe) + 1
}

pub fn rive_asset_scope_id(value: &str) -> String {
    let mut out = String::new();
    let mut previous_replacement = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
            previous_replacement = false;
        } else if !previous_replacement {
            out.push('_');
            previous_replacement = true;
        }
    }
    if out.is_empty() {
        "artboard".to_string()
    } else {
        out
    }
}

pub fn rive_asset_slug(value: &str) -> String {
    let mut out = String::new();
    let mut previous_replacement = false;
    for ch in value.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            previous_replacement = false;
        } else if !previous_replacement {
            out.push('-');
            previous_replacement = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "asset".to_string()
    } else {
        trimmed
    }
}

/// Apple's system faces named by brand mean the paired platform's System font;
/// they are never downloadable by family name.
/// Mirrors `APPLE_SYSTEM_FONT_FAMILIES` in `@nuxie/nuxie-editor/style/font-plan-utils`.
pub const RIVE_APPLE_SYSTEM_FONT_FAMILIES: &[&str] = &[
    "sf pro",
    "sf pro text",
    "sf pro display",
    "sf pro rounded",
    "sf compact",
    "sf compact text",
    "sf compact display",
    "sf compact rounded",
    "sf ui text",
    "sf ui display",
    "san francisco",
    ".sf ns",
    ".applesystemuifont",
    "new york",
];

pub fn rive_normalize_font_family(value: Option<&str>) -> String {
    let Some(value) = value else {
        return RIVE_DEFAULT_FONT_FAMILY.to_string();
    };
    let first = value
        .trim()
        .trim_matches(['"', '\''])
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\''])
        .to_string();
    if first.is_empty() {
        return RIVE_DEFAULT_FONT_FAMILY.to_string();
    }
    match first.to_ascii_lowercase().as_str() {
        "system" => "System".to_string(),
        "system-ui" | "-apple-system" | "blinkmacsystemfont" | "sans-serif" | "ui-sans-serif"
        | "serif" | "ui-serif" | "monospace" | "ui-monospace" | "ui-rounded" | "emoji" | "math"
        | "fangsong" | "cursive" | "fantasy" => RIVE_DEFAULT_FONT_FAMILY.to_string(),
        lowered if RIVE_APPLE_SYSTEM_FONT_FAMILIES.contains(&lowered) => {
            RIVE_DEFAULT_FONT_FAMILY.to_string()
        }
        _ => first,
    }
}

pub fn rive_normalize_font_weight_string(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.chars().all(|ch| ch.is_ascii_digit()) && !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "thin" => "100",
        "extralight" => "200",
        "light" => "300",
        "normal" => "400",
        "medium" => "500",
        "semibold" => "600",
        "bold" => "700",
        "extrabold" => "800",
        "black" => "900",
        _ => RIVE_DEFAULT_FONT_WEIGHT,
    }
    .to_string()
}

pub fn rive_normalize_font_weight(value: Option<&Value>) -> String {
    match value {
        Some(Value::Number(number)) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(|value| rive_normalize_font_weight_string(&format!("{}", value.round() as i64)))
            .unwrap_or_else(|| RIVE_DEFAULT_FONT_WEIGHT.to_string()),
        Some(Value::String(text)) => rive_normalize_font_weight_string(text),
        _ => RIVE_DEFAULT_FONT_WEIGHT.to_string(),
    }
}

pub fn rive_normalize_font_style(value: Option<&str>) -> String {
    if value.map(|value| value == "italic").unwrap_or(false) {
        "italic".to_string()
    } else {
        RIVE_DEFAULT_FONT_STYLE.to_string()
    }
}

pub fn rive_font_request_key(family: &str, weight: &str, style: &str) -> String {
    format!("{family}::{weight}::{style}")
}

pub fn rive_font_request_key_for(view: &impl SceneViewLike) -> String {
    rive_font_request_parts_for(view).3
}

pub fn rive_font_request_parts_for(view: &impl SceneViewLike) -> (String, String, String, String) {
    let family = rive_normalize_font_family(view.font_family());
    let weight = rive_normalize_font_weight(view.font_weight());
    let style = if family == RIVE_DEFAULT_FONT_FAMILY {
        RIVE_DEFAULT_FONT_STYLE.to_string()
    } else {
        rive_normalize_font_style(view.font_style())
    };
    let request_key = rive_font_request_key(&family, &weight, &style);
    (family, weight, style, request_key)
}

pub fn rive_font_asset_object_key(artboard_id: &str, request_key: &str) -> String {
    format!(
        "font_asset/{}/{:08x}",
        rive_asset_scope_id(artboard_id),
        rive_hash_string_fnv1a(request_key)
    )
}

pub fn rive_font_asset_object_key_for(view: &impl SceneViewLike) -> String {
    view.font_asset_object_key()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            rive_font_asset_object_key(view.artboard_id(), &rive_font_request_key_for(view))
        })
}

pub fn rive_font_asset_unique_name(request_key: &str) -> String {
    let mut parts = request_key.split("::");
    let family = parts
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or(RIVE_DEFAULT_FONT_FAMILY);
    let weight = parts
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or(RIVE_DEFAULT_FONT_WEIGHT);
    let style = parts
        .next()
        .filter(|value| *value == "italic")
        .unwrap_or(RIVE_DEFAULT_FONT_STYLE);
    format!(
        "font-{}-{}-{}-{:08x}",
        rive_asset_slug(family),
        weight,
        style,
        rive_hash_string_fnv1a(request_key)
    )
}

pub fn rive_image_source_asset_key_for(view: &impl SceneViewLike) -> Option<Cow<'_, str>> {
    view.picture()?.address()
}

pub fn rive_image_resource_asset_key_for(view: &impl SceneViewLike) -> Option<Cow<'_, str>> {
    view.picture()?.key().map(Cow::Borrowed)
}

pub fn rive_image_asset_kind_for(view: &impl SceneViewLike) -> &'static str {
    if rive_scene_is_icon_component(view.component_type()) {
        "icon"
    } else {
        "image"
    }
}

pub fn rive_image_asset_identity_key_for(view: &impl SceneViewLike) -> Option<String> {
    let asset_key = view.picture()?.key()?;
    Some(rive_image_asset_identity_key_from_parts(
        view.component_type(),
        asset_key,
        view.image_tint_color(),
    ))
}

/// A named icon drawn in a themed color (UNIV-5152). Its picture is tinted
/// in that color, so it follows the theme by picture: the `Theme` global
/// holds an image property, `property`, whose light and dark values are the
/// icon tinted in the color's light and dark values, and the icon's Image
/// is bound to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneViewThemeIcon {
    /// The `Theme` image property: `<icon> in <color property>`.
    pub property: String,
    /// The icon's picture in each appearance, as image identity keys.
    pub light: String,
    pub dark: String,
}

pub fn scene_view_theme_icon(view: &SceneView) -> Option<SceneViewThemeIcon> {
    if !rive_scene_is_icon_component(view.component_type.as_deref()) {
        return None;
    }
    let tint = view
        .theme_colors
        .iter()
        .find(|color| color.slot == SceneViewThemeSlot::IconTint)?;
    let icon = view.picture.as_ref()?.key()?;
    let light = rive_image_asset_identity_key_for(view)?;
    let dark =
        rive_image_asset_identity_key_from_parts(view.component_type.as_deref(), icon, Some(tint.dark));
    (light != dark).then(|| SceneViewThemeIcon {
        property: format!("{icon} in {}", tint.property),
        light,
        dark,
    })
}

/// The view as its picture is planned in the dark appearance: a themed
/// icon tinted in its color's dark value, `None` for any other view.
pub fn scene_view_dark_icon(view: &SceneView) -> Option<SceneView> {
    scene_view_theme_icon(view)?;
    let tint = view
        .theme_colors
        .iter()
        .find(|color| color.slot == SceneViewThemeSlot::IconTint)?;
    Some(SceneView {
        text_color: Some(tint.dark),
        ..view.clone()
    })
}

pub fn rive_image_asset_identity_key_from_parts(
    component_type: Option<&str>,
    asset_key: &str,
    tint_color: Option<u32>,
) -> String {
    if rive_scene_is_icon_component(component_type) {
        format!("icon::{}::{}", asset_key, tint_color.unwrap_or(0))
    } else {
        format!("image::{}", asset_key)
    }
}

pub fn rive_image_asset_object_key(artboard_id: &str, identity_key: &str) -> String {
    format!(
        "image_asset/{}/{:08x}",
        rive_asset_scope_id(artboard_id),
        rive_hash_string_fnv1a(identity_key)
    )
}

pub fn rive_image_asset_object_key_for(view: &impl SceneViewLike) -> Option<String> {
    let identity_key = rive_image_asset_identity_key_for(view)?;
    Some(rive_image_asset_object_key(
        view.artboard_id(),
        &identity_key,
    ))
}

pub fn rive_image_asset_unique_name(identity: &str) -> String {
    let parts = identity.split("::").collect::<Vec<_>>();
    let kind = parts.first().copied().unwrap_or("image");
    let source = parts.get(1).copied().unwrap_or("asset");
    let source_slug = rive_asset_slug(source);
    let source_prefix = source_slug.chars().take(48).collect::<String>();
    format!(
        "{}-{}-{:08x}",
        kind,
        source_prefix,
        rive_hash_string_fnv1a(identity)
    )
}

pub fn rive_text_align_value(text_align: Option<&str>, center_fallback: bool) -> u32 {
    match text_align {
        Some("right") => 1,
        Some("center") => 2,
        None if center_fallback => 2,
        _ => 0,
    }
}

pub fn rive_text_wrap_value(
    text_wrap: Option<&str>,
    text_white_space: Option<&str>,
    text_overflow: Option<&str>,
) -> u32 {
    match text_wrap {
        _ if matches!(text_overflow, Some("ellipsis")) => 1,
        Some("nowrap") | Some("noWrap") => 1,
        Some("wrap" | "balance" | "pretty") => RIVE_DEFAULT_TEXT_WRAP,
        _ if matches!(text_white_space, Some("nowrap" | "pre")) => 1,
        _ => RIVE_DEFAULT_TEXT_WRAP,
    }
}

pub fn rive_text_overflow_value(
    text_overflow: Option<&str>,
    overflow: Option<&str>,
    overflow_x: Option<&str>,
    overflow_y: Option<&str>,
) -> u32 {
    match text_overflow {
        Some("hidden") => 1,
        Some("clipped") | Some("clip") => 2,
        Some("ellipsis") => 3,
        Some("fit") => 4,
        _ if matches!(
            (overflow, overflow_x, overflow_y),
            (Some("hidden"), _, _) | (_, Some("hidden"), _) | (_, _, Some("hidden"))
        ) =>
        {
            1
        }
        _ => 0,
    }
}

pub fn rive_text_value(
    text_value: Option<&str>,
    text_transform: Option<&str>,
    fallback: &str,
) -> String {
    let value = text_value
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback);
    if text_transform == Some("uppercase") {
        value.to_uppercase()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Part 1 of UNIV-6292 writes in place for a plain box only: a picture
    /// and a component sized by Layout, Scale or Fit rebuild, main's path,
    /// however fixed and own their size is.
    #[test]
    fn only_a_plain_box_writes_its_record_values_in_place() {
        let fixed = |component_type: &str| -> SceneView {
            SceneView {
                component_type: Some(component_type.into()),
                record_inputs: vec![SceneViewRecordInput { longhand: "width".into(), value: serde_json::json!(120) }],
                size_is_fixed: true,
                width_is_its_own: true,
                height_is_its_own: true,
                ..SceneView::default()
            }
        };
        for kind in ["View", "Pressable"] {
            assert_eq!(fixed(kind).record_edge_inputs().len(), 1, "a plain {kind} box writes in place");
        }
        assert!(fixed("Image").record_edge_inputs().is_empty(), "a picture rebuilds");
        for sizing in [SceneComponentSizing::Layout, SceneComponentSizing::Scale, SceneComponentSizing::Fit] {
            let component: SceneView = SceneView {
                component_artboard_id: Some("card".into()),
                component_instance: Some(SceneComponentInstance {
                    sizing,
                    component_artboard_id: "card".into(),
                    view_node_id: "card_view".into(),
                    child_vm_ref_path: String::new(),
                    data_bindings: Vec::new(),
                    input_bindings: Vec::new(),
                    initial_overrides: Vec::new(),
                }),
                ..fixed("ComponentInstance")
            };
            assert!(component.record_edge_inputs().is_empty(), "a component sized by {sizing:?} rebuilds");
        }
    }

    #[test]
    fn system_font_requests_are_upright_without_changing_the_authored_style() {
        for family in [None, Some("System"), Some("sans-serif")] {
            let view: SceneView = SceneView {
                font_family: family.map(str::to_string),
                font_weight: Some(serde_json::json!(700)),
                font_style: Some("italic".into()),
                ..SceneView::default()
            };
            assert_eq!(rive_font_request_parts_for(&view), (
                "System".into(), "700".into(), "normal".into(), "System::700::normal".into()
            ));
            assert_eq!(rive_font_request_key_for(&view), "System::700::normal");
            assert_eq!(view.font_style.as_deref(), Some("italic"));
        }
    }

    #[test]
    fn file_and_named_font_requests_keep_their_italic_style() {
        for family in ["asset:brand.ttf", "Roboto"] {
            let view: SceneView = SceneView {
                font_family: Some(family.into()),
                font_style: Some("italic".into()),
                ..SceneView::default()
            };
            assert_eq!(rive_font_request_parts_for(&view).2, "italic");
            assert_eq!(rive_font_request_key_for(&view), format!("{family}::400::italic"));
        }
    }

    #[test]
    fn apple_system_faces_resolve_to_the_default_family() {
        for family in ["SF Pro", "\"SF Pro Display\", sans-serif", "New York", "SF Compact Rounded"] {
            assert_eq!(rive_normalize_font_family(Some(family)), RIVE_DEFAULT_FONT_FAMILY);
        }
        assert_eq!(rive_normalize_font_family(Some("Fraunces")), "Fraunces");
    }

    #[test]
    fn explicit_system_family_preserves_device_font_identity() {
        for value in ["System", " system ", "'SYSTEM'", "\"System\", sans-serif"] {
            assert_eq!(rive_normalize_font_family(Some(value)), "System");
        }
        assert_eq!(rive_normalize_font_family(Some("Roboto")), "Roboto");
        assert_eq!(rive_normalize_font_family(Some("Inter")), "Inter");
    }

    #[test]
    fn implicit_families_use_system() {
        assert_eq!(rive_normalize_font_family(None), "System");
        for value in [
            "",
            "  ",
            "system-ui",
            "-apple-system",
            "BlinkMacSystemFont",
            "sans-serif",
            "serif",
            "monospace",
            "ui-rounded",
            "cursive",
            "fantasy",
            "math",
        ] {
            assert_eq!(rive_normalize_font_family(Some(value)), "System");
        }
    }

    #[derive(Default)]
    struct TestView {
        component_type: Option<&'static str>,
        picture: Option<ScenePicture>,
        image_tint_color: Option<u32>,
    }

    impl SceneViewLike for TestView {
        fn node_id(&self) -> &str {
            "node"
        }

        fn artboard_id(&self) -> &str {
            "artboard"
        }

        fn component_type(&self) -> Option<&str> {
            self.component_type
        }

        fn picture(&self) -> Option<&ScenePicture> {
            self.picture.as_ref()
        }

        fn image_tint_color(&self) -> Option<u32> {
            self.image_tint_color
        }
    }

    #[test]
    fn a_workspace_pictures_key_and_address_come_from_its_one_name() {
        let view = TestView {
            component_type: Some("Image"),
            picture: Some(ScenePicture::Workspace("lake".into())),
            ..Default::default()
        };

        assert_eq!(rive_image_resource_asset_key_for(&view).as_deref(), Some("lake"));
        assert_eq!(rive_image_source_asset_key_for(&view).as_deref(), Some("asset:lake"));
        assert_eq!(rive_image_asset_identity_key_for(&view).as_deref(), Some("image::lake"));
    }

    #[test]
    fn an_unreadable_picture_has_no_key_or_address() {
        let view = TestView {
            component_type: Some("Image"),
            picture: Some(ScenePicture::Unreadable),
            ..Default::default()
        };

        assert_eq!(rive_image_resource_asset_key_for(&view), None);
        assert_eq!(rive_image_source_asset_key_for(&view), None);
        assert_eq!(rive_image_asset_identity_key_for(&view), None);
    }

    #[test]
    fn a_cards_identity_stays_distinct_from_its_delivery_locator() {
        let view = TestView {
            component_type: Some("Image"),
            picture: Some(ScenePicture::Card {
                asset: "asset-hero".into(),
                address: "https://example.test/hero.png".into(),
            }),
            ..Default::default()
        };

        assert_eq!(
            rive_image_source_asset_key_for(&view).as_deref(),
            Some("https://example.test/hero.png")
        );
        assert_eq!(
            rive_image_asset_identity_key_for(&view).as_deref(),
            Some("image::asset-hero")
        );
    }

    #[test]
    fn icon_identity_includes_tint() {
        let view = TestView {
            component_type: Some("Icon"),
            picture: Some(ScenePicture::Icon("lucide/sparkles".into())),
            image_tint_color: Some(0xff00_00aa),
            ..Default::default()
        };

        assert_eq!(
            rive_image_asset_identity_key_for(&view).as_deref(),
            Some("icon::lucide/sparkles::4278190250")
        );
    }

    #[test]
    fn text_value_falls_back_only_to_the_given_fallback() {
        assert_eq!(rive_text_value(None, None, ""), "");
        assert_eq!(rive_text_value(Some(""), Some("uppercase"), ""), "");
        assert_eq!(rive_text_value(Some("go"), Some("uppercase"), ""), "GO");
    }
}
