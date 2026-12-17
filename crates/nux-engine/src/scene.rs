//! Top-level [`Scene`] container, atomic `NXCB` batch validation & apply,
//! and incremental `advance`.
//!
//! Disjoint struct fields replace per-object `RefCell` / `BorrowScope` entirely.

use std::collections::HashMap;
use std::rc::Rc;

use nux_kernels::css_layout::{keys as css_keys, style::CssRole};
use nux_kernels::math::{aabb::Aabb, mat2d::Mat2D, vec2d::Vec2D};
use nux_kernels::text::text_engine::FontRef;
use nux_render_api::{
    Factory, FillRule, RenderImage, Renderer, SharedModel3dAssetCache, StrokeCap, StrokeJoin,
};

use crate::draw_order::{DrawOp, DrawOrder, DrawStats, InterleavedDrawOp};
use crate::flight::{FlightTable, ResolvedSurfaceFlight, TYPE_LIVE_FLIGHT, WorldRect};
use crate::id::{
    BoneId, BoxId, CommandId, ConstraintId, DragId, FastMap, FastSet, ImageId, Model3dId, NodeId,
    NodeIdx, ObjectRef, PaintId, PathId, Scene3dId, ScriptId, ScrollId, SemanticId, ShaderId,
    ShapeId, SkinId, StackingCtxId, TendonId, TextId, TextInputId, TextRunId, TextStyleId,
    VertexId, VideoId,
};
use crate::input::{InputTable, PointerOutcome};
use crate::layout::{LayoutRect, LayoutSolveStats, LayoutTable};
use crate::media::MediaTable;
use crate::model3d::{Model3dAdvanceStats, Model3dTable};
use crate::motion::{
    InterpolatorDef, MotionAdvanceStats, MotionPart, MotionTable, MotionValue, PropertyWrite,
    StateChangeReport, TransitionValue,
};
use crate::nxcb::{BorrowedValue, CommandRecord, CommandStream, DecodeError};
use crate::rig::{ConstraintKind, RigSolveStats, RigTable, TYPE_IK_CONSTRAINT, TYPE_ROOT_BONE};
use crate::scene3d::{Scene3dAdvanceStats, Scene3dAudioCommand, Scene3dTable, ScriptEventReport};
use crate::script::{
    ScriptAdvanceStats, ScriptArtboardTemplate, ScriptError, ScriptInputValue, ScriptPointerPhase,
    ScriptProtocol, ScriptTable, TYPE_SCRIPT_INPUT_ARTBOARD, TYPE_SCRIPT_INPUT_BOOLEAN,
    TYPE_SCRIPT_INPUT_COLOR, TYPE_SCRIPT_INPUT_IMAGE, TYPE_SCRIPT_INPUT_MATERIAL3D,
    TYPE_SCRIPT_INPUT_MODEL3D, TYPE_SCRIPT_INPUT_STRING, TYPE_SCRIPT_INPUT_TRIGGER,
    TYPE_SCRIPT_INPUT_VIDEO,
};
use crate::scroll::{
    ScrollAdvanceStats, ScrollPhysicsKind, ScrollTable, SwipeReport, TYPE_DRAG_SOURCE,
    TYPE_ELASTIC_SCROLL_PHYSICS,
};
use crate::semantics::{SemanticNodeSnapshot, SemanticsTable};
use crate::shader::{
    ShaderAdvanceStats, ShaderInputSlotValue, ShaderNodeRole, ShaderTable, TYPE_SHADER_INPUT_BOOL,
    TYPE_SHADER_INPUT_COLOR, TYPE_SHADER_INPUT_IMAGE, TYPE_SHADER_INPUT_INT,
    TYPE_SHADER_INPUT_VEC2, TYPE_SHADER_INPUT_VEC3, TYPE_SHADER_INPUT_VEC4,
    TYPE_SHADER_INPUT_VIDEO,
};
use crate::shape::{
    PaintKind, PaintOwner, PathKind, ShapeRebuildStats, ShapeTable, TYPE_FILL,
    TYPE_RADIAL_GRADIENT, TYPE_STROKE, VertexKind,
};
use crate::text::{PROP_TEXT_DECORATION_LINE, TextRebuildStats, TextTable};
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, NodeKind, TreeTable};
use crate::video::{VideoAdvanceStats, VideoAssetEntry, VideoTable};

/// Schema type key for `Artboard`.
pub const TYPE_ARTBOARD: u16 = 1;
/// Schema type key for `LayoutComponent`.
pub const TYPE_LAYOUT_COMPONENT: u16 = 409;

/// High-bit tag distinguishing 2D script event slot payloads from `<scene3d>` event slot payloads.
const SCRIPT_EVENT_SLOT_TAG: u32 = 0x8000_0000;

/// Schema property keys handled directly by Stage 0 core tables.
pub const PROP_PARENT_ID: u16 = 5;
pub const PROP_LAYOUT_WIDTH: u16 = 7;
pub const PROP_LAYOUT_HEIGHT: u16 = 8;
pub const PROP_NODE_X_ALT: u16 = 9;
pub const PROP_NODE_Y_ALT: u16 = 10;
pub const PROP_ARTBOARD_ORIGIN_X: u16 = 11;
pub const PROP_COMPONENT_ORIGIN_X: u16 = 1040;
pub const PROP_COMPONENT_ORIGIN_Y: u16 = 1041;
pub const PROP_ARTBOARD_ORIGIN_Y: u16 = 12;
pub const PROP_NODE_X: u16 = 13;
pub const PROP_NODE_Y: u16 = 14;
pub const PROP_ROTATION: u16 = 15;
pub const PROP_SCALE_X: u16 = 16;
pub const PROP_SCALE_Y: u16 = 17;
pub const PROP_OPACITY: u16 = 18;
pub const PROP_DRAWABLE_FLAGS: u16 = 129;
pub const PROP_LAYOUT_CLIP: u16 = 196;

/// Receipt returned when an `NXCB` batch passes atomic validation and applies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchReceipt {
    pub created: Vec<CommandId>,
    pub dropped: Vec<ObjectRef>,
    pub moved: Vec<ObjectRef>,
    pub revision: u64,
    pub structural_changed: bool,
    pub written: usize,
    pub played: Vec<CommandId>,
    pub ended: Vec<CommandId>,
}

/// Laid-out world-space bounds and viewport visibility fraction (`0.0..=1.0`)
/// for one named scene node (used by agent/CLI layout introspection).
#[derive(Clone, Debug, PartialEq)]
pub struct ElementBoundsEntry {
    pub name: String,
    pub slot: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Fraction of the element's area falling inside the scene viewport (`0.0..=1.0`).
    pub viewport_inside: f32,
}

/// Statistics returned by [`Scene::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdvanceStats {
    pub motion: MotionAdvanceStats,
    pub scroll: ScrollAdvanceStats,
    pub video: VideoAdvanceStats,
    pub script: ScriptAdvanceStats,
    pub shader: ShaderAdvanceStats,
    pub model3d: Model3dAdvanceStats,
    pub scene3d: Scene3dAdvanceStats,
    pub layout: LayoutSolveStats,
    pub rig: RigSolveStats,
    pub transforms_updated: usize,
    pub owes_time: bool,
}

/// Kind of interaction reported in a [`PressReport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePressKind {
    Tap,
    Change,
    Submit,
    Slide,
}

/// Press, slider, or text-field change/submit event emitted during a player step.
#[derive(Clone, Debug, PartialEq)]
pub struct PressReport {
    pub node: NodeIdx,
    pub object: Option<ObjectRef>,
    pub kind: EnginePressKind,
    pub text: Option<String>,
    /// Normalized slider position in `[0.0, 1.0]` for [`EnginePressKind::Slide`], else `0.0`.
    pub value: f32,
}

/// UTF-16 addressed text-input edit operation applied during a player step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineTextEditKind {
    Focus,
    Blur,
    Select {
        start: usize,
        end: usize,
    },
    Replace {
        start: usize,
        end: usize,
        text: String,
    },
    Mark {
        text: String,
        sel_start: usize,
        sel_end: usize,
    },
    Commit,
    Cancel,
}

/// One targeted text-input edit submitted in a player step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineTextEdit {
    pub target: ObjectRef,
    pub kind: EngineTextEditKind,
}

/// Read-only state snapshot of a `TextInput` node (UTF-16 offsets).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineTextInputState {
    pub focused: bool,
    pub obscured: bool,
    pub utf16_length: usize,
    pub selection_start: usize,
    pub selection_end: usize,
    pub marked: Option<(usize, usize)>,
}

/// World-space rectangle for a `TextInput` caret or selection run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EngineTextInputRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub writing_direction: u32,
    pub contains_start: bool,
    pub contains_end: bool,
}

/// Live drawn `TextInput` node snapshot returned by [`Scene::live_text_inputs`].
#[derive(Clone, Debug, PartialEq)]
pub struct EngineLiveTextInput {
    pub slot: u32,
    pub command_id: Option<CommandId>,
    pub text: String,
    pub multiline: bool,
    pub obscured: bool,
    pub max_characters: u32,
    pub bounds: Option<Aabb>,
}

/// Visible drawn `Video` node snapshot returned by [`Scene::visible_videos`].
#[derive(Clone, Debug, PartialEq)]
pub struct EngineVisibleVideo {
    pub video_id: VideoId,
    pub slot: u32,
    pub command_id: Option<CommandId>,
    pub source_key: String,
    pub bounds: Aabb,
}

/// Structured output packet returned by [`Scene::step`], matching `nux_player_step`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepReport {
    pub advance: AdvanceStats,
    pub presses: Vec<PressReport>,
    pub swipes: Vec<SwipeReport>,
    pub focus_changed: bool,
    pub focused_node: Option<NodeIdx>,
    pub state_changes: Vec<StateChangeReport>,
    pub reported_events: Vec<String>,
    pub script_events: Vec<ScriptEventReport>,
    pub ordered_reports: Vec<crate::player::EngineOrderedReport>,
    pub audio_commands: Vec<Scene3dAudioCommand>,
    pub owes_time: bool,
}

/// Statistics returned by [`Scene::draw`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameDrawStats {
    pub shapes: ShapeRebuildStats,
    pub texts: TextRebuildStats,
    pub draw: DrawStats,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApplyError {
    Decode(DecodeError),
    Batch(BatchError),
}

impl From<DecodeError> for ApplyError {
    fn from(value: DecodeError) -> Self {
        Self::Decode(value)
    }
}

impl From<BatchError> for ApplyError {
    fn from(value: BatchError) -> Self {
        Self::Batch(value)
    }
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode(err) => write!(f, "decode: {err}"),
            Self::Batch(err) => write!(f, "batch: {err}"),
        }
    }
}

impl std::error::Error for ApplyError {}

#[derive(Clone, Debug, PartialEq)]
pub struct BatchError {
    pub command: usize,
    pub problem: BatchProblem,
}

impl std::fmt::Display for BatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "command {}: {:?}", self.command, self.problem)
    }
}

impl std::error::Error for BatchError {}

#[derive(Clone, Debug, PartialEq)]
pub enum BatchProblem {
    IdNotAboveMark { id: CommandId, mark: CommandId },
    UnknownKind(u16),
    NotAComponent(u16),
    RefusedKind { kind: u16, reason: &'static str },
    NoSuchObject(ObjectRef),
    BeingDropped(ObjectRef),
    ParentMissing,
    ParentNotLayoutBox(ObjectRef),
    ParentNotNew(ObjectRef),
    AfterNotChild { after: ObjectRef, parent: ObjectRef },
    ParentIdNotSettable,
    PropertyNotOnKind { kind: u16, property: u16 },
    ValueDoesNotFit { property: u16 },
    NotFinite { property: u16 },
    DropNotLayoutBox(ObjectRef),
    DropRoot,
    DropNewObject(ObjectRef),
    DropInsideDrop { outer: ObjectRef },
    DropTwice(ObjectRef),
    MoveNotLayoutBox(ObjectRef),
    MoveRoot,
    MoveNewObject(ObjectRef),
    MoveTwice(ObjectRef),
    MoveUnderItself(ObjectRef),
    SleepNotLayoutBox(ObjectRef),
    SleepRoot,
    InvalidFlight(ObjectRef),
    UnsupportedCommand(&'static str),
}

impl BatchProblem {
    /// Stable ABI-v4 `NuxSceneCommandOutcome.problem` code matching `command_buffer::batch_problem_code`.
    pub fn code(&self) -> u32 {
        match self {
            Self::IdNotAboveMark { .. } => 1,
            Self::UnknownKind(_) => 2,
            Self::NotAComponent(_) => 3,
            Self::RefusedKind { .. } => 4,
            Self::NoSuchObject(_) => 6,
            Self::BeingDropped(_) => 7,
            Self::ParentNotLayoutBox(_) => 8,
            Self::ParentNotNew(_) => 9,
            Self::AfterNotChild { .. } => 10,
            Self::ParentIdNotSettable => 13,
            Self::PropertyNotOnKind { .. } => 14,
            Self::ValueDoesNotFit { .. } => 15,
            Self::NotFinite { .. } => 16,
            Self::DropNotLayoutBox(_) => 29,
            Self::DropRoot => 30,
            Self::DropNewObject(_) => 31,
            Self::DropInsideDrop { .. } => 32,
            Self::DropTwice(_) => 33,
            Self::MoveNotLayoutBox(_) => 34,
            Self::MoveRoot => 35,
            Self::MoveNewObject(_) => 37,
            Self::MoveTwice(_) => 38,
            Self::MoveUnderItself(_) => 39,
            Self::ParentMissing => 47,
            Self::SleepNotLayoutBox(_) => 90,
            Self::SleepRoot => 91,
            Self::InvalidFlight(_) => 93,
            Self::UnsupportedCommand(_) => 99,
        }
    }
}

const REFUSED_KINDS: &[(&str, &str)] = &[
    (
        "NestedArtboard",
        "nested artboards are not created by command",
    ),
    (
        "ArtboardComponentList",
        "component lists are not created by command",
    ),
    ("KeyedRowHost", "keyed row hosts are not created by command"),
    ("DataBind", "data binding belongs to legacy view models"),
    (
        "DataConverter",
        "data binding belongs to legacy view models",
    ),
];

const REFUSED_FAMILIES: &[(&str, &str)] =
    &[("ViewModel", "data binding belongs to legacy view models")];

fn refused_kind_for_def(def: &nux_schema::Definition) -> Option<&'static str> {
    REFUSED_KINDS
        .iter()
        .find(|(name, _)| def.is_a(name))
        .or_else(|| {
            REFUSED_FAMILIES
                .iter()
                .find(|(prefix, _)| def.name.starts_with(prefix))
        })
        .map(|(_, reason)| *reason)
}

/// Fast-path classification + validation for `CommandRecord::Create`.
///
/// Known non-refused `Component` (plus `ScriptedTransition` / `ScriptedInterpolator`)
/// type keys resolve in O(1) without walking `nux_schema` ancestor lists; every
/// other key falls back to a single `definition_by_type_key` lookup.
fn classify_create_kind(kind: u16) -> Result<NodeKind, BatchProblem> {
    match kind {
        2 => return Ok(NodeKind::Node),
        3 => return Ok(NodeKind::Shape),
        4 | 7 | 8 | 16 | 51 | 52 => return Ok(NodeKind::Path),
        5 | 6 | 34 | 35 => return Ok(NodeKind::PathVertex),
        17 | 22 => return Ok(NodeKind::Gradient),
        18 => return Ok(NodeKind::PaintColor),
        19 => return Ok(NodeKind::GradientStop),
        20 | 24 => return Ok(NodeKind::Paint),
        40 | 41 => return Ok(NodeKind::Bone),
        42 => return Ok(NodeKind::Clip),
        43 => return Ok(NodeKind::Skin),
        44 => return Ok(NodeKind::Tendon),
        45 | 46 => return Ok(NodeKind::Weight),
        47 => return Ok(NodeKind::TrimPath),
        81 | 83 => return Ok(NodeKind::Constraint),
        100 => return Ok(NodeKind::Image),
        134 => return Ok(NodeKind::Text),
        135 => return Ok(NodeKind::TextRun),
        144 => return Ok(NodeKind::TextStyleAxis),
        158 => return Ok(NodeKind::TextModifierRange),
        159 => return Ok(NodeKind::TextModifierGroup),
        164 => return Ok(NodeKind::TextStyleFeature),
        409 => return Ok(NodeKind::Box),
        420 => return Ok(NodeKind::LayoutStyle),
        506 => return Ok(NodeKind::DashPath),
        507 => return Ok(NodeKind::Dash),
        520 | 60007 => return Ok(NodeKind::DraggableConstraint),
        521 => return Ok(NodeKind::ScrollConstraint),
        524 | 525 => return Ok(NodeKind::ScrollPhysics),
        533 => return Ok(NodeKind::Feather),
        569 => return Ok(NodeKind::TextInput),
        571 => return Ok(NodeKind::TextInputCursor),
        572 => return Ok(NodeKind::TextInputText),
        573 => return Ok(NodeKind::TextStyle),
        574 => return Ok(NodeKind::TextInputSelection),
        603 => return Ok(NodeKind::ScriptedDrawable),
        611 | 618 | 621 | 626 | 627 | 631 | 60008 | 60009 | 63102 | 63103 => {
            return Ok(NodeKind::ScriptInput);
        }
        63100 => return Ok(NodeKind::Scene3d),
        63101 => return Ok(NodeKind::Scene3dEventSlot),
        637 => return Ok(NodeKind::ScriptedLayout),
        640 => return Ok(NodeKind::ScriptedPathEffect),
        647 => return Ok(NodeKind::ScriptedTransition),
        653 => return Ok(NodeKind::FocusData),
        668 => return Ok(NodeKind::SemanticData),
        972 => return Ok(NodeKind::ScriptedInterpolator),
        1039 => return Ok(NodeKind::ComponentOrigin),
        1066 => return Ok(NodeKind::LayoutParticipant),
        60001 => return Ok(NodeKind::Video),
        60002 => return Ok(NodeKind::TextDecoration),
        60005 => return Ok(NodeKind::PropertyTransition),
        css_keys::LAYOUT_CSS_STYLE => return Ok(NodeKind::CssStyle),
        css_keys::BOX_BORDER => return Ok(NodeKind::BoxBorder),
        css_keys::BOX_GRADIENT => return Ok(NodeKind::BoxGradient),
        css_keys::BOX_SHADOW => return Ok(NodeKind::BoxShadow),
        61005 => return Ok(NodeKind::TextCssText),
        62001 => return Ok(NodeKind::LiveStep),
        62002 => return Ok(NodeKind::LiveStepUnit),
        62003 => return Ok(NodeKind::LiveFlight),
        _ => {}
    }
    let Some(node_kind) = NodeKind::from_schema_type_key(kind) else {
        return Err(BatchProblem::UnknownKind(kind));
    };
    let Some(def) = nux_schema::definition_by_type_key(kind) else {
        return Err(BatchProblem::UnknownKind(kind));
    };
    if let Some(reason) = refused_kind_for_def(def) {
        return Err(BatchProblem::RefusedKind { kind, reason });
    }
    if !def.is_a("Component")
        && !matches!(
            node_kind,
            NodeKind::ScriptedTransition | NodeKind::ScriptedInterpolator
        )
    {
        return Err(BatchProblem::NotAComponent(kind));
    }
    Ok(node_kind)
}

#[inline]
fn value_fits_prop(prop: &nux_schema::Property, property: u16, value: &BorrowedValue<'_>) -> bool {
    match value {
        BorrowedValue::Number(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Double),
        BorrowedValue::Unsigned(_) => matches!(
            prop.runtime_type,
            nux_schema::FieldKind::Uint | nux_schema::FieldKind::Int
        ),
        BorrowedValue::Bool(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Bool),
        BorrowedValue::Color(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Color),
        BorrowedValue::Text(_) => matches!(prop.runtime_type, nux_schema::FieldKind::String),
        BorrowedValue::Bytes(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Bytes),
        BorrowedValue::Id(_) => {
            (prop.declared_type == "Id" && nux_schema::is_id_property_key(property))
                || matches!(prop.runtime_type, nux_schema::FieldKind::Uint)
        }
        BorrowedValue::Asset(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Uint),
    }
}

/// Validate `(tk, property)` exists and `value` matches its schema field kind,
/// with an O(1) fast path for `LayoutCssStyle` properties (`61000..=61113`).
#[inline]
fn validate_property_value(
    tk: u16,
    property: u16,
    value: &BorrowedValue<'_>,
) -> Result<(), BatchProblem> {
    if tk == css_keys::LAYOUT_CSS_STYLE && property >= css_keys::FIRST_KEY {
        if property == css_keys::FLIGHT_KEY {
            return if matches!(
                value,
                BorrowedValue::Unsigned(_) | BorrowedValue::Id(_) | BorrowedValue::Asset(_)
            ) {
                Ok(())
            } else {
                Err(BatchProblem::ValueDoesNotFit { property })
            };
        }
        if property == css_keys::PRESS_BACKGROUND_COLOR
            || matches!(
                property,
                crate::layout::PROP_APP_HOVER_BACKGROUND_COLOR
                    | crate::layout::PROP_APP_HOVER_COLOR
                    | crate::layout::PROP_APP_HOVER_BORDER_COLOR
                    | crate::layout::PROP_APP_FOCUS_RING_COLOR
            )
        {
            return if matches!(value, BorrowedValue::Color(_)) {
                Ok(())
            } else {
                Err(BatchProblem::ValueDoesNotFit { property })
            };
        }
        if matches!(
            property,
            crate::layout::PROP_APP_HOVER_OPACITY | crate::layout::PROP_APP_BACKDROP_BLUR
        ) {
            return if matches!(value, BorrowedValue::Number(_)) {
                Ok(())
            } else {
                Err(BatchProblem::ValueDoesNotFit { property })
            };
        }
        if matches!(
            property,
            crate::layout::PROP_APP_CURSOR_STYLE
                | crate::layout::PROP_APP_FONT_VARIANT_NUMERIC
                | crate::layout::PROP_APP_FLEX_WRAP
                | crate::layout::PROP_APP_ALIGN_CONTENT
                | crate::layout::PROP_APP_OVERFLOW_X
                | crate::layout::PROP_APP_OVERFLOW_Y
                | crate::layout::PROP_APP_Z_INDEX
        ) {
            return if matches!(value, BorrowedValue::Text(_)) {
                Ok(())
            } else {
                Err(BatchProblem::ValueDoesNotFit { property })
            };
        }
        if css_keys::owner(property) == Some((css_keys::LAYOUT_CSS_STYLE, css_keys::FIRST_KEY)) {
            if let Some(field) = css_keys::field(property) {
                let fits = match field {
                    css_keys::Field::Enum { .. } => matches!(
                        value,
                        BorrowedValue::Unsigned(_) | BorrowedValue::Id(_) | BorrowedValue::Asset(_)
                    ),
                    css_keys::Field::Number { .. } => matches!(value, BorrowedValue::Number(_)),
                };
                return if fits {
                    Ok(())
                } else {
                    Err(BatchProblem::ValueDoesNotFit { property })
                };
            }
        }
    }
    let Some((_, prop)) = nux_schema::property_by_key_in_hierarchy(tk, property) else {
        return Err(BatchProblem::PropertyNotOnKind { kind: tk, property });
    };
    if !value_fits_prop(prop, property, value) {
        return Err(BatchProblem::ValueDoesNotFit { property });
    }
    Ok(())
}

/// One clip layer above an island box in root-artboard space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineClipLayer {
    pub space: Mat2D,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub bounded_x: bool,
    pub bounded_y: bool,
    /// Top-left, top-right, bottom-right, bottom-left `(rx, ry)` pairs.
    pub radii: [f32; 8],
}

/// Platform-view placement geometry for one `LayoutComponent` box.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineIslandFrame {
    pub world: Mat2D,
    pub frame: Aabb,
    pub content: Aabb,
    pub visible: bool,
    pub opacity: f32,
    pub clips: Vec<EngineClipLayer>,
    pub placeable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineIslandError {
    NotFound,
    NotABox,
}

/// Styling and state read from a `TextInput` (plus optional placeholder `Text`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineTextFieldLook {
    pub font_asset: Option<u32>,
    pub font_from_host: bool,
    pub font_size: f32,
    pub weight: Option<f32>,
    pub letter_spacing: f32,
    pub color: u32,
    pub placeholder_color: Option<u32>,
    pub align: u32,
    pub obscured: bool,
    pub max_characters: u32,
    pub disabled: bool,
    pub value_len: usize,
    pub placeholder_len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineTextFieldError {
    NotFound,
    NotATextInput,
    NotAText,
    NotText,
}

/// One visible scroll viewport reported in a semantic snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineScrollRegion {
    pub scroll_id: ScrollId,
    pub owner_node: NodeIdx,
    pub bounds: Aabb,
    pub can_scroll: u32,
    pub parent: i32,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub range_x: f32,
    pub range_y: f32,
}

/// Settled geometry for a named `TextValueRun`'s owning `Text` node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineTextRunGeometry {
    pub world: Mat2D,
    pub content: Mat2D,
    pub bounds: Aabb,
    pub first_baseline: Option<f32>,
    pub layout_ancestor: Option<(Mat2D, Aabb)>,
}

/// Settled geometry for a native `TextInput` node under a semantic field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineTextInputGeometry {
    pub world: Mat2D,
    pub bounds: Aabb,
    pub first_baseline: Option<f32>,
    pub obscured: bool,
    pub multiline: bool,
    pub layout_ancestor: Option<(Mat2D, Aabb)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineTextGeometryError {
    NotFound,
    Ambiguous,
}

/// Top-level command-tree runtime scene.
pub struct Scene {
    pub tree: TreeTable,
    pub transforms: TransformTable,
    pub layout: LayoutTable,
    pub shapes: ShapeTable,
    pub texts: TextTable,
    pub media: MediaTable,
    pub videos: VideoTable,
    pub scripts: ScriptTable,
    pub shaders: ShaderTable,
    pub models: Model3dTable,
    pub scene3d: Scene3dTable,
    pub motions: MotionTable,
    pub scrolls: ScrollTable,
    pub input: InputTable,
    pub semantics: SemanticsTable,
    pub rigs: RigTable,
    pub flights: FlightTable,
    pub draw_order: DrawOrder,
    id_to_node: FastMap<CommandId, NodeId>,
    id_mark: CommandId,
    revision: u64,
    presentation_tick: u64,
    reduce_motion: bool,
    next_internal_motion_id: CommandId,
    /// Optional manual follow-source overrides `(pos_x, travel_x, pos_y, travel_y)` keyed by source `NodeIdx`.
    follow_sources: FastMap<NodeIdx, (f32, f32, f32, f32)>,
    /// Sparse component names (`Component.name`, key 4) keyed by `NodeIdx`.
    node_names: FastMap<NodeIdx, String>,
    walk_scratch: Vec<(NodeIdx, bool, bool)>,
    retire_scratch: Vec<(NodeIdx, Option<CommandId>)>,
    motion_writes_scratch: Vec<PropertyWrite>,
    completed_exits_scratch: Vec<NodeIdx>,
    dropped_nodes_scratch: Vec<ObjectRef>,
    newly_created_stamp: Vec<u32>,
    newly_created_epoch: u32,
    pending_presses: Vec<PressReport>,
    pending_swipes: Vec<SwipeReport>,
    pending_ordered_reports: Vec<crate::player::EngineOrderedReport>,
    pending_script_event_count: usize,
    pending_script_event_bytes: usize,
    pending_motion_report_count: usize,
    pending_focus_changed: bool,
    pending_hover_changed: bool,
    active_cursor: crate::layout::CursorStyle,
    script_cursor_override: Option<crate::layout::CursorStyle>,
    script_cursor_owner: Option<NodeIdx>,
    last_hover_hit: Option<NodeIdx>,
    /// Interactive `<canvas>` overlays that declined `pointerDown` for a given
    /// `pointer_id`, suppressed from blocking press-release hit-tests until up/cancel.
    declined_script_overlays: FastMap<i32, Vec<NodeIdx>>,
}

/// Expected schema field kind for a host driver property write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverPropertyKind {
    Number,
    Unsigned,
    Bool,
    Color,
    Text,
}

/// Owned runtime property value returned by [`Scene::read_property`] and
/// [`default_property_value`].
#[derive(Clone, Debug, PartialEq)]
pub enum OwnedPropertyValue {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    Color(u32),
    Text(String),
}

/// Returns the schema-defined default value for `(type_key, property)` matching
/// `kind` (without constructing a legacy `CoreObject`), falling back to
/// `LayoutCssStyle` defaults for Nux CSS keys (`>= 60000`).
pub fn default_property_value(
    type_key: u16,
    property: u16,
    kind: DriverPropertyKind,
) -> Option<OwnedPropertyValue> {
    if let Some((_, prop)) = nux_schema::property_by_key_in_hierarchy(type_key, property)
        && let Some(init) = prop.stored_field_initializer()
    {
        return match (kind, init) {
            (DriverPropertyKind::Number, nux_schema::StoredFieldInitializer::Double(v)) => {
                Some(OwnedPropertyValue::Number(v as f32))
            }
            (DriverPropertyKind::Unsigned, nux_schema::StoredFieldInitializer::Uint(v)) => {
                Some(OwnedPropertyValue::Unsigned(v as u32))
            }
            (DriverPropertyKind::Unsigned, nux_schema::StoredFieldInitializer::Int(v)) => {
                Some(OwnedPropertyValue::Unsigned(v as u32))
            }
            (DriverPropertyKind::Bool, nux_schema::StoredFieldInitializer::Bool(v)) => {
                Some(OwnedPropertyValue::Bool(v))
            }
            (DriverPropertyKind::Color, nux_schema::StoredFieldInitializer::Color(v)) => {
                Some(OwnedPropertyValue::Color(v as u32))
            }
            (DriverPropertyKind::Text, nux_schema::StoredFieldInitializer::String(s)) => {
                Some(OwnedPropertyValue::Text(s.to_owned()))
            }
            _ => None,
        };
    }
    if css_keys::owner(property).is_some_and(|(owner, _)| owner == css_keys::LAYOUT_CSS_STYLE) {
        let def = css_keys::default_value(property);
        return match kind {
            DriverPropertyKind::Number => Some(OwnedPropertyValue::Number(def)),
            DriverPropertyKind::Unsigned => Some(OwnedPropertyValue::Unsigned(def as u32)),
            DriverPropertyKind::Bool => Some(OwnedPropertyValue::Bool(def != 0.0)),
            DriverPropertyKind::Color => Some(OwnedPropertyValue::Color(0)),
            DriverPropertyKind::Text => Some(OwnedPropertyValue::Text(String::new())),
        };
    }
    match kind {
        DriverPropertyKind::Number => Some(OwnedPropertyValue::Number(0.0)),
        DriverPropertyKind::Unsigned => Some(OwnedPropertyValue::Unsigned(0)),
        DriverPropertyKind::Bool => Some(OwnedPropertyValue::Bool(false)),
        DriverPropertyKind::Color => Some(OwnedPropertyValue::Color(0)),
        DriverPropertyKind::Text => Some(OwnedPropertyValue::Text(String::new())),
    }
}

impl Scene {
    /// Create a new command-tree scene with an empty root artboard (`Loaded(0)`).
    pub fn new() -> Self {
        Self::with_size(0.0, 0.0)
    }

    /// Create a new command-tree scene with a sized root artboard (`Loaded(0)`).
    pub fn with_size(width: f32, height: f32) -> Self {
        let mut transforms = TransformTable::new();
        if let Some(w) = transforms.width.get_mut(NodeIdx::ROOT.as_usize()) {
            *w = width;
        }
        if let Some(h) = transforms.height.get_mut(NodeIdx::ROOT.as_usize()) {
            *h = height;
        }
        let shared_model3d_gpu_assets = SharedModel3dAssetCache::default();
        Self {
            tree: TreeTable::new(TYPE_ARTBOARD),
            transforms,
            layout: LayoutTable::new(),
            shapes: ShapeTable::new(),
            texts: TextTable::new(),
            media: MediaTable::new(),
            videos: VideoTable::new(),
            scripts: ScriptTable::new(),
            shaders: ShaderTable::new(),
            models: Model3dTable::new_with_shared_gpu_assets(shared_model3d_gpu_assets.clone()),
            scene3d: Scene3dTable::new_with_shared_gpu_assets(shared_model3d_gpu_assets),
            motions: MotionTable::new(),
            scrolls: ScrollTable::new(),
            input: InputTable::new(),
            semantics: SemanticsTable::new(),
            rigs: RigTable::new(),
            flights: FlightTable::new(),
            draw_order: DrawOrder::new(),
            id_to_node: FastMap::default(),
            id_mark: 0,
            revision: 0,
            presentation_tick: 1,
            reduce_motion: false,
            next_internal_motion_id: 1u64 << 62,
            follow_sources: FastMap::default(),
            node_names: FastMap::default(),
            walk_scratch: Vec::new(),
            retire_scratch: Vec::new(),
            motion_writes_scratch: Vec::new(),
            completed_exits_scratch: Vec::new(),
            dropped_nodes_scratch: Vec::new(),
            newly_created_stamp: Vec::new(),
            newly_created_epoch: 0,
            pending_presses: Vec::new(),
            pending_swipes: Vec::new(),
            pending_ordered_reports: Vec::new(),
            pending_script_event_count: 0,
            pending_script_event_bytes: 0,
            pending_motion_report_count: 0,
            pending_focus_changed: false,
            pending_hover_changed: false,
            active_cursor: crate::layout::CursorStyle::Default,
            script_cursor_override: None,
            script_cursor_owner: None,
            last_hover_hit: None,
            declined_script_overlays: FastMap::default(),
        }
    }

    /// Update a live scroll/drag follow source's `(position, travel)` for `axis` (`0=Y, 1=X`).
    pub fn set_follow_source_sample(
        &mut self,
        source: ObjectRef,
        axis: u8,
        position: f32,
        travel: f32,
    ) -> bool {
        let Some(idx) = self.resolve_ref(source) else {
            return false;
        };
        let entry = self
            .follow_sources
            .entry(idx)
            .or_insert((0.0, 0.0, 0.0, 0.0));
        if axis == 1 {
            entry.0 = position;
            entry.1 = travel;
        } else {
            entry.2 = position;
            entry.3 = travel;
        }
        true
    }

    /// Register a decoded font for `asset_id` in [`TextTable`].
    pub fn register_font(&mut self, asset_id: u32, font: FontRef) {
        self.texts.register_font(asset_id, font);
        self.mark_all_text_leaves_dirty();
    }

    /// Register a decoded font by both `asset_id` and `name` in [`TextTable`].
    pub fn register_named_font(&mut self, asset_id: u32, name: impl Into<String>, font: FontRef) {
        self.texts.register_named_font(asset_id, name, font);
        self.mark_all_text_leaves_dirty();
    }

    /// Set the default fallback font used when a `TextStyle`'s `font_asset_id` is unset.
    pub fn set_default_font(&mut self, font: FontRef) {
        self.texts.set_default_font(font);
        self.mark_all_text_leaves_dirty();
    }

    /// Register a decoded GPU `RenderImage` for `asset_id` in [`MediaTable`]
    /// (and in script / `<scene3d>` asset tables for ID-bound inputs), preserving
    /// any existing name alias already associated with `asset_id`.
    pub fn register_image(&mut self, asset_id: u32, image: Rc<dyn RenderImage>) {
        self.media.register_image(asset_id, Rc::clone(&image));
        self.scripts
            .update_image_asset_by_id(asset_id, Rc::clone(&image));
        if self.scene3d.update_image_asset_by_id(asset_id, image) {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// Register a decoded GPU `RenderImage` by both `asset_id` and `name` in
    /// [`MediaTable`] (and as a named poster candidate in [`VideoTable`]).
    pub fn register_named_image(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        image: Rc<dyn RenderImage>,
    ) {
        self.register_named_image_sized(asset_id, name, image, 0.0, 0.0);
    }

    /// Register a decoded GPU `RenderImage` with optional explicit declared
    /// intrinsic `(width, height)` override when both are finite and `> 0.0`.
    pub fn register_named_image_sized(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        image: Rc<dyn RenderImage>,
        width: f32,
        height: f32,
    ) {
        let name = name.into();
        self.media.register_named_image_sized(
            asset_id,
            name.clone(),
            Rc::clone(&image),
            width,
            height,
        );
        let clean_name = (!name.is_empty()).then_some(name.clone());
        self.scripts
            .register_image_asset_with_id(asset_id, clean_name.clone(), Rc::clone(&image));
        if self
            .scene3d
            .register_image_asset_with_id(asset_id, clean_name, Rc::clone(&image))
        {
            self.revision = self.revision.saturating_add(1);
        }
        self.videos.register_named_poster(asset_id, name, image);
        self.mark_all_media_leaves_dirty();
    }

    /// Reserve a named image placeholder slot before decoded pixels arrive.
    pub fn register_image_placeholder(&mut self, asset_id: u32, name: impl Into<String>) {
        self.register_image_placeholder_sized(asset_id, name, 0.0, 0.0);
    }

    /// Reserve a named image placeholder slot with declared intrinsic `(width, height)`.
    pub fn register_image_placeholder_sized(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        width: f32,
        height: f32,
    ) {
        let name = name.into();
        self.media
            .register_image_placeholder_sized(asset_id, name.clone(), width, height);
        let clean_name = (!name.is_empty()).then_some(name.as_str());
        self.scripts
            .register_image_placeholder(asset_id, clean_name);
        if self
            .scene3d
            .register_image_placeholder(asset_id, clean_name)
        {
            self.revision = self.revision.saturating_add(1);
        }
        self.mark_all_media_leaves_dirty();
    }

    #[cfg(test)]
    pub(crate) fn declined_script_overlays_len(&self) -> usize {
        self.declined_script_overlays.len()
    }

    /// Register or update a committed artboard template for `ScriptInputArtboard`.
    pub fn register_artboard_template(&mut self, template: ScriptArtboardTemplate) {
        self.scripts.register_artboard_template(template);
    }

    /// Re-initialize every live script that binds a `ScriptInputArtboard` so cached
    /// `self.<slot>:instance()` artboards rebuild against updated templates.
    pub fn refresh_script_input_artboards(&mut self) -> bool {
        let changed = self.scripts.refresh_artboard_input_scripts();
        self.scripts.sync_interactive_flags(&mut self.tree);
        changed
    }

    /// Register a `VideoAsset` metadata/bytes entry in [`VideoTable`].
    pub fn register_video_asset(&mut self, asset: VideoAssetEntry) {
        self.videos.register_asset(asset);
        self.mark_all_video_leaves_dirty();
        self.draw_order.mark_all_dirty();
        self.revision = self.revision.saturating_add(1);
    }

    /// Register a `VideoAsset` under an explicit `name` in [`VideoTable`].
    pub fn register_named_video_asset(&mut self, name: impl Into<String>, asset: VideoAssetEntry) {
        self.videos.register_named_asset(name, asset);
        self.mark_all_video_leaves_dirty();
        self.draw_order.mark_all_dirty();
        self.revision = self.revision.saturating_add(1);
    }

    /// Register a decoded poster image for `poster_asset_id` in [`VideoTable`].
    pub fn register_video_poster(&mut self, poster_asset_id: u32, image: Rc<dyn RenderImage>) {
        self.videos.register_poster(poster_asset_id, image);
    }

    /// Update the root artboard viewport dimensions `(width, height)` and mark layout dirty.
    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        let w = width.max(0.0);
        let h = height.max(0.0);
        let mut changed = false;
        if let Some(slot) = self.transforms.width.get_mut(NodeIdx::ROOT.as_usize())
            && slot.to_bits() != w.to_bits()
        {
            *slot = w;
            changed = true;
        }
        if let Some(slot) = self.transforms.height.get_mut(NodeIdx::ROOT.as_usize())
            && slot.to_bits() != h.to_bits()
        {
            *slot = h;
            changed = true;
        }
        if changed {
            self.tree.mark_dirty(NodeIdx::ROOT, DirtyBits::LAYOUT_STYLE);
            self.layout.mark_layout_dirty();
        }
    }

    /// Active scroll physics platform (`Ios` on Apple/desktop by default, `Android` on Android).
    #[inline]
    pub fn scroll_platform(&self) -> crate::scroll::ScrollPlatform {
        self.scrolls.platform()
    }

    /// Select the scroll physics platform (`Ios` or `Android`).
    pub fn set_scroll_platform(&mut self, platform: crate::scroll::ScrollPlatform) {
        self.scrolls.set_platform(platform);
    }

    /// Update the active display pixel ratio (artboard-to-surface scale) for
    /// high-DPI offscreen rendering in `<scene3d>` / `<canvas>` and pixel-aligned scroll
    /// presentation. Returns `true` when `<scene3d>` or `<canvas>` changed.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> bool {
        self.scrolls.set_pixel_scale(pixel_ratio);
        let scene3d_changed = self.scene3d.set_pixel_ratio(pixel_ratio);
        let scripts_changed = self.scripts.set_pixel_ratio(pixel_ratio);
        if scene3d_changed || scripts_changed {
            self.revision = self.revision.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Current root artboard viewport `(width, height)`.
    pub fn viewport_size(&self) -> (f32, f32) {
        let w = self
            .transforms
            .width
            .get(NodeIdx::ROOT.as_usize())
            .copied()
            .unwrap_or(0.0);
        let h = self
            .transforms
            .height
            .get(NodeIdx::ROOT.as_usize())
            .copied()
            .unwrap_or(0.0);
        (w, h)
    }

    /// Solved content height of the root artboard box (falls back to viewport height).
    pub fn content_height(&self) -> f32 {
        let rect = self.layout.solved_content_rect(BoxId::ROOT);
        if rect.height > 0.0 {
            rect.height
        } else {
            self.layout
                .solved_rect(BoxId::ROOT)
                .height
                .max(self.viewport_size().1)
        }
    }

    /// Intrinsic content height of the active top awake content subtree directly
    /// under the root artboard, returning `None` when no awake layout content
    /// exists (matching `nux_player_content_height`).
    ///
    /// - When multiple awake non-leaving `Box` rows/sheets exist under `ROOT`
    ///   (e.g. during a push/overlap), measures the topmost (last) awake non-leaving
    ///   `Box` subtree independently of sibling rows or viewport `y` offsets.
    /// - Includes scroll overflow inside any `HAS_SCROLL` box in that subtree so
    ///   `fit-content` sheets with `scroll height="100%"` report their full content height.
    /// - When no awake non-leaving `Box` child exists, falls back to direct awake
    ///   leaf layout children (`Text`, `TextInput`, `Image`, `Video`, `ScriptedLayout`).
    pub fn awake_content_height(&self) -> Option<f32> {
        let mut top_box: Option<NodeIdx> = None;
        let mut leaf_max_bottom: Option<f32> = None;
        let skip_mask =
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0);
        for child in self.tree.children(NodeIdx::ROOT) {
            if self.tree.flags(child).intersects(skip_mask) {
                continue;
            }
            match self.tree.kind(child) {
                NodeKind::Box => {
                    top_box = Some(child);
                }
                NodeKind::Text
                | NodeKind::TextInput
                | NodeKind::Image
                | NodeKind::Video
                | NodeKind::ScriptedLayout => {
                    let rect = self.layout.leaf_solved_rect(child);
                    let bottom = (rect.y + rect.height).max(0.0);
                    leaf_max_bottom = Some(leaf_max_bottom.map_or(bottom, |prev| prev.max(bottom)));
                }
                _ => {}
            }
        }
        if let Some(sheet_root) = top_box {
            let root_box = BoxId(self.tree.payload(sheet_root));
            let root_rect = self.layout.solved_rect(root_box);
            let mut height = root_rect
                .height
                .max(self.layout.solved_content_rect(root_box).height)
                .max(0.0);
            let mut stack: Vec<(NodeIdx, f32)> = vec![(sheet_root, 0.0)];
            while let Some((node, rel_y)) = stack.pop() {
                if self.tree.flags(node).contains(NodeFlags::HAS_SCROLL) {
                    let box_id = BoxId(self.tree.payload(node));
                    let (_, scroll_h) = self.layout.solved_scroll_range(box_id);
                    if scroll_h > 0.0 {
                        let rect = self.layout.solved_rect(box_id);
                        height = height.max((rel_y + rect.height + scroll_h).max(0.0));
                    }
                }
                for child in self.tree.children(node) {
                    if self.tree.kind(child) != NodeKind::Box
                        || self.tree.flags(child).intersects(skip_mask)
                    {
                        continue;
                    }
                    let child_rect = self.layout.solved_rect(BoxId(self.tree.payload(child)));
                    stack.push((child, rel_y + child_rect.y));
                }
            }
            return Some(height);
        }
        leaf_max_bottom
    }

    /// Submit a decoded video frame texture from a platform decoder (`nux-video-host`).
    pub fn submit_video_frame(
        &mut self,
        video_ref: ObjectRef,
        image: Rc<dyn RenderImage>,
        pts: f64,
        duration: Option<f64>,
    ) -> bool {
        let Some(idx) = self.resolve_ref(video_ref) else {
            return false;
        };
        match self.tree.kind(idx) {
            NodeKind::Video => {
                let vid = VideoId(self.tree.payload(idx));
                let ok = self.videos.submit_decoded_frame(vid, image, pts, duration);
                if ok {
                    self.layout.mark_leaf_dirty(idx);
                    self.revision = self.revision.saturating_add(1);
                }
                ok
            }
            NodeKind::ShaderInput => {
                let slot_id = self.tree.payload(idx);
                let Some(vid) = self.shaders.input_video_id(slot_id) else {
                    return false;
                };
                let ok = self.videos.submit_decoded_frame(vid, image, pts, duration);
                if ok {
                    self.shaders.mark_input_owner_dirty(slot_id);
                    self.revision = self.revision.saturating_add(1);
                }
                ok
            }
            NodeKind::ScriptInput => {
                let slot_id = self.tree.payload(idx);
                if slot_id == u32::MAX {
                    return false;
                }
                let parent = self.tree.parent(idx);
                if parent.is_some() && self.tree.kind(parent) == NodeKind::Scene3d {
                    let vid = self.scene3d.slot_hidden_video(slot_id);
                    if !vid.is_some() {
                        return false;
                    }
                    let ok = self.videos.submit_decoded_frame(vid, image, pts, duration);
                    if ok && self.scene3d.mark_video_input_dirty(slot_id) {
                        self.revision = self.revision.saturating_add(1);
                    }
                    ok
                } else {
                    let vid = self.scripts.slot_hidden_video(slot_id);
                    if !vid.is_some() {
                        return false;
                    }
                    let ok = self.videos.submit_decoded_frame(vid, image, pts, duration);
                    if ok {
                        self.revision = self.revision.saturating_add(1);
                    }
                    ok
                }
            }
            _ => false,
        }
    }

    /// Register compiled Luau bytecode for `asset_id` in [`ScriptTable`] and [`Scene3dTable`].
    pub fn register_script_bytecode(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        bytecode: Vec<u8>,
    ) {
        let name = name.into();
        self.scripts
            .register_bytecode(asset_id, name.clone(), bytecode.clone());
        self.scripts.sync_interactive_flags(&mut self.tree);
        if self
            .scene3d
            .register_script_bytecode(asset_id, name, bytecode)
        {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// Instantiate any pending `<canvas>` or `<scene3d>` controllers whose assets
    /// have now been synchronized, solving layout first when a `<scene3d>` or `<canvas>` is ready
    /// so `factory`, `init`, and the initial `update` observe resolved dimensions.
    pub(crate) fn instantiate_pending_scripts(&mut self) {
        self.instantiate_pending_canvas_scripts_with_layout();
        let has_interactive_script = self.scripts.sync_interactive_flags(&mut self.tree);
        let instantiated_scene3d = self.instantiate_pending_scene3d_with_layout();
        if instantiated_scene3d > 0 {
            self.revision = self.revision.saturating_add(1);
        } else if has_interactive_script {
            self.resolve_layout_and_transforms();
        }
        self.sync_script_drawable_sizes();
    }

    fn instantiate_pending_canvas_scripts_with_layout(&mut self) {
        self.scripts.instantiate_pending_non_drawables();
        if self.scripts.has_pending_instantiation(&self.tree) {
            self.resolve_layout_and_transforms();
            for (sid, snode) in self.scripts.pending_instantiation_nodes(&self.tree) {
                let (w, h) = self.scene3d_node_size(snode);
                self.scripts.sync_initial_size(sid, w, h);
            }
        }
        self.scripts.instantiate_pending();
        self.drain_scene3d_events_ordered();
    }

    fn sync_script_drawable_sizes(&mut self) -> bool {
        let mut any_resized = false;
        for (sid, snode) in self.scripts.alive_drawable_nodes() {
            if !self.tree.is_idx_alive(snode)
                || self.tree.any_in_ancestry_has_flag(
                    snode,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                )
            {
                continue;
            }
            let (w, h) = self.scene3d_node_size(snode);
            if self.scripts.notify_resize_with_pixel_ratio(sid, w, h) {
                any_resized = true;
            }
        }
        if any_resized {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        any_resized
    }

    fn resolve_layout_and_transforms(&mut self) {
        let layout = self.layout.solve(
            &mut self.tree,
            &mut self.transforms,
            &mut self.texts,
            &mut self.media,
            &mut self.videos,
            &mut self.scripts,
            &self.input,
        );
        if layout.taffy_ran {
            let _ = self.scrolls.sync_and_advance(
                0.0,
                &mut self.tree,
                &self.layout,
                &mut self.transforms,
            );
        }
        let _ = self
            .transforms
            .update_dirty(&mut self.tree, &mut self.walk_scratch);
    }

    fn instantiate_pending_scene3d_with_layout(&mut self) -> usize {
        self.scene3d.refresh_waiting_bound_assets();
        if !self.scene3d.has_pending_instantiation(&self.tree) {
            return 0;
        }
        self.resolve_layout_and_transforms();
        for (sid, snode) in self.scene3d.pending_instantiation_nodes(&self.tree) {
            let (w, h) = self.scene3d_node_size(snode);
            self.scene3d.sync_initial_size(sid, w, h);
        }
        let instantiated = self.scene3d.instantiate_pending(&self.tree);
        if instantiated > 0 {
            self.drain_scene3d_events_ordered();
        }
        instantiated
    }

    /// Synchronizes a `Text` node's `separate_glyphs` shaping flag with its
    /// currently awake `ShaderPaint` (if any), invalidating shaping and layout
    /// when the flag changes.
    fn sync_text_shader_separate_glyphs(&mut self, text_node: NodeIdx) {
        sync_text_shader_separate_glyphs_fields(
            &self.tree,
            &self.shaders,
            &mut self.texts,
            &mut self.layout,
            &mut self.draw_order,
            text_node,
        );
    }

    /// Synchronizes `separate_glyphs` for all `Text` nodes that currently own a `ShaderPaint`.
    fn sync_all_text_shader_separate_glyphs(&mut self) {
        let text_owners: Vec<NodeIdx> = self
            .shaders
            .paint_owner_nodes()
            .into_iter()
            .filter(|&n| self.tree.is_idx_alive(n) && self.tree.kind(n) == NodeKind::Text)
            .collect();
        for text_node in text_owners {
            self.sync_text_shader_separate_glyphs(text_node);
        }
    }

    /// Register a compiled RSTB v4 + `NXIF` declarative shader asset for `asset_id`
    /// without native Metal/Vulkan provenance (portable WebGPU/WebGL2 path).
    pub fn register_shader_asset(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        artifact_bytes: Vec<u8>,
    ) -> Result<nux_render_api::ShaderInterface, String> {
        let iface = self
            .shaders
            .register_shader_asset(asset_id, name, artifact_bytes)?;
        if let Some(reg) = self.shaders.registered_asset(asset_id).cloned() {
            self.scene3d.sync_shader_asset(reg);
        }
        self.sync_all_text_shader_separate_glyphs();
        self.draw_order.mark_all_dirty();
        self.revision = self.revision.saturating_add(1);
        Ok(iface)
    }

    /// Register a compiled RSTB v4 + `NXIF` declarative shader asset with optional
    /// host-issued provenance authorizing native Metal/Vulkan execution.
    pub fn register_shader_asset_with_provenance(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        artifact_bytes: Vec<u8>,
        provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
    ) -> Result<nux_render_api::ShaderInterface, String> {
        let iface = self.shaders.register_shader_asset_with_provenance(
            asset_id,
            name,
            artifact_bytes,
            provenance,
        )?;
        if let Some(reg) = self.shaders.registered_asset(asset_id).cloned() {
            self.scene3d.sync_shader_asset(reg);
        }
        self.sync_all_text_shader_separate_glyphs();
        self.draw_order.mark_all_dirty();
        self.revision = self.revision.saturating_add(1);
        Ok(iface)
    }

    /// Register and parse a binary glTF (`.glb`) 3D model asset for `asset_id`.
    pub fn register_model3d_asset(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        glb_bytes: &[u8],
    ) -> Result<std::sync::Arc<nux_model3d::Model>, String> {
        let model = self.models.register_glb_asset(asset_id, name, glb_bytes)?;
        if let Some(reg) = self.models.registered_asset(asset_id).cloned() {
            self.scene3d.sync_model_asset(reg);
        }
        self.draw_order.mark_all_dirty();
        self.revision = self.revision.saturating_add(1);
        Ok(model)
    }

    /// Register and parse a `.glb` asset with a monotonic revision tag.
    pub fn register_model3d_asset_revision(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        glb_bytes: &[u8],
        revision: u64,
    ) -> Result<std::sync::Arc<nux_model3d::Model>, String> {
        let prev_rev = self.models.registered_asset(asset_id).map(|a| a.revision);
        let model = self
            .models
            .register_glb_asset_revision(asset_id, name, glb_bytes, revision)?;
        if revision == 0 || prev_rev != Some(revision) {
            if let Some(reg) = self.models.registered_asset(asset_id).cloned() {
                self.scene3d.sync_model_asset(reg);
            }
            self.draw_order.mark_all_dirty();
            self.revision = self.revision.saturating_add(1);
        }
        Ok(model)
    }

    /// Evaluate a `ScriptedTransitionCondition` node's `evaluate(self) -> bool`.
    pub fn evaluate_script_condition(
        &mut self,
        script_ref: ObjectRef,
    ) -> Result<bool, ScriptError> {
        let Some(idx) = self.resolve_ref(script_ref) else {
            return Ok(false);
        };
        if self.tree.kind(idx) != NodeKind::ScriptedTransition {
            return Ok(false);
        }
        self.scripts
            .evaluate_condition(ScriptId(self.tree.payload(idx)))
    }

    /// Evaluate a `ScriptedInterpolator` node's `interpolate(self, factor) -> f32`.
    pub fn evaluate_script_interpolator(
        &mut self,
        script_ref: ObjectRef,
        factor: f32,
    ) -> Result<f32, ScriptError> {
        let Some(idx) = self.resolve_ref(script_ref) else {
            return Ok(factor);
        };
        if self.tree.kind(idx) != NodeKind::ScriptedInterpolator {
            return Ok(factor);
        }
        self.scripts
            .evaluate_interpolator(ScriptId(self.tree.payload(idx)), factor)
    }

    fn mark_all_text_leaves_dirty(&mut self) {
        for raw_idx in 0..self.tree.slot_count() {
            let idx = NodeIdx(raw_idx as u32);
            if self.tree.is_idx_alive(idx) && self.tree.kind(idx) == NodeKind::Text {
                self.layout.mark_leaf_dirty(idx);
            }
        }
    }

    fn mark_all_media_leaves_dirty(&mut self) {
        let nodes: Vec<NodeIdx> = self.media.live_image_nodes().collect();
        for idx in nodes {
            if self.tree.is_idx_alive(idx) {
                self.layout.mark_leaf_dirty(idx);
                let parent = self.tree.parent(idx);
                if self.tree.is_idx_alive(parent) && self.tree.kind(parent) == NodeKind::Box {
                    self.layout
                        .mark_box_measure_dirty(BoxId(self.tree.payload(parent)));
                }
            }
        }
    }

    fn mark_all_video_leaves_dirty(&mut self) {
        if self.videos.is_empty() {
            return;
        }
        let nodes: Vec<NodeIdx> = self
            .videos
            .live_videos()
            .map(|(_, entry)| entry.node)
            .collect();
        for idx in nodes {
            if self.tree.is_idx_alive(idx) {
                self.layout.mark_leaf_dirty(idx);
                let parent = self.tree.parent(idx);
                if self.tree.is_idx_alive(parent) && self.tree.kind(parent) == NodeKind::Box {
                    self.layout
                        .mark_box_measure_dirty(BoxId(self.tree.payload(parent)));
                }
            }
        }
    }

    /// Attach a `LayoutCssStyle` to the root artboard and set a CSS property on it.
    pub fn set_root_css_property(&mut self, key: u16, value: BorrowedValue<'_>) -> bool {
        self.layout.attach_css_style(BoxId::ROOT);
        let changed = self.layout.set_css_property(BoxId::ROOT, key, value);
        if changed {
            if matches!(key, css_keys::OVERFLOW_X | css_keys::OVERFLOW_Y)
                && let Some(flags) = self.tree.flags.get_mut(NodeIdx::ROOT.as_usize())
            {
                flags.set(
                    NodeFlags::CLIPS_OVERFLOW,
                    self.layout.box_clips_overflow(BoxId::ROOT),
                );
            } else if matches!(
                key,
                css_keys::PRESS_BACKGROUND_COLOR
                    | crate::layout::PROP_APP_HOVER_BACKGROUND_COLOR
                    | crate::layout::PROP_APP_FOCUS_RING_COLOR
            ) && let Some(flags) = self.tree.flags.get_mut(NodeIdx::ROOT.as_usize())
            {
                flags.set(
                    NodeFlags::HAS_BOX_PAINT,
                    !self.layout.box_paints(BoxId::ROOT).is_empty()
                        || self.layout.has_synthetic_box_paint(BoxId::ROOT)
                        || self.shaders.owner_paint(NodeIdx::ROOT).is_some(),
                );
            }
        }
        changed
    }

    /// Read the solved border-box layout rectangle for a live box (`Root` or `LayoutComponent`)
    /// or intrinsic leaf (`Text` or `Image`).
    pub fn layout_rect(&self, reference: ObjectRef) -> Option<LayoutRect> {
        let idx = self.resolve_ref(reference)?;
        let kind = self.tree.kind(idx);
        if kind.is_layout_box() {
            let box_id = BoxId(self.tree.payload(idx));
            self.layout
                .is_alive(box_id)
                .then(|| self.layout.solved_rect(box_id))
        } else if matches!(
            kind,
            NodeKind::Text | NodeKind::Image | NodeKind::Video | NodeKind::ScriptedLayout
        ) {
            Some(self.layout.leaf_solved_rect(idx))
        } else {
            None
        }
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    pub fn id_mark(&self) -> CommandId {
        self.id_mark
    }

    /// Resolve an external [`ObjectRef`] to a live [`NodeIdx`].
    #[inline]
    pub fn resolve_ref(&self, reference: ObjectRef) -> Option<NodeIdx> {
        match reference {
            ObjectRef::Loaded(0) => Some(NodeIdx::ROOT),
            ObjectRef::Loaded(_) => None,
            ObjectRef::Id(id) => {
                let node_id = *self.id_to_node.get(&id)?;
                self.tree.is_alive(node_id).then_some(node_id.idx)
            }
        }
    }

    /// Check whether a stacking context has pending paint-order work.
    #[inline]
    pub fn is_stacking_ctx_dirty(&self, ctx: StackingCtxId) -> bool {
        self.draw_order.is_dirty(ctx)
    }

    /// Toggle host reduced-motion preference (`nux_player_set_reduce_motion`).
    pub fn set_reduce_motion(&mut self, reduced: bool) {
        self.reduce_motion = reduced;
        self.scene3d.set_reduced_motion(reduced);
        if reduced {
            // Drain any synchronous Scene3D emissions (wheel/trigger/init/pointer)
            // before publishing reduced-motion snap reports so chronological order holds.
            self.drain_scene3d_events_ordered();
            let mut mutated_gpu_node = false;
            for w in self.motions.drain_reducible_transitions() {
                mutated_gpu_node |= self.apply_motion_write(w);
            }
            // Capture motion end reports queued by `drain_reducible_transitions`
            // immediately so later pointer/script callbacks never appear ahead of them
            // in `pending_ordered_reports`.
            self.drain_motion_reports_ordered(true);
            if mutated_gpu_node {
                self.revision = self.revision.saturating_add(1);
            }
            if self.scrolls.snap_active_reveals() {
                self.tree
                    .mark_dirty(NodeIdx::ROOT, DirtyBits::WORLD_TRANSFORM);
            }
        }
    }

    #[inline]
    fn apply_motion_write(&mut self, w: PropertyWrite) -> bool {
        if !self.tree.is_idx_alive(w.target) {
            return false;
        }
        let val = match w.value {
            MotionValue::Number(n) => BorrowedValue::Number(n),
            MotionValue::Color(c) => BorrowedValue::Color(c),
            MotionValue::Bool(b) => BorrowedValue::Bool(b),
            MotionValue::Unsigned(u) => BorrowedValue::Unsigned(u),
        };
        if !self.apply_property(w.target, w.property, val) {
            return false;
        }
        matches!(
            self.tree.kind(w.target),
            NodeKind::ShaderDrawable
                | NodeKind::ShaderEffect
                | NodeKind::ShaderPaint
                | NodeKind::ShaderInput
                | NodeKind::Model3d
                | NodeKind::Scene3d
                | NodeKind::ScriptInput
        )
    }

    #[inline]
    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    /// Snapshot current world rects for all live boxes with a nonzero `flightKey` (61108).
    pub fn snapshot_flight_keys(&self) -> HashMap<u32, WorldRect> {
        FlightTable::snapshot_flight_keys(&self.tree, &self.layout, &self.transforms)
    }

    /// Start damped-spring Magic Move flights for every live box whose `flightKey`
    /// appears in `before` and whose settled world rect moved or resized.
    pub fn start_keyed_spring_flights(
        &mut self,
        before: &HashMap<u32, WorldRect>,
        spring: InterpolatorDef,
        duration: f32,
    ) -> usize {
        self.flights.start_keyed_spring_flights(
            before,
            spring,
            duration,
            &self.tree,
            &self.layout,
            &self.transforms,
        )
    }

    /// Host driver write (`SceneWriter::set_number`): consults any attached
    /// `PropertyTransition` (60005) on `target` before writing immediately.
    pub fn set_driver_number(&mut self, target: ObjectRef, property: u16, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        if self.motions.has_property_transition_for(idx, property) {
            let visible = !self.is_effectively_hidden(idx);
            let current = self.read_property_number(idx, property).unwrap_or(0.0);
            if let Some(TransitionValue::Number(initial)) =
                self.motions.try_start_property_transition(
                    idx,
                    property,
                    TransitionValue::Number(current),
                    TransitionValue::Number(value),
                    self.presentation_tick,
                    self.reduce_motion,
                    visible,
                )
            {
                self.apply_property(idx, property, BorrowedValue::Number(initial));
                return true;
            }
        }
        self.apply_property(idx, property, BorrowedValue::Number(value))
    }

    /// Host driver write (`SceneWriter::set_color`): consults any attached
    /// `PropertyTransition` (60005) on `target` before writing immediately.
    pub fn set_driver_color(&mut self, target: ObjectRef, property: u16, color: u32) -> bool {
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        if self.motions.has_property_transition_for(idx, property) {
            let visible = !self.is_effectively_hidden(idx);
            let current = self.read_property_color(idx, property).unwrap_or(color);
            if let Some(TransitionValue::Color(initial)) =
                self.motions.try_start_property_transition(
                    idx,
                    property,
                    TransitionValue::Color(current),
                    TransitionValue::Color(color),
                    self.presentation_tick,
                    self.reduce_motion,
                    visible,
                )
            {
                self.apply_property(idx, property, BorrowedValue::Color(initial));
                return true;
            }
        }
        self.apply_property(idx, property, BorrowedValue::Color(color))
    }

    /// Direct non-transition numeric property write for 120Hz editor scrubbing.
    ///
    /// Validates `(target, property)` accepts a numeric value before canceling any
    /// running `PropertyTransition` on `(target, property)` (including X/Y aliases),
    /// then writes directly via `apply_property` with zero command-buffer allocation
    /// and zero layout/step work.
    pub fn set_property_number_immediate(
        &mut self,
        target: ObjectRef,
        property: u16,
        value: f32,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        let tk = self.tree.schema_type_key(idx);
        let val = BorrowedValue::Number(value);
        if validate_property_value(tk, property, &val).is_err() {
            return false;
        }
        let canceled = self.motions.cancel_property_transition(idx, property);
        self.apply_property(idx, property, val) || canceled
    }

    /// Direct non-transition color property write for 120Hz editor scrubbing.
    ///
    /// Validates `(target, property)` accepts a color value before canceling any
    /// running `PropertyTransition` on `(target, property)`, then writes directly
    /// via `apply_property` with zero command-buffer allocation and zero layout/step work.
    pub fn set_property_color_immediate(
        &mut self,
        target: ObjectRef,
        property: u16,
        color: u32,
    ) -> bool {
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        let tk = self.tree.schema_type_key(idx);
        let val = BorrowedValue::Color(color);
        if validate_property_value(tk, property, &val).is_err() {
            return false;
        }
        let canceled = self.motions.cancel_property_transition(idx, property);
        self.apply_property(idx, property, val) || canceled
    }

    /// Host driver write (`SceneWriter::set_unsigned`).
    pub fn set_driver_unsigned(&mut self, target: ObjectRef, property: u16, value: u32) -> bool {
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        self.apply_property(idx, property, BorrowedValue::Unsigned(value))
    }

    /// Host driver write (`SceneWriter::set_bool`).
    pub fn set_driver_bool(&mut self, target: ObjectRef, property: u16, value: bool) -> bool {
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        self.apply_property(idx, property, BorrowedValue::Bool(value))
    }

    /// Resolve an [`ObjectRef`] to its schema type key, if present in the live tree.
    pub fn object_schema_type_key(&self, reference: ObjectRef) -> Option<u16> {
        let idx = self.resolve_ref(reference)?;
        Some(self.tree.schema_type_key(idx))
    }

    /// Check whether `reference` exists in the live tree and accepts `property_key`
    /// with the expected [`DriverPropertyKind`].
    /// Returns `None` if `reference` is not found, `Some(false)` if the property is
    /// unsupported or has a different schema field kind, and `Some(true)` if valid.
    pub fn object_supports_driver_property(
        &self,
        reference: ObjectRef,
        property_key: u16,
        expected: DriverPropertyKind,
    ) -> Option<bool> {
        let type_key = self.object_schema_type_key(reference)?;
        let Some((_, prop)) = nux_schema::property_by_key_in_hierarchy(type_key, property_key)
        else {
            return Some(false);
        };
        let matches = match expected {
            DriverPropertyKind::Number => prop.runtime_type == nux_schema::FieldKind::Double,
            DriverPropertyKind::Unsigned => matches!(
                prop.runtime_type,
                nux_schema::FieldKind::Uint | nux_schema::FieldKind::Int
            ),
            DriverPropertyKind::Bool => prop.runtime_type == nux_schema::FieldKind::Bool,
            DriverPropertyKind::Color => prop.runtime_type == nux_schema::FieldKind::Color,
            DriverPropertyKind::Text => prop.runtime_type == nux_schema::FieldKind::String,
        };
        Some(matches)
    }

    /// Host driver write (`SceneWriter::set_text`).
    pub fn set_driver_text(&mut self, target: ObjectRef, property: u16, value: &str) -> bool {
        let Some(idx) = self.resolve_ref(target) else {
            return false;
        };
        self.apply_property(idx, property, BorrowedValue::Text(value))
    }

    fn is_effectively_hidden(&self, mut idx: NodeIdx) -> bool {
        while idx.is_some() {
            let flags = self.tree.flags(idx);
            if flags.intersects(NodeFlags::ASLEEP)
                || flags.intersects(NodeFlags::COLLAPSED)
                || flags.intersects(NodeFlags::HIDDEN_IN_PLACE)
            {
                return true;
            }
            idx = self.tree.parent(idx);
        }
        false
    }

    fn read_property_number(&self, idx: NodeIdx, property: u16) -> Option<f32> {
        let i = idx.as_usize();
        if self.tree.kind(idx) == NodeKind::CssStyle {
            let owner_box = BoxId(self.tree.payload(idx));
            if let Some(v) = self.layout.read_css_number(owner_box, property) {
                return Some(v);
            }
        }
        if self.tree.kind(idx) == NodeKind::LayoutStyle {
            let owner_box = BoxId(self.tree.payload(idx));
            if let Some(v) = self.layout.read_layout_style_number(owner_box, property) {
                return Some(v);
            }
        }
        match self.tree.kind(idx) {
            NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
                if let Some(s) = self.shaders.shader(ShaderId(self.tree.payload(idx))) {
                    let v = match property {
                        crate::shader::PROP_SHADER_DRAWABLE_TIME_SCALE
                        | crate::shader::PROP_SHADER_EFFECT_TIME_SCALE
                        | crate::shader::PROP_SHADER_PAINT_TIME_SCALE => Some(s.time_scale),
                        crate::shader::PROP_SHADER_DRAWABLE_RESOLUTION_SCALE
                        | crate::shader::PROP_SHADER_EFFECT_RESOLUTION_SCALE => {
                            Some(s.resolution_scale)
                        }
                        crate::shader::PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET => {
                            Some(s.max_sample_offset)
                        }
                        crate::shader::PROP_SHADER_PAINT_OPACITY => Some(s.opacity),
                        _ => None,
                    };
                    if v.is_some() {
                        return v;
                    }
                }
            }
            NodeKind::ShaderInput => {
                if let Some(slot) = self.shaders.input_slot(self.tree.payload(idx)) {
                    let v = match (&slot.value, property) {
                        (
                            crate::shader::ShaderInputSlotValue::Float(v),
                            crate::shader::PROP_SHADER_INPUT_FLOAT_VALUE,
                        ) => Some(*v),
                        (
                            crate::shader::ShaderInputSlotValue::Vec2(v),
                            crate::shader::PROP_SHADER_INPUT_VEC2_X,
                        ) => Some(v[0]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec2(v),
                            crate::shader::PROP_SHADER_INPUT_VEC2_Y,
                        ) => Some(v[1]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec3(v),
                            crate::shader::PROP_SHADER_INPUT_VEC3_X,
                        ) => Some(v[0]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec3(v),
                            crate::shader::PROP_SHADER_INPUT_VEC3_Y,
                        ) => Some(v[1]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec3(v),
                            crate::shader::PROP_SHADER_INPUT_VEC3_Z,
                        ) => Some(v[2]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec4(v),
                            crate::shader::PROP_SHADER_INPUT_VEC4_X,
                        ) => Some(v[0]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec4(v),
                            crate::shader::PROP_SHADER_INPUT_VEC4_Y,
                        ) => Some(v[1]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec4(v),
                            crate::shader::PROP_SHADER_INPUT_VEC4_Z,
                        ) => Some(v[2]),
                        (
                            crate::shader::ShaderInputSlotValue::Vec4(v),
                            crate::shader::PROP_SHADER_INPUT_VEC4_W,
                        ) => Some(v[3]),
                        (
                            crate::shader::ShaderInputSlotValue::Int(v),
                            crate::shader::PROP_SHADER_INPUT_INT_VALUE,
                        ) => Some(*v as f32),
                        (
                            crate::shader::ShaderInputSlotValue::Uint(v),
                            crate::shader::PROP_SHADER_INPUT_INT_VALUE,
                        ) => Some(*v as f32),
                        _ => None,
                    };
                    if v.is_some() {
                        return v;
                    }
                }
            }
            NodeKind::Model3d => {
                if let Some(m) = self.models.model(Model3dId(self.tree.payload(idx))) {
                    let v = match property {
                        crate::model3d::PROP_MODEL3D_YAW => Some(m.yaw),
                        crate::model3d::PROP_MODEL3D_PITCH => Some(m.pitch),
                        crate::model3d::PROP_MODEL3D_DISTANCE => Some(m.distance),
                        crate::model3d::PROP_MODEL3D_FOV => Some(m.fov),
                        crate::model3d::PROP_MODEL3D_EXPOSURE => Some(m.exposure),
                        crate::model3d::PROP_MODEL3D_AUTO_ROTATE_SPEED => Some(m.auto_rotate_speed),
                        crate::model3d::PROP_MODEL3D_ANIMATION_TIME => Some(m.animation_time),
                        _ => None,
                    };
                    if v.is_some() {
                        return v;
                    }
                }
            }
            NodeKind::Scene3d => {
                if let Some(e) = self.scene3d.entry(Scene3dId(self.tree.payload(idx))) {
                    let v = match property {
                        crate::scene3d::PROP_SCENE3D_TIME_SCALE => Some(e.time_scale),
                        crate::scene3d::PROP_SCENE3D_EXPOSURE => Some(e.world.borrow().exposure),
                        crate::scene3d::PROP_SCENE3D_RESOLUTION_SCALE => Some(e.resolution_scale),
                        _ => None,
                    };
                    if v.is_some() {
                        return v;
                    }
                }
            }
            NodeKind::ScriptInput if property == crate::script::PROP_CUSTOM_NUMBER_VALUE => {
                let slot_id = self.tree.payload(idx);
                let parent = self.tree.parent(idx);
                let val = if parent.is_some() && self.tree.kind(parent) == NodeKind::Scene3d {
                    self.scene3d.input_slot_value(slot_id)
                } else {
                    self.scripts.input_slot_value(slot_id)
                };
                if let Some(ScriptInputValue::Number(v)) = val {
                    return Some(*v as f32);
                }
            }
            _ => {}
        }
        match property {
            PROP_NODE_X | PROP_NODE_X_ALT => self.transforms.x.get(i).copied(),
            PROP_NODE_Y | PROP_NODE_Y_ALT => self.transforms.y.get(i).copied(),
            PROP_ROTATION => self.transforms.rotation.get(i).copied(),
            PROP_SCALE_X => self.transforms.scale_x.get(i).copied(),
            PROP_SCALE_Y => self.transforms.scale_y.get(i).copied(),
            PROP_ARTBOARD_ORIGIN_X => self.transforms.origin_x.get(i).copied(),
            PROP_ARTBOARD_ORIGIN_Y => self.transforms.origin_y.get(i).copied(),
            PROP_LAYOUT_WIDTH => self.transforms.width.get(i).copied(),
            PROP_LAYOUT_HEIGHT => self.transforms.height.get(i).copied(),
            PROP_OPACITY => self.transforms.opacity.get(i).copied(),
            _ => None,
        }
    }

    fn read_property_color(&self, idx: NodeIdx, property: u16) -> Option<u32> {
        match self.tree.kind(idx) {
            NodeKind::Paint | NodeKind::PaintColor => {
                let paint_id = PaintId(self.tree.payload(idx));
                self.shapes.paint(paint_id).map(|p| p.color)
            }
            NodeKind::CssStyle if property == css_keys::PRESS_BACKGROUND_COLOR => {
                self.layout.press_bg_color(BoxId(self.tree.payload(idx)))
            }
            NodeKind::ShaderInput if property == crate::shader::PROP_SHADER_INPUT_COLOR_VALUE => {
                match self.shaders.input_slot(self.tree.payload(idx)) {
                    Some(slot) => match slot.value {
                        crate::shader::ShaderInputSlotValue::Color(c) => Some(c),
                        _ => None,
                    },
                    None => None,
                }
            }
            NodeKind::ScriptInput if property == crate::script::PROP_CUSTOM_COLOR_VALUE => {
                let slot_id = self.tree.payload(idx);
                let parent = self.tree.parent(idx);
                let val = if parent.is_some() && self.tree.kind(parent) == NodeKind::Scene3d {
                    self.scene3d.input_slot_value(slot_id)
                } else {
                    self.scripts.input_slot_value(slot_id)
                };
                match val {
                    Some(ScriptInputValue::Color(c)) => Some(*c),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Put a subtree to sleep (or wake it) in O(1).
    pub fn set_sleep(&mut self, reference: ObjectRef, asleep: bool) -> bool {
        let Some(idx) = self.resolve_ref(reference) else {
            return false;
        };
        let ctx = self.tree.stacking_ctx(idx);
        self.tree.set_sleep(idx, asleep);
        if asleep {
            self.shaders.release_asleep_targets(&self.tree);
            if self.scene3d.release_sleeping_targets(&self.tree) {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
            }
            if self.scripts.release_sleeping_captures(&self.tree) {
                self.revision = self.revision.saturating_add(1);
            }
        }
        let parent = self.tree.parent(idx);
        if parent.is_some() && self.tree.kind(parent).is_layout_box() {
            self.layout
                .mark_children_dirty(BoxId(self.tree.payload(parent)));
        }
        if self.tree.kind(idx) == NodeKind::ShaderPaint {
            let sid = ShaderId(self.tree.payload(idx));
            let owner = self
                .shaders
                .shader(sid)
                .map(|s| s.owner_node)
                .filter(|n| n.is_some())
                .unwrap_or_else(|| self.tree.parent(idx));
            self.sync_text_shader_separate_glyphs(owner);
        }
        self.draw_order.mark_dirty(ctx);
        true
    }

    /// Reverse paint-order hit-test at artboard point `(x, y)`.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeIdx> {
        InputTable::hit_test(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.texts,
            x,
            y,
        )
    }

    /// Front-to-back reverse paint-order hit-test returning every drawn node slot
    /// and its world AABB containing `(x, y)`, respecting ancestor clips.
    pub fn hit_test_nodes_with_bounds(&self, x: f32, y: f32) -> Vec<(u32, Aabb)> {
        InputTable::hit_test_all_with_bounds(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.texts,
            x,
            y,
        )
        .into_iter()
        .map(|(idx, bounds)| (idx.0, bounds))
        .collect()
    }

    /// Look up the live slot index (`NodeIdx::0`) for a command-created `cmd_id`.
    #[inline]
    pub fn command_slot(&self, cmd_id: CommandId) -> Option<u32> {
        self.resolve_ref(ObjectRef::Id(cmd_id)).map(|idx| idx.0)
    }

    /// Reverse of [`Self::command_slot`]: return the command ID for a live `slot`.
    #[inline]
    pub fn node_command_id(&self, slot: u32) -> Option<CommandId> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return None;
        }
        self.tree.command_id(idx)
    }

    /// Count all currently alive nodes in this scene (including root).
    pub fn alive_node_count(&self) -> usize {
        (0..self.tree.slot_count())
            .filter(|&i| self.tree.is_idx_alive(NodeIdx(i as u32)))
            .count()
    }

    /// Solved layout rect for an arbitrary live node `slot` (box or intrinsic leaf).
    pub fn node_layout_rect(&self, slot: u32) -> Option<LayoutRect> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return None;
        }
        let kind = self.tree.kind(idx);
        if kind.is_layout_box() {
            let box_id = BoxId(self.tree.payload(idx));
            self.layout
                .is_alive(box_id)
                .then(|| self.layout.solved_rect(box_id))
        } else if matches!(
            kind,
            NodeKind::Text | NodeKind::Image | NodeKind::Video | NodeKind::ScriptedLayout
        ) {
            Some(self.layout.leaf_solved_rect(idx))
        } else {
            None
        }
    }

    /// Read the resolved CSS `flex-direction` (`0` row, `1` row-reverse, `2` column,
    /// `3` column-reverse) for a live layout box `slot`.
    pub fn node_flex_direction(&self, slot: u32) -> Option<u32> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) || !self.tree.kind(idx).is_layout_box() {
            return None;
        }
        let box_id = BoxId(self.tree.payload(idx));
        self.layout
            .read_css_number(box_id, nux_kernels::css_layout::keys::FLEX_DIRECTION)
            .map(|v| v.round().max(0.0) as u32)
    }

    /// Taffy-solved border widths `[top, right, bottom, left]` for a live layout box `slot`.
    pub fn node_solved_border(&self, slot: u32) -> Option<[f32; 4]> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) || !self.tree.kind(idx).is_layout_box() {
            return None;
        }
        Some(self.layout.solved_border(BoxId(self.tree.payload(idx))))
    }

    /// Taffy-solved padding `[top, right, bottom, left]` for a live layout box `slot`.
    pub fn node_solved_padding(&self, slot: u32) -> Option<[f32; 4]> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) || !self.tree.kind(idx).is_layout_box() {
            return None;
        }
        Some(self.layout.solved_padding(BoxId(self.tree.payload(idx))))
    }

    /// Exact margin `(left, top)` in points when a box's margin side is a fixed length
    /// or `auto` (`0.0`), or `None` for percent / calc sides.
    pub fn node_exact_margin_left_top(&self, slot: u32) -> Option<(Option<f32>, Option<f32>)> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) || !self.tree.kind(idx).is_layout_box() {
            return None;
        }
        Some(
            self.layout
                .exact_margin_left_top(BoxId(self.tree.payload(idx))),
        )
    }

    /// Collect all non-empty settled text strings from alive, drawn `Text` and
    /// `TextInput` nodes within the subtree rooted at `slot` (preorder).
    pub fn collect_subtree_text(&self, slot: u32) -> Vec<String> {
        let root = NodeIdx(slot);
        if !self.tree.is_idx_alive(root) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            if !self.tree.is_idx_alive(idx) {
                continue;
            }
            let flags = self.tree.flags(idx);
            if flags.intersects(NodeFlags(
                NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0,
            )) {
                continue;
            }
            match self.tree.kind(idx) {
                NodeKind::Text => {
                    let text = self.texts.settled_text(TextId(self.tree.payload(idx)));
                    if !text.is_empty() {
                        out.push(text);
                    }
                }
                NodeKind::TextInput => {
                    if let Some(ti) = self.input.text_input(TextInputId(self.tree.payload(idx)))
                        && !ti.text.is_empty()
                    {
                        out.push(ti.text.clone());
                    }
                }
                _ => {}
            }
            let mut children = Vec::new();
            let mut ch = self.tree.first_child(idx);
            while ch.is_some() {
                children.push(ch);
                ch = self.tree.next_sibling(ch);
            }
            for ch in children.into_iter().rev() {
                stack.push(ch);
            }
        }
        out
    }

    /// Return all alive, drawn `TextInput` nodes with their current text, input
    /// flags, and world bounds (falling back up the parent chain to the nearest
    /// enclosing box with non-empty world bounds).
    pub fn live_text_inputs(&self) -> Vec<EngineLiveTextInput> {
        let mut out = Vec::new();
        for (_, ti) in self.input.live_text_inputs() {
            let idx = ti.node;
            if !self.node_is_drawn(idx.0) {
                continue;
            }
            let mut bounds = self.node_world_bounds(idx.0);
            if bounds.is_none() {
                let mut cur = self.tree.parent(idx);
                let mut guard = 0usize;
                while cur.is_some() && guard < 64 {
                    if let Some(b) = self.node_world_bounds(cur.0) {
                        bounds = Some(b);
                        break;
                    }
                    cur = self.tree.parent(cur);
                    guard += 1;
                }
            }
            out.push(EngineLiveTextInput {
                slot: idx.0,
                command_id: self.tree.command_id(idx),
                text: ti.text.clone(),
                multiline: ti.multiline,
                obscured: ti.obscured,
                max_characters: ti.max_characters,
                bounds,
            });
        }
        out
    }

    /// Return all alive, drawn `Video` and `ShaderInputVideo` nodes whose world
    /// bounds intersect `viewport`.
    pub fn visible_videos(&self, viewport: Aabb) -> Vec<EngineVisibleVideo> {
        let mut out = Vec::new();
        for (video_id, entry) in self.videos.live_videos() {
            let idx = entry.node;
            let bounds = if self.tree.kind(idx) == NodeKind::ShaderInput {
                let Some((target, tw, th)) = self.shader_input_owner_target(idx) else {
                    continue;
                };
                if !self.node_is_drawn(idx.0) || !self.node_is_drawn(target.0) {
                    continue;
                }
                if self.transforms.render_opacity(target) <= 0.0 || tw <= 0.0 || th <= 0.0 {
                    continue;
                }
                let world = self.transforms.world(target);
                let corners = [
                    world * Vec2D::new(0.0, 0.0),
                    world * Vec2D::new(tw, 0.0),
                    world * Vec2D::new(0.0, th),
                    world * Vec2D::new(tw, th),
                ];
                let mut min_x = f32::INFINITY;
                let mut min_y = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for c in corners {
                    min_x = min_x.min(c.x);
                    min_y = min_y.min(c.y);
                    max_x = max_x.max(c.x);
                    max_y = max_y.max(c.y);
                }
                Aabb::new(min_x, min_y, max_x, max_y)
            } else if self.tree.kind(idx) == NodeKind::ScriptInput {
                let owner = self.tree.parent(idx);
                if !owner.is_some() || !self.node_is_drawn(idx.0) || !self.node_is_drawn(owner.0) {
                    continue;
                }
                let (tw, th) = if self.tree.kind(owner) == NodeKind::Scene3d {
                    self.scene3d_node_size(owner)
                } else {
                    self.script_owner_node_size(owner)
                };
                if self.transforms.render_opacity(owner) <= 0.0 || tw <= 0.0 || th <= 0.0 {
                    continue;
                }
                let world = self.transforms.world(owner);
                let corners = [
                    world * Vec2D::new(0.0, 0.0),
                    world * Vec2D::new(tw, 0.0),
                    world * Vec2D::new(0.0, th),
                    world * Vec2D::new(tw, th),
                ];
                let mut min_x = f32::INFINITY;
                let mut min_y = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for c in corners {
                    min_x = min_x.min(c.x);
                    min_y = min_y.min(c.y);
                    max_x = max_x.max(c.x);
                    max_y = max_y.max(c.y);
                }
                Aabb::new(min_x, min_y, max_x, max_y)
            } else {
                if !self.node_is_drawn(idx.0) {
                    continue;
                }
                let Some(b) = self.node_world_bounds(idx.0) else {
                    continue;
                };
                b
            };
            if bounds.max_x <= viewport.min_x
                || bounds.min_x >= viewport.max_x
                || bounds.max_y <= viewport.min_y
                || bounds.min_y >= viewport.max_y
            {
                continue;
            }
            let source_key = self
                .videos
                .asset(entry.asset_id)
                .map(|a| a.source_key.clone())
                .unwrap_or_default();
            out.push(EngineVisibleVideo {
                video_id,
                slot: idx.0,
                command_id: self.tree.command_id(idx),
                source_key,
                bounds,
            });
        }
        out
    }

    /// Return live node slots currently lifted by an active surface or keyed flight.
    pub fn lifted_slots(&self) -> Vec<u32> {
        self.flights
            .active_lifted_nodes()
            .into_iter()
            .filter(|&idx| self.tree.is_idx_alive(idx))
            .map(|idx| idx.0)
            .collect()
    }

    /// Whether `slot` corresponds to an alive node in this scene.
    #[inline]
    pub fn is_slot_alive(&self, slot: u32) -> bool {
        self.tree.is_idx_alive(NodeIdx(slot))
    }

    /// Return the direct parent slot of `slot`, or `None` for root / invalid slots.
    pub fn node_parent(&self, slot: u32) -> Option<u32> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) || idx == NodeIdx::ROOT {
            return None;
        }
        let parent = self.tree.parent(idx);
        parent.is_some().then_some(parent.0)
    }

    /// Return the ordered child slots of `slot`.
    pub fn node_children(&self, slot: u32) -> Vec<u32> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut child = self.tree.first_child(idx);
        while child.is_some() {
            out.push(child.0);
            child = self.tree.next_sibling(child);
        }
        out
    }

    /// Nearest-first live slot parent chain starting at `slot` up to the root (`0`).
    pub fn node_ancestry(&self, slot: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut cursor = NodeIdx(slot);
        if !self.tree.is_idx_alive(cursor) {
            return out;
        }
        let mut guard = 0usize;
        while cursor.is_some() && guard < 1024 {
            out.push(cursor.0);
            cursor = self.tree.parent(cursor);
            guard += 1;
        }
        out
    }

    /// Whether `slot` clips its descendants (layout clip or CSS overflow clip).
    pub fn node_clips(&self, slot: u32) -> bool {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return false;
        }
        if self.tree.flags(idx).contains(NodeFlags::CLIPS) {
            return true;
        }
        if self.tree.kind(idx).is_layout_box() {
            let box_id = BoxId(self.tree.payload(idx));
            return self.layout.box_clips_overflow(box_id);
        }
        false
    }

    /// Whether `slot` is live, not sleeping/collapsed/leaving, and visible
    /// under CSS `visibility` inheritance (`docs/CSS_LAYOUT.md` §4.7).
    pub fn node_is_drawn(&self, slot: u32) -> bool {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return false;
        }
        if self.tree.any_in_ancestry_has_flag(
            idx,
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0),
        ) {
            return false;
        }
        self.tree.node_is_css_visible(idx)
    }

    /// Laid-out world-space AABB for `slot` (`Box`, `Root`, `Text`, `Image`,
    /// `Video`, `TextInput`, `ScriptedLayout`).
    pub fn node_world_bounds(&self, slot: u32) -> Option<Aabb> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return None;
        }
        let (w, h) = match self.tree.kind(idx) {
            NodeKind::Root | NodeKind::Box => {
                let box_id = BoxId(self.tree.payload(idx));
                if !self.layout.is_alive(box_id) {
                    return None;
                }
                let r = self.layout.solved_rect(box_id);
                (r.width, r.height)
            }
            NodeKind::Text | NodeKind::Image | NodeKind::Video | NodeKind::ScriptedLayout => {
                let r = self.layout.leaf_solved_rect(idx);
                (r.width, r.height)
            }
            NodeKind::ShaderDrawable | NodeKind::Model3d => {
                let parent = self.tree.parent(idx);
                if parent.is_some() && self.tree.kind(parent).is_layout_box() {
                    let r = self.layout.solved_rect(BoxId(self.tree.payload(parent)));
                    (r.width, r.height)
                } else {
                    return None;
                }
            }
            NodeKind::Scene3d => {
                let (w, h) = self.scene3d_node_size(idx);
                if w > 0.0 || h > 0.0 {
                    (w, h)
                } else {
                    return None;
                }
            }
            NodeKind::TextInput => {
                let r = self.layout.leaf_solved_rect(idx);
                if r.width > 0.0 || r.height > 0.0 {
                    (r.width, r.height)
                } else {
                    let ni = idx.as_usize();
                    (
                        self.transforms.width.get(ni).copied().unwrap_or(0.0),
                        self.transforms.height.get(ni).copied().unwrap_or(0.0),
                    )
                }
            }
            _ => return None,
        };
        let world = self.transforms.world(idx);
        let corners = [
            world * Vec2D::new(0.0, 0.0),
            world * Vec2D::new(w, 0.0),
            world * Vec2D::new(0.0, h),
            world * Vec2D::new(w, h),
        ];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for c in corners {
            min_x = min_x.min(c.x);
            min_y = min_y.min(c.y);
            max_x = max_x.max(c.x);
            max_y = max_y.max(c.y);
        }
        Some(Aabb::new(min_x, min_y, max_x, max_y))
    }

    /// Returns laid-out world bounds and viewport `inside` fraction (`0.0..=1.0`)
    /// for every live, awake, visible named node in the scene.
    pub fn element_bounds_report(&self) -> Vec<ElementBoundsEntry> {
        let (vp_w, vp_h) = self.viewport_size();
        let mut out = Vec::new();
        for slot in 0..self.tree.alive.len() as u32 {
            let idx = NodeIdx(slot);
            if !self.tree.is_idx_alive(idx) {
                continue;
            }
            if !self.tree.node_is_awake_in_tree(idx) || !self.tree.node_is_css_visible(idx) {
                continue;
            }
            let Some(name) = self.node_name(idx) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let Some(aabb) = self.node_world_bounds(slot) else {
                continue;
            };
            let w = (aabb.max_x - aabb.min_x).max(0.0);
            let h = (aabb.max_y - aabb.min_y).max(0.0);
            let area = w * h;
            let viewport_inside = if area > 0.0 && vp_w > 0.0 && vp_h > 0.0 {
                let ix0 = aabb.min_x.max(0.0);
                let iy0 = aabb.min_y.max(0.0);
                let ix1 = aabb.max_x.min(vp_w);
                let iy1 = aabb.max_y.min(vp_h);
                let iw = (ix1 - ix0).max(0.0);
                let ih = (iy1 - iy0).max(0.0);
                ((iw * ih) / area).clamp(0.0, 1.0)
            } else {
                0.0
            };
            out.push(ElementBoundsEntry {
                name: name.to_owned(),
                slot,
                x: aabb.min_x,
                y: aabb.min_y,
                width: w,
                height: h,
                viewport_inside,
            });
        }
        out
    }

    /// Re-solve dirty layout and transforms without advancing clocks or animations.
    pub fn refresh_layout(&mut self) {
        let layout = self.layout.solve(
            &mut self.tree,
            &mut self.transforms,
            &mut self.texts,
            &mut self.media,
            &mut self.videos,
            &mut self.scripts,
            &self.input,
        );
        if layout.taffy_ran {
            let _ = self.scrolls.sync_and_advance(
                0.0,
                &mut self.tree,
                &self.layout,
                &mut self.transforms,
            );
        }
        let _ = self
            .transforms
            .update_dirty(&mut self.tree, &mut self.walk_scratch);
        if !self.scene3d.is_empty() {
            let mut any_resized = false;
            for (sid, snode) in self.scene3d.alive_nodes() {
                if self.tree.any_in_ancestry_has_flag(
                    snode,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                ) {
                    continue;
                }
                let (w, h) = self.scene3d_node_size(snode);
                if self.scene3d.notify_resize(sid, w, h) {
                    any_resized = true;
                }
            }
            if any_resized {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
            }
        }
    }

    /// Read the current live value of `(slot, property)` matching `kind` (used by
    /// editor live-preview save/restore).
    pub fn read_property(
        &self,
        slot: u32,
        property: u16,
        kind: DriverPropertyKind,
    ) -> Option<OwnedPropertyValue> {
        let idx = NodeIdx(slot);
        if !self.tree.is_idx_alive(idx) {
            return None;
        }
        match kind {
            DriverPropertyKind::Number => {
                if let Some(v) = self.read_property_number(idx, property) {
                    return Some(OwnedPropertyValue::Number(v));
                }
                match self.tree.kind(idx) {
                    NodeKind::TextStyle => {
                        let s = self.texts.style(TextStyleId(self.tree.payload(idx)))?;
                        match property {
                            crate::text::PROP_TEXT_STYLE_FONT_SIZE => {
                                Some(OwnedPropertyValue::Number(s.font_size))
                            }
                            crate::text::PROP_TEXT_STYLE_LINE_HEIGHT => {
                                Some(OwnedPropertyValue::Number(s.line_height))
                            }
                            crate::text::PROP_TEXT_STYLE_LETTER_SPACING => {
                                Some(OwnedPropertyValue::Number(s.letter_spacing))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::TextStyleAxis => {
                        if property == crate::text::PROP_TEXT_AXIS_VALUE {
                            self.texts
                                .axis_value(self.tree.payload(idx))
                                .map(OwnedPropertyValue::Number)
                        } else {
                            None
                        }
                    }
                    NodeKind::BoxShadow => {
                        let p = self.shapes.paint(PaintId(self.tree.payload(idx)))?;
                        if property == css_keys::SHADOW_SPREAD {
                            Some(OwnedPropertyValue::Number(p.shadow_spread))
                        } else {
                            None
                        }
                    }
                    NodeKind::Feather => {
                        let p = self.shapes.paint(PaintId(self.tree.payload(idx)))?;
                        let f = p.feather.as_ref()?;
                        match property {
                            crate::shape::PROP_FEATHER_STRENGTH => {
                                Some(OwnedPropertyValue::Number(f.strength))
                            }
                            crate::shape::PROP_FEATHER_OFFSET_X => {
                                Some(OwnedPropertyValue::Number(f.offset_x))
                            }
                            crate::shape::PROP_FEATHER_OFFSET_Y => {
                                Some(OwnedPropertyValue::Number(f.offset_y))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::Text => {
                        let t = self.texts.text(TextId(self.tree.payload(idx)))?;
                        match property {
                            crate::text::PROP_TEXT_WIDTH => {
                                Some(OwnedPropertyValue::Number(t.width))
                            }
                            crate::text::PROP_TEXT_HEIGHT => {
                                Some(OwnedPropertyValue::Number(t.height))
                            }
                            crate::text::PROP_TEXT_PARAGRAPH_SPACING => {
                                Some(OwnedPropertyValue::Number(t.paragraph_spacing))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
                        let s = self.shaders.shader(ShaderId(self.tree.payload(idx)))?;
                        match property {
                            crate::shader::PROP_SHADER_DRAWABLE_TIME_SCALE
                            | crate::shader::PROP_SHADER_EFFECT_TIME_SCALE
                            | crate::shader::PROP_SHADER_PAINT_TIME_SCALE => {
                                Some(OwnedPropertyValue::Number(s.time_scale))
                            }
                            crate::shader::PROP_SHADER_DRAWABLE_RESOLUTION_SCALE
                            | crate::shader::PROP_SHADER_EFFECT_RESOLUTION_SCALE => {
                                Some(OwnedPropertyValue::Number(s.resolution_scale))
                            }
                            crate::shader::PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET => {
                                Some(OwnedPropertyValue::Number(s.max_sample_offset))
                            }
                            crate::shader::PROP_SHADER_PAINT_OPACITY => {
                                Some(OwnedPropertyValue::Number(s.opacity))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::ShaderInput => {
                        let slot = self.shaders.input_slot(self.tree.payload(idx))?;
                        match (&slot.value, property) {
                            (
                                crate::shader::ShaderInputSlotValue::Float(v),
                                crate::shader::PROP_SHADER_INPUT_FLOAT_VALUE,
                            ) => Some(OwnedPropertyValue::Number(*v)),
                            (
                                crate::shader::ShaderInputSlotValue::Vec2(v),
                                crate::shader::PROP_SHADER_INPUT_VEC2_X,
                            ) => Some(OwnedPropertyValue::Number(v[0])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec2(v),
                                crate::shader::PROP_SHADER_INPUT_VEC2_Y,
                            ) => Some(OwnedPropertyValue::Number(v[1])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec3(v),
                                crate::shader::PROP_SHADER_INPUT_VEC3_X,
                            ) => Some(OwnedPropertyValue::Number(v[0])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec3(v),
                                crate::shader::PROP_SHADER_INPUT_VEC3_Y,
                            ) => Some(OwnedPropertyValue::Number(v[1])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec3(v),
                                crate::shader::PROP_SHADER_INPUT_VEC3_Z,
                            ) => Some(OwnedPropertyValue::Number(v[2])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec4(v),
                                crate::shader::PROP_SHADER_INPUT_VEC4_X,
                            ) => Some(OwnedPropertyValue::Number(v[0])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec4(v),
                                crate::shader::PROP_SHADER_INPUT_VEC4_Y,
                            ) => Some(OwnedPropertyValue::Number(v[1])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec4(v),
                                crate::shader::PROP_SHADER_INPUT_VEC4_Z,
                            ) => Some(OwnedPropertyValue::Number(v[2])),
                            (
                                crate::shader::ShaderInputSlotValue::Vec4(v),
                                crate::shader::PROP_SHADER_INPUT_VEC4_W,
                            ) => Some(OwnedPropertyValue::Number(v[3])),
                            (
                                crate::shader::ShaderInputSlotValue::Int(v),
                                crate::shader::PROP_SHADER_INPUT_INT_VALUE,
                            ) => Some(OwnedPropertyValue::Number(*v as f32)),
                            (
                                crate::shader::ShaderInputSlotValue::Uint(v),
                                crate::shader::PROP_SHADER_INPUT_INT_VALUE,
                            ) => Some(OwnedPropertyValue::Number(*v as f32)),
                            _ => None,
                        }
                    }
                    NodeKind::Model3d => {
                        let m = self.models.model(Model3dId(self.tree.payload(idx)))?;
                        match property {
                            crate::model3d::PROP_MODEL3D_YAW => {
                                Some(OwnedPropertyValue::Number(m.yaw))
                            }
                            crate::model3d::PROP_MODEL3D_PITCH => {
                                Some(OwnedPropertyValue::Number(m.pitch))
                            }
                            crate::model3d::PROP_MODEL3D_DISTANCE => {
                                Some(OwnedPropertyValue::Number(m.distance))
                            }
                            crate::model3d::PROP_MODEL3D_FOV => {
                                Some(OwnedPropertyValue::Number(m.fov))
                            }
                            crate::model3d::PROP_MODEL3D_EXPOSURE => {
                                Some(OwnedPropertyValue::Number(m.exposure))
                            }
                            crate::model3d::PROP_MODEL3D_AUTO_ROTATE_SPEED => {
                                Some(OwnedPropertyValue::Number(m.auto_rotate_speed))
                            }
                            crate::model3d::PROP_MODEL3D_ANIMATION_TIME => {
                                Some(OwnedPropertyValue::Number(m.animation_time))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            DriverPropertyKind::Unsigned => {
                if self.tree.kind(idx) == NodeKind::CssStyle {
                    let owner_box = BoxId(self.tree.payload(idx));
                    if let Some(v) = self.layout.read_css_number(owner_box, property) {
                        return Some(OwnedPropertyValue::Unsigned(v as u32));
                    }
                }
                match self.tree.kind(idx) {
                    NodeKind::Text => {
                        let t = self.texts.text(TextId(self.tree.payload(idx)))?;
                        use nux_kernels::text::text_engine::{
                            TextAlign, TextOverflow, TextSizing, TextWrap,
                        };
                        match property {
                            crate::text::PROP_TEXT_ALIGN => {
                                Some(OwnedPropertyValue::Unsigned(match t.align {
                                    TextAlign::Right => 1,
                                    TextAlign::Center => 2,
                                    _ => 0,
                                }))
                            }
                            crate::text::PROP_TEXT_SIZING => {
                                Some(OwnedPropertyValue::Unsigned(match t.sizing {
                                    TextSizing::AutoHeight => 1,
                                    TextSizing::Fixed => 2,
                                    _ => 0,
                                }))
                            }
                            crate::text::PROP_TEXT_OVERFLOW => {
                                Some(OwnedPropertyValue::Unsigned(match t.overflow {
                                    TextOverflow::Hidden => 1,
                                    TextOverflow::Clipped => 2,
                                    TextOverflow::Ellipsis => 3,
                                    TextOverflow::Fit => 4,
                                    TextOverflow::FitFontSize => 5,
                                    _ => 0,
                                }))
                            }
                            crate::text::PROP_TEXT_WRAP => {
                                Some(OwnedPropertyValue::Unsigned(match t.wrap {
                                    TextWrap::NoWrap => 1,
                                    _ => 0,
                                }))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::TextDecoration if property == PROP_TEXT_DECORATION_LINE => self
                        .texts
                        .style(TextStyleId(self.tree.payload(idx)))
                        .map(|s| OwnedPropertyValue::Unsigned(s.decoration_line)),
                    NodeKind::BoxBorder => {
                        let p = self.shapes.paint(PaintId(self.tree.payload(idx)))?;
                        match property {
                            css_keys::BORDER_SIDES => {
                                Some(OwnedPropertyValue::Unsigned(p.box_border_sides))
                            }
                            css_keys::BORDER_STYLE => {
                                Some(OwnedPropertyValue::Unsigned(p.box_border_style))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::TextCssText => {
                        let s = self.texts.style(TextStyleId(self.tree.payload(idx)))?;
                        match property {
                            crate::text::PROP_TEXT_TRANSFORM => {
                                Some(OwnedPropertyValue::Unsigned(s.text_transform))
                            }
                            crate::text::PROP_WHITE_SPACE => {
                                Some(OwnedPropertyValue::Unsigned(s.white_space))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::Model3d => {
                        let m = self.models.model(Model3dId(self.tree.payload(idx)))?;
                        match property {
                            crate::model3d::PROP_MODEL3D_ENVIRONMENT_PRESET => {
                                Some(OwnedPropertyValue::Unsigned(m.environment_preset as u32))
                            }
                            crate::model3d::PROP_MODEL3D_TONE_MAPPING => {
                                Some(OwnedPropertyValue::Unsigned(m.tone_mapping as u32))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::Scene3d => {
                        let e = self.scene3d.entry(Scene3dId(self.tree.payload(idx)))?;
                        match property {
                            crate::scene3d::PROP_SCENE3D_SCRIPT_ASSET_ID => {
                                Some(OwnedPropertyValue::Unsigned(e.script_asset_id))
                            }
                            crate::scene3d::PROP_SCENE3D_ENVIRONMENT_PRESET => Some(
                                OwnedPropertyValue::Unsigned(e.world.borrow().environment as u32),
                            ),
                            crate::scene3d::PROP_SCENE3D_TONE_MAPPING => Some(
                                OwnedPropertyValue::Unsigned(e.world.borrow().tone_mapping as u32),
                            ),
                            crate::scene3d::PROP_SCENE3D_SHADOW_MODE => Some(
                                OwnedPropertyValue::Unsigned(e.world.borrow().shadow_mode as u32),
                            ),
                            crate::scene3d::PROP_SCENE3D_REDUCE_MOTION_POLICY => {
                                Some(OwnedPropertyValue::Unsigned(e.reduce_motion_policy as u32))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            DriverPropertyKind::Bool => {
                if self.tree.kind(idx) == NodeKind::CssStyle {
                    let owner_box = BoxId(self.tree.payload(idx));
                    if let Some(v) = self.layout.read_css_number(owner_box, property) {
                        return Some(OwnedPropertyValue::Bool(v != 0.0));
                    }
                }
                if property == PROP_LAYOUT_CLIP {
                    return Some(OwnedPropertyValue::Bool(
                        self.tree.flags(idx).contains(NodeFlags::CLIPS),
                    ));
                }
                match self.tree.kind(idx) {
                    NodeKind::TextRun if property == crate::text::PROP_TEXT_RUN_PRESSABLE => self
                        .texts
                        .run(TextRunId(self.tree.payload(idx)))
                        .map(|r| OwnedPropertyValue::Bool(r.pressable)),
                    NodeKind::Feather => {
                        let p = self.shapes.paint(PaintId(self.tree.payload(idx)))?;
                        let f = p.feather.as_ref()?;
                        match property {
                            crate::shape::PROP_FEATHER_INNER => {
                                Some(OwnedPropertyValue::Bool(f.inner))
                            }
                            crate::shape::PROP_FEATHER_ENABLED => {
                                Some(OwnedPropertyValue::Bool(f.enabled))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
                        let s = self.shaders.shader(ShaderId(self.tree.payload(idx)))?;
                        match property {
                            crate::shader::PROP_SHADER_EFFECT_ENABLED => {
                                Some(OwnedPropertyValue::Bool(s.enabled))
                            }
                            crate::shader::PROP_SHADER_DRAWABLE_PAUSED
                            | crate::shader::PROP_SHADER_EFFECT_PAUSED
                            | crate::shader::PROP_SHADER_PAINT_PAUSED => {
                                Some(OwnedPropertyValue::Bool(s.paused))
                            }
                            crate::shader::PROP_SHADER_DRAWABLE_HAS_FEEDBACK => {
                                Some(OwnedPropertyValue::Bool(s.has_feedback))
                            }
                            crate::shader::PROP_SHADER_DRAWABLE_DEPTH => {
                                Some(OwnedPropertyValue::Bool(s.depth))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::ShaderInput => {
                        let slot = self.shaders.input_slot(self.tree.payload(idx))?;
                        if property == crate::shader::PROP_SHADER_INPUT_BOOL_VALUE
                            && let crate::shader::ShaderInputSlotValue::Bool(b) = slot.value
                        {
                            Some(OwnedPropertyValue::Bool(b))
                        } else {
                            None
                        }
                    }
                    NodeKind::Model3d => {
                        let m = self.models.model(Model3dId(self.tree.payload(idx)))?;
                        match property {
                            crate::model3d::PROP_MODEL3D_ORBIT_ENABLED => {
                                Some(OwnedPropertyValue::Bool(m.orbit_enabled))
                            }
                            crate::model3d::PROP_MODEL3D_PAUSED => {
                                Some(OwnedPropertyValue::Bool(m.paused))
                            }
                            crate::model3d::PROP_MODEL3D_SHADOW => {
                                Some(OwnedPropertyValue::Bool(m.shadow))
                            }
                            _ => None,
                        }
                    }
                    NodeKind::Scene3d => {
                        let e = self.scene3d.entry(Scene3dId(self.tree.payload(idx)))?;
                        match property {
                            crate::scene3d::PROP_SCENE3D_PAUSED => {
                                Some(OwnedPropertyValue::Bool(e.paused))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            DriverPropertyKind::Color => {
                if self.tree.kind(idx) == NodeKind::ShaderInput
                    && property == crate::shader::PROP_SHADER_INPUT_COLOR_VALUE
                    && let Some(slot) = self.shaders.input_slot(self.tree.payload(idx))
                    && let crate::shader::ShaderInputSlotValue::Color(c) = slot.value
                {
                    return Some(OwnedPropertyValue::Color(c));
                }
                self.read_property_color(idx, property)
                    .map(OwnedPropertyValue::Color)
            }
            DriverPropertyKind::Text => {
                if property == crate::script::PROP_COMPONENT_NAME {
                    return Some(OwnedPropertyValue::Text(
                        self.node_names.get(&idx).cloned().unwrap_or_default(),
                    ));
                }
                match self.tree.kind(idx) {
                    NodeKind::TextRun if property == crate::text::PROP_TEXT_RUN_TEXT => self
                        .texts
                        .run(TextRunId(self.tree.payload(idx)))
                        .map(|r| OwnedPropertyValue::Text(r.text.clone())),
                    _ => None,
                }
            }
        }
    }

    /// Dispatch pointer down at `(x, y)` (default pointer ID `0`).
    pub fn pointer_down(&mut self, x: f32, y: f32) -> PointerOutcome {
        self.pointer_down_with_id(x, y, 0)
    }

    fn has_enabled_pressable_ancestor(&self, mut cursor: NodeIdx) -> bool {
        while cursor.is_some() {
            if self.tree.flags(cursor).contains(NodeFlags::PRESSABLE)
                && !self.semantics.nearest_disabled(&self.tree, cursor)
            {
                return true;
            }
            cursor = self.tree.parent(cursor);
        }
        false
    }

    fn set_overlay_interactive_flags(&mut self, nodes: &[NodeIdx], enabled: bool) {
        for &n in nodes {
            if self.tree.is_idx_alive(n) {
                self.tree
                    .set_flag(n, NodeFlags::INTERACTIVE_SCRIPT, enabled);
            }
        }
    }

    fn prepare_geometry_for_pointer(&mut self, wheel: bool) {
        let has_interactive_script = if wheel {
            self.scripts.sync_wheel_interactive_flags(&mut self.tree)
        } else {
            self.scripts.sync_interactive_flags(&mut self.tree)
        };
        let has_scene3d = !self.scene3d.is_empty();
        if has_interactive_script || has_scene3d {
            self.resolve_layout_and_transforms();
        }
        if has_scene3d {
            for (sid, snode) in self.scene3d.alive_nodes() {
                if self.tree.any_in_ancestry_has_flag(
                    snode,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                ) {
                    continue;
                }
                let (w, h) = self.scene3d_node_size(snode);
                if self.scene3d.notify_resize(sid, w, h) {
                    self.revision = self.revision.saturating_add(1);
                }
            }
            self.drain_scene3d_events_ordered();
        }
        self.sync_script_drawable_sizes();
    }

    fn dispatch_uncaptured_script_pointer(
        &mut self,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        x: f32,
        y: f32,
        initial_hit: NodeIdx,
    ) -> Option<NodeIdx> {
        let mut declined: Vec<NodeIdx> = Vec::new();
        let mut cursor = Some(initial_hit);
        let mut captured = None;
        for _ in 0..16 {
            let Some(hit_node) = cursor else {
                break;
            };
            let hit_kind = self.tree.kind(hit_node);
            if !matches!(
                hit_kind,
                NodeKind::Scene3d | NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout
            ) {
                break;
            }
            let mut inv = Mat2D::default();
            let local = if self.transforms.world(hit_node).invert(&mut inv) {
                inv * Vec2D::new(x, y)
            } else {
                Vec2D::new(x, y)
            };
            if hit_kind == NodeKind::Scene3d {
                let dispatch = self
                    .scene3d
                    .dispatch_pointer_for_node(hit_node, phase, pointer_id, local.x, local.y);
                if dispatch.dirtied {
                    self.drain_scene3d_events_ordered();
                    self.revision = self.revision.saturating_add(1);
                }
                captured = dispatch.captured;
                break;
            }
            let sid = ScriptId(self.tree.payload(hit_node));
            let dispatch = self
                .scripts
                .dispatch_pointer_for_node(hit_node, sid, phase, pointer_id, local.x, local.y);
            if dispatch.dirtied {
                self.revision = self.revision.saturating_add(1);
            }
            if let Some(cap_node) = dispatch.captured {
                captured = Some(cap_node);
                break;
            }
            self.tree
                .set_flag(hit_node, NodeFlags::INTERACTIVE_SCRIPT, false);
            declined.push(hit_node);
            cursor = self.hit_test(x, y);
        }
        if !declined.is_empty() {
            self.set_overlay_interactive_flags(&declined, true);
        }
        self.drain_scene3d_events_ordered();
        captured
    }

    /// Dispatch pointer down at `(x, y)` for `pointer_id`.
    pub fn pointer_down_with_id(&mut self, x: f32, y: f32, pointer_id: i32) -> PointerOutcome {
        self.prepare_geometry_for_pointer(false);
        self.declined_script_overlays.remove(&pointer_id);
        let stale_dirtied = if self.scene3d.is_captured_pointer(pointer_id) {
            self.scene3d.pointer_cancel(Some(pointer_id))
        } else {
            false
        } | if self.scripts.is_captured_pointer(pointer_id) {
            self.scripts.pointer_cancel(Some(pointer_id))
        } else {
            false
        };
        if stale_dirtied {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if self.models.is_orbit_pointer(pointer_id) {
            self.models.pointer_cancel(Some(pointer_id));
        }
        self.scene3d.clear_pointer_history(pointer_id);
        self.scripts.clear_pointer_history(pointer_id);
        self.scene3d.note_pointer_down(pointer_id);
        self.scripts.note_pointer_down(pointer_id);
        let prev_focus = self.input.focused_node();

        // Offer `pointerDown` to front-most interactive `<canvas>` overlays that
        // do not sit inside an enabled pressable; if a canvas declines (does not
        // consume), pass hit-testing through to underlying siblings.
        let mut declined_scripts: Vec<NodeIdx> = Vec::new();
        let mut pre_script_captured: Option<NodeIdx> = None;
        if !self.input.has_active_slider_for(pointer_id) {
            for _ in 0..16 {
                let Some(hit_node) = self.hit_test(x, y) else {
                    break;
                };
                let hit_kind = self.tree.kind(hit_node);
                if !matches!(
                    hit_kind,
                    NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout
                ) {
                    break;
                }
                if self.has_enabled_pressable_ancestor(hit_node) {
                    break;
                }
                let mut inv = Mat2D::default();
                let local = if self.transforms.world(hit_node).invert(&mut inv) {
                    inv * Vec2D::new(x, y)
                } else {
                    Vec2D::new(x, y)
                };
                let sid = ScriptId(self.tree.payload(hit_node));
                let dispatch = self.scripts.dispatch_pointer_for_node(
                    hit_node,
                    sid,
                    ScriptPointerPhase::Down,
                    pointer_id,
                    local.x,
                    local.y,
                );
                self.drain_scene3d_events_ordered();
                if dispatch.dirtied {
                    self.revision = self.revision.saturating_add(1);
                }
                if let Some(cap_node) = dispatch.captured {
                    pre_script_captured = Some(cap_node);
                    break;
                }
                self.tree
                    .set_flag(hit_node, NodeFlags::INTERACTIVE_SCRIPT, false);
                declined_scripts.push(hit_node);
            }
        }

        let mut outcome = self.input.pointer_down_with_id(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.texts,
            &self.semantics,
            &mut self.scrolls,
            x,
            y,
            pointer_id,
        );
        if !declined_scripts.is_empty() {
            self.set_overlay_interactive_flags(&declined_scripts, true);
            if self.input.has_active_press_for(pointer_id)
                || self.input.has_active_slider_for(pointer_id)
                || self.input.has_active_scroll_or_drag_for(pointer_id)
                || outcome
                    .hit
                    .is_some_and(|h| self.tree.kind(h) == NodeKind::Scene3d)
            {
                self.declined_script_overlays
                    .insert(pointer_id, declined_scripts);
            }
        }
        if self.shaders.dispatch_pointer(
            x,
            y,
            pointer_id,
            Some(true),
            &self.tree,
            &self.layout,
            &self.transforms,
        ) {
            self.revision = self.revision.saturating_add(1);
        }
        if let Some(cap_node) = pre_script_captured {
            self.input
                .cancel_latched_scroll_and_drag_for_pointer(&mut self.scrolls, pointer_id);
            outcome.scroll_active = None;
            outcome.drag_active = None;
            outcome.script_captured = Some(cap_node);
        } else {
            // Arbitrate interactive `<model3d orbit>` through `InputTable`'s clipped
            // reverse-paint-order hit test so clipped or occluded models never steal
            // presses and an orbitable model claims the pointer exclusively from scrollers.
            if !self.input.has_active_slider_for(pointer_id)
                && outcome.pressed_node.is_none()
                && let Some(hit_node) = outcome.hit
                && self.tree.kind(hit_node) == NodeKind::Model3d
                && let Some(orbit_node) = self.models.pointer_down_for_node(
                    hit_node,
                    x,
                    y,
                    pointer_id,
                    &self.tree,
                    &self.layout,
                    &self.transforms,
                )
            {
                self.input
                    .cancel_latched_scroll_and_drag_for_pointer(&mut self.scrolls, pointer_id);
                outcome.scroll_active = None;
                outcome.drag_active = None;
                outcome.orbit_active = Some(orbit_node);
                self.revision = self.revision.saturating_add(1);
            }
            // Arbitrate interactive `<scene3d>` pointers through `InputTable`'s clipped
            // reverse-paint-order hit test.
            if !self.input.has_active_slider_for(pointer_id)
                && outcome.pressed_node.is_none()
                && outcome.orbit_active.is_none()
                && let Some(hit_node) = outcome.hit
                && self.tree.kind(hit_node) == NodeKind::Scene3d
            {
                let mut inv = Mat2D::default();
                let local = if self.transforms.world(hit_node).invert(&mut inv) {
                    inv * Vec2D::new(x, y)
                } else {
                    Vec2D::new(x, y)
                };
                let dispatch = self.scene3d.dispatch_pointer_for_node(
                    hit_node,
                    ScriptPointerPhase::Down,
                    pointer_id,
                    local.x,
                    local.y,
                );
                if dispatch.dirtied {
                    self.drain_scene3d_events_ordered();
                    self.revision = self.revision.saturating_add(1);
                }
                if let Some(cap_node) = dispatch.captured {
                    self.declined_script_overlays.remove(&pointer_id);
                    self.input
                        .cancel_latched_scroll_and_drag_for_pointer(&mut self.scrolls, pointer_id);
                    outcome.scroll_active = None;
                    outcome.drag_active = None;
                    outcome.script_captured = Some(cap_node);
                }
            }
        }
        if outcome.focused_node != prev_focus {
            self.pending_focus_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.flush_blur_committed_text_inputs();
        if let Some((ti_node, world_pos)) = outcome.tapped_text_input {
            self.place_text_input_caret_at_world_pos(ti_node, world_pos);
            self.revision = self.revision.saturating_add(1);
        }
        self.last_hover_hit = outcome.hit;
        self.clear_stale_script_cursor(outcome.hit);
        let hover_visual_changed = self.layout.set_hovered_chain(&self.tree, outcome.hit);
        if hover_visual_changed {
            self.pending_hover_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.active_cursor = self
            .script_cursor_override
            .unwrap_or_else(|| self.layout.effective_cursor(&self.tree, outcome.hit));
        if let Some((node, value)) = outcome.slide {
            self.pending_presses.push(PressReport {
                node,
                object: self.object_ref_for_node(node),
                kind: EnginePressKind::Slide,
                text: None,
                value,
            });
        }
        outcome
    }

    /// Dispatch pointer move at `(x, y)` with frame step `dt` (default pointer ID `0`).
    pub fn pointer_move(&mut self, x: f32, y: f32, dt: f32) -> PointerOutcome {
        self.pointer_move_with_id(x, y, dt, 0)
    }

    /// Dispatch pointer move at `(x, y)` with frame step `dt` for `pointer_id`.
    pub fn pointer_move_with_id(
        &mut self,
        x: f32,
        y: f32,
        dt: f32,
        pointer_id: i32,
    ) -> PointerOutcome {
        self.prepare_geometry_for_pointer(false);
        // Drop captures for any Scene3D or canvas script node that went asleep or collapsed before routing.
        if self.scene3d.release_sleeping_targets(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if self.scripts.release_sleeping_captures(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        // Route captured `<scene3d>` / `<canvas>` pointers exclusively so they
        // cannot trigger ancestor scroll/drag gestures while captured.
        if self.scene3d.is_captured_pointer(pointer_id) {
            let mut outcome = PointerOutcome::default();
            let transforms = &self.transforms;
            let dispatch = self.scene3d.dispatch_captured_pointer(
                ScriptPointerPhase::Move,
                pointer_id,
                x,
                y,
                |n| transforms.world(n),
            );
            if dispatch.dirtied {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
            }
            if let Some(cap_node) = dispatch.captured {
                outcome.script_captured = Some(cap_node);
            }
            return outcome;
        }
        if self.scripts.is_captured_pointer(pointer_id) {
            let mut outcome = PointerOutcome::default();
            let transforms = &self.transforms;
            let dispatch = self.scripts.dispatch_captured_pointer(
                ScriptPointerPhase::Move,
                pointer_id,
                x,
                y,
                |n| transforms.world(n),
            );
            self.drain_scene3d_events_ordered();
            if dispatch.dirtied {
                self.revision = self.revision.saturating_add(1);
            }
            if let Some(cap_node) = dispatch.captured {
                outcome.script_captured = Some(cap_node);
            }
            return outcome;
        }
        // Route captured `<model3d>` orbit pointers exclusively to orbit so
        // they cannot interfere with another pointer's scroll/drag gesture.
        if self.models.is_orbit_pointer(pointer_id) {
            let mut outcome = PointerOutcome::default();
            if let Some(orbit_node) = self.models.pointer_move(x, y, dt, pointer_id) {
                outcome.orbit_active = Some(orbit_node);
                self.revision = self.revision.saturating_add(1);
            }
            return outcome;
        }
        let declined_for_move = self.declined_script_overlays.get(&pointer_id).cloned();
        if let Some(ref nodes) = declined_for_move {
            self.set_overlay_interactive_flags(nodes, false);
        }
        let mut outcome = self.input.pointer_move_with_id(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.texts,
            &mut self.scrolls,
            x,
            y,
            dt,
            pointer_id,
        );
        if let Some(ref nodes) = declined_for_move {
            self.set_overlay_interactive_flags(nodes, true);
        }
        if self.shaders.dispatch_pointer(
            x,
            y,
            pointer_id,
            None,
            &self.tree,
            &self.layout,
            &self.transforms,
        ) {
            self.revision = self.revision.saturating_add(1);
        }
        if let Some(orbit_node) = self.models.pointer_move(x, y, dt, pointer_id) {
            outcome.orbit_active = Some(orbit_node);
            self.revision = self.revision.saturating_add(1);
        }
        // Deliver non-captured pointer moves to `<scene3d>` and `<canvas>` scripts
        // while preserving active press, slider, scroll, drag, and orbit ownership.
        if !self.input.has_active_slider_for(pointer_id)
            && !self.input.has_active_press_for(pointer_id)
            && outcome.scroll_active.is_none()
            && outcome.drag_active.is_none()
            && outcome.orbit_active.is_none()
            && let Some(hit_node) = outcome.hit
            && let Some(cap_node) = self.dispatch_uncaptured_script_pointer(
                ScriptPointerPhase::Move,
                pointer_id,
                x,
                y,
                hit_node,
            )
        {
            self.input
                .cancel_latched_scroll_and_drag_for_pointer(&mut self.scrolls, pointer_id);
            outcome.script_captured = Some(cap_node);
        }
        self.last_hover_hit = outcome.hit;
        self.clear_stale_script_cursor(outcome.hit);
        let hover_visual_changed = self.layout.set_hovered_chain(&self.tree, outcome.hit);
        if hover_visual_changed {
            self.pending_hover_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.active_cursor = self
            .script_cursor_override
            .unwrap_or_else(|| self.layout.effective_cursor(&self.tree, outcome.hit));
        if let Some((node, value)) = outcome.slide {
            self.pending_presses.push(PressReport {
                node,
                object: self.object_ref_for_node(node),
                kind: EnginePressKind::Slide,
                text: None,
                value,
            });
        }
        outcome
    }

    /// Update keyboard modifier bitmask forwarded onto scripted Luau `PointerEvent`s.
    pub fn set_pointer_modifiers(&mut self, modifiers: u8) {
        self.scripts.set_pointer_modifiers(modifiers);
    }

    /// Snapshot currently active live `StateMachine` layer states for live editor readback.
    pub fn active_state_machine_states(&self) -> Vec<crate::motion::ActiveStateMachineState> {
        self.motions.active_state_machine_states()
    }

    /// Clear desktop hover state and reset active cursor when the pointer leaves the surface.
    pub fn pointer_leave_with_id(&mut self, _pointer_id: i32) -> bool {
        let visual_changed = self.layout.set_hovered_chain(&self.tree, None);
        self.last_hover_hit = None;
        self.script_cursor_override = None;
        self.script_cursor_owner = None;
        self.active_cursor = crate::layout::CursorStyle::Default;
        if visual_changed {
            self.pending_hover_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        visual_changed
    }

    fn clear_stale_script_cursor(&mut self, hit: Option<NodeIdx>) {
        if let Some(owner) = self.script_cursor_owner
            && hit != Some(owner)
            && !self.scripts.is_node_captured(owner)
        {
            self.script_cursor_override = None;
            self.script_cursor_owner = None;
        }
    }

    /// Active desktop pointer cursor resolved from the hovered box chain or active script.
    #[inline]
    pub fn active_cursor(&self) -> crate::layout::CursorStyle {
        self.active_cursor
    }

    /// Override the active desktop cursor from a 2D/3D script (`None` restores CSS box resolution).
    #[inline]
    pub fn set_script_cursor_override(&mut self, cursor: Option<crate::layout::CursorStyle>) {
        self.script_cursor_override = cursor;
        match cursor {
            Some(c) => {
                self.active_cursor = c;
            }
            None => {
                self.script_cursor_owner = None;
                self.active_cursor = self.layout.effective_cursor(&self.tree, self.last_hover_hit);
            }
        }
    }

    /// Take and clear whether desktop hover visual state changed since the last step.
    #[inline]
    pub fn take_hover_changed(&mut self) -> bool {
        std::mem::take(&mut self.pending_hover_changed)
    }

    /// Dispatch pointer up at `(x, y)` (default pointer ID `0`).
    pub fn pointer_up(&mut self, x: f32, y: f32) -> PointerOutcome {
        self.pointer_up_with_id(x, y, 0)
    }

    /// Dispatch pointer up at `(x, y)` for `pointer_id`.
    pub fn pointer_up_with_id(&mut self, x: f32, y: f32, pointer_id: i32) -> PointerOutcome {
        self.pointer_up_with_id_and_idle(x, y, pointer_id, 0.0)
    }

    /// Dispatch pointer up at `(x, y)` for `pointer_id`, supplying `release_idle_dt`
    /// elapsed since the pointer's last move timestamp for orbit inertia aging.
    pub fn pointer_up_with_id_and_idle(
        &mut self,
        x: f32,
        y: f32,
        pointer_id: i32,
        release_idle_dt: f32,
    ) -> PointerOutcome {
        let declined_for_up = self.declined_script_overlays.remove(&pointer_id);
        self.prepare_geometry_for_pointer(false);
        if self.scene3d.release_sleeping_targets(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if self.scripts.release_sleeping_captures(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if self.scene3d.is_captured_pointer(pointer_id) {
            if self.shaders.dispatch_pointer(
                x,
                y,
                pointer_id,
                Some(false),
                &self.tree,
                &self.layout,
                &self.transforms,
            ) {
                self.revision = self.revision.saturating_add(1);
            }
            let mut outcome = PointerOutcome::default();
            let transforms = &self.transforms;
            let dispatch = self.scene3d.dispatch_captured_pointer(
                ScriptPointerPhase::Up,
                pointer_id,
                x,
                y,
                |n| transforms.world(n),
            );
            if dispatch.dirtied {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
            }
            if let Some(cap_node) = dispatch.captured {
                outcome.script_captured = Some(cap_node);
            }
            self.scene3d.clear_pointer_history(pointer_id);
            self.scripts.clear_pointer_history(pointer_id);
            return outcome;
        }
        if self.scripts.is_captured_pointer(pointer_id) {
            if self.shaders.dispatch_pointer(
                x,
                y,
                pointer_id,
                Some(false),
                &self.tree,
                &self.layout,
                &self.transforms,
            ) {
                self.revision = self.revision.saturating_add(1);
            }
            let mut outcome = PointerOutcome::default();
            let transforms = &self.transforms;
            let dispatch = self.scripts.dispatch_captured_pointer(
                ScriptPointerPhase::Up,
                pointer_id,
                x,
                y,
                |n| transforms.world(n),
            );
            self.drain_scene3d_events_ordered();
            if dispatch.dirtied {
                self.revision = self.revision.saturating_add(1);
            }
            if let Some(cap_node) = dispatch.captured {
                outcome.script_captured = Some(cap_node);
            }
            self.scene3d.clear_pointer_history(pointer_id);
            self.scripts.clear_pointer_history(pointer_id);
            let hover_hit = self.hit_test(x, y);
            self.last_hover_hit = hover_hit;
            self.clear_stale_script_cursor(hover_hit);
            if self.script_cursor_override.is_none() {
                self.active_cursor = self.layout.effective_cursor(&self.tree, hover_hit);
            }
            return outcome;
        }
        if self.models.is_orbit_pointer(pointer_id) {
            let mut outcome = PointerOutcome::default();
            if let Some(orbit_node) = self
                .models
                .pointer_up_with_idle(pointer_id, release_idle_dt)
            {
                outcome.orbit_active = Some(orbit_node);
                self.revision = self.revision.saturating_add(1);
            }
            self.scene3d.clear_pointer_history(pointer_id);
            self.scripts.clear_pointer_history(pointer_id);
            return outcome;
        }
        let had_ui_gesture = self.input.has_active_press_for(pointer_id)
            || self.input.has_active_slider_for(pointer_id)
            || self.input.has_active_scroll_or_drag_for(pointer_id);
        if let Some(ref nodes) = declined_for_up {
            self.set_overlay_interactive_flags(nodes, false);
        }
        let mut outcome = self.input.pointer_up_with_id_and_idle(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.texts,
            &mut self.scrolls,
            x,
            y,
            pointer_id,
            release_idle_dt,
        );
        if let Some(ref nodes) = declined_for_up {
            self.set_overlay_interactive_flags(nodes, true);
        }
        if self.shaders.dispatch_pointer(
            x,
            y,
            pointer_id,
            Some(false),
            &self.tree,
            &self.layout,
            &self.transforms,
        ) {
            self.revision = self.revision.saturating_add(1);
        }
        if let Some(orbit_node) = self
            .models
            .pointer_up_with_idle(pointer_id, release_idle_dt)
        {
            outcome.orbit_active = Some(orbit_node);
            self.revision = self.revision.saturating_add(1);
        }
        // Deliver non-captured pointer releases to `<scene3d>` and `<canvas>`
        // scripts only when no press, slider, scroll, drag, swipe, or orbit owned the gesture.
        if !had_ui_gesture
            && outcome.clicked_node.is_none()
            && outcome.swipe.is_none()
            && outcome.slide.is_none()
            && outcome.orbit_active.is_none()
            && let Some(hit_node) = outcome.hit
            && let Some(cap_node) = self.dispatch_uncaptured_script_pointer(
                ScriptPointerPhase::Up,
                pointer_id,
                x,
                y,
                hit_node,
            )
        {
            outcome.script_captured = Some(cap_node);
        }
        self.last_hover_hit = outcome.hit;
        self.clear_stale_script_cursor(outcome.hit);
        let hover_visual_changed = self.layout.set_hovered_chain(&self.tree, outcome.hit);
        if hover_visual_changed {
            self.pending_hover_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.active_cursor = self
            .script_cursor_override
            .unwrap_or_else(|| self.layout.effective_cursor(&self.tree, outcome.hit));
        if let Some((node, value)) = outcome.slide {
            self.pending_presses.push(PressReport {
                node,
                object: self.object_ref_for_node(node),
                kind: EnginePressKind::Slide,
                text: None,
                value,
            });
        }
        if let Some(node) = outcome.clicked_node
            && !self.semantics.nearest_disabled(&self.tree, node)
        {
            self.pending_presses.push(PressReport {
                node,
                object: self.object_ref_for_node(node),
                kind: EnginePressKind::Tap,
                text: None,
                value: 0.0,
            });
            // CSS_LAYOUT §4.8 bubbling: a pressed TextValueRun reports itself
            // first, then bubbles up to enclosing pressable ancestors.
            if self.tree.kind(node) == NodeKind::TextRun {
                let mut cursor = self.tree.parent(node);
                while cursor.is_some() {
                    if self.tree.flags(cursor).contains(NodeFlags::PRESSABLE)
                        && !self.semantics.nearest_disabled(&self.tree, cursor)
                    {
                        self.pending_presses.push(PressReport {
                            node: cursor,
                            object: self.object_ref_for_node(cursor),
                            kind: EnginePressKind::Tap,
                            text: None,
                            value: 0.0,
                        });
                    }
                    cursor = self.tree.parent(cursor);
                }
            }
        }
        if let Some(mut swipe) = outcome.swipe {
            swipe.object = self.object_ref_for_node(swipe.node);
            outcome.swipe = Some(swipe);
            self.pending_swipes.push(swipe);
        }
        self.scene3d.clear_pointer_history(pointer_id);
        self.scripts.clear_pointer_history(pointer_id);
        outcome
    }

    /// Cancel any active pointer gesture.
    pub fn pointer_cancel(&mut self) -> PointerOutcome {
        self.declined_script_overlays.clear();
        self.shaders.clear_pointer_presses();
        self.models.pointer_cancel(None);
        let dirtied = self.scene3d.pointer_cancel(None) | self.scripts.pointer_cancel(None);
        if dirtied {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        self.input.pointer_cancel(&mut self.scrolls)
    }

    /// Cancel an active pointer gesture for `pointer_id`.
    pub fn pointer_cancel_with_id(&mut self, pointer_id: i32) -> PointerOutcome {
        self.declined_script_overlays.remove(&pointer_id);
        if self.shaders.dispatch_pointer(
            -1.0,
            -1.0,
            pointer_id,
            Some(false),
            &self.tree,
            &self.layout,
            &self.transforms,
        ) {
            self.revision = self.revision.saturating_add(1);
        }
        if self.scene3d.release_sleeping_targets(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if self.scripts.release_sleeping_captures(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        let was_script_captured = self.scene3d.is_captured_pointer(pointer_id)
            || self.scripts.is_captured_pointer(pointer_id);
        self.models.pointer_cancel(Some(pointer_id));
        let dirtied = self.scene3d.pointer_cancel(Some(pointer_id))
            | self.scripts.pointer_cancel(Some(pointer_id));
        if dirtied {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        // If this pointer was owned exclusively by a Scene3D or canvas capture,
        // do not wipe unrelated global press/scroll/drag state held by other pointers.
        if was_script_captured {
            return PointerOutcome::default();
        }
        self.input
            .pointer_cancel_with_id(&mut self.scrolls, Some(pointer_id))
    }

    /// Dispatch a wheel scroll delta `(dx, dy)` at `(x, y)` with nested scroll arbitration:
    /// innermost scroll ancestor consumes delta along its enabled axis while it has room,
    /// handing off remaining overflow delta to enclosing scroll containers.
    pub fn scroll_wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        self.prepare_geometry_for_pointer(true);
        let handled = self.scroll_wheel_inner(x, y, dx, dy);
        let _ = self.scripts.sync_interactive_flags(&mut self.tree);
        handled
    }

    fn scroll_wheel_inner(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        let mut declined_scripts: Vec<NodeIdx> = Vec::new();
        let mut target: Option<NodeIdx> = None;
        for _ in 0..16 {
            let Some(hit) = self.hit_test(x, y) else {
                break;
            };
            let hit_kind = self.tree.kind(hit);
            if matches!(
                hit_kind,
                NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout
            ) {
                let mut inv = Mat2D::default();
                let local = if self.transforms.world(hit).invert(&mut inv) {
                    inv * Vec2D::new(x, y)
                } else {
                    Vec2D::new(x, y)
                };
                let sid = ScriptId(self.tree.payload(hit));
                let (consumed, dirtied) = self
                    .scripts
                    .dispatch_wheel_for_node(sid, local.x, local.y, dx, dy);
                self.drain_scene3d_events_ordered();
                if dirtied || consumed {
                    self.revision = self.revision.saturating_add(1);
                }
                if consumed {
                    self.set_overlay_interactive_flags(&declined_scripts, true);
                    return true;
                }
                self.tree
                    .set_flag(hit, NodeFlags::INTERACTIVE_SCRIPT, false);
                declined_scripts.push(hit);
                continue;
            }
            target = Some(hit);
            break;
        }
        if !declined_scripts.is_empty() {
            self.set_overlay_interactive_flags(&declined_scripts, true);
        }
        let Some(mut cursor) = target else {
            return false;
        };
        if self.tree.kind(cursor) == NodeKind::Scene3d {
            let mut inv = Mat2D::default();
            let local = if self.transforms.world(cursor).invert(&mut inv) {
                inv * Vec2D::new(x, y)
            } else {
                Vec2D::new(x, y)
            };
            let (consumed, dirtied) = self
                .scene3d
                .dispatch_wheel_for_node(cursor, local.x, local.y, dx, dy);
            self.drain_scene3d_events_ordered();
            if dirtied || consumed {
                self.revision = self.revision.saturating_add(1);
            }
            if consumed {
                return true;
            }
        }
        let mut rem_x = dx;
        let mut rem_y = dy;
        let mut any_changed = false;
        while cursor.is_some() {
            if let Some(sid) = self.scrolls.scroll_for_node(cursor) {
                let (changed, next_x, next_y) =
                    self.scrolls.scroll_wheel_overflow(sid, rem_x, rem_y);
                if changed {
                    any_changed = true;
                }
                rem_x = next_x;
                rem_y = next_y;
                if rem_x.abs() <= 1e-4 && rem_y.abs() <= 1e-4 {
                    break;
                }
            }
            cursor = self.tree.parent(cursor);
        }
        any_changed
    }

    /// Emit `Change` and mark layout dirty for any composing `TextInput` whose
    /// composition was committed when focus moved away.
    fn flush_blur_committed_text_inputs(&mut self) {
        let committed: Vec<(NodeIdx, TextInputId)> =
            self.input.drain_blur_committed_text_inputs().collect();
        for (node, id) in committed {
            self.emit_text_input_change(node, id);
        }
    }

    /// Focus a target node (or clear focus with `None`).
    pub fn set_focus(&mut self, target: Option<ObjectRef>) -> Option<NodeIdx> {
        let prev = self.input.focused_node();
        let idx = target.and_then(|r| self.resolve_ref(r));
        let next = self.input.set_focus(&self.tree, idx);
        if next != prev {
            self.pending_focus_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.flush_blur_committed_text_inputs();
        next
    }

    /// Move keyboard focus to the next (or previous) focusable node.
    pub fn advance_focus(&mut self, reverse: bool) -> Option<NodeIdx> {
        let prev = self.input.focused_node();
        let next = self
            .input
            .advance_focus(&self.tree, &self.semantics, reverse);
        if next != prev {
            self.pending_focus_changed = true;
            self.revision = self.revision.saturating_add(1);
        }
        self.flush_blur_committed_text_inputs();
        next
    }

    fn drain_scene3d_events_ordered(&mut self) {
        use crate::scene3d::{
            MAX_PENDING_SCENE3D_EVENTS, MAX_SCENE3D_PENDING_EVENT_BYTES, script_event_bytes,
        };
        if let Some((owner_node, cursor_opt)) = self.scripts.take_cursor_override() {
            match cursor_opt {
                Some(c) => {
                    self.script_cursor_owner = Some(owner_node);
                    self.script_cursor_override = Some(c);
                    self.active_cursor = c;
                }
                None => {
                    self.script_cursor_owner = None;
                    self.script_cursor_override = None;
                    self.active_cursor =
                        self.layout.effective_cursor(&self.tree, self.last_hover_hit);
                }
            }
        }
        let mut combined = self.scene3d.take_pending_events();
        combined.extend(self.scripts.take_pending_events());
        for mut ev in combined {
            let ev_bytes = script_event_bytes(&ev.name, &ev.payload);
            if self.pending_script_event_count >= MAX_PENDING_SCENE3D_EVENTS
                || self.pending_script_event_bytes.saturating_add(ev_bytes)
                    > MAX_SCENE3D_PENDING_EVENT_BYTES
            {
                if let Some(sid) = self.scene3d.entry_for_node(ev.node)
                    && let Some(e) = self.scene3d.entry_mut(sid)
                {
                    e.last_error = Some(crate::script::ScriptError::Runtime(format!(
                        "Scene3D unpublished event queue limit exceeded ({MAX_PENDING_SCENE3D_EVENTS} events / {MAX_SCENE3D_PENDING_EVENT_BYTES} bytes)"
                    )));
                }
                continue;
            }
            if ev.object.is_none() {
                ev.object = self.object_ref_for_node(ev.node);
            }
            self.pending_script_event_count += 1;
            self.pending_script_event_bytes =
                self.pending_script_event_bytes.saturating_add(ev_bytes);
            self.pending_ordered_reports
                .push(crate::player::EngineOrderedReport::ScriptEvent(ev));
        }
    }

    fn drain_motion_reports_ordered(&mut self, bound_retention: bool) {
        const MAX_PENDING_MOTION_REPORTS: usize = 1024;
        let mut reported = Vec::new();
        self.motions.drain_reported_events(&mut reported);
        for name in reported {
            if bound_retention && self.pending_motion_report_count >= MAX_PENDING_MOTION_REPORTS {
                break;
            }
            self.pending_motion_report_count += 1;
            self.pending_ordered_reports
                .push(crate::player::EngineOrderedReport::Reported(name));
        }
    }

    fn drain_flight_reports_ordered(&mut self, bound_retention: bool) {
        const MAX_PENDING_MOTION_REPORTS: usize = 1024;
        let mut completed_flights = Vec::new();
        self.flights.drain_completed_keyed(&mut completed_flights);
        for node in completed_flights {
            if bound_retention && self.pending_motion_report_count >= MAX_PENDING_MOTION_REPORTS {
                break;
            }
            if self.tree.is_idx_alive(node)
                && let Some(cmd_id) = self.tree.command_id(node)
            {
                let name = format!("#f {cmd_id} moveend");
                self.pending_motion_report_count += 1;
                self.pending_ordered_reports
                    .push(crate::player::EngineOrderedReport::Reported(name));
            }
        }
    }

    /// Advance the scene by `dt` seconds and return a structured [`StepReport`]
    /// draining presses, swipes, focus changes, and state-machine transitions
    /// recorded since the previous step (matching `nux_player_step`).
    pub fn step(&mut self, dt: f32) -> StepReport {
        self.step_inner(dt, true, true)
    }

    /// Advance the scene while deferring Scene3D audio publication until the
    /// enclosing [`crate::EnginePlayer::step`] succeeds (avoiding committed
    /// audio state transitions when a host driver later faults).
    pub(crate) fn step_deferred_audio(&mut self, dt: f32) -> StepReport {
        self.step_inner(dt, true, false)
    }

    /// Settle driver-emitted writes within the same frame without replaying
    /// per-frame `<scene3d>` simulation (`advance(self, dt)`) and while
    /// deferring audio publication until the full step succeeds.
    pub(crate) fn step_settle_deferred_audio(&mut self) -> StepReport {
        self.step_inner(0.0, false, false)
    }

    fn step_inner(&mut self, dt: f32, run_scene3d_advance: bool, take_audio: bool) -> StepReport {
        let advance = self.advance_inner(dt, false, run_scene3d_advance);
        let mut state_changes = Vec::new();
        self.motions.drain_state_changes(&mut state_changes);
        // Drain any remaining motion/flight/script reports produced outside `advance`.
        self.drain_motion_reports_ordered(false);
        self.drain_flight_reports_ordered(false);
        self.drain_scene3d_events_ordered();
        let focus_changed = self.pending_focus_changed;
        self.pending_focus_changed = false;
        let ordered_reports = std::mem::take(&mut self.pending_ordered_reports);
        self.pending_script_event_count = 0;
        self.pending_script_event_bytes = 0;
        self.pending_motion_report_count = 0;
        let mut reported_events = Vec::new();
        let mut script_events = Vec::new();
        for rep in &ordered_reports {
            match rep {
                crate::player::EngineOrderedReport::Reported(name) => {
                    reported_events.push(name.clone());
                }
                crate::player::EngineOrderedReport::ScriptEvent(ev) => {
                    script_events.push(ev.clone());
                }
            }
        }
        let audio_commands = if take_audio {
            self.scene3d.take_pending_audio()
        } else {
            Vec::new()
        };
        StepReport {
            owes_time: advance.owes_time,
            advance,
            presses: std::mem::take(&mut self.pending_presses),
            swipes: std::mem::take(&mut self.pending_swipes),
            focus_changed,
            focused_node: self.input.focused_node(),
            state_changes,
            reported_events,
            script_events,
            ordered_reports,
            audio_commands,
        }
    }

    fn object_ref_for_node(&self, idx: NodeIdx) -> Option<ObjectRef> {
        if idx == NodeIdx::ROOT {
            return Some(ObjectRef::Loaded(0));
        }
        self.tree.command_id(idx).map(ObjectRef::Id)
    }

    fn place_text_input_caret_at_world_pos(
        &mut self,
        ti_node: NodeIdx,
        world_pos: nux_kernels::math::vec2d::Vec2D,
    ) {
        if self.tree.kind(ti_node) != NodeKind::TextInput {
            return;
        }
        let mut inv = nux_kernels::math::mat2d::Mat2D::default();
        if !self.transforms.world(ti_node).invert(&mut inv) {
            return;
        }
        let local = inv * world_pos;
        let ti_id = TextInputId(self.tree.payload(ti_node));
        let style_id = self.tree.children(ti_node).find_map(|c| {
            (self.tree.kind(c) == NodeKind::TextStyle).then(|| TextStyleId(self.tree.payload(c)))
        });
        let (display_text, align_value) = match self.input.text_input(ti_id) {
            Some(ti) if ti.obscured => ("•".repeat(ti.text.chars().count()), ti.align_value),
            Some(ti) => (ti.text.clone(), ti.align_value),
            None => return,
        };
        let box_width = crate::draw_order::text_input_layout_width(
            &self.tree,
            &self.layout,
            &self.transforms,
            ti_node,
        );
        let shaped =
            self.texts
                .shape_text_input_aligned(style_id, &display_text, align_value, box_width);
        let char_idx = shaped.char_for_x(local.x);
        if let Some(ti) = self.input.text_input_mut(ti_id) {
            ti.set_caret_char_index(char_idx);
        }
    }

    /// Scroll the horizontal `ScrollConstraint` wrapping the focused `TextInput`
    /// (`input_box -> content_box (HAS_SCROLL) -> words_box -> TextInput`) so
    /// the caret remains inside the visible field viewport.
    fn keep_focused_text_input_caret_in_view(&mut self) {
        let Some(ti_node) = self.input.focused_node() else {
            return;
        };
        if !self.tree.is_idx_alive(ti_node) || self.tree.kind(ti_node) != NodeKind::TextInput {
            return;
        }
        let ti_id = TextInputId(self.tree.payload(ti_node));
        let Some((display_text, cursor_char, align_value)) =
            self.input.text_input(ti_id).map(|ti| {
                let text = if ti.obscured {
                    "•".repeat(ti.text.chars().count())
                } else {
                    ti.text.clone()
                };
                let cursor_char = ti.text
                    [..crate::input::clamp_char_boundary(&ti.text, ti.cursor_byte)]
                    .chars()
                    .count();
                (text, cursor_char, ti.align_value)
            })
        else {
            return;
        };
        let style_id = self.tree.children(ti_node).find_map(|c| {
            (self.tree.kind(c) == NodeKind::TextStyle).then(|| TextStyleId(self.tree.payload(c)))
        });
        let box_width = crate::draw_order::text_input_layout_width(
            &self.tree,
            &self.layout,
            &self.transforms,
            ti_node,
        );
        let shaped =
            self.texts
                .shape_text_input_aligned(style_id, &display_text, align_value, box_width);
        let caret_x = shaped.x_for_char(cursor_char);
        let mut cursor = self.tree.parent(ti_node);
        let mut scroll_id = None;
        for _ in 0..3 {
            if !cursor.is_some() {
                break;
            }
            if let Some(sid) = self.scrolls.scroll_for_node(cursor)
                && self
                    .scrolls
                    .scroll(sid)
                    .is_some_and(|s| s.direction.allows_x())
            {
                scroll_id = Some((sid, cursor));
                break;
            }
            cursor = self.tree.parent(cursor);
        }
        let Some((sid, content_node)) = scroll_id else {
            return;
        };
        // Viewport width is the parent `<input>` box's inner content width (or padding box).
        let vp_node = self.tree.parent(content_node);
        let vp_w = if vp_node.is_some() && self.tree.kind(vp_node).is_layout_box() {
            let vp_box = BoxId(self.tree.payload(vp_node));
            let c_rect = self.layout.solved_content_rect(vp_box);
            if c_rect.width > 0.0 {
                c_rect.width
            } else {
                self.layout.solved_rect(vp_box).width
            }
        } else {
            self.layout
                .solved_rect(BoxId(self.tree.payload(content_node)))
                .width
        };
        if vp_w <= 0.0 {
            return;
        }
        let max_x = (shaped.width + 1.0 - vp_w).max(0.0);
        if let Some(cur_x) = self.scrolls.scroll(sid).map(|s| s.offset_x) {
            let mut next = cur_x.clamp(0.0, max_x);
            if caret_x + 1.0 > next + vp_w {
                next = (caret_x + 1.0 - vp_w).clamp(0.0, max_x);
            } else if caret_x < next {
                next = caret_x.clamp(0.0, max_x);
            }
            let _ = self.scrolls.set_content_offset_x(sid, next);
        }
    }

    fn emit_text_input_change(&mut self, node: NodeIdx, id: TextInputId) {
        self.layout.mark_leaf_dirty(node);
        self.revision = self.revision.saturating_add(1);
        let value = self.input.text_input(id).map(|ti| ti.text.clone());
        if let Some(existing) = self
            .pending_presses
            .iter_mut()
            .rev()
            .find(|p| p.node == node && p.kind == EnginePressKind::Change)
        {
            existing.text = value;
            return;
        }
        self.pending_presses.push(PressReport {
            node,
            object: self.object_ref_for_node(node),
            kind: EnginePressKind::Change,
            text: value,
            value: 0.0,
        });
    }

    /// Insert UTF-8 text into the currently focused `TextInput`.
    /// Emits an [`EnginePressKind::Change`] [`PressReport`] when text changes.
    pub fn insert_text(&mut self, text: &str) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let changed = self
            .input
            .text_input_mut(id)
            .is_some_and(|ti| ti.insert_str(text));
        if changed {
            self.emit_text_input_change(node, id);
        }
        true
    }

    /// Apply backspace to the currently focused `TextInput`.
    /// Emits an [`EnginePressKind::Change`] [`PressReport`] when text changes.
    pub fn backspace(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let changed = self
            .input
            .text_input_mut(id)
            .is_some_and(|ti| ti.backspace());
        if changed {
            self.emit_text_input_change(node, id);
        }
        true
    }

    /// Apply forward delete to the currently focused `TextInput`.
    /// Emits an [`EnginePressKind::Change`] [`PressReport`] when text changes.
    pub fn delete_forward(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let changed = self
            .input
            .text_input_mut(id)
            .is_some_and(|ti| ti.delete_forward());
        if changed {
            self.emit_text_input_change(node, id);
        }
        true
    }

    /// Select all text in the currently focused `TextInput`.
    pub fn select_all_text_input(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        if let Some(ti) = self.input.text_input_mut(id) {
            ti.select_all();
            self.revision = self.revision.saturating_add(1);
            return true;
        }
        false
    }

    /// Move the caret in the currently focused `TextInput`. Reports no edit.
    pub fn move_caret_text_input(
        &mut self,
        direction: i8,
        to_boundary: bool,
        extend_selection: bool,
    ) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        if let Some(ti) = self.input.text_input_mut(id) {
            ti.move_caret(direction, to_boundary, extend_selection);
            self.revision = self.revision.saturating_add(1);
            return true;
        }
        false
    }

    /// Undo the last edit in the currently focused `TextInput`.
    pub fn undo_text_input(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let changed = self.input.text_input_mut(id).is_some_and(|ti| ti.undo());
        if changed {
            self.emit_text_input_change(node, id);
        }
        true
    }

    /// Redo the last undone edit in the currently focused `TextInput`.
    pub fn redo_text_input(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let changed = self.input.text_input_mut(id).is_some_and(|ti| ti.redo());
        if changed {
            self.emit_text_input_change(node, id);
        }
        true
    }

    /// Submit the currently focused `TextInput`, emitting an [`EnginePressKind::Submit`]
    /// [`PressReport`] carrying its current text value.
    pub fn submit_text_input(&mut self) -> bool {
        let Some(node) = self.input.focused_node() else {
            return false;
        };
        if self.tree.kind(node) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(node));
        let Some(value) = self.input.text_input(id).map(|ti| ti.text.clone()) else {
            return false;
        };
        self.pending_presses.push(PressReport {
            node,
            object: self.object_ref_for_node(node),
            kind: EnginePressKind::Submit,
            text: Some(value),
            value: 0.0,
        });
        true
    }

    /// Apply a UTF-16 addressed [`EngineTextEdit`] to a targeted `TextInput` node.
    pub fn apply_text_edit(&mut self, edit: &EngineTextEdit) -> bool {
        let Some(idx) = self.resolve_ref(edit.target) else {
            return false;
        };
        if self.tree.kind(idx) != NodeKind::TextInput {
            return false;
        }
        let id = TextInputId(self.tree.payload(idx));
        if self.input.text_input(id).is_none() {
            return false;
        }
        match &edit.kind {
            EngineTextEditKind::Focus => {
                if self.semantics.nearest_disabled(&self.tree, idx) {
                    return false;
                }
                let focused = self.set_focus(Some(edit.target));
                focused == Some(idx)
            }
            EngineTextEditKind::Blur => {
                if self.input.focused_node() == Some(idx) {
                    self.set_focus(None);
                    true
                } else {
                    false
                }
            }
            EngineTextEditKind::Select { start, end } => {
                if let Some(ti) = self.input.text_input_mut(id) {
                    ti.select_utf16(*start, *end);
                    self.revision = self.revision.saturating_add(1);
                    if self.input.focused_node() == Some(idx) {
                        self.keep_focused_text_input_caret_in_view();
                    }
                    true
                } else {
                    false
                }
            }
            EngineTextEditKind::Replace { start, end, text } => {
                let changed = self
                    .input
                    .text_input_mut(id)
                    .is_some_and(|ti| ti.replace_utf16(*start, *end, text));
                if changed {
                    self.emit_text_input_change(idx, id);
                } else {
                    self.revision = self.revision.saturating_add(1);
                }
                if self.input.focused_node() == Some(idx) {
                    self.keep_focused_text_input_caret_in_view();
                }
                true
            }
            EngineTextEditKind::Mark {
                text,
                sel_start,
                sel_end,
            } => {
                let (dirty, ended_with_change) =
                    self.input.text_input_mut(id).map_or((false, false), |ti| {
                        ti.set_marked_text(text, *sel_start, *sel_end)
                    });
                if ended_with_change {
                    self.emit_text_input_change(idx, id);
                } else {
                    if dirty {
                        self.layout.mark_leaf_dirty(idx);
                    }
                    self.revision = self.revision.saturating_add(1);
                }
                if self.input.focused_node() == Some(idx) {
                    self.keep_focused_text_input_caret_in_view();
                }
                true
            }
            EngineTextEditKind::Commit => {
                let committed = self
                    .input
                    .text_input_mut(id)
                    .is_some_and(|ti| ti.commit_marked_text());
                if committed {
                    self.emit_text_input_change(idx, id);
                } else {
                    self.revision = self.revision.saturating_add(1);
                }
                if self.input.focused_node() == Some(idx) {
                    self.keep_focused_text_input_caret_in_view();
                }
                committed
            }
            EngineTextEditKind::Cancel => {
                let canceled = self
                    .input
                    .text_input_mut(id)
                    .is_some_and(|ti| ti.cancel_marked_text());
                if canceled {
                    self.layout.mark_leaf_dirty(idx);
                    self.revision = self.revision.saturating_add(1);
                    if self.input.focused_node() == Some(idx) {
                        self.keep_focused_text_input_caret_in_view();
                    }
                }
                canceled
            }
        }
    }

    /// Read UTF-16 editing/composition state for a `TextInput` node.
    pub fn text_input_state(
        &self,
        target: ObjectRef,
    ) -> Result<EngineTextInputState, EngineTextFieldError> {
        let idx = self
            .resolve_ref(target)
            .ok_or(EngineTextFieldError::NotFound)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return Err(EngineTextFieldError::NotATextInput);
        }
        let id = TextInputId(self.tree.payload(idx));
        let ti = self
            .input
            .text_input(id)
            .ok_or(EngineTextFieldError::NotATextInput)?;
        let (selection_start, selection_end) = ti.selection_utf16_range();
        Ok(EngineTextInputState {
            focused: self.input.focused_node() == Some(idx),
            obscured: ti.obscured,
            utf16_length: ti.utf16_len(),
            selection_start,
            selection_end,
            marked: ti.marked_utf16_range(),
        })
    }

    fn shape_text_input_node_readonly(
        &self,
        idx: NodeIdx,
        ti: &crate::input::TextInputEntry,
    ) -> crate::text::TextInputShaped {
        let style_id = self.tree.children(idx).find_map(|c| {
            (self.tree.kind(c) == NodeKind::TextStyle).then(|| TextStyleId(self.tree.payload(c)))
        });
        let display_text = if ti.obscured {
            "•".repeat(ti.text.chars().count())
        } else {
            ti.text.clone()
        };
        let box_width = crate::draw_order::text_input_layout_width(
            &self.tree,
            &self.layout,
            &self.transforms,
            idx,
        );
        self.texts
            .shape_text_input_readonly(style_id, &display_text, ti.align_value, box_width)
    }

    /// World-space caret rectangle at `utf16_offset` inside a `TextInput`.
    pub fn text_input_caret_rect(
        &self,
        target: ObjectRef,
        utf16_offset: usize,
    ) -> Result<EngineTextInputRect, EngineTextFieldError> {
        let idx = self
            .resolve_ref(target)
            .ok_or(EngineTextFieldError::NotFound)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return Err(EngineTextFieldError::NotATextInput);
        }
        let id = TextInputId(self.tree.payload(idx));
        let ti = self
            .input
            .text_input(id)
            .ok_or(EngineTextFieldError::NotATextInput)?;
        let shaped = self.shape_text_input_node_readonly(idx, ti);
        let byte = crate::input::utf16_to_byte_floor(&ti.text, utf16_offset);
        let char_idx = ti.text[..byte].chars().count();
        let cx = shaped.x_for_char(char_idx);
        let world = self.transforms.world(idx);
        let rect = world_rect_from_local(world, cx, 0.0, cx + 1.0, shaped.height);
        Ok(EngineTextInputRect {
            min_x: rect.min_x,
            min_y: rect.min_y,
            max_x: rect.max_x,
            max_y: rect.max_y,
            writing_direction: 0,
            contains_start: true,
            contains_end: true,
        })
    }

    /// World-space selection rectangles for UTF-16 range `(start_utf16, end_utf16)`.
    pub fn text_input_selection_rects(
        &self,
        target: ObjectRef,
        start_utf16: usize,
        end_utf16: usize,
    ) -> Result<Vec<EngineTextInputRect>, EngineTextFieldError> {
        let idx = self
            .resolve_ref(target)
            .ok_or(EngineTextFieldError::NotFound)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return Err(EngineTextFieldError::NotATextInput);
        }
        let id = TextInputId(self.tree.payload(idx));
        let ti = self
            .input
            .text_input(id)
            .ok_or(EngineTextFieldError::NotATextInput)?;
        let (lo_u16, hi_u16) = (start_utf16.min(end_utf16), start_utf16.max(end_utf16));
        let lo_byte = crate::input::utf16_to_byte_floor(&ti.text, lo_u16);
        let hi_byte = if lo_u16 == hi_u16 {
            lo_byte
        } else {
            crate::input::utf16_to_byte_ceil(&ti.text, hi_u16)
        };
        if lo_byte >= hi_byte {
            return Ok(Vec::new());
        }
        let shaped = self.shape_text_input_node_readonly(idx, ti);
        let lo_char = ti.text[..lo_byte].chars().count();
        let hi_char = ti.text[..hi_byte].chars().count();
        let x0 = shaped.x_for_char(lo_char);
        let x1 = shaped.x_for_char(hi_char);
        let world = self.transforms.world(idx);
        let rect = world_rect_from_local(world, x0.min(x1), 0.0, x0.max(x1), shaped.height);
        Ok(vec![EngineTextInputRect {
            min_x: rect.min_x,
            min_y: rect.min_y,
            max_x: rect.max_x,
            max_y: rect.max_y,
            writing_direction: 0,
            contains_start: true,
            contains_end: true,
        }])
    }

    /// Closest UTF-16 code-unit offset for world-space point `(x, y)` in a `TextInput`.
    pub fn text_input_offset_at(
        &self,
        target: ObjectRef,
        x: f32,
        y: f32,
    ) -> Result<usize, EngineTextFieldError> {
        let idx = self
            .resolve_ref(target)
            .ok_or(EngineTextFieldError::NotFound)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return Err(EngineTextFieldError::NotATextInput);
        }
        let id = TextInputId(self.tree.payload(idx));
        let ti = self
            .input
            .text_input(id)
            .ok_or(EngineTextFieldError::NotATextInput)?;
        let mut inv = Mat2D::default();
        if !self.transforms.world(idx).invert(&mut inv) {
            return Ok(0);
        }
        let local = inv * Vec2D::new(x, y);
        let shaped = self.shape_text_input_node_readonly(idx, ti);
        let char_idx = shaped.char_for_x(local.x);
        let utf16_offset: usize = ti.text.chars().take(char_idx).map(char::len_utf16).sum();
        Ok(utf16_offset)
    }

    /// Read the current text value of a `TextInput` node.
    pub fn text_input_value(&self, target: ObjectRef) -> Option<&str> {
        let idx = self.resolve_ref(target)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return None;
        }
        let id = TextInputId(self.tree.payload(idx));
        self.input.text_input(id).map(|ti| ti.text.as_str())
    }

    /// Build a flat preorder accessibility snapshot for platform bridges.
    pub fn semantic_snapshot(&self) -> Vec<SemanticNodeSnapshot> {
        self.semantics.build_snapshot(
            &self.tree,
            &self.transforms,
            &self.layout,
            &self.input,
            &self.texts,
        )
    }

    /// Resolve an `ObjectRef`'s own semantic node ID (if a `SemanticData` child is attached).
    pub fn semantic_id_for_object(&self, object_ref: ObjectRef) -> Option<u32> {
        let owner = self.resolve_ref(object_ref)?;
        self.semantics.semantic_id_for_owner(owner)
    }

    /// Collect all awake, visible scroll regions in tree order (up to 256).
    pub fn scroll_regions(&self) -> Vec<EngineScrollRegion> {
        let mut out: Vec<EngineScrollRegion> = Vec::new();
        self.collect_scroll_regions_preorder(NodeIdx::ROOT, -1, &mut out);
        out
    }

    fn collect_scroll_regions_preorder(
        &self,
        node: NodeIdx,
        parent_region: i32,
        out: &mut Vec<EngineScrollRegion>,
    ) {
        let flags = self.tree.flags(node);
        if flags.intersects(NodeFlags(
            NodeFlags::ASLEEP.0
                | NodeFlags::COLLAPSED.0
                | NodeFlags::HIDDEN_IN_PLACE.0
                | NodeFlags::LEAVING.0,
        )) {
            return;
        }
        let mut current_region = parent_region;
        if let Some((sid, s)) = self
            .scrolls
            .live_scrolls()
            .find(|(_, s)| s.owner_node == node)
            && out.len() <= 256
        {
            let world = self.transforms.world(node);
            let rect = self.layout.solved_rect(s.owner_box);
            let p0 = world * Vec2D::new(0.0, 0.0);
            let p1 = world * Vec2D::new(rect.width, rect.height);
            let bounds = Aabb::new(
                p0.x.min(p1.x),
                p0.y.min(p1.y),
                p0.x.max(p1.x),
                p0.y.max(p1.y),
            );
            let max_x = s.max_scroll_x();
            let max_y = s.max_scroll_y();
            let target_x = s.target_offset_x();
            let target_y = s.target_offset_y();
            let mut can_scroll = 0u32;
            if s.direction.allows_y() && target_y > 0.5 {
                can_scroll |= 1 << 0;
            }
            if s.direction.allows_y() && target_y < max_y - 0.5 {
                can_scroll |= 1 << 1;
            }
            if s.direction.allows_x() && target_x > 0.5 {
                can_scroll |= 1 << 2;
            }
            if s.direction.allows_x() && target_x < max_x - 0.5 {
                can_scroll |= 1 << 3;
            }
            let idx = out.len() as i32;
            out.push(EngineScrollRegion {
                scroll_id: sid,
                owner_node: node,
                bounds,
                can_scroll,
                parent: parent_region,
                scroll_x: if s.direction.allows_x() {
                    target_x.max(0.0)
                } else {
                    0.0
                },
                scroll_y: if s.direction.allows_y() {
                    target_y.max(0.0)
                } else {
                    0.0
                },
                range_x: if s.direction.allows_x() { max_x } else { 0.0 },
                range_y: if s.direction.allows_y() { max_y } else { 0.0 },
            });
            current_region = idx;
        }
        let mut child = self.tree.first_child(node);
        while child.is_some() {
            self.collect_scroll_regions_preorder(child, current_region, out);
            child = self.tree.next_sibling(child);
        }
    }

    /// Find the innermost scroll region index enclosing `node`, or `-1`.
    pub fn node_scroll_region(&self, node: NodeIdx, regions: &[EngineScrollRegion]) -> i32 {
        let mut cursor = self.tree.parent(node);
        while cursor.is_some() {
            if let Some(pos) = regions.iter().position(|r| r.owner_node == cursor) {
                return pos as i32;
            }
            cursor = self.tree.parent(cursor);
        }
        -1
    }

    /// Reveal the semantic node with `semantic_id` by minimally scrolling ancestor
    /// scrollers. Returns `None` if not found or hidden; `Some(moved)` otherwise.
    pub fn reveal_semantic_node(&mut self, semantic_id: u32) -> Option<bool> {
        let entry = self.semantics.entry_by_semantic_id(semantic_id)?;
        if (entry.state_flags & crate::semantics::STATE_BIT_HIDDEN) != 0 {
            return None;
        }
        let owner = entry.owner_node;
        if !self.tree.is_idx_alive(owner)
            || self.tree.any_in_ancestry_has_flag(
                owner,
                NodeFlags(
                    NodeFlags::ASLEEP.0
                        | NodeFlags::COLLAPSED.0
                        | NodeFlags::HIDDEN_IN_PLACE.0
                        | NodeFlags::LEAVING.0,
                ),
            )
        {
            return None;
        }
        let moved = self.scrolls.reveal_node(
            owner,
            &self.tree,
            &self.transforms,
            &self.layout,
            self.reduce_motion,
        );
        if moved {
            self.tree
                .mark_dirty(NodeIdx::ROOT, DirtyBits::WORLD_TRANSFORM);
        }
        Some(moved)
    }

    /// Look up the authored `Component.name` (key 4) of `idx`, if set.
    pub fn node_name(&self, idx: NodeIdx) -> Option<&str> {
        self.node_names.get(&idx).map(String::as_str)
    }

    /// Resolves a `ShaderInputVideo` metadata node to its owning shader's
    /// drawable/target node and logical `(width, height)`.
    fn shader_input_owner_target(&self, raw_node: NodeIdx) -> Option<(NodeIdx, f32, f32)> {
        let parent = self.tree.parent(raw_node);
        if !parent.is_some() || !self.tree.is_idx_alive(parent) {
            return None;
        }
        let target = match self.tree.kind(parent) {
            NodeKind::ShaderDrawable => parent,
            NodeKind::ShaderEffect => {
                let sid = ShaderId(self.tree.payload(parent));
                if let Some(s) = self.shaders.shader(sid)
                    && !s.enabled
                {
                    return None;
                }
                let owner = self
                    .shaders
                    .shader(sid)
                    .map(|s| s.owner_node)
                    .filter(|o| o.is_some())
                    .unwrap_or_else(|| self.tree.parent(parent));
                if !owner.is_some() || !self.tree.is_idx_alive(owner) {
                    return None;
                }
                owner
            }
            NodeKind::ShaderPaint => {
                let sid = ShaderId(self.tree.payload(parent));
                let owner = self
                    .shaders
                    .shader(sid)
                    .map(|s| s.owner_node)
                    .filter(|o| o.is_some())
                    .unwrap_or_else(|| self.tree.parent(parent));
                if !owner.is_some() || !self.tree.is_idx_alive(owner) {
                    return None;
                }
                owner
            }
            _ => return None,
        };
        let (tw, th) = if self.tree.kind(target).is_layout_box() {
            let r = self.layout.solved_rect(BoxId(self.tree.payload(target)));
            (r.width, r.height)
        } else {
            let r = self.layout.leaf_solved_rect(target);
            if r.width > 0.0 || r.height > 0.0 {
                (r.width, r.height)
            } else {
                let ni = target.as_usize();
                let ew = self.transforms.width.get(ni).copied().unwrap_or(0.0);
                let eh = self.transforms.height.get(ni).copied().unwrap_or(0.0);
                if ew > 0.0 && eh > 0.0 {
                    (ew, eh)
                } else {
                    let gp = self.tree.parent(target);
                    if gp.is_some() && self.tree.kind(gp).is_layout_box() {
                        let gr = self.layout.solved_rect(BoxId(self.tree.payload(gp)));
                        (gr.width, gr.height)
                    } else {
                        (0.0, 0.0)
                    }
                }
            }
        };
        Some((target, tw, th))
    }

    /// Check whether `Video` `id` is visible inside `viewport` (root-artboard space).
    pub fn video_is_visible_in(&self, id: VideoId, viewport: Aabb) -> Option<bool> {
        let v = self.videos.video(id)?;
        let raw_node = v.node;
        if !self.tree.is_idx_alive(raw_node) {
            return None;
        }
        // A `ShaderInputVideo` or `ScriptInputVideo` metadata node has no layout box of its own:
        // evaluate visibility against its owning shader/scene3d/script drawable node.
        let (node, w, h) = if self.tree.kind(raw_node) == NodeKind::ShaderInput {
            if self.tree.any_in_ancestry_has_flag(
                raw_node,
                NodeFlags(
                    NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0,
                ),
            ) {
                return Some(false);
            }
            let Some((target, tw, th)) = self.shader_input_owner_target(raw_node) else {
                return Some(false);
            };
            (target, tw, th)
        } else if self.tree.kind(raw_node) == NodeKind::ScriptInput {
            if self.tree.any_in_ancestry_has_flag(
                raw_node,
                NodeFlags(
                    NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0,
                ),
            ) {
                return Some(false);
            }
            let owner = self.tree.parent(raw_node);
            if !owner.is_some() || !self.tree.is_idx_alive(owner) {
                return Some(false);
            }
            let (tw, th) = if self.tree.kind(owner) == NodeKind::Scene3d {
                self.scene3d_node_size(owner)
            } else {
                self.script_owner_node_size(owner)
            };
            (owner, tw, th)
        } else {
            let rect = self.layout.leaf_solved_rect(raw_node);
            let w = if rect.width > 0.0 {
                rect.width
            } else {
                v.solved_width
            };
            let h = if rect.height > 0.0 {
                rect.height
            } else {
                v.solved_height
            };
            (raw_node, w, h)
        };
        if self.tree.any_in_ancestry_has_flag(
            node,
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0),
        ) {
            return Some(false);
        }
        if self.transforms.render_opacity(node) <= 0.0 {
            return Some(false);
        }
        if w <= 0.0 || h <= 0.0 {
            return Some(false);
        }
        let world = self.transforms.world(node);
        let corners = [
            world * Vec2D::new(0.0, 0.0),
            world * Vec2D::new(w, 0.0),
            world * Vec2D::new(0.0, h),
            world * Vec2D::new(w, h),
        ];
        let min_x = corners[0]
            .x
            .min(corners[1].x)
            .min(corners[2].x)
            .min(corners[3].x);
        let max_x = corners[0]
            .x
            .max(corners[1].x)
            .max(corners[2].x)
            .max(corners[3].x);
        let min_y = corners[0]
            .y
            .min(corners[1].y)
            .min(corners[2].y)
            .min(corners[3].y);
        let max_y = corners[0]
            .y
            .max(corners[1].y)
            .max(corners[2].y)
            .max(corners[3].y);
        // Check ancestor overflow clips.
        let mut cursor = self.tree.parent(node);
        while cursor.is_some() {
            if self.tree.kind(cursor).is_layout_box() {
                let anc_box = BoxId(self.tree.payload(cursor));
                let (cx, cy) = self.layout.box_overflow_axes(anc_box);
                if cx || cy {
                    let arect = self.layout.solved_rect(anc_box);
                    let aworld = self.transforms.world(cursor);
                    let cc = [
                        aworld * Vec2D::new(0.0, 0.0),
                        aworld * Vec2D::new(arect.width, 0.0),
                        aworld * Vec2D::new(0.0, arect.height),
                        aworld * Vec2D::new(arect.width, arect.height),
                    ];
                    let cmin_x = cc[0].x.min(cc[1].x).min(cc[2].x).min(cc[3].x);
                    let cmax_x = cc[0].x.max(cc[1].x).max(cc[2].x).max(cc[3].x);
                    let cmin_y = cc[0].y.min(cc[1].y).min(cc[2].y).min(cc[3].y);
                    let cmax_y = cc[0].y.max(cc[1].y).max(cc[2].y).max(cc[3].y);
                    if (cx && (max_x <= cmin_x || min_x >= cmax_x))
                        || (cy && (max_y <= cmin_y || min_y >= cmax_y))
                    {
                        return Some(false);
                    }
                }
            }
            cursor = self.tree.parent(cursor);
        }
        let intersects = max_x > viewport.min_x
            && min_x < viewport.max_x
            && max_y > viewport.min_y
            && min_y < viewport.max_y;
        Some(intersects)
    }

    /// Queue a semantic action (`0=tap`, `1=increase`, `2=decrease`) on `semantic_id`.
    /// Returns `Some(true)` if queued, `Some(false)` if ineligible/unsupported, `None` if not found.
    pub fn queue_semantic_action(&mut self, semantic_id: u32, action: u32) -> Option<bool> {
        let entry = self.semantics.entry_by_semantic_id(semantic_id)?;
        if (entry.state_flags & crate::semantics::STATE_BIT_HIDDEN) != 0
            || (entry.state_flags & crate::semantics::STATE_BIT_DISABLED) != 0
        {
            return Some(false);
        }
        let owner = entry.owner_node;
        if !self.tree.is_idx_alive(owner)
            || self.semantics.nearest_disabled(&self.tree, owner)
            || self.tree.any_in_ancestry_has_flag(
                owner,
                NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0),
            )
            || !self.tree.node_is_css_visible(owner)
            || self.transforms.render_opacity(owner) <= 0.0
        {
            return Some(false);
        }
        let world = self.transforms.world(owner);
        let rect = if self.tree.kind(owner).is_layout_box() {
            self.layout.solved_rect(BoxId(self.tree.payload(owner)))
        } else {
            self.layout.leaf_solved_rect(owner)
        };
        let p0 = world * Vec2D::new(0.0, 0.0);
        let p1 = world * Vec2D::new(rect.width, rect.height);
        let bounds = Aabb::new(
            p0.x.min(p1.x),
            p0.y.min(p1.y),
            p0.x.max(p1.x),
            p0.y.max(p1.y),
        );
        if !crate::semantics::SemanticsTable::is_within_ancestor_clips(
            &self.tree,
            &self.transforms,
            &self.layout,
            owner,
            bounds,
        ) {
            return Some(false);
        }
        if action != 0 || !self.tree.flags(owner).contains(NodeFlags::PRESSABLE) {
            return Some(false);
        }
        let object = self.object_ref_for_node(owner);
        self.pending_presses.push(PressReport {
            node: owner,
            object,
            kind: EnginePressKind::Tap,
            text: None,
            value: 0.0,
        });
        Some(true)
    }

    /// Find the nearest `LayoutBox` ancestor of `node` and its `(world_transform, local_bounds)`.
    fn nearest_layout_ancestor(&self, node: NodeIdx) -> Option<(Mat2D, Aabb)> {
        let mut cursor = self.tree.parent(node);
        while cursor.is_some() {
            if self.tree.kind(cursor).is_layout_box() && cursor != NodeIdx::ROOT {
                let box_id = BoxId(self.tree.payload(cursor));
                let rect = self.layout.solved_rect(box_id);
                return Some((
                    self.transforms.world(cursor),
                    Aabb::new(0.0, 0.0, rect.width, rect.height),
                ));
            }
            cursor = self.tree.parent(cursor);
        }
        None
    }

    /// Resolve a unique `TextValueRun` by authored `Component.name` and return its owning `Text` node.
    fn find_unique_named_text_owner(&self, name: &str) -> Result<NodeIdx, EngineTextGeometryError> {
        let mut found: Option<NodeIdx> = None;
        for (&node, node_name) in &self.node_names {
            if node_name != name
                || !self.tree.is_idx_alive(node)
                || self.tree.kind(node) != NodeKind::TextRun
            {
                continue;
            }
            let parent = self.tree.parent(node);
            if parent.is_some() && self.tree.kind(parent) == NodeKind::Text {
                if found.is_some() {
                    return Err(EngineTextGeometryError::Ambiguous);
                }
                found = Some(parent);
            }
        }
        found.ok_or(EngineTextGeometryError::NotFound)
    }

    /// Read settled geometry for a named `TextValueRun`'s owning `Text` node.
    pub fn text_run_geometry(
        &self,
        name: &str,
    ) -> Result<EngineTextRunGeometry, EngineTextGeometryError> {
        let text_node = self.find_unique_named_text_owner(name)?;
        let text_id = TextId(self.tree.payload(text_node));
        let entry = self
            .texts
            .text(text_id)
            .ok_or(EngineTextGeometryError::NotFound)?;
        let world = self.transforms.world(text_node);
        let bounds = entry.bounds;
        let first_baseline = self.texts.first_baseline(text_id);
        let layout_ancestor = self.nearest_layout_ancestor(text_node);
        Ok(EngineTextRunGeometry {
            world,
            content: world,
            bounds,
            first_baseline,
            layout_ancestor,
        })
    }

    /// Resolve the unique named `TextInput` inside `semantic_id`'s owner subtree.
    fn find_named_text_input_under_semantic(
        &self,
        semantic_id: u32,
        name: &str,
    ) -> Result<NodeIdx, EngineTextGeometryError> {
        let entry = self
            .semantics
            .entry_by_semantic_id(semantic_id)
            .ok_or(EngineTextGeometryError::NotFound)?;
        if (entry.state_flags & crate::semantics::STATE_BIT_HIDDEN) != 0
            || (entry.state_flags & crate::semantics::STATE_BIT_DISABLED) != 0
        {
            return Err(EngineTextGeometryError::NotFound);
        }
        let root = entry.owner_node;
        if !self.tree.is_idx_alive(root)
            || self.tree.any_in_ancestry_has_flag(
                root,
                NodeFlags(
                    NodeFlags::ASLEEP.0
                        | NodeFlags::COLLAPSED.0
                        | NodeFlags::HIDDEN_IN_PLACE.0
                        | NodeFlags::LEAVING.0,
                ),
            )
        {
            return Err(EngineTextGeometryError::NotFound);
        }
        let mut found: Option<NodeIdx> = None;
        let mut stack = vec![root];
        while let Some(cur) = stack.pop() {
            if self.tree.kind(cur) == NodeKind::TextInput
                && self.node_names.get(&cur).is_some_and(|n| n == name)
            {
                if found.is_some() {
                    return Err(EngineTextGeometryError::Ambiguous);
                }
                found = Some(cur);
            }
            let mut ch = self.tree.first_child(cur);
            while ch.is_some() {
                stack.push(ch);
                ch = self.tree.next_sibling(ch);
            }
        }
        found.ok_or(EngineTextGeometryError::NotFound)
    }

    /// Read settled geometry for a named `TextInput` under `semantic_id`.
    pub fn text_input_geometry(
        &self,
        semantic_id: u32,
        name: &str,
    ) -> Result<EngineTextInputGeometry, EngineTextGeometryError> {
        let ti_node = self.find_named_text_input_under_semantic(semantic_id, name)?;
        let ti = self
            .input
            .text_input(TextInputId(self.tree.payload(ti_node)))
            .ok_or(EngineTextGeometryError::NotFound)?;
        let world = self.transforms.world(ti_node);
        let layout_ancestor = self.nearest_layout_ancestor(ti_node);
        let bounds = layout_ancestor
            .map(|(_, b)| b)
            .unwrap_or(Aabb::new(0.0, 0.0, 0.0, 0.0));
        Ok(EngineTextInputGeometry {
            world,
            bounds,
            first_baseline: None,
            obscured: ti.obscured,
            multiline: ti.multiline,
            layout_ancestor,
        })
    }

    /// Synchronize a native editor's content scroll offset on the `ScrollConstraint`
    /// attached to a named `TextInput` under `semantic_id`.
    pub fn set_text_input_content_offset(
        &mut self,
        semantic_id: u32,
        name: &str,
        offset_x: f32,
        offset_y: f32,
    ) -> Result<bool, EngineTextGeometryError> {
        let ti_node = self.find_named_text_input_under_semantic(semantic_id, name)?;
        let mut scroll_id: Option<ScrollId> = None;
        let mut ch = self.tree.first_child(ti_node);
        while ch.is_some() {
            if self.tree.kind(ch) == NodeKind::ScrollConstraint {
                scroll_id = Some(ScrollId(self.tree.payload(ch)));
                break;
            }
            ch = self.tree.next_sibling(ch);
        }
        let sid = scroll_id.ok_or(EngineTextGeometryError::NotFound)?;
        let changed = self
            .scrolls
            .set_content_offset(sid, offset_x, offset_y)
            .ok_or(EngineTextGeometryError::NotFound)?;
        if changed {
            self.tree
                .mark_dirty(NodeIdx::ROOT, DirtyBits::WORLD_TRANSFORM);
        }
        Ok(changed)
    }

    /// Resolve a named `TextValueRun`'s semantic node ID (matching `nux_player_semantic_node_for_text_run`).
    pub fn semantic_id_for_text_run(&self, name: &str) -> Result<u32, EngineTextGeometryError> {
        let text_node = self.find_unique_named_text_owner(name)?;
        let mut cursor = text_node;
        let mut found: Option<u32> = None;
        while cursor.is_some() {
            if let Some(sid) = self.semantics.semantic_id_for_owner(cursor)
                && let Some(e) = self.semantics.entry_by_semantic_id(sid)
                && e.role == 7
            {
                if found.is_some() {
                    return Err(EngineTextGeometryError::Ambiguous);
                }
                found = Some(sid);
            }
            cursor = self.tree.parent(cursor);
        }
        found.ok_or(EngineTextGeometryError::NotFound)
    }

    /// Move `scroll_id` by `(dx, dy)` in wheel-delta sense, clamped to scroll range.
    pub fn scroll_region_by(&mut self, scroll_id: ScrollId, dx: f32, dy: f32) -> bool {
        let moved = self
            .scrolls
            .scroll_by_clamped(scroll_id, dx, dy, self.reduce_motion);
        if moved {
            self.tree
                .mark_dirty(NodeIdx::ROOT, DirtyBits::WORLD_TRANSFORM);
        }
        moved
    }

    /// Set or clear a host-reported intrinsic natural `(width, height)` for a
    /// `LayoutBox` island. Returns `Ok(true)` when the stored natural size changed.
    pub fn set_island_natural_size(
        &mut self,
        object_ref: ObjectRef,
        size: Option<(f32, f32)>,
    ) -> Result<bool, EngineIslandError> {
        let idx = self
            .resolve_ref(object_ref)
            .ok_or(EngineIslandError::NotFound)?;
        if !self.tree.kind(idx).is_layout_box() {
            return Err(EngineIslandError::NotABox);
        }
        let box_id = BoxId(self.tree.payload(idx));
        let changed = self.layout.set_box_natural_size(box_id, size);
        if changed {
            self.revision = self.revision.saturating_add(1);
        }
        Ok(changed)
    }

    /// Read platform-view island placement geometry for a `LayoutBox` node.
    pub fn island_frame(
        &self,
        object_ref: ObjectRef,
    ) -> Result<EngineIslandFrame, EngineIslandError> {
        let idx = self
            .resolve_ref(object_ref)
            .ok_or(EngineIslandError::NotFound)?;
        if !self.tree.kind(idx).is_layout_box() {
            return Err(EngineIslandError::NotABox);
        }
        let box_id = BoxId(self.tree.payload(idx));
        let rect = self.layout.solved_rect(box_id);
        let content_rect = self.layout.solved_content_rect(box_id);
        let frame = Aabb::new(0.0, 0.0, rect.width, rect.height);
        let content = Aabb::new(
            content_rect.x,
            content_rect.y,
            content_rect.x + content_rect.width,
            content_rect.y + content_rect.height,
        );
        let world = self.transforms.world(idx);
        let opacity = self.transforms.render_opacity(idx);

        // Detect when `idx` or any ancestor is the element of an active surface flight.
        // Lifted subtrees draw at the root level (matching `draw_order.rs`), escaping all
        // ancestor clips and `ASLEEP | COLLAPSED | HIDDEN_IN_PLACE` flags above the lifted root.
        // An active surface flight that is NOT currently lifted (unsolvable lift) hides the box.
        let mut lifted_root: Option<NodeIdx> = None;
        let mut unsolvable_flight = false;
        let mut flight_cursor = idx;
        while flight_cursor.is_some() {
            if let Some(is_lifted) = self.flights.surface_flight_state(flight_cursor) {
                if is_lifted {
                    lifted_root = Some(flight_cursor);
                } else {
                    unsolvable_flight = true;
                }
                break;
            }
            flight_cursor = self.tree.parent(flight_cursor);
        }

        let mut ancestors = Vec::new();
        if lifted_root != Some(idx) {
            let mut cursor = self.tree.parent(idx);
            while cursor.is_some() {
                ancestors.push(cursor);
                if lifted_root == Some(cursor) {
                    break;
                }
                cursor = self.tree.parent(cursor);
            }
            ancestors.reverse();
        }

        let (surf_w, surf_h) = self.viewport_size();
        let mut clips = Vec::new();
        let mut placeable = true;
        let mut clipped_away = false;

        let bp0 = world * Vec2D::new(0.0, 0.0);
        let bp1 = world * Vec2D::new(rect.width, rect.height);
        let box_world = Aabb::new(
            bp0.x.min(bp1.x),
            bp0.y.min(bp1.y),
            bp0.x.max(bp1.x),
            bp0.y.max(bp1.y),
        );

        for &anc in &ancestors {
            let mut ch = self.tree.first_child(anc);
            while ch.is_some() {
                if self.tree.kind(ch) == NodeKind::Clip {
                    placeable = false;
                    break;
                }
                ch = self.tree.next_sibling(ch);
            }
            if !placeable {
                clips.clear();
                break;
            }
            if !self.tree.kind(anc).is_layout_box() {
                continue;
            }
            let anc_box = BoxId(self.tree.payload(anc));
            let (cx, cy) = self.layout.box_overflow_axes(anc_box);
            if !cx && !cy {
                continue;
            }
            let arect = self.layout.solved_rect(anc_box);
            let aworld = self.transforms.world(anc);
            let aradii = if cx && cy {
                let r = self.layout.box_radii(anc_box);
                [
                    r[0].x, r[0].y, r[1].x, r[1].y, r[2].x, r[2].y, r[3].x, r[3].y,
                ]
            } else {
                [0.0; 8]
            };
            let cp0 = aworld * Vec2D::new(0.0, 0.0);
            let cp1 = aworld * Vec2D::new(arect.width, arect.height);
            let cmin_x = cp0.x.min(cp1.x);
            let cmax_x = cp0.x.max(cp1.x);
            let cmin_y = cp0.y.min(cp1.y);
            let cmax_y = cp0.y.max(cp1.y);
            if (cx && (box_world.max_x <= cmin_x || box_world.min_x >= cmax_x))
                || (cy && (box_world.max_y <= cmin_y || box_world.min_y >= cmax_y))
            {
                clipped_away = true;
            }
            let is_axis_aligned = aworld.xy().abs() < 1e-4 && aworld.yx().abs() < 1e-4;
            let has_radii = aradii.iter().any(|&v| v > 1e-4);
            let holds_surface = is_axis_aligned
                && !has_radii
                && (!cx || (cmin_x <= 0.01 && cmax_x >= surf_w - 0.01))
                && (!cy || (cmin_y <= 0.01 && cmax_y >= surf_h - 0.01));
            if !holds_surface {
                clips.push(EngineClipLayer {
                    space: aworld,
                    min_x: 0.0,
                    min_y: 0.0,
                    max_x: if cx { arect.width } else { 0.0 },
                    max_y: if cy { arect.height } else { 0.0 },
                    bounded_x: cx,
                    bounded_y: cy,
                    radii: aradii,
                });
            }
        }

        let hide_mask =
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0);
        let hidden_flag = if let Some(stop_at) = lifted_root {
            let mut hidden = false;
            let mut cursor = idx;
            while cursor.is_some() {
                if self.tree.flags(cursor).intersects(hide_mask) {
                    hidden = true;
                    break;
                }
                if cursor == stop_at {
                    break;
                }
                cursor = self.tree.parent(cursor);
            }
            hidden
        } else {
            self.tree.any_in_ancestry_has_flag(idx, hide_mask)
        };
        let css_hidden = self.layout.is_css_hidden(box_id);
        let visible = !unsolvable_flight
            && !hidden_flag
            && !css_hidden
            && !clipped_away
            && rect.width > 0.0
            && rect.height > 0.0
            && opacity > 0.0;

        Ok(EngineIslandFrame {
            world,
            frame,
            content,
            visible,
            opacity,
            clips,
            placeable,
        })
    }

    /// Read styling and text metadata for a `TextInput` (plus optional placeholder `Text`).
    pub fn text_field_look(
        &self,
        field_ref: ObjectRef,
        placeholder_ref: Option<ObjectRef>,
    ) -> Result<EngineTextFieldLook, EngineTextFieldError> {
        const WEIGHT_TAG: u32 = u32::from_be_bytes(*b"wght");
        const BLACK: u32 = 0xff00_0000;

        let idx = self
            .resolve_ref(field_ref)
            .ok_or(EngineTextFieldError::NotFound)?;
        if self.tree.kind(idx) != NodeKind::TextInput {
            return Err(EngineTextFieldError::NotATextInput);
        }
        let ti_id = TextInputId(self.tree.payload(idx));
        let ti = self
            .input
            .text_input(ti_id)
            .ok_or(EngineTextFieldError::NotATextInput)?;

        let mut style_id: Option<TextStyleId> = None;
        let mut color = BLACK;
        let mut ch = self.tree.first_child(idx);
        while ch.is_some() {
            match self.tree.kind(ch) {
                NodeKind::TextStyle if style_id.is_none() => {
                    let sid = TextStyleId(self.tree.payload(ch));
                    if self.texts.style(sid).is_some() {
                        style_id = Some(sid);
                    }
                }
                NodeKind::TextInputText => {
                    let mut p_ch = self.tree.first_child(ch);
                    while p_ch.is_some() {
                        if self.tree.kind(p_ch) == NodeKind::Paint
                            && let Some(paint) = self.shapes.paint(PaintId(self.tree.payload(p_ch)))
                            && matches!(paint.kind, PaintKind::Fill { .. })
                        {
                            color = paint.color;
                            break;
                        }
                        p_ch = self.tree.next_sibling(p_ch);
                    }
                }
                _ => {}
            }
            ch = self.tree.next_sibling(ch);
        }

        let (font_asset, font_size, letter_spacing, weight) = if let Some(sid) = style_id
            && let Some(style) = self.texts.style(sid)
        {
            let font_asset = self
                .texts
                .has_font_asset(style.font_asset_id)
                .then_some(style.font_asset_id);
            (
                font_asset,
                style.font_size,
                style.letter_spacing,
                self.texts.style_axis_value(sid, WEIGHT_TAG),
            )
        } else {
            (None, 0.0, 0.0, None)
        };

        let (placeholder_color, placeholder_len) = match placeholder_ref {
            None => (None, 0),
            Some(ph_ref) => {
                let ph_idx = self
                    .resolve_ref(ph_ref)
                    .ok_or(EngineTextFieldError::NotFound)?;
                if self.tree.kind(ph_idx) != NodeKind::Text {
                    return Err(EngineTextFieldError::NotAText);
                }
                let text_id = TextId(self.tree.payload(ph_idx));
                let words = self.texts.settled_text(text_id);
                let ph_color = self
                    .texts
                    .first_run_style(text_id)
                    .and_then(|sid| self.texts.style(sid))
                    .and_then(|style| {
                        style.paints.iter().find_map(|&pid| {
                            let p = self.shapes.paint(pid)?;
                            matches!(p.kind, PaintKind::Fill { .. }).then_some(p.color)
                        })
                    })
                    .unwrap_or(BLACK);
                (Some(ph_color), words.len())
            }
        };

        let disabled = self.semantics.nearest_disabled(&self.tree, idx);

        Ok(EngineTextFieldLook {
            font_asset,
            font_from_host: false,
            font_size,
            weight,
            letter_spacing,
            color,
            placeholder_color,
            align: ti.align_value,
            obscured: ti.obscured,
            max_characters: ti.max_characters,
            disabled,
            value_len: ti.text.len(),
            placeholder_len,
        })
    }

    /// Read UTF-8 text from a `TextInput` or concatenated runs of a `Text`.
    pub fn scene_text(&self, object_ref: ObjectRef) -> Result<String, EngineTextFieldError> {
        let idx = self
            .resolve_ref(object_ref)
            .ok_or(EngineTextFieldError::NotFound)?;
        match self.tree.kind(idx) {
            NodeKind::TextInput => {
                let id = TextInputId(self.tree.payload(idx));
                self.input
                    .text_input(id)
                    .map(|ti| ti.text.clone())
                    .ok_or(EngineTextFieldError::NotText)
            }
            NodeKind::Text => {
                let id = TextId(self.tree.payload(idx));
                Ok(self.texts.settled_text(id))
            }
            _ => Err(EngineTextFieldError::NotText),
        }
    }

    /// Rebuild dirty vector geometry/paints/text outlines (O(dirty)) and emit
    /// draw commands directly into `renderer` via per-stacking-context [`DrawOrder`].
    pub fn draw(
        &mut self,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> FrameDrawStats {
        let shapes = self
            .shapes
            .rebuild_dirty(&self.tree, &self.transforms, &self.rigs, factory);
        let texts = self.texts.rebuild_dirty(factory);
        let draw = self.draw_order.draw(
            &self.tree,
            &self.transforms,
            &mut self.layout,
            &mut self.shapes,
            &mut self.texts,
            &self.media,
            &self.videos,
            &mut self.scripts,
            &mut self.shaders,
            &mut self.models,
            &mut self.scene3d,
            &self.input,
            &self.flights,
            renderer,
            factory,
        );
        FrameDrawStats {
            shapes,
            texts,
            draw,
        }
    }

    /// Evaluate a `LinearAnimation` definition at an explicit timestamp (`time_sec`),
    /// apply all resulting property writes, and settle layout and transforms (`advance(0.0)`).
    pub fn apply_linear_animation_at(
        &mut self,
        def_id: CommandId,
        target_ids: &[CommandId],
        time_sec: f32,
    ) -> bool {
        let targets: Vec<Option<NodeIdx>> = target_ids
            .iter()
            .map(|&cid| self.resolve_ref(ObjectRef::Id(cid)))
            .collect();
        self.motion_writes_scratch.clear();
        if !self.motions.apply_linear_animation_at(
            def_id,
            &targets,
            time_sec,
            &mut self.motion_writes_scratch,
        ) {
            return false;
        }
        let mut mutated_gpu_node = false;
        let writes_len = self.motion_writes_scratch.len();
        for i in 0..writes_len {
            let w = self.motion_writes_scratch[i];
            mutated_gpu_node |= self.apply_motion_write(w);
        }
        if mutated_gpu_node {
            self.revision = self.revision.saturating_add(1);
        }
        self.refresh_layout();
        if !self.scene3d.is_empty() {
            if self.scene3d.instantiate_pending(&self.tree) > 0 {
                self.revision = self.revision.saturating_add(1);
            }
            // Settle reactive Scene3D `update(self)` / pixel-ratio resize work without
            // replaying per-frame `advance(self, dt)` or advancing clip clocks.
            let settled = self.scene3d.advance_inner(0.0, &self.tree, false);
            self.drain_scene3d_events_ordered();
            if settled.scenes_advanced > 0 {
                self.revision = self.revision.saturating_add(1);
            }
        }
        true
    }

    /// Rebuild dirty shapes/texts/draw order and return a flattened CSS paint-order
    /// stream with `EnterContainer`/`LeaveContainer` brackets and explicit `Marker`
    /// entries for `marker_nodes`.
    pub fn prepare_interleaved_draw_ops(
        &mut self,
        marker_nodes: &[NodeIdx],
        factory: &mut dyn Factory,
    ) -> Vec<InterleavedDrawOp> {
        let _ = self
            .shapes
            .rebuild_dirty(&self.tree, &self.transforms, &self.rigs, factory);
        let _ = self.texts.rebuild_dirty(factory);
        self.draw_order.collect_interleaved_ops(
            &self.tree,
            &self.layout,
            &self.flights,
            &self.shaders,
            marker_nodes,
        )
    }

    /// Execute one [`DrawOp`] into `renderer` (used with [`Self::prepare_interleaved_draw_ops`]).
    pub fn execute_draw_op(
        &mut self,
        op: DrawOp,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) {
        self.draw_order.execute_single_op(
            op,
            &self.tree,
            &self.transforms,
            &mut self.layout,
            &mut self.shapes,
            &mut self.texts,
            &self.media,
            &self.videos,
            &mut self.scripts,
            &mut self.shaders,
            &mut self.models,
            &mut self.scene3d,
            &self.input,
            &self.flights,
            renderer,
            factory,
        );
    }

    /// Temporarily override `node`'s local opacity, immediately recomputing
    /// `transforms.render_opacity` for its subtree, and return the previous local opacity.
    pub fn set_node_opacity_override(&mut self, node: NodeIdx, opacity: f32) -> f32 {
        let idx = node.as_usize();
        let prev = self.transforms.opacity.get(idx).copied().unwrap_or(1.0);
        if let Some(slot) = self.transforms.opacity.get_mut(idx) {
            *slot = opacity;
        }
        self.tree.mark_dirty(node, DirtyBits::OPACITY);
        let _ = self
            .transforms
            .update_dirty(&mut self.tree, &mut self.walk_scratch);
        prev
    }

    /// Validate and apply an `NXCB` command buffer atomically.
    ///
    /// Phase 1 validates wire format and all batch invariants in-place over
    /// `bytes` without mutating the scene. Phase 2 applies directly into the
    /// SoA tables in a second zero-alloc pass.
    pub fn apply_command_buffer(&mut self, bytes: &[u8]) -> Result<BatchReceipt, ApplyError> {
        let stream = CommandStream::validate(bytes)?;
        let (create_count, box_count) = self.validate_stream(&stream)?;
        let receipt = self.apply_validated_stream(&stream, create_count, box_count);
        self.scene3d.advance_batch_seq();
        self.instantiate_pending_canvas_scripts_with_layout();
        let has_interactive_script = self.scripts.sync_interactive_flags(&mut self.tree);
        let instantiated_scene3d = self.instantiate_pending_scene3d_with_layout();
        if has_interactive_script && instantiated_scene3d == 0 {
            self.resolve_layout_and_transforms();
        }
        self.sync_script_drawable_sizes();
        self.videos.flush_script_video_commands();
        Ok(receipt)
    }

    /// Advance the scene by `dt` seconds.
    ///
    /// Solves incremental Taffy layout when dirty, advances scroll inertia and
    /// child scroll offsets, runs active motions (`LinearAnimation`,
    /// `AnimationFollow` sampling live scroll/drag sources, `StateMachine`,
    /// exits, spring flights), drops completed exits, re-solves layout if
    /// motions mutated styles, and updates only dirty transform subtrees.
    pub fn advance(&mut self, dt: f32) -> AdvanceStats {
        self.advance_inner(dt, true, true)
    }

    fn advance_inner(
        &mut self,
        dt: f32,
        bound_pending_reports: bool,
        run_scene3d_advance: bool,
    ) -> AdvanceStats {
        // Drop focus if the focused node is no longer focusable, visible, awake, or enabled.
        if let Some(focused) = self.input.focused_node() {
            let valid = self.tree.is_idx_alive(focused)
                && self.tree.flags(focused).contains(NodeFlags::HAS_FOCUS)
                && !self.tree.any_in_ancestry_has_flag(
                    focused,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0),
                )
                && self.tree.node_is_css_visible(focused)
                && !self.semantics.nearest_disabled(&self.tree, focused);
            if !valid {
                self.input.set_focus(&self.tree, None);
                self.pending_focus_changed = true;
                self.flush_blur_committed_text_inputs();
            }
        }
        let mut layout = self.layout.solve(
            &mut self.tree,
            &mut self.transforms,
            &mut self.texts,
            &mut self.media,
            &mut self.videos,
            &mut self.scripts,
            &self.input,
        );
        self.keep_focused_text_input_caret_in_view();
        if self.scripts.release_sleeping_captures(&self.tree) {
            self.drain_scene3d_events_ordered();
            self.revision = self.revision.saturating_add(1);
        }
        if !self.scene3d.is_empty() {
            if self.scene3d.release_sleeping_targets(&self.tree) {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
            }
            if run_scene3d_advance {
                self.scene3d.prepare_frame_dt(dt, &self.tree);
            }
            for (sid, snode) in self.scene3d.alive_nodes() {
                if self.tree.any_in_ancestry_has_flag(
                    snode,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                ) {
                    continue;
                }
                let (w, h) = self.scene3d_node_size(snode);
                self.scene3d.notify_resize(sid, w, h);
            }
        }
        let mut scroll =
            self.scrolls
                .sync_and_advance(dt, &mut self.tree, &self.layout, &mut self.transforms);
        let video = self.videos.advance(dt, &self.tree);
        self.instantiate_pending_canvas_scripts_with_layout();
        self.scripts.sync_interactive_flags(&mut self.tree);
        if self.scene3d.instantiate_pending(&self.tree) > 0 {
            self.revision = self.revision.saturating_add(1);
        }
        self.sync_script_drawable_sizes();
        // Record any Scene3D/canvas events emitted during pointer/wheel/init/resize
        // BEFORE motions advance so ordered reports preserve chronological order.
        self.drain_scene3d_events_ordered();
        let script = if run_scene3d_advance {
            self.scripts.advance(dt, &self.tree)
        } else {
            self.scripts.settled_advance_stats(&self.tree)
        };
        self.drain_scene3d_events_ordered();
        let mut shader = self.shaders.advance(dt, self.reduce_motion, &self.tree);
        let mut model3d = self.models.advance(dt, &self.tree);
        if shader.ticked > 0
            || model3d.ticked > 0
            || (dt > 0.0 && (shader.needs_redraw || model3d.needs_redraw))
        {
            self.revision = self.revision.saturating_add(1);
        }
        self.videos.flush_script_video_commands();

        self.motions.unbind_dead_follow_sources(&self.tree);
        let follow_sources = &self.follow_sources;
        let scrolls_ref = &self.scrolls;
        let tree_ref = &self.tree;
        let motion = self.motions.advance(
            dt,
            |src_node, axis| {
                if !tree_ref.is_idx_alive(src_node)
                    || tree_ref.flags(src_node).intersects(NodeFlags::ASLEEP)
                {
                    return None;
                }
                if let Some(sample) = scrolls_ref.sample_follow_source(src_node, axis) {
                    return Some(sample);
                }
                let &(px, tx, py, ty) = follow_sources.get(&src_node)?;
                if axis == 1 {
                    Some((px, tx))
                } else {
                    Some((py, ty))
                }
            },
            &mut self.motion_writes_scratch,
            &mut self.completed_exits_scratch,
        );

        // Drain motion transition/keyframe reports produced by `motions.advance`
        // BEFORE applying motion writes so any synchronous Scene3D trigger callback
        // invoked by a keyframe write appears AFTER the reports that preceded it.
        self.drain_motion_reports_ordered(bound_pending_reports);

        let mut motion_mutated_gpu_node = false;
        let writes_len = self.motion_writes_scratch.len();
        for i in 0..writes_len {
            let w = self.motion_writes_scratch[i];
            motion_mutated_gpu_node |= self.apply_motion_write(w);
        }
        if motion_mutated_gpu_node {
            self.revision = self.revision.saturating_add(1);
            if self
                .shaders
                .has_active_redraw_shaders(self.reduce_motion, &self.tree)
            {
                shader.needs_redraw = true;
            }
            if self.models.has_active_motion(&self.tree) {
                model3d.needs_redraw = true;
            }
        }

        let exits_len = self.completed_exits_scratch.len();
        for i in 0..exits_len {
            let exit_node = self.completed_exits_scratch[i];
            if self.tree.is_idx_alive(exit_node) {
                let mut dropped_tmp = std::mem::take(&mut self.dropped_nodes_scratch);
                dropped_tmp.clear();
                self.drop_node_subtree(exit_node, &mut dropped_tmp);
                self.dropped_nodes_scratch = dropped_tmp;
                self.revision = self.revision.saturating_add(1);
            }
        }

        // Record motion transition/entry reports before advancing Scene3D so
        // ordered reports match execution order.
        self.drain_motion_reports_ordered(bound_pending_reports);

        // Advance Scene3D controllers AFTER motion property writes and completed
        // exits so animated ScriptInput* values reach `update(self)` and
        // `advance(self, dt)` on the exact same frame without double-stepping.
        let mut scene3d = self
            .scene3d
            .advance_inner(dt, &self.tree, run_scene3d_advance);
        self.drain_scene3d_events_ordered();
        if scene3d.scenes_advanced > 0 || (dt > 0.0 && scene3d.owes_time) {
            self.revision = self.revision.saturating_add(1);
        }
        if motion_mutated_gpu_node && self.scene3d.any_owes_time(&self.tree) {
            scene3d.owes_time = true;
        }

        // Barrier 1 (Size): capture active `LiveFlight` layout-mode size & corner overrides.
        if self.flights.has_active() {
            self.flights
                .apply_size_barrier(&self.tree, &mut self.layout);
        }

        let layout_after = self.layout.solve(
            &mut self.tree,
            &mut self.transforms,
            &mut self.texts,
            &mut self.media,
            &mut self.videos,
            &mut self.scripts,
            &self.input,
        );
        if layout_after.taffy_ran {
            layout.styles_synced = layout
                .styles_synced
                .saturating_add(layout_after.styles_synced);
            layout.children_synced = layout
                .children_synced
                .saturating_add(layout_after.children_synced);
            layout.rects_changed = layout
                .rects_changed
                .saturating_add(layout_after.rects_changed);
            layout.taffy_ran = true;
            self.keep_focused_text_input_caret_in_view();
            let scroll_after = self.scrolls.sync_and_advance(
                0.0,
                &mut self.tree,
                &self.layout,
                &mut self.transforms,
            );
            scroll.offsets_applied = scroll
                .offsets_applied
                .saturating_add(scroll_after.offsets_applied);
        }
        let bones_synced = if self.rigs.is_empty() {
            0
        } else {
            self.rigs
                .sync_bone_offsets(&mut self.tree, &mut self.transforms)
        };
        if self.flights.has_active() {
            self.flights.mark_lifted_dirty_for_rest(&mut self.tree);
        }
        let mut transforms_updated = self
            .transforms
            .update_dirty(&mut self.tree, &mut self.walk_scratch);
        // If a newly started Layout-mode (`size_mode == 1`) flight just resolved
        // its initial endpoint rects after the first layout pass, apply its size
        // barrier and re-solve once so takeoff lays out at the interpolated size.
        // When a carried target subtree simultaneously plays a one-shot CSS
        // animation (e.g. `nux-machine` `carry_easing` animating `width=size` /
        // `height=size` from the departure value), temporarily probe its final
        // destination CSS numbers so Taffy resolves the true resting destination
        // `(x, y, width, height)`, then restore the pre-probe CSS values before
        // running the takeoff size barrier.
        if self.flights.has_active() {
            let mut saved_css: Vec<(BoxId, u16, f32)> = Vec::new();
            if self.motions.has_active_time_motions() {
                let mut pending_to = Vec::new();
                self.flights.pending_layout_to_nodes(&mut pending_to);
                if !pending_to.is_empty() {
                    let mut stack = Vec::new();
                    let mut end_nums = Vec::new();
                    for root in pending_to {
                        if !self.tree.is_idx_alive(root) {
                            continue;
                        }
                        stack.push(root);
                        while let Some(node) = stack.pop() {
                            if !self.tree.is_idx_alive(node) {
                                continue;
                            }
                            if self.tree.kind(node) == NodeKind::CssStyle {
                                let parent = self.tree.parent(node);
                                if parent.is_some() && self.tree.kind(parent).is_layout_box() {
                                    let box_id = BoxId(self.tree.payload(parent));
                                    end_nums.clear();
                                    self.motions
                                        .collect_one_shot_end_numbers(node, &mut end_nums);
                                    for &(prop, end_val) in &end_nums {
                                        if let Some(cur) = self.layout.read_css_number(box_id, prop)
                                            && cur.to_bits() != end_val.to_bits()
                                        {
                                            if !saved_css
                                                .iter()
                                                .any(|&(b, p, _)| b == box_id && p == prop)
                                            {
                                                saved_css.push((box_id, prop, cur));
                                            }
                                            self.layout.set_css_property(
                                                box_id,
                                                prop,
                                                BorrowedValue::Number(end_val),
                                            );
                                        }
                                    }
                                }
                            }
                            let mut child = self.tree.first_child(node);
                            while child.is_some() {
                                stack.push(child);
                                child = self.tree.next_sibling(child);
                            }
                        }
                    }
                }
            }
            let probed_css = !saved_css.is_empty();
            if probed_css {
                let _ = self.layout.solve(
                    &mut self.tree,
                    &mut self.transforms,
                    &mut self.texts,
                    &mut self.media,
                    &mut self.videos,
                    &mut self.scripts,
                    &self.input,
                );
                transforms_updated = transforms_updated.saturating_add(
                    self.transforms
                        .update_dirty(&mut self.tree, &mut self.walk_scratch),
                );
            }
            let needs_layout_pass = self.flights.capture_pending_layout_endpoints(
                &self.tree,
                &self.layout,
                &self.transforms,
            );
            if probed_css {
                for (box_id, prop, prev_val) in saved_css {
                    self.layout
                        .set_css_property(box_id, prop, BorrowedValue::Number(prev_val));
                }
            }
            if needs_layout_pass || probed_css {
                self.flights
                    .apply_size_barrier(&self.tree, &mut self.layout);
                let layout_takeoff = self.layout.solve(
                    &mut self.tree,
                    &mut self.transforms,
                    &mut self.texts,
                    &mut self.media,
                    &mut self.videos,
                    &mut self.scripts,
                    &self.input,
                );
                if layout_takeoff.taffy_ran {
                    layout.styles_synced = layout
                        .styles_synced
                        .saturating_add(layout_takeoff.styles_synced);
                    layout.children_synced = layout
                        .children_synced
                        .saturating_add(layout_takeoff.children_synced);
                    layout.rects_changed = layout
                        .rects_changed
                        .saturating_add(layout_takeoff.rects_changed);
                    layout.taffy_ran = true;
                }
                transforms_updated = transforms_updated.saturating_add(
                    self.transforms
                        .update_dirty(&mut self.tree, &mut self.walk_scratch),
                );
            }
        }
        // Synchronize Scene3D logical dimensions after the final layout solve
        // (post-motions and LiveFlight size barriers) so `scene.width`/`height`,
        // `screenToRay`, and `worldToScreen` always match the rendered frame.
        if !self.scene3d.is_empty() && layout.taffy_ran {
            let mut any_resized = false;
            for (sid, snode) in self.scene3d.alive_nodes() {
                if self.tree.any_in_ancestry_has_flag(
                    snode,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                ) {
                    continue;
                }
                let (w, h) = self.scene3d_node_size(snode);
                if self.scene3d.notify_resize(sid, w, h) {
                    any_resized = true;
                }
            }
            if any_resized {
                self.drain_scene3d_events_ordered();
                self.revision = self.revision.saturating_add(1);
                if self.scene3d.any_owes_time(&self.tree) {
                    scene3d.owes_time = true;
                }
            }
        }
        self.sync_script_drawable_sizes();
        // Barriers 3 & 4 (Pose + Settle): sample awake flight endpoints and propagate lifted poses.
        if self.flights.has_active() {
            let lift_changed = self.flights.apply_pose_and_settle(
                dt,
                &mut self.tree,
                &self.layout,
                &mut self.transforms,
                &mut self.walk_scratch,
            );
            if lift_changed {
                self.draw_order.mark_all_dirty();
            }
            self.drain_flight_reports_ordered(bound_pending_reports);
        }
        self.flights.clear_recently_moved();
        let mut rig = if self.rigs.is_empty() {
            RigSolveStats::default()
        } else {
            let stats = self.rigs.solve_constraints_and_skins(
                &mut self.tree,
                &mut self.transforms,
                &mut self.walk_scratch,
            );
            if stats.skins_updated > 0 {
                self.shapes.mark_skinned_shapes_dirty(&self.rigs);
            }
            stats
        };
        rig.bones_synced = bones_synced;
        let press_owes_time =
            self.layout
                .advance_press_looks(dt, &self.tree, &self.input, &self.semantics);
        let (caret_owes_time, caret_toggled) = self.input.advance_caret_blink(&self.tree, dt);
        if caret_toggled {
            self.revision = self.revision.saturating_add(1);
        }
        self.presentation_tick = self.presentation_tick.saturating_add(1);
        AdvanceStats {
            motion,
            scroll,
            video,
            script,
            shader,
            model3d,
            scene3d,
            layout,
            rig,
            transforms_updated,
            owes_time: motion.owes_time
                || scroll.owes_time
                || video.owes_time
                || script.owes_time
                || shader.needs_redraw
                || model3d.needs_redraw
                || scene3d.owes_time
                || press_owes_time
                || caret_owes_time
                || self.flights.owes_time(),
        }
    }

    fn scene3d_node_size(&self, node: NodeIdx) -> (f32, f32) {
        crate::scene3d::resolve_scene3d_dimensions(&self.tree, &self.layout, &self.transforms, node)
    }

    /// Size of a `<canvas>` (`ScriptedDrawable` / `ScriptedLayout`) node for
    /// video visibility checks, mirroring `input::hit_test_self`'s fallback chain.
    fn script_owner_node_size(&self, node: NodeIdx) -> (f32, f32) {
        let r = self.layout.leaf_solved_rect(node);
        if r.width > 0.0 || r.height > 0.0 {
            return (r.width, r.height);
        }
        let ni = node.as_usize();
        let tw = self.transforms.width.get(ni).copied().unwrap_or(0.0);
        let th = self.transforms.height.get(ni).copied().unwrap_or(0.0);
        if tw > 0.0 || th > 0.0 {
            return (tw, th);
        }
        let parent = self.tree.parent(node);
        if parent.is_some() && parent != NodeIdx::ROOT && self.tree.kind(parent) == NodeKind::Box {
            let pr = self.layout.solved_rect(BoxId(self.tree.payload(parent)));
            return (pr.width, pr.height);
        }
        (0.0, 0.0)
    }

    fn validate_stream(&self, stream: &CommandStream<'_>) -> Result<(usize, usize), BatchError> {
        let mut batch_mark = self.id_mark;
        // New objects created in this batch (strictly ascending CommandId):
        // (id, schema_type_key, NodeKind, parent_ref)
        let mut batch_created: Vec<(CommandId, u16, NodeKind, ObjectRef)> = Vec::new();
        // New motion definition parts created in this batch (strictly ascending CommandId).
        let mut batch_defs: Vec<(CommandId, u16, MotionPart)> = Vec::new();
        // Motions started in this batch (for validating Bind/Input/Fire/End in the same batch).
        let mut batch_motions: FastSet<CommandId> = FastSet::default();
        // Existing nodes dropped by this batch (by root NodeIdx and original ObjectRef).
        let mut dropped_roots: Vec<(NodeIdx, ObjectRef)> = Vec::new();
        let mut dropped_set: FastSet<NodeIdx> = FastSet::default();
        // Existing nodes moved by this batch (NodeIdx -> new_parent).
        let mut moved_parents: FastMap<NodeIdx, ObjectRef> = FastMap::default();
        let mut box_count = 0usize;

        #[inline]
        fn lookup_created(
            created: &[(CommandId, u16, NodeKind, ObjectRef)],
            id: CommandId,
        ) -> Option<(u16, NodeKind, ObjectRef)> {
            let len = created.len();
            if len == 0 {
                return None;
            }
            // Fast path: Set/Create references most often target one of the most
            // recently created objects in the batch.
            let tail_start = len.saturating_sub(4);
            for &(cid, tk, kind, parent) in created[tail_start..].iter().rev() {
                if cid == id {
                    return Some((tk, kind, parent));
                }
            }
            if id > created[tail_start].0 {
                return None;
            }
            created[..tail_start]
                .binary_search_by_key(&id, |e| e.0)
                .ok()
                .map(|i| {
                    let (_, tk, kind, parent) = created[i];
                    (tk, kind, parent)
                })
        }

        #[inline]
        fn lookup_def(
            defs: &[(CommandId, u16, MotionPart)],
            id: CommandId,
        ) -> Option<(u16, MotionPart)> {
            if defs.is_empty() {
                return None;
            }
            if let Some(&(cid, tk, part)) = defs.last()
                && cid == id
            {
                return Some((tk, part));
            }
            defs.binary_search_by_key(&id, |e| e.0)
                .ok()
                .map(|i| (defs[i].1, defs[i].2))
        }

        let is_dropped =
            |node: NodeIdx, dropped_roots: &[(NodeIdx, ObjectRef)]| -> Option<ObjectRef> {
                for &(root, root_ref) in dropped_roots {
                    if self.tree.is_ancestor_or_self(root, node) {
                        return Some(root_ref);
                    }
                }
                None
            };

        let resolve_existing_or_new =
            |reference: ObjectRef,
             batch_created: &[(CommandId, u16, NodeKind, ObjectRef)],
             dropped_roots: &[(NodeIdx, ObjectRef)]|
             -> Result<(Option<NodeIdx>, u16, NodeKind, bool), BatchProblem> {
                match reference {
                    ObjectRef::Id(id) => {
                        if let Some((tk, kind, _)) = lookup_created(batch_created, id) {
                            return Ok((None, tk, kind, true));
                        }
                        let Some(idx) = self.resolve_ref(reference) else {
                            return Err(BatchProblem::NoSuchObject(reference));
                        };
                        if !dropped_roots.is_empty() && is_dropped(idx, dropped_roots).is_some() {
                            return Err(BatchProblem::BeingDropped(reference));
                        }
                        Ok((
                            Some(idx),
                            self.tree.schema_type_key(idx),
                            self.tree.kind(idx),
                            false,
                        ))
                    }
                    ObjectRef::Loaded(_) => {
                        let Some(idx) = self.resolve_ref(reference) else {
                            return Err(BatchProblem::NoSuchObject(reference));
                        };
                        if !dropped_roots.is_empty() && is_dropped(idx, dropped_roots).is_some() {
                            return Err(BatchProblem::BeingDropped(reference));
                        }
                        Ok((
                            Some(idx),
                            self.tree.schema_type_key(idx),
                            self.tree.kind(idx),
                            false,
                        ))
                    }
                }
            };

        for (cmd_idx, record) in stream.iter() {
            let err = |problem: BatchProblem| BatchError {
                command: cmd_idx,
                problem,
            };
            match record {
                CommandRecord::Create {
                    id,
                    kind,
                    parent,
                    after,
                } => {
                    if id <= batch_mark {
                        return Err(err(BatchProblem::IdNotAboveMark {
                            id,
                            mark: batch_mark,
                        }));
                    }
                    // Motion definition part (`Create` with no parent or parented under a motion part).
                    if let Some(part) = MotionPart::from_type_key(kind) {
                        let parent_is_motion_def = match parent {
                            None => true,
                            Some(ObjectRef::Id(pid)) => {
                                lookup_def(&batch_defs, pid).is_some()
                                    || self.motions.is_definition_id(pid)
                            }
                            Some(ObjectRef::Loaded(_)) => false,
                        };
                        if parent_is_motion_def {
                            batch_mark = id;
                            batch_defs.push((id, kind, part));
                            continue;
                        }
                    }
                    let node_kind = classify_create_kind(kind).map_err(err)?;
                    let Some(parent_ref) = parent else {
                        return Err(err(BatchProblem::ParentMissing));
                    };
                    let (parent_existing, _, parent_kind, parent_is_new) =
                        resolve_existing_or_new(parent_ref, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    if matches!(
                        kind,
                        TYPE_SCRIPT_INPUT_MODEL3D | TYPE_SCRIPT_INPUT_MATERIAL3D
                    ) && parent_kind != NodeKind::Scene3d
                    {
                        return Err(err(BatchProblem::RefusedKind {
                            kind,
                            reason: "3D model and material inputs require a Scene3d parent",
                        }));
                    }
                    if node_kind == NodeKind::Scene3dEventSlot
                        && !matches!(
                            parent_kind,
                            NodeKind::Scene3d
                                | NodeKind::ScriptedDrawable
                                | NodeKind::ScriptedLayout
                        )
                    {
                        return Err(err(BatchProblem::RefusedKind {
                            kind,
                            reason: "Scene3dEventSlot requires a Scene3d or script parent",
                        }));
                    }
                    if node_kind.is_layout_box() {
                        if !parent_kind.is_layout_box() {
                            return Err(err(BatchProblem::ParentNotLayoutBox(parent_ref)));
                        }
                        box_count = box_count.saturating_add(1);
                    } else if !parent_is_new
                        && !matches!(
                            node_kind,
                            NodeKind::PropertyTransition
                                | NodeKind::LiveStep
                                | NodeKind::LiveStepUnit
                                | NodeKind::LiveFlight
                                | NodeKind::ScrollPhysics
                                | NodeKind::ScriptedTransition
                                | NodeKind::ScriptedInterpolator
                                | NodeKind::ShaderEffect
                                | NodeKind::ShaderPaint
                        )
                        && !(parent_existing == Some(NodeIdx::ROOT)
                            && matches!(
                                node_kind,
                                NodeKind::Text
                                    | NodeKind::TextInput
                                    | NodeKind::Image
                                    | NodeKind::Video
                                    | NodeKind::ScriptedLayout
                            ))
                    {
                        return Err(err(BatchProblem::ParentNotNew(parent_ref)));
                    }
                    if let Some(after_ref) = after {
                        let (after_existing, _, _, after_is_new) =
                            resolve_existing_or_new(after_ref, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        let same_parent = if after_is_new {
                            match after_ref {
                                ObjectRef::Id(aid) => lookup_created(&batch_created, aid)
                                    .is_some_and(|(_, _, ap)| ap == parent_ref),
                                ObjectRef::Loaded(_) => false,
                            }
                        } else if let Some(after_idx) = after_existing {
                            if let Some(&moved_p) = moved_parents.get(&after_idx) {
                                moved_p == parent_ref
                            } else {
                                parent_existing == Some(self.tree.parent(after_idx))
                            }
                        } else {
                            false
                        };
                        if !same_parent {
                            return Err(err(BatchProblem::AfterNotChild {
                                after: after_ref,
                                parent: parent_ref,
                            }));
                        }
                    }
                    batch_mark = id;
                    batch_created.push((id, kind, node_kind, parent_ref));
                }
                CommandRecord::Set {
                    object,
                    property,
                    value,
                } => {
                    if let ObjectRef::Id(cid) = object
                        && (lookup_def(&batch_defs, cid).is_some()
                            || self.motions.is_definition_id(cid))
                    {
                        if let BorrowedValue::Number(v) = value
                            && !v.is_finite()
                        {
                            return Err(err(BatchProblem::NotFinite { property }));
                        }
                        continue;
                    }
                    let (_, tk, _, _) =
                        resolve_existing_or_new(object, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    if property == PROP_PARENT_ID {
                        return Err(err(BatchProblem::ParentIdNotSettable));
                    }
                    validate_property_value(tk, property, &value).map_err(err)?;
                    if let BorrowedValue::Number(v) = value
                        && !v.is_finite()
                    {
                        return Err(err(BatchProblem::NotFinite { property }));
                    }
                    if let BorrowedValue::Id(target_ref) = value {
                        let is_motion_def = match target_ref {
                            ObjectRef::Id(cid) => {
                                lookup_def(&batch_defs, cid).is_some()
                                    || self.motions.is_definition_id(cid)
                            }
                            ObjectRef::Loaded(_) => false,
                        };
                        if !is_motion_def {
                            let _ =
                                resolve_existing_or_new(target_ref, &batch_created, &dropped_roots)
                                    .map_err(err)?;
                        }
                    }
                }
                CommandRecord::Drop { element, exit } => {
                    if let Some((def_ref, targets)) = exit {
                        let valid_def = match def_ref {
                            ObjectRef::Id(cid) => {
                                lookup_def(&batch_defs, cid).is_some_and(|(_, p)| {
                                    matches!(p, MotionPart::Animation | MotionPart::StateMachine)
                                }) || self.motions.is_playable_definition(cid)
                            }
                            ObjectRef::Loaded(_) => false,
                        };
                        if !valid_def {
                            return Err(err(BatchProblem::NoSuchObject(def_ref)));
                        }
                        for target in targets.iter().flatten() {
                            let _ = resolve_existing_or_new(target, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        }
                    }
                    if let ObjectRef::Id(id) = element
                        && lookup_created(&batch_created, id).is_some()
                    {
                        return Err(err(BatchProblem::DropNewObject(element)));
                    }
                    let Some(idx) = self.resolve_ref(element) else {
                        return Err(err(BatchProblem::NoSuchObject(element)));
                    };
                    if idx == NodeIdx::ROOT {
                        return Err(err(BatchProblem::DropRoot));
                    }
                    if dropped_set.contains(&idx) {
                        return Err(err(BatchProblem::DropTwice(element)));
                    }
                    if let Some(outer) = is_dropped(idx, &dropped_roots) {
                        return Err(err(BatchProblem::DropInsideDrop { outer }));
                    }
                    let kind = self.tree.kind(idx);
                    let droppable_record = exit.is_none()
                        && matches!(
                            kind,
                            NodeKind::LiveFlight
                                | NodeKind::LiveStep
                                | NodeKind::LiveStepUnit
                                | NodeKind::ShaderEffect
                                | NodeKind::ShaderPaint
                        );
                    if !kind.is_layout_box() && !droppable_record {
                        return Err(err(BatchProblem::DropNotLayoutBox(element)));
                    }
                    dropped_set.insert(idx);
                    if exit.is_none() {
                        dropped_roots.push((idx, element));
                    }
                }
                CommandRecord::Move { id, parent, after } => {
                    if let ObjectRef::Id(cid) = id
                        && lookup_created(&batch_created, cid).is_some()
                    {
                        return Err(err(BatchProblem::MoveNewObject(id)));
                    }
                    let Some(idx) = self.resolve_ref(id) else {
                        return Err(err(BatchProblem::NoSuchObject(id)));
                    };
                    if is_dropped(idx, &dropped_roots).is_some() {
                        return Err(err(BatchProblem::BeingDropped(id)));
                    }
                    if idx == NodeIdx::ROOT {
                        return Err(err(BatchProblem::MoveRoot));
                    }
                    if !self.tree.kind(idx).is_layout_box() {
                        return Err(err(BatchProblem::MoveNotLayoutBox(id)));
                    }
                    if moved_parents.contains_key(&idx) {
                        return Err(err(BatchProblem::MoveTwice(id)));
                    }
                    let (parent_existing, _, parent_kind, _) =
                        resolve_existing_or_new(parent, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    if !parent_kind.is_layout_box() {
                        return Err(err(BatchProblem::ParentNotLayoutBox(parent)));
                    }
                    // Cycle check: cannot move `id` under itself or its own descendants.
                    if let Some(p_idx) = parent_existing
                        && self.tree.is_ancestor_or_self(idx, p_idx)
                    {
                        return Err(err(BatchProblem::MoveUnderItself(id)));
                    }
                    if let Some(after_ref) = after {
                        let (after_existing, _, _, after_is_new) =
                            resolve_existing_or_new(after_ref, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        let same_parent = if after_is_new {
                            match after_ref {
                                ObjectRef::Id(aid) => lookup_created(&batch_created, aid)
                                    .is_some_and(|(_, _, ap)| ap == parent),
                                ObjectRef::Loaded(_) => false,
                            }
                        } else if let Some(after_idx) = after_existing {
                            if let Some(&moved_p) = moved_parents.get(&after_idx) {
                                moved_p == parent
                            } else {
                                parent_existing == Some(self.tree.parent(after_idx))
                            }
                        } else {
                            false
                        };
                        if !same_parent {
                            return Err(err(BatchProblem::AfterNotChild {
                                after: after_ref,
                                parent,
                            }));
                        }
                    }
                    moved_parents.insert(idx, parent);
                }
                CommandRecord::Play {
                    motion,
                    definition,
                    targets,
                } => {
                    if motion <= batch_mark {
                        return Err(err(BatchProblem::IdNotAboveMark {
                            id: motion,
                            mark: batch_mark,
                        }));
                    }
                    let valid_def = match definition {
                        ObjectRef::Id(cid) => {
                            lookup_def(&batch_defs, cid).is_some_and(|(_, p)| {
                                matches!(p, MotionPart::Animation | MotionPart::StateMachine)
                            }) || self.motions.is_playable_definition(cid)
                        }
                        ObjectRef::Loaded(_) => false,
                    };
                    if !valid_def {
                        return Err(err(BatchProblem::NoSuchObject(definition)));
                    }
                    for target in targets.iter().flatten() {
                        if let ObjectRef::Id(cid) = target
                            && (lookup_def(&batch_defs, cid)
                                .is_some_and(|(_, p)| p == MotionPart::Event)
                                || self.motions.is_event_definition(cid))
                        {
                            continue;
                        }
                        let _ = resolve_existing_or_new(target, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    }
                    batch_mark = motion;
                    batch_motions.insert(motion);
                }
                CommandRecord::PlayFollow {
                    motion,
                    definition,
                    targets,
                    source,
                } => {
                    if motion <= batch_mark {
                        return Err(err(BatchProblem::IdNotAboveMark {
                            id: motion,
                            mark: batch_mark,
                        }));
                    }
                    let valid_def = match definition {
                        ObjectRef::Id(cid) => {
                            lookup_def(&batch_defs, cid)
                                .is_some_and(|(_, p)| p == MotionPart::Animation)
                                || self.motions.is_playable_definition(cid)
                        }
                        ObjectRef::Loaded(_) => false,
                    };
                    if !valid_def {
                        return Err(err(BatchProblem::NoSuchObject(definition)));
                    }
                    if let Some(src) = source {
                        let _ = resolve_existing_or_new(src, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    }
                    for target in targets.iter().flatten() {
                        if let ObjectRef::Id(cid) = target
                            && (lookup_def(&batch_defs, cid)
                                .is_some_and(|(_, p)| p == MotionPart::Event)
                                || self.motions.is_event_definition(cid))
                        {
                            continue;
                        }
                        let _ = resolve_existing_or_new(target, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    }
                    batch_mark = motion;
                    batch_motions.insert(motion);
                }
                CommandRecord::BindSource { motion, source } => {
                    if !batch_motions.contains(&motion) && !self.motions.is_active_motion(motion) {
                        return Err(err(BatchProblem::NoSuchObject(ObjectRef::Id(motion))));
                    }
                    if let Some(src) = source {
                        let _ = resolve_existing_or_new(src, &batch_created, &dropped_roots)
                            .map_err(err)?;
                    }
                }
                CommandRecord::End { motion } => {
                    if !batch_motions.remove(&motion) && !self.motions.is_active_motion(motion) {
                        return Err(err(BatchProblem::NoSuchObject(ObjectRef::Id(motion))));
                    }
                }
                CommandRecord::Bind { motion, object, .. } => {
                    if !batch_motions.contains(&motion) && !self.motions.is_active_motion(motion) {
                        return Err(err(BatchProblem::NoSuchObject(ObjectRef::Id(motion))));
                    }
                    let _ = resolve_existing_or_new(object, &batch_created, &dropped_roots)
                        .map_err(err)?;
                }
                CommandRecord::Input { motion, value, .. } => {
                    if !batch_motions.contains(&motion) && !self.motions.is_active_motion(motion) {
                        return Err(err(BatchProblem::NoSuchObject(ObjectRef::Id(motion))));
                    }
                    if let BorrowedValue::Number(v) = value
                        && !v.is_finite()
                    {
                        return Err(err(BatchProblem::NotFinite { property: 0 }));
                    }
                }
                CommandRecord::Fire { motion, .. } => {
                    if !batch_motions.contains(&motion) && !self.motions.is_active_motion(motion) {
                        return Err(err(BatchProblem::NoSuchObject(ObjectRef::Id(motion))));
                    }
                }
                CommandRecord::Sleep { ids, .. } => {
                    for target in ids.iter() {
                        if let ObjectRef::Id(cid) = target
                            && (batch_motions.contains(&cid) || self.motions.is_active_motion(cid))
                        {
                            continue;
                        }
                        let (existing, _, kind, _) =
                            resolve_existing_or_new(target, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        if existing == Some(NodeIdx::ROOT) {
                            return Err(err(BatchProblem::SleepRoot));
                        }
                        if !kind.is_layout_box() {
                            return Err(err(BatchProblem::SleepNotLayoutBox(target)));
                        }
                    }
                }
                CommandRecord::BeginFlights { flights } => {
                    for f in flights.iter() {
                        let (_, rec_tk, _, _) =
                            resolve_existing_or_new(f.record, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        if rec_tk != TYPE_LIVE_FLIGHT {
                            return Err(err(BatchProblem::InvalidFlight(f.record)));
                        }
                        let _ = resolve_existing_or_new(f.element, &batch_created, &dropped_roots)
                            .map_err(err)?;
                        let _ = resolve_existing_or_new(f.from, &batch_created, &dropped_roots)
                            .map_err(err)?;
                        let _ = resolve_existing_or_new(f.to, &batch_created, &dropped_roots)
                            .map_err(err)?;
                        let _ = resolve_existing_or_new(f.anchor, &batch_created, &dropped_roots)
                            .map_err(err)?;
                        if let Some(fr) = f.from_row_root {
                            let _ = resolve_existing_or_new(fr, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        }
                        if let Some(tr) = f.to_row_root {
                            let _ = resolve_existing_or_new(tr, &batch_created, &dropped_roots)
                                .map_err(err)?;
                        }
                    }
                }
                CommandRecord::EndFlights => {}
            }
        }

        Ok((batch_created.len(), box_count))
    }

    fn apply_validated_stream(
        &mut self,
        stream: &CommandStream<'_>,
        create_count: usize,
        box_count: usize,
    ) -> BatchReceipt {
        let mut receipt = BatchReceipt::default();
        if create_count > 16 {
            self.tree.reserve(create_count);
            self.transforms.reserve(create_count);
            self.id_to_node.reserve(create_count);
            receipt.created.reserve(create_count);
        }
        if box_count > 16 {
            self.layout.reserve_boxes(box_count, create_count);
        }
        self.newly_created_epoch = self.newly_created_epoch.wrapping_add(1);
        if self.newly_created_epoch == 0 {
            self.newly_created_stamp.fill(0);
            self.newly_created_epoch = 1;
        }
        let batch_epoch = self.newly_created_epoch;

        for (_, record) in stream.iter() {
            match record {
                CommandRecord::Create {
                    id,
                    kind,
                    parent,
                    after,
                } => {
                    let parent_def_id = match parent {
                        None => Some(None),
                        Some(ObjectRef::Id(pid)) if self.motions.is_definition_id(pid) => {
                            Some(Some(pid))
                        }
                        _ => None,
                    };
                    if let Some(part) = MotionPart::from_type_key(kind)
                        && let Some(pdef) = parent_def_id
                    {
                        self.motions.create_part(id, part, pdef);
                        if id > self.id_mark {
                            self.id_mark = id;
                        }
                        receipt.created.push(id);
                        continue;
                    }
                    let Some(parent_idx) = parent.and_then(|p| self.resolve_ref(p)) else {
                        continue;
                    };
                    let after_idx = after.and_then(|a| self.resolve_ref(a));
                    let node_kind = NodeKind::from_schema_type_key(kind).unwrap_or(NodeKind::Other);
                    let stacking_ctx = self.tree.stacking_ctx(parent_idx);
                    let node_id = self.tree.create_node(
                        parent_idx,
                        after_idx,
                        node_kind,
                        kind,
                        id,
                        stacking_ctx,
                    );
                    self.transforms.ensure_and_reset_slot(node_id.idx);
                    match node_kind {
                        NodeKind::Box => {
                            let box_id = self.layout.alloc_box(node_id.idx, CssRole::Box);
                            self.tree.set_payload(node_id.idx, box_id.0);
                            if self.tree.kind(parent_idx).is_layout_box() {
                                self.layout
                                    .mark_children_dirty(BoxId(self.tree.payload(parent_idx)));
                            }
                        }
                        NodeKind::CssStyle => {
                            if self.tree.kind(parent_idx).is_layout_box() {
                                let owner_box = BoxId(self.tree.payload(parent_idx));
                                self.layout.attach_css_style(owner_box);
                                self.tree.set_payload(node_id.idx, owner_box.0);
                                let mut ch = self.tree.first_child(parent_idx);
                                while ch.is_some() {
                                    if self.tree.kind(ch) == NodeKind::Text {
                                        self.texts
                                            .set_css_owned(TextId(self.tree.payload(ch)), true);
                                        self.layout.mark_leaf_dirty(ch);
                                    }
                                    ch = self.tree.next_sibling(ch);
                                }
                            }
                        }
                        NodeKind::LayoutStyle => {
                            if self.tree.kind(parent_idx).is_layout_box() {
                                let owner_box = BoxId(self.tree.payload(parent_idx));
                                self.tree.set_payload(node_id.idx, owner_box.0);
                            }
                        }
                        NodeKind::Shape => {
                            let shape_id = self.shapes.alloc_shape(node_id.idx);
                            self.tree.set_payload(node_id.idx, shape_id.0);
                        }
                        NodeKind::Path => {
                            if let Some(owner_shape) =
                                ShapeTable::find_enclosing_shape(&self.tree, parent_idx)
                                && let Some(path_kind) = PathKind::from_type_key(kind)
                            {
                                let path_id =
                                    self.shapes.alloc_path(owner_shape, node_id.idx, path_kind);
                                self.tree.set_payload(node_id.idx, path_id.0);
                            }
                        }
                        NodeKind::Paint => {
                            if let Some((owner, owner_node)) =
                                ShapeTable::find_paint_owner(&self.tree, parent_idx)
                            {
                                let paint_kind = match kind {
                                    TYPE_STROKE => PaintKind::Stroke {
                                        thickness: 1.0,
                                        cap: StrokeCap::Butt,
                                        join: StrokeJoin::Miter,
                                        transform_affects_stroke: true,
                                    },
                                    TYPE_FILL => PaintKind::Fill {
                                        fill_rule: FillRule::NonZero,
                                    },
                                    _ => PaintKind::Fill {
                                        fill_rule: FillRule::NonZero,
                                    },
                                };
                                let paint_id = self.shapes.alloc_paint(
                                    owner,
                                    owner_node,
                                    node_id.idx,
                                    paint_kind,
                                );
                                match owner {
                                    PaintOwner::TextStyle(style_id) => {
                                        self.texts.attach_style_paint(style_id, paint_id);
                                    }
                                    PaintOwner::Box(box_id) => {
                                        self.layout.attach_box_paint(box_id, paint_id);
                                        if let Some(flags) =
                                            self.tree.flags.get_mut(owner_node.as_usize())
                                        {
                                            flags.insert(NodeFlags::HAS_BOX_PAINT);
                                        }
                                    }
                                    PaintOwner::Shape(_) | PaintOwner::Detached => {}
                                }
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::PaintColor => {
                            if self.tree.kind(parent_idx) == NodeKind::Paint {
                                self.tree
                                    .set_payload(node_id.idx, self.tree.payload(parent_idx));
                            }
                        }
                        NodeKind::Gradient => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes
                                    .attach_gradient(paint_id, kind == TYPE_RADIAL_GRADIENT);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::GradientStop => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.add_gradient_stop(paint_id, node_id.idx);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::Feather => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.attach_feather(paint_id);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::TrimPath => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.attach_trim(paint_id);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::DashPath => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.attach_dash_path(paint_id);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::Dash => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.add_dash(paint_id, node_id.idx);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::BoxBorder => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.attach_box_border(paint_id);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::BoxGradient => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.shapes.attach_box_gradient(paint_id);
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::BoxShadow => {
                            if let Some(paint_id) =
                                ShapeTable::find_enclosing_paint(&self.tree, parent_idx)
                            {
                                self.tree.set_payload(node_id.idx, paint_id.0);
                            }
                        }
                        NodeKind::Clip => {
                            let clip_id = self.draw_order.alloc_clip(node_id.idx, parent_idx);
                            self.tree.set_payload(node_id.idx, clip_id);
                        }
                        NodeKind::TextDecoration => {
                            if let Some(owner_style) =
                                TextTable::find_enclosing_style(&self.tree, parent_idx)
                            {
                                self.tree.set_payload(node_id.idx, owner_style.0);
                            }
                        }
                        NodeKind::TextCssText => {
                            if let Some(owner_style) =
                                TextTable::find_enclosing_style(&self.tree, parent_idx)
                            {
                                self.tree.set_payload(node_id.idx, owner_style.0);
                                if let Some(owner_text) =
                                    self.texts.attach_style_css_text(owner_style)
                                    && let Some(text_node) =
                                        self.texts.text(owner_text).map(|t| t.node)
                                {
                                    self.layout.mark_leaf_dirty(text_node);
                                }
                            }
                        }
                        NodeKind::TextModifierGroup => {
                            if let Some(owner_text) =
                                TextTable::find_enclosing_text(&self.tree, parent_idx)
                            {
                                let gid = self.texts.alloc_modifier_group(owner_text, node_id.idx);
                                self.tree.set_payload(node_id.idx, gid);
                            }
                        }
                        NodeKind::TextModifierRange => {
                            let mut cursor = parent_idx;
                            while cursor.is_some()
                                && self.tree.kind(cursor) != NodeKind::TextModifierGroup
                            {
                                cursor = self.tree.parent(cursor);
                            }
                            if cursor.is_some() {
                                let owner_group = self.tree.payload(cursor);
                                let rid = self.texts.alloc_modifier_range(owner_group, node_id.idx);
                                self.tree.set_payload(node_id.idx, rid);
                            }
                        }
                        NodeKind::Text => {
                            let text_id = self.texts.alloc_text(node_id.idx);
                            self.tree.set_payload(node_id.idx, text_id.0);
                            self.layout.alloc_leaf(node_id.idx);
                            if self.tree.kind(parent_idx).is_layout_box() {
                                let parent_box = BoxId(self.tree.payload(parent_idx));
                                if self.layout.has_css_style(parent_box) {
                                    self.texts.set_css_owned(text_id, true);
                                }
                                self.layout.mark_children_dirty(parent_box);
                            }
                        }
                        NodeKind::TextStyle => {
                            if let Some(owner_text) =
                                TextTable::find_enclosing_text(&self.tree, parent_idx)
                            {
                                let style_id = self.texts.alloc_style(owner_text, node_id.idx);
                                self.tree.set_payload(node_id.idx, style_id.0);
                                if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node)
                                {
                                    self.layout.mark_leaf_dirty(text_node);
                                }
                            } else if self.tree.kind(parent_idx) == NodeKind::TextInput {
                                let style_id = self.texts.alloc_style(TextId::NONE, node_id.idx);
                                self.tree.set_payload(node_id.idx, style_id.0);
                            }
                        }
                        NodeKind::TextRun => {
                            if let Some(owner_text) =
                                TextTable::find_enclosing_text(&self.tree, parent_idx)
                            {
                                let run_id = self.texts.alloc_run(owner_text, node_id.idx);
                                self.tree.set_payload(node_id.idx, run_id.0);
                                if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node)
                                {
                                    self.layout.mark_leaf_dirty(text_node);
                                }
                            }
                        }
                        NodeKind::TextStyleAxis => {
                            if let Some(owner_style) =
                                TextTable::find_enclosing_style(&self.tree, parent_idx)
                            {
                                let axis_id = self.texts.alloc_axis(owner_style, node_id.idx);
                                self.tree.set_payload(node_id.idx, axis_id);
                            }
                        }
                        NodeKind::TextStyleFeature => {
                            if let Some(owner_style) =
                                TextTable::find_enclosing_style(&self.tree, parent_idx)
                            {
                                let feat_id = self.texts.alloc_feature(owner_style, node_id.idx);
                                self.tree.set_payload(node_id.idx, feat_id);
                            }
                        }
                        NodeKind::Image => {
                            let image_id = self.media.alloc_image(node_id.idx);
                            self.tree.set_payload(node_id.idx, image_id.0);
                        }
                        NodeKind::Video => {
                            let video_id = self.videos.alloc_video(node_id.idx);
                            self.tree.set_payload(node_id.idx, video_id.0);
                        }
                        NodeKind::LayoutParticipant => {
                            if matches!(
                                self.tree.kind(parent_idx),
                                NodeKind::Image | NodeKind::Video
                            ) {
                                self.layout.alloc_leaf(parent_idx);
                                let gp = self.tree.parent(parent_idx);
                                if gp.is_some() && self.tree.kind(gp).is_layout_box() {
                                    self.layout
                                        .mark_children_dirty(BoxId(self.tree.payload(gp)));
                                }
                            }
                        }
                        NodeKind::ScriptedDrawable
                        | NodeKind::ScriptedLayout
                        | NodeKind::ScriptedPathEffect
                        | NodeKind::ScriptedTransition
                        | NodeKind::ScriptedInterpolator => {
                            let protocol = match node_kind {
                                NodeKind::ScriptedLayout => ScriptProtocol::Layout,
                                NodeKind::ScriptedPathEffect => ScriptProtocol::PathEffect,
                                NodeKind::ScriptedTransition => ScriptProtocol::TransitionCondition,
                                NodeKind::ScriptedInterpolator => ScriptProtocol::Interpolator,
                                _ => ScriptProtocol::Drawable,
                            };
                            let script_id = self.scripts.alloc_script_with_object(
                                node_id.idx,
                                Some(ObjectRef::Id(id)),
                                protocol,
                            );
                            self.tree.set_payload(node_id.idx, script_id.0);
                            if node_kind == NodeKind::ScriptedLayout {
                                self.layout.alloc_leaf(node_id.idx);
                                if self.tree.kind(parent_idx).is_layout_box() {
                                    self.layout
                                        .mark_children_dirty(BoxId(self.tree.payload(parent_idx)));
                                }
                            }
                        }
                        NodeKind::ScriptInput => {
                            let initial = match kind {
                                TYPE_SCRIPT_INPUT_BOOLEAN => ScriptInputValue::Bool(false),
                                TYPE_SCRIPT_INPUT_STRING => ScriptInputValue::String(String::new()),
                                TYPE_SCRIPT_INPUT_COLOR => ScriptInputValue::Color(0xFF1D_1D1D),
                                TYPE_SCRIPT_INPUT_ARTBOARD => ScriptInputValue::Artboard(None),
                                TYPE_SCRIPT_INPUT_IMAGE => ScriptInputValue::Image(None),
                                TYPE_SCRIPT_INPUT_VIDEO => ScriptInputValue::Video(None),
                                TYPE_SCRIPT_INPUT_MODEL3D => ScriptInputValue::Model3d(None),
                                TYPE_SCRIPT_INPUT_MATERIAL3D => ScriptInputValue::Material3d(None),
                                TYPE_SCRIPT_INPUT_TRIGGER => ScriptInputValue::Trigger(0),
                                _ => ScriptInputValue::Number(0.0),
                            };
                            if self.tree.kind(parent_idx) == NodeKind::Scene3d {
                                let owner = Scene3dId(self.tree.payload(parent_idx));
                                let slot_id = self.scene3d.alloc_input_slot(owner, initial);
                                self.tree.set_payload(node_id.idx, slot_id);
                            } else if matches!(
                                self.tree.kind(parent_idx),
                                NodeKind::ScriptedDrawable
                                    | NodeKind::ScriptedLayout
                                    | NodeKind::ScriptedPathEffect
                                    | NodeKind::ScriptedTransition
                                    | NodeKind::ScriptedInterpolator
                            ) {
                                let owner_script = ScriptId(self.tree.payload(parent_idx));
                                let slot_id = self.scripts.alloc_input_slot(owner_script, initial);
                                self.tree.set_payload(node_id.idx, slot_id);
                            } else {
                                self.tree.set_payload(node_id.idx, u32::MAX);
                            }
                        }
                        NodeKind::ShaderDrawable
                        | NodeKind::ShaderEffect
                        | NodeKind::ShaderPaint => {
                            let role = match node_kind {
                                NodeKind::ShaderEffect => ShaderNodeRole::Effect,
                                NodeKind::ShaderPaint => ShaderNodeRole::Paint,
                                _ => ShaderNodeRole::Surface,
                            };
                            let owner_node = if role == ShaderNodeRole::Surface {
                                NodeIdx::NONE
                            } else {
                                parent_idx
                            };
                            let sid = self.shaders.alloc_shader(node_id.idx, owner_node, role);
                            self.tree.set_payload(node_id.idx, sid.0);
                            if role == ShaderNodeRole::Effect {
                                self.draw_order
                                    .mark_dirty(self.tree.stacking_ctx(parent_idx));
                            } else if role == ShaderNodeRole::Paint {
                                if self.tree.kind(parent_idx) == NodeKind::Box
                                    && let Some(flags) =
                                        self.tree.flags.get_mut(parent_idx.as_usize())
                                {
                                    flags.insert(NodeFlags::HAS_BOX_PAINT);
                                }
                                self.sync_text_shader_separate_glyphs(parent_idx);
                                self.draw_order
                                    .mark_dirty(self.tree.stacking_ctx(parent_idx));
                            }
                        }
                        NodeKind::ShaderInput => {
                            let owner_shader = if matches!(
                                self.tree.kind(parent_idx),
                                NodeKind::ShaderDrawable
                                    | NodeKind::ShaderEffect
                                    | NodeKind::ShaderPaint
                            ) {
                                ShaderId(self.tree.payload(parent_idx))
                            } else {
                                ShaderId::NONE
                            };
                            if owner_shader.is_some() {
                                let initial = match kind {
                                    TYPE_SHADER_INPUT_VEC2 => ShaderInputSlotValue::Vec2([0.0; 2]),
                                    TYPE_SHADER_INPUT_VEC3 => ShaderInputSlotValue::Vec3([0.0; 3]),
                                    TYPE_SHADER_INPUT_VEC4 => ShaderInputSlotValue::Vec4([0.0; 4]),
                                    TYPE_SHADER_INPUT_COLOR => {
                                        ShaderInputSlotValue::Color(0xFFFF_FFFF)
                                    }
                                    TYPE_SHADER_INPUT_BOOL => ShaderInputSlotValue::Bool(false),
                                    TYPE_SHADER_INPUT_INT => ShaderInputSlotValue::Int(0),
                                    TYPE_SHADER_INPUT_IMAGE => {
                                        ShaderInputSlotValue::ImageAsset(None)
                                    }
                                    TYPE_SHADER_INPUT_VIDEO => {
                                        ShaderInputSlotValue::VideoAsset(None)
                                    }
                                    _ => ShaderInputSlotValue::Float(0.0),
                                };
                                let video_id = if kind == TYPE_SHADER_INPUT_VIDEO {
                                    let vid = self.videos.alloc_video(node_id.idx);
                                    self.videos.configure_shader_input_video(vid);
                                    Some(vid)
                                } else {
                                    None
                                };
                                let slot_id =
                                    self.shaders
                                        .alloc_input_slot(owner_shader, initial, video_id);
                                self.tree.set_payload(node_id.idx, slot_id);
                            } else {
                                self.tree.set_payload(node_id.idx, u32::MAX);
                            }
                        }
                        NodeKind::ShaderPass => {
                            let owner_shader = if matches!(
                                self.tree.kind(parent_idx),
                                NodeKind::ShaderDrawable
                                    | NodeKind::ShaderEffect
                                    | NodeKind::ShaderPaint
                            ) {
                                ShaderId(self.tree.payload(parent_idx))
                            } else {
                                ShaderId::NONE
                            };
                            if owner_shader.is_some() {
                                let pass_id = self.shaders.alloc_pass(node_id.idx, owner_shader);
                                self.tree.set_payload(node_id.idx, pass_id);
                            } else {
                                self.tree.set_payload(node_id.idx, u32::MAX);
                            }
                        }
                        NodeKind::Model3d => {
                            let mid = self.models.alloc_model(node_id.idx);
                            self.tree.set_payload(node_id.idx, mid.0);
                        }
                        NodeKind::Scene3d => {
                            let sid = self
                                .scene3d
                                .alloc_scene3d(node_id.idx, Some(ObjectRef::Id(id)));
                            self.tree.set_payload(node_id.idx, sid.0);
                        }
                        NodeKind::Scene3dEventSlot => {
                            let parent_kind = self.tree.kind(parent_idx);
                            if parent_kind == NodeKind::Scene3d {
                                let owner = Scene3dId(self.tree.payload(parent_idx));
                                let slot_id = self.scene3d.alloc_event_slot(owner);
                                self.tree.set_payload(node_id.idx, slot_id);
                            } else if matches!(
                                parent_kind,
                                NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout
                            ) {
                                let owner = ScriptId(self.tree.payload(parent_idx));
                                let slot_id = self.scripts.alloc_event_slot(owner);
                                self.tree
                                    .set_payload(node_id.idx, SCRIPT_EVENT_SLOT_TAG | slot_id);
                            } else {
                                self.tree.set_payload(node_id.idx, u32::MAX);
                            }
                        }
                        NodeKind::ScrollConstraint => {
                            let mut cursor = parent_idx;
                            while cursor.is_some() && !self.tree.kind(cursor).is_layout_box() {
                                cursor = self.tree.parent(cursor);
                            }
                            if cursor.is_some() {
                                let owner_box = BoxId(self.tree.payload(cursor));
                                let scroll_id =
                                    self.scrolls.alloc_scroll(node_id.idx, owner_box, cursor);
                                self.tree.set_payload(node_id.idx, scroll_id.0);
                                if let Some(flags) = self.tree.flags.get_mut(cursor.as_usize()) {
                                    flags.insert(NodeFlags::HAS_SCROLL);
                                }
                                self.layout.mark_style_dirty(owner_box);
                                let vp_parent = self.tree.parent(cursor);
                                if vp_parent.is_some() && self.tree.kind(vp_parent).is_layout_box()
                                {
                                    self.layout
                                        .mark_style_dirty(BoxId(self.tree.payload(vp_parent)));
                                }
                            }
                        }
                        NodeKind::ScrollPhysics => {
                            let mut cursor = parent_idx;
                            let mut found_scroll = None;
                            while cursor.is_some() {
                                if self.tree.kind(cursor) == NodeKind::ScrollConstraint {
                                    found_scroll = Some(ScrollId(self.tree.payload(cursor)));
                                    break;
                                }
                                if let Some(sid) = self.scrolls.scroll_for_node(cursor) {
                                    found_scroll = Some(sid);
                                    break;
                                }
                                cursor = self.tree.parent(cursor);
                            }
                            let physics = if kind == TYPE_ELASTIC_SCROLL_PHYSICS {
                                ScrollPhysicsKind::Elastic {
                                    friction: 8.0,
                                    speed_multiplier: 1.0,
                                    elastic_factor: 0.66,
                                }
                            } else {
                                ScrollPhysicsKind::Clamped
                            };
                            self.scrolls
                                .register_physics_node(node_id.idx, physics, found_scroll);
                            if let Some(sid) = found_scroll {
                                self.tree.set_payload(node_id.idx, sid.0);
                            }
                        }
                        NodeKind::DraggableConstraint => {
                            let drag_id = self.scrolls.alloc_drag(
                                node_id.idx,
                                parent_idx,
                                kind == TYPE_DRAG_SOURCE,
                            );
                            self.tree.set_payload(node_id.idx, drag_id.0);
                            if let Some(flags) = self.tree.flags.get_mut(parent_idx.as_usize()) {
                                flags.insert(NodeFlags::HAS_DRAG);
                            }
                        }
                        NodeKind::TextInput => {
                            let ti_id = self.input.alloc_text_input(node_id.idx);
                            self.tree.set_payload(node_id.idx, ti_id.0);
                            self.layout.alloc_leaf(node_id.idx);
                            if let Some(flags) = self.tree.flags.get_mut(node_id.idx.as_usize()) {
                                flags.insert(NodeFlags::HAS_FOCUS);
                            }
                            if self.tree.kind(parent_idx).is_layout_box() {
                                self.layout
                                    .mark_children_dirty(BoxId(self.tree.payload(parent_idx)));
                            }
                        }
                        NodeKind::ComponentOrigin => {
                            self.tree.set_payload(node_id.idx, parent_idx.0);
                        }
                        NodeKind::FocusData => {
                            self.tree.set_payload(node_id.idx, parent_idx.0);
                            if let Some(flags) = self.tree.flags.get_mut(parent_idx.as_usize()) {
                                flags.insert(NodeFlags::HAS_FOCUS);
                            }
                        }
                        NodeKind::SemanticData => {
                            let sem_id = self.semantics.alloc_semantic(node_id.idx, parent_idx);
                            self.tree.set_payload(node_id.idx, sem_id.0);
                            if let Some(flags) = self.tree.flags.get_mut(parent_idx.as_usize()) {
                                flags.insert(NodeFlags::HAS_SEMANTICS);
                            }
                        }
                        NodeKind::Bone => {
                            let is_root = kind == TYPE_ROOT_BONE;
                            let parent_bone = self.rigs.bone_for_node(parent_idx);
                            let bone_id = self.rigs.alloc_bone(node_id.idx, is_root, parent_bone);
                            self.tree.set_payload(node_id.idx, bone_id.0);
                        }
                        NodeKind::Skin => {
                            let skin_id = self.rigs.alloc_skin(node_id.idx, parent_idx);
                            self.tree.set_payload(node_id.idx, skin_id.0);
                        }
                        NodeKind::Tendon => {
                            if self.tree.kind(parent_idx) == NodeKind::Skin {
                                let skin_id = SkinId(self.tree.payload(parent_idx));
                                let tendon_id = self.rigs.alloc_tendon(node_id.idx, skin_id);
                                self.tree.set_payload(node_id.idx, tendon_id.0);
                            }
                        }
                        NodeKind::Weight => {
                            let wid = self.rigs.alloc_weight(node_id.idx, parent_idx);
                            self.tree.set_payload(node_id.idx, wid);
                        }
                        NodeKind::Constraint => {
                            let ckind = if kind == TYPE_IK_CONSTRAINT {
                                let owner_bone =
                                    self.rigs.bone_for_node(parent_idx).unwrap_or(BoneId::NONE);
                                ConstraintKind::Ik {
                                    owner_bone,
                                    parent_bone_count: 0,
                                    invert_direction: false,
                                }
                            } else {
                                ConstraintKind::Transform
                            };
                            let cid = self.rigs.alloc_constraint(node_id.idx, parent_idx, ckind);
                            self.tree.set_payload(node_id.idx, cid.0);
                        }
                        NodeKind::PathVertex => {
                            if self.tree.kind(parent_idx) == NodeKind::Path
                                && let Some(vkind) = VertexKind::from_type_key(kind)
                            {
                                let path_id = PathId(self.tree.payload(parent_idx));
                                let vid = self.shapes.alloc_vertex(path_id, node_id.idx, vkind);
                                self.tree.set_payload(node_id.idx, vid.0);
                            }
                        }
                        NodeKind::PropertyTransition => {
                            let pt_id = self.motions.alloc_property_transition(
                                node_id.idx,
                                parent_idx,
                                self.presentation_tick,
                            );
                            self.tree.set_payload(node_id.idx, pt_id);
                        }
                        NodeKind::LiveFlight => {
                            let fid = self.flights.alloc_flight_record(node_id.idx);
                            self.tree.set_payload(node_id.idx, fid);
                        }
                        NodeKind::LiveStep => {
                            let sid = self.flights.alloc_step(node_id.idx);
                            self.tree.set_payload(node_id.idx, sid);
                        }
                        NodeKind::LiveStepUnit => {
                            let uid = self.flights.alloc_unit(node_id.idx, parent_idx);
                            self.tree.set_payload(node_id.idx, uid);
                        }
                        _ => {}
                    }
                    self.id_to_node.insert(id, node_id);
                    if id > self.id_mark {
                        self.id_mark = id;
                    }
                    let ni = node_id.idx.as_usize();
                    if ni >= self.newly_created_stamp.len() {
                        self.newly_created_stamp.resize(ni + 1, 0);
                    }
                    self.newly_created_stamp[ni] = batch_epoch;
                    self.mark_stacking_ctx_dirty(stacking_ctx);
                    receipt.created.push(id);
                    receipt.structural_changed = true;
                }
                CommandRecord::Set {
                    object,
                    property,
                    value,
                } => {
                    if let ObjectRef::Id(cid) = object
                        && self.motions.is_definition_id(cid)
                    {
                        self.motions.set_part_property(cid, property, value);
                        receipt.written = receipt.written.saturating_add(1);
                        continue;
                    }
                    let Some(idx) = self.resolve_ref(object) else {
                        continue;
                    };
                    let changed = self.apply_property(idx, property, value);
                    let is_new = self
                        .newly_created_stamp
                        .get(idx.as_usize())
                        .copied()
                        .is_some_and(|e| e == batch_epoch);
                    if !is_new {
                        if changed {
                            receipt.written = receipt.written.saturating_add(1);
                        }
                        if property == PROP_LAYOUT_CLIP {
                            receipt.structural_changed = true;
                        }
                    }
                }
                CommandRecord::Drop { element, exit } => {
                    let Some(idx) = self.resolve_ref(element) else {
                        continue;
                    };
                    if let Some((ObjectRef::Id(def_cid), targets)) = exit {
                        if self.tree.kind(idx).is_layout_box() {
                            let box_id = BoxId(self.tree.payload(idx));
                            let parent_idx = self.tree.parent(idx);
                            let parent_box = (parent_idx.is_some()
                                && self.tree.kind(parent_idx).is_layout_box())
                            .then(|| BoxId(self.tree.payload(parent_idx)));
                            let (width_keyed, height_keyed) =
                                self.motions.animation_keys_size_axes(def_cid);
                            self.layout.enter_leaving(
                                idx,
                                box_id,
                                parent_box,
                                width_keyed,
                                height_keyed,
                            );
                        }
                        if let Some(flags) = self.tree.flags.get_mut(idx.as_usize()) {
                            flags.insert(NodeFlags::LEAVING);
                        }
                        let resolved: Vec<Option<NodeIdx>> = targets
                            .iter()
                            .map(|t| t.and_then(|r| self.resolve_ref(r)))
                            .collect();
                        let exit_motion_id = self.next_internal_motion_id;
                        self.next_internal_motion_id =
                            self.next_internal_motion_id.saturating_add(1);
                        self.motions
                            .play(exit_motion_id, def_cid, resolved, Some(idx));
                        receipt.structural_changed = true;
                        continue;
                    }
                    self.drop_node_subtree(idx, &mut receipt.dropped);
                    receipt.structural_changed = true;
                }
                CommandRecord::Move { id, parent, after } => {
                    let (Some(idx), Some(parent_idx)) =
                        (self.resolve_ref(id), self.resolve_ref(parent))
                    else {
                        continue;
                    };
                    let after_idx = after.and_then(|a| self.resolve_ref(a));
                    let old_parent = self.tree.parent(idx);
                    let old_ctx = self.tree.stacking_ctx(idx);
                    let new_ctx = self.tree.stacking_ctx(parent_idx);
                    self.flights
                        .note_node_moved(idx, &self.tree, &self.layout, &self.transforms);
                    if self.tree.move_node(idx, parent_idx, after_idx) {
                        if let Some(slot) = self.tree.stacking_ctx.get_mut(idx.as_usize()) {
                            *slot = new_ctx;
                        }
                        if self.tree.kind(idx) == NodeKind::Box {
                            if old_parent.is_some() && self.tree.kind(old_parent).is_layout_box() {
                                self.layout
                                    .mark_children_dirty(BoxId(self.tree.payload(old_parent)));
                            }
                            if self.tree.kind(parent_idx).is_layout_box() {
                                self.layout
                                    .mark_children_dirty(BoxId(self.tree.payload(parent_idx)));
                            }
                        }
                        self.mark_stacking_ctx_dirty(old_ctx);
                        self.mark_stacking_ctx_dirty(new_ctx);
                        receipt.moved.push(id);
                        receipt.structural_changed = true;
                    }
                }
                CommandRecord::Play {
                    motion,
                    definition,
                    targets,
                } => {
                    if let ObjectRef::Id(def_cid) = definition {
                        let resolved: Vec<Option<NodeIdx>> = targets
                            .iter()
                            .map(|t| t.and_then(|r| self.resolve_ref(r)))
                            .collect();
                        let event_targets: Vec<Option<usize>> = targets
                            .iter()
                            .map(|t| match t {
                                Some(ObjectRef::Id(cid)) => self.motions.resolve_event_def(cid),
                                _ => None,
                            })
                            .collect();
                        if self.motions.play_with_events(
                            motion,
                            def_cid,
                            resolved,
                            event_targets,
                            None,
                        ) {
                            if motion > self.id_mark {
                                self.id_mark = motion;
                            }
                            receipt.played.push(motion);
                        }
                    }
                }
                CommandRecord::PlayFollow {
                    motion,
                    definition,
                    targets,
                    source,
                } => {
                    if let ObjectRef::Id(def_cid) = definition {
                        let resolved: Vec<Option<NodeIdx>> = targets
                            .iter()
                            .map(|t| t.and_then(|r| self.resolve_ref(r)))
                            .collect();
                        let src_idx = source.and_then(|s| self.resolve_ref(s));
                        if self.motions.play_follow(motion, def_cid, resolved, src_idx) {
                            if motion > self.id_mark {
                                self.id_mark = motion;
                            }
                            receipt.played.push(motion);
                        }
                    }
                }
                CommandRecord::BindSource { motion, source } => {
                    let src_idx = source.and_then(|s| self.resolve_ref(s));
                    self.motions.bind_source(motion, src_idx);
                    receipt.written = receipt.written.saturating_add(1);
                }
                CommandRecord::End { motion } => {
                    if self.motions.end_motion(motion) {
                        receipt.ended.push(motion);
                    }
                }
                CommandRecord::Bind {
                    motion,
                    slot,
                    object,
                } => {
                    if let Some(idx) = self.resolve_ref(object) {
                        self.motions.bind_slot(motion, slot, idx);
                        receipt.written = receipt.written.saturating_add(1);
                    }
                }
                CommandRecord::Input {
                    motion,
                    input,
                    value,
                } => {
                    self.motions.set_input(motion, input, value);
                    receipt.written = receipt.written.saturating_add(1);
                }
                CommandRecord::Fire { motion, input } => {
                    self.motions.fire_trigger(motion, input);
                    receipt.written = receipt.written.saturating_add(1);
                }
                CommandRecord::Sleep { asleep, ids } => {
                    let mut any_node_slept = false;
                    for target in ids.iter() {
                        if let ObjectRef::Id(cid) = target
                            && self.motions.set_motion_sleep(cid, asleep)
                        {
                            receipt.written = receipt.written.saturating_add(1);
                            continue;
                        }
                        if let Some(idx) = self.resolve_ref(target) {
                            let ctx = self.tree.stacking_ctx(idx);
                            self.tree.set_sleep(idx, asleep);
                            if asleep {
                                any_node_slept = true;
                            }
                            self.mark_stacking_ctx_dirty(ctx);
                            let parent = self.tree.parent(idx);
                            if parent.is_some() && self.tree.kind(parent).is_layout_box() {
                                self.layout
                                    .mark_children_dirty(BoxId(self.tree.payload(parent)));
                            }
                            receipt.written = receipt.written.saturating_add(1);
                        }
                    }
                    if any_node_slept {
                        self.shaders.release_asleep_targets(&self.tree);
                        if self.scene3d.release_sleeping_targets(&self.tree) {
                            self.drain_scene3d_events_ordered();
                            self.revision = self.revision.saturating_add(1);
                        }
                        if self.scripts.release_sleeping_captures(&self.tree) {
                            self.revision = self.revision.saturating_add(1);
                        }
                    }
                }
                CommandRecord::BeginFlights { flights } => {
                    let mut resolved = Vec::with_capacity(flights.len());
                    for f in flights.iter() {
                        let (Some(rec_idx), Some(elem), Some(from), Some(to), Some(anchor)) = (
                            self.resolve_ref(f.record),
                            self.resolve_ref(f.element),
                            self.resolve_ref(f.from),
                            self.resolve_ref(f.to),
                            self.resolve_ref(f.anchor),
                        ) else {
                            continue;
                        };
                        resolved.push(ResolvedSurfaceFlight {
                            record_slot: self.tree.payload(rec_idx),
                            element: elem,
                            from,
                            to,
                            anchor,
                            from_row_root: f.from_row_root.and_then(|r| self.resolve_ref(r)),
                            to_row_root: f.to_row_root.and_then(|r| self.resolve_ref(r)),
                        });
                    }
                    self.flights.begin_surface_flights(
                        &resolved,
                        &self.tree,
                        &mut self.layout,
                        &self.transforms,
                    );
                    self.draw_order.mark_all_dirty();
                    receipt.written = receipt.written.saturating_add(1);
                }
                CommandRecord::EndFlights => {
                    self.flights
                        .end_surface_flights(&self.tree, &mut self.layout);
                    self.draw_order.mark_all_dirty();
                    self.tree.mark_dirty(
                        NodeIdx::ROOT,
                        DirtyBits(DirtyBits::WORLD_TRANSFORM.0 | DirtyBits::OPACITY.0),
                    );
                    receipt.written = receipt.written.saturating_add(1);
                }
            }
        }

        if receipt.structural_changed {
            self.revision = self.revision.saturating_add(1);
        }
        receipt.revision = self.revision;
        receipt
    }

    fn drop_node_subtree(&mut self, idx: NodeIdx, out_dropped: &mut Vec<ObjectRef>) {
        let parent_idx = self.tree.parent(idx);
        let ctx = self.tree.stacking_ctx(idx);
        // Preserve `ScriptInput` owner kind BEFORE `TreeTable::drop_subtree` clears
        // parent pointers, so dropping a `Scene3d` subtree retires its own input slots
        // instead of corrupting surviving `<canvas>` input slots.
        let mut scene3d_input_nodes: std::collections::HashSet<NodeIdx> =
            std::collections::HashSet::new();
        {
            let mut stack = vec![idx];
            while let Some(cur) = stack.pop() {
                if self.tree.kind(cur) == NodeKind::ScriptInput {
                    let p = self.tree.parent(cur);
                    if p.is_some() && self.tree.kind(p) == NodeKind::Scene3d {
                        scene3d_input_nodes.insert(cur);
                    }
                }
                let mut child = self.tree.first_child(cur);
                while child.is_some() {
                    stack.push(child);
                    child = self.tree.next_sibling(child);
                }
            }
        }
        self.retire_scratch.clear();
        self.tree.drop_subtree(idx, &mut self.retire_scratch);
        if parent_idx.is_some() && self.tree.kind(parent_idx).is_layout_box() {
            self.layout
                .mark_children_dirty(BoxId(self.tree.payload(parent_idx)));
        }
        for &(r_idx, maybe_cid) in &self.retire_scratch {
            self.follow_sources.remove(&r_idx);
            self.node_names.remove(&r_idx);
            self.input.on_node_retired(r_idx);
            self.motions.cancel_transitions_for_node(r_idx);
            self.flights
                .on_node_dropped(r_idx, &mut self.layout, &self.tree);
            if self.tree.flags(r_idx).contains(NodeFlags::IS_STACKING_CTX) {
                self.draw_order.retire_ctx(self.tree.stacking_ctx(r_idx));
            }
            match self.tree.kind(r_idx) {
                NodeKind::Box => {
                    self.layout.retire_box(BoxId(self.tree.payload(r_idx)));
                }
                NodeKind::Shape => {
                    self.shapes.retire_shape(ShapeId(self.tree.payload(r_idx)));
                }
                NodeKind::Path => {
                    self.shapes.retire_path(PathId(self.tree.payload(r_idx)));
                }
                NodeKind::Paint => {
                    let paint_id = PaintId(self.tree.payload(r_idx));
                    if let Some(owner) = self.shapes.retire_paint(paint_id) {
                        match owner {
                            PaintOwner::TextStyle(style_id) => {
                                self.texts.detach_style_paint(style_id, paint_id);
                            }
                            PaintOwner::Box(box_id) => {
                                self.layout.detach_box_paint(box_id, paint_id);
                                let box_node = self.tree.parent(r_idx);
                                if self.tree.is_idx_alive(box_node)
                                    && let Some(flags) =
                                        self.tree.flags.get_mut(box_node.as_usize())
                                {
                                    flags.set(
                                        NodeFlags::HAS_BOX_PAINT,
                                        !self.layout.box_paints(box_id).is_empty()
                                            || self.layout.has_synthetic_box_paint(box_id)
                                            || self.shaders.owner_paint(box_node).is_some(),
                                    );
                                }
                            }
                            PaintOwner::Shape(_) | PaintOwner::Detached => {}
                        }
                    }
                }
                NodeKind::Text => {
                    self.layout.retire_leaf(r_idx);
                    self.texts.retire_text(TextId(self.tree.payload(r_idx)));
                }
                NodeKind::TextStyle => {
                    self.texts
                        .retire_style(TextStyleId(self.tree.payload(r_idx)));
                }
                NodeKind::TextRun => {
                    self.texts.retire_run(TextRunId(self.tree.payload(r_idx)));
                }
                NodeKind::TextStyleAxis => {
                    self.texts.retire_axis(self.tree.payload(r_idx));
                }
                NodeKind::TextStyleFeature => {
                    self.texts.retire_feature(self.tree.payload(r_idx));
                }
                NodeKind::Image => {
                    self.layout.retire_leaf(r_idx);
                    self.media.retire_image(ImageId(self.tree.payload(r_idx)));
                }
                NodeKind::Video => {
                    self.layout.retire_leaf(r_idx);
                    self.videos.retire_video(VideoId(self.tree.payload(r_idx)));
                }
                NodeKind::ScriptedDrawable
                | NodeKind::ScriptedLayout
                | NodeKind::ScriptedPathEffect
                | NodeKind::ScriptedTransition
                | NodeKind::ScriptedInterpolator => {
                    if self.tree.kind(r_idx) == NodeKind::ScriptedLayout {
                        self.layout.retire_leaf(r_idx);
                    }
                    self.scripts
                        .retire_script(ScriptId(self.tree.payload(r_idx)));
                    if self.script_cursor_owner == Some(r_idx) {
                        self.script_cursor_owner = None;
                        self.script_cursor_override = None;
                        self.active_cursor =
                            self.layout.effective_cursor(&self.tree, self.last_hover_hit);
                    }
                    if self.pending_script_event_count > 0 {
                        let before = self.pending_ordered_reports.len();
                        self.pending_ordered_reports.retain(|rep| {
                            !matches!(
                                rep,
                                crate::player::EngineOrderedReport::ScriptEvent(ev)
                                    if ev.node == r_idx
                            )
                        });
                        if self.pending_ordered_reports.len() != before {
                            let mut count = 0usize;
                            let mut bytes = 0usize;
                            for rep in &self.pending_ordered_reports {
                                if let crate::player::EngineOrderedReport::ScriptEvent(ev) = rep {
                                    count += 1;
                                    bytes = bytes.saturating_add(
                                        crate::scene3d::script_event_bytes(&ev.name, &ev.payload),
                                    );
                                }
                            }
                            self.pending_script_event_count = count;
                            self.pending_script_event_bytes = bytes;
                        }
                    }
                }
                NodeKind::ScriptInput => {
                    let slot_id = self.tree.payload(r_idx);
                    if slot_id != u32::MAX {
                        let old_video = if scene3d_input_nodes.contains(&r_idx) {
                            self.scene3d.retire_input_slot(slot_id)
                        } else {
                            self.scripts.retire_input_slot(slot_id)
                        };
                        if old_video.is_some() {
                            self.videos.retire_video(old_video);
                        }
                    }
                }
                NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
                    let was_paint = self.tree.kind(r_idx) == NodeKind::ShaderPaint;
                    let sid = ShaderId(self.tree.payload(r_idx));
                    let parent_idx = self
                        .shaders
                        .shader(sid)
                        .map(|s| s.owner_node)
                        .filter(|n| n.is_some())
                        .unwrap_or_else(|| self.tree.parent(r_idx));
                    self.shaders.retire_shader(sid);
                    if was_paint && parent_idx != NodeIdx::NONE {
                        if self.tree.kind(parent_idx) == NodeKind::Box {
                            let box_id = BoxId(self.tree.payload(parent_idx));
                            if let Some(flags) = self.tree.flags.get_mut(parent_idx.as_usize()) {
                                flags.set(
                                    NodeFlags::HAS_BOX_PAINT,
                                    !self.layout.box_paints(box_id).is_empty()
                                        || self.layout.has_synthetic_box_paint(box_id)
                                        || self.shaders.owner_paint(parent_idx).is_some(),
                                );
                            }
                        }
                        sync_text_shader_separate_glyphs_fields(
                            &self.tree,
                            &self.shaders,
                            &mut self.texts,
                            &mut self.layout,
                            &mut self.draw_order,
                            parent_idx,
                        );
                        self.draw_order
                            .mark_dirty(self.tree.stacking_ctx(parent_idx));
                    }
                }
                NodeKind::ShaderInput => {
                    let slot_id = self.tree.payload(r_idx);
                    if slot_id != u32::MAX
                        && let Some(vid) = self.shaders.retire_input_slot(slot_id)
                    {
                        self.videos.retire_video(vid);
                    }
                }
                NodeKind::ShaderPass => {
                    let pass_id = self.tree.payload(r_idx);
                    if pass_id != u32::MAX {
                        self.shaders.retire_pass(pass_id);
                    }
                }
                NodeKind::Model3d => {
                    self.models
                        .retire_model(Model3dId(self.tree.payload(r_idx)));
                }
                NodeKind::Scene3d => {
                    self.scene3d
                        .retire_scene3d(Scene3dId(self.tree.payload(r_idx)));
                    if self.pending_script_event_count > 0 {
                        let before = self.pending_ordered_reports.len();
                        self.pending_ordered_reports.retain(|rep| {
                            !matches!(
                                rep,
                                crate::player::EngineOrderedReport::ScriptEvent(ev)
                                    if ev.node == r_idx
                            )
                        });
                        if self.pending_ordered_reports.len() != before {
                            let mut count = 0usize;
                            let mut bytes = 0usize;
                            for rep in &self.pending_ordered_reports {
                                if let crate::player::EngineOrderedReport::ScriptEvent(ev) = rep {
                                    count += 1;
                                    bytes = bytes.saturating_add(
                                        crate::scene3d::script_event_bytes(&ev.name, &ev.payload),
                                    );
                                }
                            }
                            self.pending_script_event_count = count;
                            self.pending_script_event_bytes = bytes;
                        }
                    }
                }
                NodeKind::Scene3dEventSlot => {
                    let slot_id = self.tree.payload(r_idx);
                    if slot_id != u32::MAX {
                        if (slot_id & SCRIPT_EVENT_SLOT_TAG) != 0 {
                            self.scripts
                                .retire_event_slot(slot_id & !SCRIPT_EVENT_SLOT_TAG);
                        } else {
                            self.scene3d.retire_event_slot(slot_id);
                        }
                    }
                }
                NodeKind::ScrollConstraint => {
                    self.scrolls
                        .retire_scroll(ScrollId(self.tree.payload(r_idx)));
                }
                NodeKind::ScrollPhysics => {
                    self.scrolls.retire_physics_node(r_idx);
                }
                NodeKind::DraggableConstraint => {
                    self.scrolls.retire_drag(DragId(self.tree.payload(r_idx)));
                }
                NodeKind::TextInput => {
                    self.input
                        .retire_text_input(TextInputId(self.tree.payload(r_idx)));
                }
                NodeKind::SemanticData => {
                    self.semantics
                        .retire_semantic(SemanticId(self.tree.payload(r_idx)));
                }
                NodeKind::Bone => {
                    self.rigs.retire_bone(BoneId(self.tree.payload(r_idx)));
                }
                NodeKind::Skin => {
                    self.rigs.retire_skin(SkinId(self.tree.payload(r_idx)));
                }
                NodeKind::Tendon => {
                    self.rigs.retire_tendon(TendonId(self.tree.payload(r_idx)));
                }
                NodeKind::Weight => {
                    self.rigs.retire_weight(self.tree.payload(r_idx));
                }
                NodeKind::Constraint => {
                    self.rigs
                        .retire_constraint(ConstraintId(self.tree.payload(r_idx)));
                }
                NodeKind::PathVertex => {
                    self.shapes
                        .retire_vertex(VertexId(self.tree.payload(r_idx)));
                }
                NodeKind::Clip => {
                    self.draw_order.retire_clip(self.tree.payload(r_idx));
                }
                NodeKind::PropertyTransition => {
                    self.motions
                        .retire_property_transition(self.tree.payload(r_idx));
                }
                NodeKind::LiveFlight => {
                    self.flights.retire_flight_record(self.tree.payload(r_idx));
                }
                NodeKind::LiveStep => {
                    self.flights.retire_step(self.tree.payload(r_idx));
                }
                NodeKind::LiveStepUnit => {
                    self.flights.retire_unit(self.tree.payload(r_idx));
                }
                _ => {}
            }
            if let Some(cid) = maybe_cid {
                self.id_to_node.remove(&cid);
                out_dropped.push(ObjectRef::Id(cid));
            }
        }
        self.mark_stacking_ctx_dirty(ctx);
    }

    fn mark_stacking_ctx_dirty(&mut self, ctx: StackingCtxId) {
        self.draw_order.mark_dirty(ctx);
    }

    /// Ensure `owner_node` owns a dedicated `StackingCtxId` when CSS `z-index`,
    /// `fadeOutside`, or `opacity < 1` requires a stacking context, and update its sort key.
    fn sync_box_stacking_ctx(&mut self, owner_node: NodeIdx, owner_box: BoxId) {
        let z_opt = self.layout.z_index(owner_box);
        let fade_outside = self.layout.fade_outside(owner_box);
        let above_rank = self.layout.above_rank(owner_box);
        let is_translucent = self
            .transforms
            .opacity
            .get(owner_node.as_usize())
            .copied()
            .unwrap_or(1.0)
            < 1.0;
        let needs_ctx = z_opt.is_some() || fade_outside > 0 || is_translucent;
        let z_index = z_opt.unwrap_or(0);

        let parent = self.tree.parent(owner_node);
        let parent_ctx = if parent.is_some() {
            self.tree.stacking_ctx(parent)
        } else {
            StackingCtxId::ROOT
        };

        let already = self
            .tree
            .flags(owner_node)
            .contains(NodeFlags::IS_STACKING_CTX);
        if needs_ctx {
            if !already {
                let new_ctx =
                    self.draw_order
                        .alloc_ctx(owner_node, z_index, fade_outside, above_rank);
                if let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize()) {
                    flags.insert(NodeFlags::IS_STACKING_CTX);
                }
                propagate_stacking_ctx(&mut self.tree, owner_node, new_ctx);
                self.draw_order.mark_dirty(new_ctx);
            } else {
                let ctx = self.tree.stacking_ctx(owner_node);
                self.draw_order
                    .set_ctx_order(ctx, z_index, fade_outside, above_rank);
                self.draw_order.mark_dirty(ctx);
            }
            self.draw_order.mark_dirty(parent_ctx);
        } else if already {
            let old_ctx = self.tree.stacking_ctx(owner_node);
            if let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize()) {
                flags.remove(NodeFlags::IS_STACKING_CTX);
            }
            propagate_stacking_ctx(&mut self.tree, owner_node, parent_ctx);
            self.draw_order.retire_ctx(old_ctx);
            self.draw_order.mark_dirty(parent_ctx);
        }
    }

    fn apply_property(&mut self, idx: NodeIdx, property: u16, value: BorrowedValue<'_>) -> bool {
        let mut name_changed = false;
        if property == crate::script::PROP_COMPONENT_NAME
            && let BorrowedValue::Text(name) = value
        {
            if name.is_empty() {
                name_changed = self.node_names.remove(&idx).is_some();
            } else if self.node_names.get(&idx).map(String::as_str) != Some(name) {
                self.node_names.insert(idx, name.to_owned());
                name_changed = true;
            }
        }
        match self.tree.kind(idx) {
            NodeKind::CssStyle => {
                let owner_box = BoxId(self.tree.payload(idx));
                let changed = self.layout.set_css_property(owner_box, property, value);
                if property == css_keys::DISPLAY {
                    let owner_node = self.tree.parent(idx);
                    let is_none = self
                        .layout
                        .read_css_number(owner_box, css_keys::DISPLAY)
                        .is_some_and(|v| v as u32 == 3);
                    if owner_node.is_some()
                        && let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize())
                    {
                        flags.set(NodeFlags::COLLAPSED, is_none);
                    }
                    let ctx = self.tree.stacking_ctx(idx);
                    self.mark_stacking_ctx_dirty(ctx);
                }
                if property == css_keys::VISIBILITY {
                    let owner_node = self.tree.parent(idx);
                    let is_hidden = self.layout.is_css_hidden(owner_box);
                    if owner_node.is_some()
                        && let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize())
                    {
                        flags.set(NodeFlags::HIDDEN_IN_PLACE, is_hidden);
                        flags.set(NodeFlags::VISIBILITY_EXPLICIT_VISIBLE, !is_hidden);
                    }
                    let ctx = self.tree.stacking_ctx(idx);
                    self.mark_stacking_ctx_dirty(ctx);
                }
                if changed {
                    if matches!(property, css_keys::OVERFLOW_X | css_keys::OVERFLOW_Y) {
                        let owner_node = self.tree.parent(idx);
                        if owner_node.is_some()
                            && let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize())
                        {
                            flags.set(
                                NodeFlags::CLIPS_OVERFLOW,
                                self.layout.box_clips_overflow(owner_box),
                            );
                        }
                        let ctx = self.tree.stacking_ctx(idx);
                        self.mark_stacking_ctx_dirty(ctx);
                    }
                    if matches!(
                        property,
                        css_keys::PRESS_BACKGROUND_COLOR
                            | crate::layout::PROP_APP_HOVER_BACKGROUND_COLOR
                            | crate::layout::PROP_APP_FOCUS_RING_COLOR
                    ) {
                        let owner_node = self.tree.parent(idx);
                        if owner_node.is_some()
                            && let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize())
                        {
                            flags.set(
                                NodeFlags::HAS_BOX_PAINT,
                                !self.layout.box_paints(owner_box).is_empty()
                                    || self.layout.has_synthetic_box_paint(owner_box)
                                    || self.shaders.owner_paint(owner_node).is_some(),
                            );
                        }
                        let ctx = self.tree.stacking_ctx(idx);
                        self.mark_stacking_ctx_dirty(ctx);
                    }
                    if matches!(
                        property,
                        crate::layout::PROP_APP_HOVER_OPACITY
                            | crate::layout::PROP_APP_HOVER_COLOR
                            | crate::layout::PROP_APP_HOVER_BORDER_COLOR
                    ) {
                        let ctx = self.tree.stacking_ctx(idx);
                        self.mark_stacking_ctx_dirty(ctx);
                    }
                    if property == css_keys::PRESSABLE {
                        let owner_node = self.tree.parent(idx);
                        if owner_node.is_some()
                            && let Some(flags) = self.tree.flags.get_mut(owner_node.as_usize())
                        {
                            flags.set(NodeFlags::PRESSABLE, self.layout.is_pressable(owner_box));
                        }
                    }
                    if matches!(
                        property,
                        css_keys::Z_INDEX_KIND
                            | css_keys::Z_INDEX
                            | css_keys::FADE_OUTSIDE
                            | css_keys::ABOVE_RANK
                    ) {
                        let owner_node = self.tree.parent(idx);
                        if owner_node.is_some() && owner_node != NodeIdx::ROOT {
                            self.sync_box_stacking_ctx(owner_node, owner_box);
                        }
                    }
                }
                return changed;
            }
            NodeKind::LayoutStyle => {
                let owner_box = BoxId(self.tree.payload(idx));
                let changed = self
                    .layout
                    .set_layout_style_property(owner_box, property, value);
                if changed {
                    let ctx = self.tree.stacking_ctx(idx);
                    self.mark_stacking_ctx_dirty(ctx);
                }
                return changed;
            }
            NodeKind::Paint | NodeKind::PaintColor => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self.shapes.set_paint_property(paint_id, property, value);
            }
            NodeKind::Gradient | NodeKind::BoxGradient => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self.shapes.set_gradient_property(paint_id, property, value);
            }
            NodeKind::GradientStop => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self
                    .shapes
                    .set_gradient_stop_property(paint_id, idx, property, value);
            }
            NodeKind::Feather => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self.shapes.set_feather_property(paint_id, property, value);
            }
            NodeKind::TrimPath => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self.shapes.set_trim_property(paint_id, property, value);
            }
            NodeKind::DashPath => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self
                    .shapes
                    .set_dash_path_property(paint_id, property, value);
            }
            NodeKind::Dash => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self
                    .shapes
                    .set_dash_property(paint_id, idx, property, value);
            }
            NodeKind::BoxBorder => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self
                    .shapes
                    .set_box_border_property(paint_id, property, value);
            }
            NodeKind::BoxShadow => {
                let paint_id = PaintId(self.tree.payload(idx));
                return self
                    .shapes
                    .set_box_shadow_property(paint_id, property, value);
            }
            NodeKind::Clip => {
                let clip_id = self.tree.payload(idx);
                let resolved = match value {
                    BorrowedValue::Id(r) => self.resolve_ref(r),
                    _ => None,
                };
                if self
                    .draw_order
                    .set_clip_property(clip_id, property, value, resolved)
                {
                    let ctx = self.tree.stacking_ctx(idx);
                    self.mark_stacking_ctx_dirty(ctx);
                    return true;
                }
                return false;
            }
            NodeKind::TextDecoration => {
                if property == PROP_TEXT_DECORATION_LINE
                    && let BorrowedValue::Unsigned(line) = value
                {
                    let style_id = TextStyleId(self.tree.payload(idx));
                    if self
                        .texts
                        .set_style_decoration_line(style_id, line)
                        .is_some()
                    {
                        return true;
                    }
                }
                return false;
            }
            NodeKind::TextCssText => {
                let style_id = TextStyleId(self.tree.payload(idx));
                if let Some(owner_text) = self
                    .texts
                    .set_style_css_text_property(style_id, property, value)
                {
                    if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node) {
                        self.layout.mark_leaf_dirty(text_node);
                    }
                    return true;
                }
                return false;
            }
            NodeKind::TextModifierGroup => {
                let gid = self.tree.payload(idx);
                if self
                    .texts
                    .set_modifier_group_property(gid, property, value)
                    .is_some()
                {
                    return true;
                }
                return false;
            }
            NodeKind::TextModifierRange => {
                let rid = self.tree.payload(idx);
                if self
                    .texts
                    .set_modifier_range_property(rid, property, value)
                    .is_some()
                {
                    return true;
                }
                return false;
            }
            NodeKind::Path => {
                let path_id = PathId(self.tree.payload(idx));
                if self.shapes.set_path_property(path_id, property, value) {
                    return true;
                }
            }
            NodeKind::Text => {
                let text_id = TextId(self.tree.payload(idx));
                if self.texts.set_text_property(text_id, property, value) {
                    self.layout.mark_leaf_dirty(idx);
                    return true;
                }
            }
            NodeKind::TextStyle => {
                let style_id = TextStyleId(self.tree.payload(idx));
                if let Some(owner_text) = self.texts.set_style_property(style_id, property, value) {
                    if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node) {
                        self.layout.mark_leaf_dirty(text_node);
                    } else {
                        let parent = self.tree.parent(idx);
                        if self.tree.is_idx_alive(parent)
                            && self.tree.kind(parent) == NodeKind::TextInput
                        {
                            self.layout.mark_leaf_dirty(parent);
                        }
                    }
                    return true;
                }
            }
            NodeKind::TextRun => {
                let run_id = TextRunId(self.tree.payload(idx));
                let resolved_style = match value {
                    BorrowedValue::Id(style_ref) => self
                        .resolve_ref(style_ref)
                        .filter(|&sidx| self.tree.kind(sidx) == NodeKind::TextStyle)
                        .map(|sidx| TextStyleId(self.tree.payload(sidx))),
                    _ => None,
                };
                if let Some(owner_text) =
                    self.texts
                        .set_run_property(run_id, property, value, resolved_style)
                {
                    if property == crate::text::PROP_TEXT_RUN_PRESSABLE
                        && let BorrowedValue::Bool(b) = value
                        && let Some(flags) = self.tree.flags.get_mut(idx.as_usize())
                    {
                        flags.set(NodeFlags::PRESSABLE, b);
                    }
                    if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node) {
                        self.layout.mark_leaf_dirty(text_node);
                    }
                    return true;
                }
            }
            NodeKind::TextStyleAxis => {
                let axis_id = self.tree.payload(idx);
                if let Some(owner_text) = self.texts.set_axis_property(axis_id, property, value) {
                    if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node) {
                        self.layout.mark_leaf_dirty(text_node);
                    } else {
                        let style_node = self.tree.parent(idx);
                        let ti_node = self.tree.parent(style_node);
                        if self.tree.is_idx_alive(ti_node)
                            && self.tree.kind(ti_node) == NodeKind::TextInput
                        {
                            self.layout.mark_leaf_dirty(ti_node);
                        }
                    }
                    return true;
                }
            }
            NodeKind::TextStyleFeature => {
                let feat_id = self.tree.payload(idx);
                if let Some(owner_text) = self.texts.set_feature_property(feat_id, property, value)
                {
                    if let Some(text_node) = self.texts.text(owner_text).map(|t| t.node) {
                        self.layout.mark_leaf_dirty(text_node);
                    }
                    return true;
                }
            }
            NodeKind::Image => {
                let image_id = ImageId(self.tree.payload(idx));
                if self.media.set_image_property(image_id, property, value) {
                    self.layout.mark_leaf_dirty(idx);
                    let parent = self.tree.parent(idx);
                    if self.tree.is_idx_alive(parent) && self.tree.kind(parent) == NodeKind::Box {
                        self.layout
                            .mark_box_measure_dirty(BoxId(self.tree.payload(parent)));
                    }
                    return true;
                }
            }
            NodeKind::Video => {
                let video_id = VideoId(self.tree.payload(idx));
                if self.videos.set_video_property(video_id, property, value) {
                    self.layout.mark_leaf_dirty(idx);
                    let parent = self.tree.parent(idx);
                    if self.tree.is_idx_alive(parent) && self.tree.kind(parent) == NodeKind::Box {
                        self.layout
                            .mark_box_measure_dirty(BoxId(self.tree.payload(parent)));
                    }
                    return true;
                }
            }
            NodeKind::ScriptedDrawable
            | NodeKind::ScriptedLayout
            | NodeKind::ScriptedPathEffect
            | NodeKind::ScriptedTransition
            | NodeKind::ScriptedInterpolator => {
                let script_id = ScriptId(self.tree.payload(idx));
                if self.scripts.set_script_property(script_id, property, value) {
                    self.scripts
                        .sync_interactive_flag_for(script_id, &mut self.tree);
                    if self.tree.kind(idx) == NodeKind::ScriptedLayout {
                        self.layout.mark_leaf_dirty(idx);
                    }
                    return true;
                }
            }
            NodeKind::ScriptInput => {
                let slot_id = self.tree.payload(idx);
                if slot_id == u32::MAX {
                    return false;
                }
                let parent = self.tree.parent(idx);
                let is_scene3d = parent.is_some() && self.tree.kind(parent) == NodeKind::Scene3d;
                if is_scene3d {
                    if property == crate::script::PROP_SCRIPT_INPUT_VIDEO_ASSET_ID
                        && matches!(
                            value,
                            BorrowedValue::Asset(_)
                                | BorrowedValue::Text(_)
                                | BorrowedValue::Unsigned(_)
                        )
                    {
                        let prev_vid = self.scene3d.slot_hidden_video(slot_id);
                        let is_empty = match value {
                            BorrowedValue::Asset(name) | BorrowedValue::Text(name) => {
                                name.is_empty()
                            }
                            BorrowedValue::Unsigned(aid) => aid == u32::MAX,
                            _ => true,
                        };
                        if is_empty {
                            self.scene3d.set_slot_hidden_video(slot_id, VideoId::NONE);
                            if prev_vid.is_some() {
                                self.videos.retire_video(prev_vid);
                            }
                        } else {
                            let vid = if prev_vid.is_some() {
                                prev_vid
                            } else {
                                let v = self.videos.alloc_video(idx);
                                self.videos.configure_shader_input_video(v);
                                if let Some(entry) = self.videos.video_mut(v) {
                                    entry.drawn_by_script = true;
                                }
                                v
                            };
                            self.videos.set_video_property(
                                vid,
                                crate::media::PROP_IMAGE_ASSET_ID,
                                value,
                            );
                            self.scene3d.set_slot_hidden_video(slot_id, vid);
                        }
                    }
                    if self
                        .scene3d
                        .set_input_property(slot_id, property, value, &self.tree)
                    {
                        self.drain_scene3d_events_ordered();
                        return true;
                    }
                } else {
                    if property == crate::script::PROP_SCRIPT_INPUT_VIDEO_ASSET_ID
                        && matches!(
                            value,
                            BorrowedValue::Asset(_)
                                | BorrowedValue::Text(_)
                                | BorrowedValue::Unsigned(_)
                        )
                    {
                        let prev_vid = self.scripts.slot_hidden_video(slot_id);
                        let is_empty = match value {
                            BorrowedValue::Asset(name) | BorrowedValue::Text(name) => {
                                name.is_empty()
                            }
                            BorrowedValue::Unsigned(aid) => aid == u32::MAX,
                            _ => true,
                        };
                        if is_empty {
                            self.scripts
                                .set_slot_hidden_video(slot_id, VideoId::NONE, None);
                            if prev_vid.is_some() {
                                self.videos.retire_video(prev_vid);
                            }
                        } else {
                            let vid = if prev_vid.is_some() {
                                prev_vid
                            } else {
                                let v = self.videos.alloc_video(idx);
                                if let Some(entry) = self.videos.video_mut(v) {
                                    entry.drawn_by_script = true;
                                }
                                v
                            };
                            self.videos.set_video_property(
                                vid,
                                crate::media::PROP_IMAGE_ASSET_ID,
                                value,
                            );
                            let bridge = self.videos.ensure_script_bridge(vid);
                            self.scripts.set_slot_hidden_video(slot_id, vid, bridge);
                        }
                    }
                    if self.scripts.set_input_property(slot_id, property, value) {
                        return true;
                    }
                }
            }
            NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
                let shader_id = ShaderId(self.tree.payload(idx));
                if self.shaders.set_shader_property(shader_id, property, value) {
                    if self.tree.kind(idx) == NodeKind::ShaderEffect
                        && matches!(
                            property,
                            crate::shader::PROP_SHADER_EFFECT_ENABLED
                                | crate::shader::PROP_SHADER_EFFECT_ASSET_ID
                        )
                    {
                        self.draw_order.mark_all_dirty();
                    } else if self.tree.kind(idx) == NodeKind::ShaderPaint
                        && property == crate::shader::PROP_SHADER_PAINT_ASSET_ID
                        && let Some(owner_node) = self
                            .shaders
                            .shader(shader_id)
                            .map(|s| s.owner_node)
                            .filter(|n| n.is_some())
                    {
                        self.sync_text_shader_separate_glyphs(owner_node);
                    }
                    return true;
                }
            }
            NodeKind::ShaderInput => {
                let slot_id = self.tree.payload(idx);
                if slot_id != u32::MAX {
                    if property == crate::shader::PROP_SHADER_INPUT_VIDEO_ASSET_ID
                        && let Some(vid) = self.shaders.input_video_id(slot_id)
                    {
                        self.videos.set_video_property(
                            vid,
                            crate::media::PROP_IMAGE_ASSET_ID,
                            value,
                        );
                    }
                    if self.shaders.set_input_property(slot_id, property, value) {
                        return true;
                    }
                }
            }
            NodeKind::ShaderPass => {
                let pass_id = self.tree.payload(idx);
                if pass_id != u32::MAX && self.shaders.set_pass_property(pass_id, property, value) {
                    return true;
                }
            }
            NodeKind::Model3d => {
                let model_id = Model3dId(self.tree.payload(idx));
                if self.models.set_model_property(model_id, property, value) {
                    return true;
                }
            }
            NodeKind::Scene3d => {
                let scene3d_id = Scene3dId(self.tree.payload(idx));
                if self.scene3d.set_property(scene3d_id, property, value) {
                    return true;
                }
            }
            NodeKind::Scene3dEventSlot => {
                let slot_id = self.tree.payload(idx);
                if slot_id != u32::MAX {
                    let updated = if (slot_id & SCRIPT_EVENT_SLOT_TAG) != 0 {
                        self.scripts.set_event_slot_property(
                            slot_id & !SCRIPT_EVENT_SLOT_TAG,
                            property,
                            value,
                        )
                    } else {
                        self.scene3d
                            .set_event_slot_property(slot_id, property, value)
                    };
                    if updated {
                        return true;
                    }
                }
            }
            NodeKind::ScrollConstraint => {
                let scroll_id = ScrollId(self.tree.payload(idx));
                if property == crate::scroll::PROP_SCROLL_PHYSICS_ID
                    && let BorrowedValue::Id(obj_ref) = value
                    && let Some(phys_idx) = self.resolve_ref(obj_ref)
                    && self.scrolls.link_physics_node(scroll_id, phys_idx)
                {
                    return true;
                }
                if self.scrolls.set_scroll_property(scroll_id, property, value) {
                    return true;
                }
            }
            NodeKind::ScrollPhysics => {
                if self.scrolls.set_physics_node_property(idx, property, value) {
                    return true;
                }
                let scroll_id = ScrollId(self.tree.payload(idx));
                if self
                    .scrolls
                    .set_physics_property(scroll_id, property, value)
                {
                    return true;
                }
            }
            NodeKind::DraggableConstraint => {
                let drag_id = DragId(self.tree.payload(idx));
                if self.scrolls.set_drag_property(drag_id, property, value) {
                    return true;
                }
            }
            NodeKind::TextInput => {
                let ti_id = TextInputId(self.tree.payload(idx));
                if self.input.set_text_input_property(ti_id, property, value) {
                    self.layout.mark_leaf_dirty(idx);
                    return true;
                }
            }
            NodeKind::FocusData => {
                if matches!(property, 953 | 1033) {
                    let can_focus = match value {
                        BorrowedValue::Unsigned(flags) => (flags & 1) != 0,
                        BorrowedValue::Bool(b) => b,
                        _ => return false,
                    };
                    let owner = NodeIdx(self.tree.payload(idx));
                    if self.tree.is_idx_alive(owner) {
                        if let Some(flags) = self.tree.flags.get_mut(owner.as_usize()) {
                            flags.set(NodeFlags::HAS_FOCUS, can_focus);
                        }
                        if !can_focus {
                            let blur = self.input.focused_node().is_some_and(|f| {
                                f == owner || self.tree.is_ancestor_or_self(owner, f)
                            });
                            if blur {
                                self.input.set_focus(&self.tree, None);
                                self.pending_focus_changed = true;
                                self.flush_blur_committed_text_inputs();
                            }
                        }
                    }
                    return true;
                }
            }
            NodeKind::SemanticData => {
                let sem_id = SemanticId(self.tree.payload(idx));
                if self.semantics.set_property(sem_id, property, value) {
                    if let Some(owner) = self.semantics.owner_node(sem_id) {
                        if self.semantics.is_focusable(sem_id)
                            && let Some(flags) = self.tree.flags.get_mut(owner.as_usize())
                        {
                            flags.insert(NodeFlags::HAS_FOCUS);
                        }
                        if self.semantics.nearest_disabled(&self.tree, owner) {
                            if self
                                .input
                                .focused_node()
                                .is_some_and(|f| self.tree.is_ancestor_or_self(owner, f))
                            {
                                self.input.set_focus(&self.tree, None);
                                self.pending_focus_changed = true;
                                self.flush_blur_committed_text_inputs();
                            }
                            if self
                                .input
                                .pressed_node()
                                .is_some_and(|p| self.tree.is_ancestor_or_self(owner, p))
                            {
                                self.input.clear_press();
                            }
                        }
                    }
                    return true;
                }
            }
            NodeKind::Bone => {
                let bone_id = BoneId(self.tree.payload(idx));
                if self.rigs.set_bone_property(
                    bone_id,
                    property,
                    value,
                    &mut self.transforms,
                    &mut self.tree,
                ) {
                    return true;
                }
            }
            NodeKind::Skin => {
                let skin_id = SkinId(self.tree.payload(idx));
                if self.rigs.set_skin_property(skin_id, property, value) {
                    return true;
                }
            }
            NodeKind::Tendon => {
                let tendon_id = TendonId(self.tree.payload(idx));
                let resolved_target = match value {
                    BorrowedValue::Id(r) => self.resolve_ref(r),
                    _ => None,
                };
                if self
                    .rigs
                    .set_tendon_property(tendon_id, property, value, resolved_target)
                {
                    return true;
                }
            }
            NodeKind::Weight => {
                let wid = self.tree.payload(idx);
                if self.rigs.set_weight_property(wid, property, value) {
                    return true;
                }
            }
            NodeKind::Constraint => {
                let cid = ConstraintId(self.tree.payload(idx));
                let resolved_target = match value {
                    BorrowedValue::Id(r) => self.resolve_ref(r),
                    _ => None,
                };
                if self
                    .rigs
                    .set_constraint_property(cid, property, value, resolved_target)
                {
                    return true;
                }
            }
            NodeKind::PathVertex => {
                let vid = VertexId(self.tree.payload(idx));
                if self.shapes.set_vertex_property(vid, property, value) {
                    return true;
                }
            }
            NodeKind::PropertyTransition => {
                let pt_id = self.tree.payload(idx);
                return self
                    .motions
                    .set_property_transition_property(pt_id, property, value);
            }
            NodeKind::LiveFlight => {
                let fid = self.tree.payload(idx);
                return self.flights.set_flight_property(fid, property, value);
            }
            NodeKind::LiveStep => {
                let sid = self.tree.payload(idx);
                return self.flights.set_step_property(sid, property, value);
            }
            NodeKind::LiveStepUnit => {
                let uid = self.tree.payload(idx);
                return self.flights.set_unit_property(uid, property, value);
            }
            NodeKind::ComponentOrigin => {
                let owner = NodeIdx(self.tree.payload(idx));
                if owner.is_some() && self.tree.is_idx_alive(owner) {
                    let oi = owner.as_usize();
                    match (property, value) {
                        (PROP_COMPONENT_ORIGIN_X, BorrowedValue::Number(v)) => {
                            if let Some(slot) = self.transforms.origin_x.get_mut(oi)
                                && slot.to_bits() != v.to_bits()
                            {
                                *slot = v;
                                self.tree.mark_dirty(owner, DirtyBits::LOCAL_TRANSFORM);
                                return true;
                            }
                        }
                        (PROP_COMPONENT_ORIGIN_Y, BorrowedValue::Number(v)) => {
                            if let Some(slot) = self.transforms.origin_y.get_mut(oi)
                                && slot.to_bits() != v.to_bits()
                            {
                                *slot = v;
                                self.tree.mark_dirty(owner, DirtyBits::LOCAL_TRANSFORM);
                                return true;
                            }
                        }
                        _ => {}
                    }
                }
                return false;
            }
            _ => {}
        }
        let i = idx.as_usize();
        let changed = match (property, value) {
            (PROP_NODE_X | PROP_NODE_X_ALT, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.x.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_NODE_Y | PROP_NODE_Y_ALT, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.y.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_ROTATION, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.rotation.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_SCALE_X, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.scale_x.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_SCALE_Y, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.scale_y.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_ARTBOARD_ORIGIN_X, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.origin_x.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_ARTBOARD_ORIGIN_Y, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.origin_y.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_LAYOUT_WIDTH, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.width.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LAYOUT_STYLE);
                    if idx == NodeIdx::ROOT {
                        self.layout.mark_style_dirty(BoxId::ROOT);
                    }
                    true
                } else {
                    false
                }
            }
            (PROP_LAYOUT_HEIGHT, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.height.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::LAYOUT_STYLE);
                    if idx == NodeIdx::ROOT {
                        self.layout.mark_style_dirty(BoxId::ROOT);
                    }
                    true
                } else {
                    false
                }
            }
            (PROP_OPACITY, BorrowedValue::Number(v)) => {
                if let Some(slot) = self.transforms.opacity.get_mut(i)
                    && slot.to_bits() != v.to_bits()
                {
                    let was_translucent = *slot < 1.0;
                    *slot = v;
                    self.tree.mark_dirty(idx, DirtyBits::OPACITY);
                    match self.tree.kind(idx) {
                        NodeKind::Box if was_translucent != (v < 1.0) && idx != NodeIdx::ROOT => {
                            self.sync_box_stacking_ctx(idx, BoxId(self.tree.payload(idx)));
                        }
                        NodeKind::ShaderDrawable => {
                            if let Some(s) =
                                self.shaders.shader_mut(ShaderId(self.tree.payload(idx)))
                            {
                                s.dirty = true;
                            }
                        }
                        NodeKind::Model3d => {
                            if let Some(m) =
                                self.models.model_mut(Model3dId(self.tree.payload(idx)))
                            {
                                m.dirty = true;
                            }
                        }
                        NodeKind::Scene3d => {
                            if let Some(s) =
                                self.scene3d.entry_mut(Scene3dId(self.tree.payload(idx)))
                            {
                                s.world.borrow_mut().dirty_render = true;
                            }
                        }
                        _ => {}
                    }
                    true
                } else {
                    false
                }
            }
            (PROP_LAYOUT_CLIP, BorrowedValue::Bool(v)) => {
                if let Some(flags) = self.tree.flags.get_mut(i) {
                    let was = flags.contains(NodeFlags::CLIPS);
                    if was != v {
                        flags.set(NodeFlags::CLIPS, v);
                        let ctx = self.tree.stacking_ctx(idx);
                        self.mark_stacking_ctx_dirty(ctx);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            (PROP_DRAWABLE_FLAGS, BorrowedValue::Unsigned(bits)) => {
                let hidden = (bits & 1) != 0;
                if let Some(flags) = self.tree.flags.get_mut(i) {
                    let was = flags.contains(NodeFlags::HIDDEN_IN_PLACE);
                    if was != hidden {
                        flags.set(NodeFlags::HIDDEN_IN_PLACE, hidden);
                        let ctx = self.tree.stacking_ctx(idx);
                        self.mark_stacking_ctx_dirty(ctx);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            _ => name_changed,
        };
        if changed
            && self.tree.kind(idx) == NodeKind::Path
            && let Some(owner_shape) = ShapeTable::find_enclosing_shape(&self.tree, idx)
        {
            self.shapes.mark_shape_dirty(owner_shape);
        }
        changed
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

fn propagate_stacking_ctx(tree: &mut TreeTable, root: NodeIdx, ctx: StackingCtxId) {
    if let Some(slot) = tree.stacking_ctx.get_mut(root.as_usize()) {
        *slot = ctx;
    }
    let mut stack = Vec::new();
    let mut child = tree.first_child(root);
    while child.is_some() {
        stack.push(child);
        child = tree.next_sibling(child);
    }
    while let Some(node) = stack.pop() {
        if tree.flags(node).contains(NodeFlags::IS_STACKING_CTX) {
            continue;
        }
        if let Some(slot) = tree.stacking_ctx.get_mut(node.as_usize()) {
            *slot = ctx;
        }
        let mut c = tree.first_child(node);
        while c.is_some() {
            stack.push(c);
            c = tree.next_sibling(c);
        }
    }
}

fn world_rect_from_local(world: Mat2D, x0: f32, y0: f32, x1: f32, y1: f32) -> Aabb {
    let c0 = world * Vec2D::new(x0, y0);
    let c1 = world * Vec2D::new(x1, y0);
    let c2 = world * Vec2D::new(x0, y1);
    let c3 = world * Vec2D::new(x1, y1);
    Aabb::new(
        c0.x.min(c1.x).min(c2.x).min(c3.x),
        c0.y.min(c1.y).min(c2.y).min(c3.y),
        c0.x.max(c1.x).max(c2.x).max(c3.x),
        c0.y.max(c1.y).max(c2.y).max(c3.y),
    )
}

fn sync_text_shader_separate_glyphs_fields(
    tree: &TreeTable,
    shaders: &ShaderTable,
    texts: &mut TextTable,
    layout: &mut LayoutTable,
    draw_order: &mut DrawOrder,
    text_node: NodeIdx,
) {
    if !text_node.is_some()
        || !tree.is_idx_alive(text_node)
        || tree.kind(text_node) != NodeKind::Text
    {
        return;
    }
    let text_id = TextId(tree.payload(text_node));
    let separate = shaders
        .owner_paint_awake(text_node, tree)
        .is_some_and(|sp_id| shaders.paint_separate_glyphs(sp_id));
    if texts.set_separate_glyphs(text_id, separate) {
        layout.mark_leaf_dirty(text_node);
        draw_order.mark_dirty(tree.stacking_ctx(text_node));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nxcb::{DecodeProblem, NxcbBuilder};

    const ROOT: ObjectRef = ObjectRef::Loaded(0);
    const TYPE_LAYOUT_STYLE: u16 = 420;
    const TYPE_NODE: u16 = 2;

    #[test]
    fn create_move_drop_and_generational_reuse() {
        let mut scene = Scene::new();

        // Build 3 boxes under root: [1, 2, 3].
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(1)))
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(2)));
        let receipt = scene.apply_command_buffer(&b.finish()).expect("batch 1");
        assert_eq!(receipt.created, vec![1, 2, 3]);
        assert_eq!(receipt.revision, 1);
        assert_eq!(scene.tree.live_count(), 4);

        let children: Vec<Option<CommandId>> = scene
            .tree
            .children(NodeIdx::ROOT)
            .map(|idx| scene.tree.command_id(idx))
            .collect();
        assert_eq!(children, vec![Some(1), Some(2), Some(3)]);

        // Move box 3 to first -> [3, 1, 2].
        let mut b = NxcbBuilder::new();
        b.move_element(ObjectRef::Id(3), ROOT, None);
        let receipt = scene.apply_command_buffer(&b.finish()).expect("move 3");
        assert_eq!(receipt.moved, vec![ObjectRef::Id(3)]);
        assert_eq!(receipt.revision, 2);

        let children: Vec<Option<CommandId>> = scene
            .tree
            .children(NodeIdx::ROOT)
            .map(|idx| scene.tree.command_id(idx))
            .collect();
        assert_eq!(children, vec![Some(3), Some(1), Some(2)]);

        // No-op move leaves revision unchanged and moved empty.
        let mut b = NxcbBuilder::new();
        b.move_element(ObjectRef::Id(3), ROOT, None);
        let receipt = scene.apply_command_buffer(&b.finish()).expect("noop move");
        assert!(receipt.moved.is_empty());
        assert_eq!(receipt.revision, 2);

        // Remember generational handle for box 1, then drop it and allocate box 4.
        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("box 1 live");
        let id1 = scene.tree.node_id(idx1).expect("node_id 1");

        let mut b = NxcbBuilder::new();
        b.drop_element(ObjectRef::Id(1));
        let receipt = scene.apply_command_buffer(&b.finish()).expect("drop 1");
        assert_eq!(receipt.dropped, vec![ObjectRef::Id(1)]);
        assert!(!scene.tree.is_alive(id1));

        // Slot is reused with bumped generation.
        let mut b = NxcbBuilder::new();
        b.create(4, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(2)));
        scene.apply_command_buffer(&b.finish()).expect("create 4");
        let idx4 = scene.resolve_ref(ObjectRef::Id(4)).expect("box 4 live");
        assert_eq!(idx4, idx1);
        assert!(!scene.tree.is_alive(id1));
        let id4 = scene.tree.node_id(idx4).expect("node_id 4");
        assert!(id4.generation > id1.generation);
    }

    #[test]
    fn leading_layout_style_seating_preserved() {
        let mut scene = Scene::new();
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_LAYOUT_STYLE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let box1 = scene.resolve_ref(ObjectRef::Id(1)).expect("box 1");
        let children: Vec<Option<CommandId>> = scene
            .tree
            .children(box1)
            .map(|idx| scene.tree.command_id(idx))
            .collect();
        // Leading style (2) stays first; box (3) with after=None seats after it.
        assert_eq!(children, vec![Some(2), Some(3)]);
    }

    #[test]
    fn atomic_refusal_leaves_scene_untouched() {
        let mut scene = Scene::new();
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None);
        scene.apply_command_buffer(&b.finish()).expect("seed");

        // Batch creates id 2, then tries to drop root -> refused atomically!
        let mut b = NxcbBuilder::new();
        b.create(2, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .drop_element(ROOT);
        let err = scene.apply_command_buffer(&b.finish()).unwrap_err();
        assert_eq!(
            err,
            ApplyError::Batch(BatchError {
                command: 1,
                problem: BatchProblem::DropRoot,
            })
        );
        assert_eq!(scene.revision(), 1);
        assert_eq!(scene.id_mark(), 1);
        assert!(scene.resolve_ref(ObjectRef::Id(2)).is_none());
    }

    #[test]
    fn dirty_subtree_transform_and_sleep_skip() {
        let mut scene = Scene::new();
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 10.0)
            .set_number(ObjectRef::Id(1), PROP_NODE_Y, 20.0)
            .set_number(ObjectRef::Id(1), PROP_OPACITY, 0.5)
            .create(2, TYPE_NODE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_NODE_X, 5.0)
            .set_number(ObjectRef::Id(2), PROP_NODE_Y, 3.0)
            .set_number(ObjectRef::Id(2), PROP_OPACITY, 0.5)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(1)))
            .set_number(ObjectRef::Id(3), PROP_NODE_X, 100.0);
        scene.apply_command_buffer(&b.finish()).expect("build");

        let stats = scene.advance(1.0 / 60.0);
        assert_eq!(stats.transforms_updated, 4); // root + 1 + 2 + 3

        let n2 = scene.resolve_ref(ObjectRef::Id(2)).expect("n2");
        let w2 = scene.transforms.world(n2);
        assert_eq!(w2[4], 15.0);
        assert_eq!(w2[5], 23.0);
        assert!((scene.transforms.render_opacity(n2) - 0.25).abs() < 1e-6);

        // Settled frame touches 0 nodes!
        let idle = scene.advance(1.0 / 60.0);
        assert_eq!(idle.transforms_updated, 0);

        // Mutating box 3 updates ONLY box 3 (not box 1 or node 2).
        let mut b = NxcbBuilder::new();
        b.set_number(ObjectRef::Id(3), PROP_NODE_X, 200.0);
        let r = scene.apply_command_buffer(&b.finish()).expect("move x");
        assert_eq!(r.written, 1);
        let partial = scene.advance(1.0 / 60.0);
        assert_eq!(partial.transforms_updated, 1);

        // Putting box 1 asleep skips updates until woken.
        assert!(scene.set_sleep(ObjectRef::Id(1), true));
        let mut b = NxcbBuilder::new();
        b.set_number(ObjectRef::Id(1), PROP_NODE_X, 50.0);
        scene
            .apply_command_buffer(&b.finish())
            .expect("edit sleeping");
        let sleeping = scene.advance(1.0 / 60.0);
        assert_eq!(sleeping.transforms_updated, 0);
        assert_eq!(scene.transforms.world(n2)[4], 15.0);

        // Waking refreshes box 1 + descendant node 2.
        assert!(scene.set_sleep(ObjectRef::Id(1), false));
        let woken = scene.advance(1.0 / 60.0);
        assert_eq!(woken.transforms_updated, 2);
        assert_eq!(scene.transforms.world(n2)[4], 55.0);
    }

    #[test]
    fn rejects_malformed_nxcb_buffers() {
        let mut scene = Scene::new();
        let err = scene.apply_command_buffer(b"NOPE").unwrap_err();
        assert!(matches!(
            err,
            ApplyError::Decode(DecodeError {
                offset: 0,
                command: None,
                problem: DecodeProblem::TooShort { length: 4 }
            })
        ));
    }

    #[test]
    fn css_flexbox_layout_and_incremental_swap() {
        use nux_kernels::css_layout::keys;

        let mut scene = Scene::with_size(400.0, 800.0);
        scene.set_root_css_property(keys::DISPLAY, BorrowedValue::Unsigned(1)); // Flex
        scene.set_root_css_property(keys::FLEX_DIRECTION, BorrowedValue::Unsigned(2)); // Column

        // List container with padding=12, row_gap=8, width=100%, border-box + 3 fixed-height rows.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), keys::DISPLAY, 1) // Flex
            .set_unsigned(ObjectRef::Id(2), keys::BOX_SIZING, 1) // BorderBox
            .set_unsigned(ObjectRef::Id(2), keys::FLEX_DIRECTION, 2) // Column
            .set_unsigned(ObjectRef::Id(2), keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), keys::WIDTH_KIND + 2, 100.0) // 100%
            .set_number(ObjectRef::Id(2), keys::PADDING_TOP, 12.0)
            .set_number(ObjectRef::Id(2), keys::PADDING_TOP + 2, 12.0)
            .set_number(ObjectRef::Id(2), keys::PADDING_TOP + 4, 12.0)
            .set_number(ObjectRef::Id(2), keys::PADDING_TOP + 6, 12.0)
            .set_number(ObjectRef::Id(2), keys::ROW_GAP, 8.0);

        // Rows 10, 20, 30 with equal height 50px.
        let mut after: Option<ObjectRef> = None;
        for row_id in [10u64, 20, 30] {
            let css_id = row_id + 1;
            b.create(row_id, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), after)
                .create(
                    css_id,
                    keys::LAYOUT_CSS_STYLE,
                    Some(ObjectRef::Id(row_id)),
                    None,
                )
                .set_unsigned(ObjectRef::Id(css_id), keys::DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(css_id), keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(css_id), keys::HEIGHT_KIND + 1, 50.0);
            after = Some(ObjectRef::Id(row_id));
        }

        scene.apply_command_buffer(&b.finish()).expect("build list");
        let stats = scene.advance(1.0 / 60.0);
        assert!(stats.layout.taffy_ran);

        let r10 = scene.layout_rect(ObjectRef::Id(10)).expect("r10");
        let r20 = scene.layout_rect(ObjectRef::Id(20)).expect("r20");
        let r30 = scene.layout_rect(ObjectRef::Id(30)).expect("r30");
        assert_eq!(
            r10,
            LayoutRect {
                x: 12.0,
                y: 12.0,
                width: 376.0,
                height: 50.0
            }
        );
        assert_eq!(
            r20,
            LayoutRect {
                x: 12.0,
                y: 70.0,
                width: 376.0,
                height: 50.0
            }
        );
        assert_eq!(
            r30,
            LayoutRect {
                x: 12.0,
                y: 128.0,
                width: 376.0,
                height: 50.0
            }
        );

        // World transform picks up layout (x, y) automatically.
        let idx30 = scene.resolve_ref(ObjectRef::Id(30)).expect("idx30");
        assert_eq!(scene.transforms.world(idx30)[4], 12.0);
        assert_eq!(scene.transforms.world(idx30)[5], 128.0);

        // Idle frame skips Taffy completely.
        let idle = scene.advance(1.0 / 60.0);
        assert!(!idle.layout.taffy_ran);
        assert_eq!(idle.transforms_updated, 0);

        // Swap row 10 and row 30 -> only 1 container children sync, 0 style syncs, 2 changed rects!
        let mut swap = NxcbBuilder::new();
        swap.move_element(ObjectRef::Id(30), ObjectRef::Id(1), None)
            .move_element(ObjectRef::Id(10), ObjectRef::Id(1), Some(ObjectRef::Id(20)));
        scene.apply_command_buffer(&swap.finish()).expect("swap");
        let s = scene.advance(1.0 / 60.0);
        assert!(s.layout.taffy_ran);
        assert_eq!(s.layout.styles_synced, 0);
        assert_eq!(s.layout.children_synced, 1);
        assert_eq!(s.layout.rects_changed, 2);
        assert_eq!(s.transforms_updated, 2);

        assert_eq!(scene.layout_rect(ObjectRef::Id(30)).expect("r30").y, 12.0);
        assert_eq!(scene.layout_rect(ObjectRef::Id(20)).expect("r20").y, 70.0);
        assert_eq!(scene.layout_rect(ObjectRef::Id(10)).expect("r10").y, 128.0);
    }

    #[test]
    fn draw_shapes_rebuilds_only_dirty_and_skips_sleeping() {
        use crate::shape::{
            PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_RECT_CORNER_TL, PROP_SOLID_COLOR_VALUE,
            TYPE_ELLIPSE, TYPE_FILL, TYPE_RECTANGLE, TYPE_SHAPE, TYPE_SOLID_COLOR,
        };
        use nux_render_api::RecordingFactory;

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_RECTANGLE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 80.0)
            .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 40.0)
            .set_number(ObjectRef::Id(3), PROP_RECT_CORNER_TL, 6.0)
            .create(4, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(5, TYPE_SOLID_COLOR, Some(ObjectRef::Id(4)), None)
            .set_color(ObjectRef::Id(5), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            .create(6, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(1)))
            .create(7, TYPE_SHAPE, Some(ObjectRef::Id(6)), None)
            .create(8, TYPE_ELLIPSE, Some(ObjectRef::Id(7)), None)
            .set_number(ObjectRef::Id(8), PROP_PATH_WIDTH, 30.0)
            .set_number(ObjectRef::Id(8), PROP_PATH_HEIGHT, 30.0)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(7)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00);
        scene.apply_command_buffer(&b.finish()).expect("build");
        scene.advance(1.0 / 60.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let s1 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(s1.shapes.shapes_rebuilt, 2);
        assert_eq!(s1.shapes.paints_synced, 2);
        assert_eq!(s1.draw.ctxs_rebuilt, 1);
        assert_eq!(s1.draw.shapes_drawn, 2);

        // Second draw with no changes rebuilds 0 shapes, 0 paints, 0 stacking contexts!
        let s2 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(s2.shapes.shapes_rebuilt, 0);
        assert_eq!(s2.shapes.paints_synced, 0);
        assert_eq!(s2.draw.ctxs_rebuilt, 0);
        assert_eq!(s2.draw.shapes_drawn, 2);

        // Editing color on shape 1 syncs ONLY 1 paint and rebuilds 0 shapes & 0 contexts!
        let mut b = NxcbBuilder::new();
        b.set_color(ObjectRef::Id(5), PROP_SOLID_COLOR_VALUE, 0xFF00_00FF);
        scene.apply_command_buffer(&b.finish()).expect("recolor");
        let s3 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(s3.shapes.shapes_rebuilt, 0);
        assert_eq!(s3.shapes.paints_synced, 1);
        assert_eq!(s3.draw.ctxs_rebuilt, 0);
        assert_eq!(s3.draw.shapes_drawn, 2);

        // Putting box 6 asleep skips shape 7 at draw time!
        assert!(scene.set_sleep(ObjectRef::Id(6), true));
        let s4 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(s4.draw.shapes_drawn, 1);
    }

    #[test]
    fn text_shapes_once_across_taffy_width_probes_and_draws_glyphs() {
        use std::any::Any;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use nux_kernels::css_layout::keys as css_keys;
        use nux_kernels::math::{raw_path::RawPath, vec2d::Vec2D};
        use nux_kernels::text::text_engine::{
            Axis, Coord, Feature, Font, FontBase, FontRef, GlyphId, GlyphRun, LineMetrics,
            Paragraph, TextRun, Unichar,
        };
        use nux_render_api::RecordingFactory;

        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT, PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT,
            TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
        };

        struct CountingMonoFont {
            base: FontBase,
            shape_calls: Arc<AtomicUsize>,
        }

        impl Font for CountingMonoFont {
            fn base(&self) -> &FontBase {
                &self.base
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn get_weight(&self) -> u16 {
                400
            }
            fn is_italic(&self) -> bool {
                false
            }
            fn features(&self) -> Vec<u32> {
                Vec::new()
            }
            fn has_glyph(&self, _value: Unichar) -> bool {
                true
            }
            fn codepoints(&self) -> Vec<Unichar> {
                Vec::new()
            }
            fn get_axis(&self, _index: u16) -> Axis {
                Axis {
                    tag: 0,
                    min: 0.0,
                    def: 0.0,
                    max: 0.0,
                }
            }
            fn get_axis_count(&self) -> u16 {
                0
            }
            fn get_axis_value(&self, _axis_tag: u32) -> f32 {
                0.0
            }
            fn get_feature_value(&self, _feature_tag: u32) -> u32 {
                0
            }
            fn with_options(&self, _coords: &[Coord], _features: &[Feature]) -> FontRef {
                Arc::new(Self {
                    base: FontBase::new(*self.base.line_metrics()),
                    shape_calls: Arc::clone(&self.shape_calls),
                })
            }
            fn get_path(&self, _glyph: GlyphId) -> RawPath {
                let mut p = RawPath::default();
                p.move_to(0.0, -0.7);
                p.line_to(0.5, -0.7);
                p.line_to(0.5, 0.0);
                p.line_to(0.0, 0.0);
                p.close();
                p
            }
            fn on_shape_text(
                &self,
                text: &[Unichar],
                runs: &[TextRun],
                _text_direction_flag: i32,
            ) -> Vec<Paragraph> {
                self.shape_calls.fetch_add(1, Ordering::Relaxed);
                let Some(first) = runs.first() else {
                    return Vec::new();
                };
                let mut gr = GlyphRun::new(text.len());
                gr.font = first.font.clone();
                gr.size = first.size;
                gr.line_height = first.line_height;
                gr.letter_spacing = first.letter_spacing;
                gr.style_id = first.style_id;
                let adv = first.size * 0.5;
                let mut x = 0.0f32;
                gr.xpos[0] = 0.0;
                for (i, &cp) in text.iter().enumerate() {
                    gr.glyphs[i] = (cp as u16).max(1);
                    gr.text_indices[i] = i as u32;
                    gr.advances[i] = adv;
                    gr.offsets[i] = Vec2D::default();
                    x += adv;
                    gr.xpos[i + 1] = x;
                }
                vec![Paragraph {
                    runs: vec![gr],
                    level: 0,
                }]
            }
        }

        let shape_calls = Arc::new(AtomicUsize::new(0));
        let font: FontRef = Arc::new(CountingMonoFont {
            base: FontBase::new(LineMetrics {
                ascent: -0.8,
                descent: 0.2,
                cap_height: 0.7,
                x_height: 0.5,
            }),
            shape_calls: Arc::clone(&shape_calls),
        });

        let mut scene = Scene::with_size(120.0, 400.0);
        scene.set_default_font(font);
        scene.set_root_css_property(css_keys::DISPLAY, BorrowedValue::Unsigned(1));
        scene.set_root_css_property(css_keys::FLEX_DIRECTION, BorrowedValue::Unsigned(2));

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .create(3, TYPE_TEXT, Some(ObjectRef::Id(1)), None)
            .create(4, TYPE_TEXT_STYLE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(5, TYPE_FILL, Some(ObjectRef::Id(4)), None)
            .create(6, TYPE_SOLID_COLOR, Some(ObjectRef::Id(5)), None)
            .set_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(7, TYPE_TEXT_RUN, Some(ObjectRef::Id(3)), None)
            .set_id(ObjectRef::Id(7), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(4))
            .set_text(
                ObjectRef::Id(7),
                PROP_TEXT_RUN_TEXT,
                "hello world wraps cleanly",
            );
        scene.apply_command_buffer(&b.finish()).expect("build text");

        // Layout probes Text across widths, yet HarfRust/shaping runs EXACTLY ONCE!
        scene.advance(1.0 / 60.0);
        assert_eq!(shape_calls.load(Ordering::Relaxed), 1);
        let r_narrow = scene.layout_rect(ObjectRef::Id(3)).expect("text rect");
        assert!(r_narrow.width <= 100.0 + 0.01);
        assert!(
            r_narrow.height >= 40.0,
            "wrapped text should span multiple lines: {r_narrow:?}"
        );

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let d1 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(d1.texts.texts_rebuilt, 1);
        assert_eq!(d1.draw.texts_drawn, 1);
        assert_eq!(shape_calls.load(Ordering::Relaxed), 1);

        // Widen parent container from 100px -> 300px: re-wraps WITHOUT re-shaping!
        let mut widen = NxcbBuilder::new();
        widen.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0);
        scene.apply_command_buffer(&widen.finish()).expect("widen");
        scene.advance(1.0 / 60.0);
        let r_wide = scene.layout_rect(ObjectRef::Id(3)).expect("wide text rect");
        assert!(
            r_wide.height < r_narrow.height,
            "widening container should reduce wrapped height: narrow={r_narrow:?} wide={r_wide:?}"
        );
        assert_eq!(
            shape_calls.load(Ordering::Relaxed),
            1,
            "resizing container must NOT re-run shaping"
        );
    }

    #[test]
    fn css_box_paint_and_image_replaced_layout_and_draw() {
        use std::any::Any;
        use std::rc::Rc;

        use nux_kernels::css_layout::keys as css_keys;
        use nux_render_api::{RecordingFactory, RenderImage, RenderImageSizeState};

        use crate::media::{PROP_IMAGE_ASSET_ID, PROP_IMAGE_FIT, TYPE_IMAGE};
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        struct StubImage {
            size: RenderImageSizeState,
            w: u32,
            h: u32,
        }
        impl StubImage {
            fn new(w: u32, h: u32) -> Rc<Self> {
                Rc::new(Self {
                    size: RenderImageSizeState::default(),
                    w,
                    h,
                })
            }
        }
        impl RenderImage for StubImage {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.w, self.h)
            }
            fn image_identity(&self) -> usize {
                (self.w as usize) << 16 | (self.h as usize)
            }
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
        }

        let mut scene = Scene::with_size(240.0, 240.0);
        scene.register_image(42, StubImage::new(200, 100));
        scene.set_root_css_property(css_keys::DISPLAY, BorrowedValue::Unsigned(1));
        scene.set_root_css_property(css_keys::FLEX_DIRECTION, BorrowedValue::Unsigned(2));

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 2) // hidden clip
            .set_number(ObjectRef::Id(2), css_keys::RADIUS_TOP_LEFT_PERCENT, 10.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 120.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(1)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFFAA_BBCC)
            .create(5, TYPE_IMAGE, Some(ObjectRef::Id(1)), None)
            .create(6, 1066, Some(ObjectRef::Id(5)), None) // LayoutParticipant
            .set_unsigned(ObjectRef::Id(5), PROP_IMAGE_ASSET_ID, 42)
            .set_unsigned(ObjectRef::Id(5), PROP_IMAGE_FIT, 1); // Contain
        scene.apply_command_buffer(&b.finish()).expect("box+img");
        scene.advance(1.0 / 60.0);

        // Box 1 is an explicit 200x120 replaced-picture host; its image fills its 200x120 content box.
        let img_rect = scene.layout_rect(ObjectRef::Id(5)).expect("img rect");
        assert_eq!(img_rect.width, 200.0);
        assert_eq!(img_rect.height, 120.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(stats.draw.boxes_drawn, 1);
        assert_eq!(stats.draw.clips_pushed, 1);
        assert_eq!(stats.draw.images_drawn, 1);
        assert!(factory.stream().contains("drawImage "));
    }

    #[test]
    fn linear_animation_cubic_spring_and_color_lerp() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_COLOR_VALUE, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_KEYFRAME_INTERP_ID, PROP_KEYFRAME_INTERP_TYPE,
            PROP_SPRING_BOUNCE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_COLOR,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_SPRING_INTERPOLATOR,
        };
        use crate::shape::{
            PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_RECTANGLE,
            TYPE_SHAPE, TYPE_SOLID_COLOR,
        };

        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_RECTANGLE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 40.0)
            .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 40.0)
            .create(4, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(5, TYPE_SOLID_COLOR, Some(ObjectRef::Id(4)), None)
            .set_color(ObjectRef::Id(5), PROP_SOLID_COLOR_VALUE, 0xFF00_0000)
            // Spring interpolator (bounce = 0.0 -> critically damped duration spring)
            .create(10, TYPE_SPRING_INTERPOLATOR, None, None)
            .set_number(ObjectRef::Id(10), PROP_SPRING_BOUNCE, 0.0)
            // OneShot 1.0s (60 frames @ 60fps) animation driving slot 0 (shape.x) and slot 1 (color)
            .create(11, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_LOOP, 0)
            .create(12, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(11)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_KEYED_OBJECT_ID, 0)
            .create(13, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(12)), None)
            .set_unsigned(
                ObjectRef::Id(13),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(13)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_INTERP_TYPE, 2)
            .set_id(
                ObjectRef::Id(14),
                PROP_KEYFRAME_INTERP_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(15, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(13)), None)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_FRAME, 60)
            .set_number(ObjectRef::Id(15), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            .create(16, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(11)), None)
            .set_unsigned(ObjectRef::Id(16), PROP_KEYED_OBJECT_ID, 1)
            .create(17, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(16)), None)
            .set_unsigned(
                ObjectRef::Id(17),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_SOLID_COLOR_VALUE),
            )
            .create(18, TYPE_KEYFRAME_COLOR, Some(ObjectRef::Id(17)), None)
            .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_color(ObjectRef::Id(18), PROP_KEYFRAME_COLOR_VALUE, 0xFF00_0000)
            .create(19, TYPE_KEYFRAME_COLOR, Some(ObjectRef::Id(17)), None)
            .set_unsigned(ObjectRef::Id(19), PROP_KEYFRAME_FRAME, 60)
            .set_color(ObjectRef::Id(19), PROP_KEYFRAME_COLOR_VALUE, 0xFFFF_FFFE)
            .play(
                20,
                ObjectRef::Id(11),
                &[Some(ObjectRef::Id(2)), Some(ObjectRef::Id(5))],
            );
        let receipt = scene.apply_command_buffer(&b.finish()).expect("anim batch");
        assert_eq!(receipt.played, vec![20]);

        let s_mid = scene.advance(0.5);
        assert!(s_mid.owes_time);
        let idx2 = scene.resolve_ref(ObjectRef::Id(2)).expect("shape");
        let x_mid = scene.transforms.world(idx2)[4];
        assert!(
            x_mid > 75.0 && x_mid < 100.0,
            "critically damped spring at t=0.5 should be past midpoint: {x_mid}"
        );
        let paint_id = PaintId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(5)).expect("c")),
        );
        let c_mid = scene.shapes.paint(paint_id).expect("paint").color;
        assert_eq!(c_mid, 0xFF80_807F);

        let s_end = scene.advance(0.5);
        assert!(
            !s_end.owes_time,
            "OneShot finished -> owes_time must be false"
        );
        assert_eq!(scene.transforms.world(idx2)[4], 100.0);
        assert_eq!(
            scene.shapes.paint(paint_id).expect("paint").color,
            0xFFFF_FFFE
        );
    }

    #[test]
    fn state_machine_inputs_triggers_and_crossfade_blend() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_CONDITION_INPUT_ID, PROP_CONDITION_OP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME,
            PROP_TRANSITION_DURATION, PROP_TRANSITION_STATE_TO_ID, TYPE_ANIMATION_STATE,
            TYPE_ENTRY_STATE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE,
            TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE, TYPE_STATE_MACHINE_BOOL,
            TYPE_STATE_MACHINE_LAYER, TYPE_STATE_TRANSITION, TYPE_TRANSITION_BOOL_CONDITION,
        };

        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            // Anim A: holds x = 0.0
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 1)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            // Anim B: holds x = 200.0
            .create(20, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_LOOP, 1)
            .create(21, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_KEYED_OBJECT_ID, 0)
            .create(22, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(21)), None)
            .set_unsigned(
                ObjectRef::Id(22),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(23, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(23), PROP_KEYFRAME_DOUBLE_VALUE, 200.0)
            // StateMachine: Entry -> State A --(active == true, 200ms blend)--> State B
            .create(30, TYPE_STATE_MACHINE, None, None)
            .create(31, TYPE_STATE_MACHINE_BOOL, Some(ObjectRef::Id(30)), None)
            .create(32, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(30)), None)
            .create(33, TYPE_ENTRY_STATE, Some(ObjectRef::Id(32)), None)
            .create(34, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(32)), None)
            .set_id(
                ObjectRef::Id(34),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .create(35, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(32)), None)
            .set_id(
                ObjectRef::Id(35),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            // Entry -> State A
            .create(36, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(33)), None)
            .set_id(
                ObjectRef::Id(36),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(34),
            )
            // State A -> State B (duration 200ms, active == true)
            .create(37, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(34)), None)
            .set_id(
                ObjectRef::Id(37),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(35),
            )
            .set_unsigned(ObjectRef::Id(37), PROP_TRANSITION_DURATION, 200)
            .create(
                38,
                TYPE_TRANSITION_BOOL_CONDITION,
                Some(ObjectRef::Id(37)),
                None,
            )
            .set_id(
                ObjectRef::Id(38),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(31),
            )
            .set_unsigned(ObjectRef::Id(38), PROP_CONDITION_OP, 0)
            .play(40, ObjectRef::Id(30), &[Some(ObjectRef::Id(1))]);
        scene.apply_command_buffer(&b.finish()).expect("sm batch");

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("box 1");
        scene.advance(0.016);
        assert_eq!(scene.transforms.world(idx1)[4], 0.0);

        // Set bool input active = true and advance 100ms (halfway through 200ms crossfade -> x = 100.0)
        let mut inp = NxcbBuilder::new();
        inp.input_bool(40, 31, true);
        scene.apply_command_buffer(&inp.finish()).expect("input");
        scene.advance(0.1);
        assert!(
            (scene.transforms.world(idx1)[4] - 100.0).abs() < 1e-3,
            "expected midpoint crossfade x=100, got {}",
            scene.transforms.world(idx1)[4]
        );

        // Advance another 100ms -> settled on State B (x = 200.0)
        scene.advance(0.1);
        assert!((scene.transforms.world(idx1)[4] - 200.0).abs() < 1e-3);
    }

    #[test]
    fn animation_follow_scroll_scrub_and_drop_with_exit() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_FOLLOW_AXIS,
            PROP_FOLLOW_RANGE_END, PROP_FOLLOW_RANGE_START, PROP_FOLLOW_RANGE_UNIT,
            PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_KEYFRAME_INTERP_TYPE, TYPE_ANIMATION_FOLLOW,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };

        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None) // scroll source
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ROOT), Some(ObjectRef::Id(1))) // scrubbed & exiting box
            // Follow animation: y goes 0 -> 100 over scroll y in [0, 200]
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .create(11, TYPE_ANIMATION_FOLLOW, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_FOLLOW_AXIS, 0)
            .set_unsigned(ObjectRef::Id(11), PROP_FOLLOW_RANGE_UNIT, 0)
            .set_number(ObjectRef::Id(11), PROP_FOLLOW_RANGE_START, 0.0)
            .set_number(ObjectRef::Id(11), PROP_FOLLOW_RANGE_END, 200.0)
            .create(12, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_KEYED_OBJECT_ID, 0)
            .create(13, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(12)), None)
            .set_unsigned(
                ObjectRef::Id(13),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_Y),
            )
            .create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(13)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(15, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(13)), None)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_FRAME, 60)
            .set_number(ObjectRef::Id(15), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            // Exit animation: opacity 1 -> 0 over 0.25s (15 frames @ 60fps)
            .create(20, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_DURATION, 15)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_LOOP, 0)
            .create(21, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_KEYED_OBJECT_ID, 0)
            .create(22, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(21)), None)
            .set_unsigned(
                ObjectRef::Id(22),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_OPACITY),
            )
            .create(23, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(23), PROP_KEYFRAME_DOUBLE_VALUE, 1.0)
            .create(24, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(24), PROP_KEYFRAME_FRAME, 15)
            .set_number(ObjectRef::Id(24), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .play_follow(
                30,
                Some(ObjectRef::Id(1)),
                ObjectRef::Id(10),
                &[Some(ObjectRef::Id(2))],
            );
        scene
            .apply_command_buffer(&b.finish())
            .expect("follow batch");

        let idx2 = scene.resolve_ref(ObjectRef::Id(2)).expect("box 2");
        scene.set_follow_source_sample(ObjectRef::Id(1), 0, 100.0, 400.0);
        scene.advance(0.016);
        assert!((scene.transforms.world(idx2)[5] - 50.0).abs() < 1e-3);

        // Drop box 2 with exit animation -> stays alive with LEAVING until 0.25s completes.
        let mut drop_b = NxcbBuilder::new();
        drop_b.drop_with_exit(
            ObjectRef::Id(2),
            ObjectRef::Id(20),
            &[Some(ObjectRef::Id(2))],
        );
        scene.apply_command_buffer(&drop_b.finish()).expect("exit");
        assert!(scene.tree.flags(idx2).contains(NodeFlags::LEAVING));

        let mid = scene.advance(0.125);
        assert!(mid.owes_time);
        assert!(scene.resolve_ref(ObjectRef::Id(2)).is_some());
        assert!((scene.transforms.render_opacity(idx2) - 0.5).abs() < 1e-2);

        let end = scene.advance(0.125);
        assert_eq!(end.motion.exits_completed, 1);
        assert!(
            scene.resolve_ref(ObjectRef::Id(2)).is_none(),
            "exited element dropped"
        );
    }

    #[test]
    fn stage3_hit_test_pressable_and_rounded_clip() {
        use nux_render_api::RecordingFactory;

        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        // Clipped rounded container 100x100 at (0, 0) with border-radius 50% (circle)
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 2)
            .set_number(ObjectRef::Id(2), css_keys::RADIUS_TOP_LEFT_PERCENT, 50.0)
            .set_number(
                ObjectRef::Id(2),
                css_keys::RADIUS_TOP_LEFT_PERCENT + 1,
                50.0,
            )
            .set_number(
                ObjectRef::Id(2),
                css_keys::RADIUS_TOP_LEFT_PERCENT + 2,
                50.0,
            )
            .set_number(
                ObjectRef::Id(2),
                css_keys::RADIUS_TOP_LEFT_PERCENT + 3,
                50.0,
            )
            // Back pressable button covering 100x100
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::PRESSABLE, 1)
            .set_color(
                ObjectRef::Id(4),
                css_keys::PRESS_BACKGROUND_COLOR,
                0x80ff_0000,
            )
            .set_number(ObjectRef::Id(4), css_keys::PRESS_OPACITY, 0.5)
            .set_number(ObjectRef::Id(4), css_keys::PRESS_SCALE, 0.9)
            // Front pressable button at (40, 40) size 40x40 (after box 3 so painted on top)
            .create(
                5,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None)
            .set_unsigned(ObjectRef::Id(6), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(6), css_keys::INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::INSET_TOP_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::INSET_TOP_KIND + 9, 1)
            .set_number(ObjectRef::Id(6), css_keys::INSET_TOP_KIND + 10, 40.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::PRESSABLE, 1);
        scene.apply_command_buffer(&b.finish()).expect("stage3 hit");
        scene.advance(0.0);

        let idx3 = scene.resolve_ref(ObjectRef::Id(3)).expect("back");
        let idx5 = scene.resolve_ref(ObjectRef::Id(5)).expect("front");

        // Corner (2, 2) is clipped out by 50% circular border-radius!
        assert_eq!(scene.hit_test(2.0, 2.0), None);
        // Center (50, 50) hits front box 5 in reverse paint order.
        assert_eq!(scene.hit_test(50.0, 50.0), Some(idx5));
        // Inside circle but outside front box hits back box 3.
        assert_eq!(scene.hit_test(25.0, 50.0), Some(idx3));

        // Press down on back box -> pressed_node is Some(idx3), eases pressed look over 120ms.
        let down = scene.pointer_down(25.0, 50.0);
        assert_eq!(down.pressed_node, Some(idx3));
        scene.advance(0.15);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw_pressed = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw_pressed.draw.boxes_drawn, 1);
        let rec = factory.canonical_recording().stream().to_owned();
        assert!(
            rec.contains("drawPath "),
            "expected pressed background overlay draw:\n{rec}"
        );

        // Dragging outside clears pressed visual, dragging back restores it, pointer_up clicks.
        let moved_out = scene.pointer_move(200.0, 200.0, 0.016);
        assert_eq!(moved_out.pressed_node, None);
        let moved_in = scene.pointer_move(25.0, 50.0, 0.016);
        assert_eq!(moved_in.pressed_node, Some(idx3));
        let up = scene.pointer_up(25.0, 50.0);
        assert_eq!(up.clicked_node, Some(idx3));
        assert_eq!(up.pressed_node, None);

        // CSS visibility: hidden excludes box 5 from hit-testing!
        let mut hide = NxcbBuilder::new();
        hide.set_unsigned(ObjectRef::Id(6), css_keys::VISIBILITY, 1);
        scene.apply_command_buffer(&hide.finish()).expect("hide");
        assert_eq!(scene.hit_test(50.0, 50.0), Some(idx3));
    }

    #[test]
    fn stage3_scroll_drag_inertia_and_live_follow() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_FOLLOW_AXIS, PROP_FOLLOW_RANGE_END,
            PROP_FOLLOW_RANGE_START, PROP_FOLLOW_RANGE_UNIT, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME,
            PROP_KEYFRAME_INTERP_TYPE, TYPE_ANIMATION_FOLLOW, TYPE_KEYED_OBJECT,
            TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::scroll::{PROP_DRAG_DIRECTION, TYPE_SCROLL_CONSTRAINT};

        let mut scene = Scene::with_size(300.0, 300.0);
        scene.set_scroll_platform(crate::scroll::ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        // Scrollable viewport 300x100 with 4 vertical rows of 100px -> max_scroll_y = 300.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1);

        let mut next_id = 10u64;
        let first_row_id = next_id;
        let mut prev_row: Option<ObjectRef> = None;
        for _ in 0..4 {
            let row = next_id;
            let style = next_id + 1;
            next_id += 2;
            b.create(row, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), prev_row)
                .create(
                    style,
                    css_keys::LAYOUT_CSS_STYLE,
                    Some(ObjectRef::Id(row)),
                    None,
                )
                .set_unsigned(ObjectRef::Id(style), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(style), css_keys::WIDTH_KIND + 1, 300.0)
                .set_unsigned(ObjectRef::Id(style), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(style), css_keys::HEIGHT_KIND + 1, 100.0)
                .set_number(ObjectRef::Id(style), css_keys::FLEX_SHRINK, 0.0);
            prev_row = Some(ObjectRef::Id(row));
        }

        // Progress indicator box driven live by AnimationFollow bound to scroll box 1!
        let indicator_id = 50u64;
        b.create(
            indicator_id,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Loaded(0)),
            None,
        )
        .create(60, TYPE_LINEAR_ANIMATION, None, None)
        .set_unsigned(ObjectRef::Id(60), PROP_ANIM_FPS, 60)
        .set_unsigned(ObjectRef::Id(60), PROP_ANIM_DURATION, 60)
        .create(61, TYPE_ANIMATION_FOLLOW, None, None)
        .set_unsigned(ObjectRef::Id(61), PROP_FOLLOW_AXIS, 0)
        .set_unsigned(ObjectRef::Id(61), PROP_FOLLOW_RANGE_UNIT, 1) // Fraction 0..1
        .set_number(ObjectRef::Id(61), PROP_FOLLOW_RANGE_START, 0.0)
        .set_number(ObjectRef::Id(61), PROP_FOLLOW_RANGE_END, 1.0)
        .create(62, TYPE_KEYED_OBJECT, None, None)
        .set_unsigned(ObjectRef::Id(62), PROP_KEYED_OBJECT_ID, 0)
        .create(63, TYPE_KEYED_PROPERTY, None, None)
        .set_unsigned(
            ObjectRef::Id(63),
            PROP_KEYED_PROPERTY_KEY,
            u32::from(PROP_NODE_X),
        )
        .create(64, TYPE_KEYFRAME_DOUBLE, None, None)
        .set_unsigned(ObjectRef::Id(64), PROP_KEYFRAME_FRAME, 0)
        .set_unsigned(ObjectRef::Id(64), PROP_KEYFRAME_INTERP_TYPE, 1)
        .set_number(ObjectRef::Id(64), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
        .create(65, TYPE_KEYFRAME_DOUBLE, None, None)
        .set_unsigned(ObjectRef::Id(65), PROP_KEYFRAME_FRAME, 60)
        .set_number(ObjectRef::Id(65), PROP_KEYFRAME_DOUBLE_VALUE, 300.0)
        .play_follow(
            70,
            Some(ObjectRef::Id(1)),
            ObjectRef::Id(60),
            &[Some(ObjectRef::Id(indicator_id))],
        );

        scene.apply_command_buffer(&b.finish()).expect("scroll");
        scene.advance(0.0);

        let scroll_box = scene.resolve_ref(ObjectRef::Id(1)).expect("scroll box");
        let first_row = scene
            .resolve_ref(ObjectRef::Id(first_row_id))
            .expect("row 0");
        let indicator = scene.resolve_ref(ObjectRef::Id(indicator_id)).expect("ind");
        let sid = scene
            .scrolls
            .scroll_for_node(scroll_box)
            .expect("scroll id");
        assert!((scene.scrolls.scroll(sid).unwrap().max_scroll_y() - 300.0).abs() < 1e-3);

        // Drag upward by 60px over 0.05s -> 10px slop removed => offset_y = 50, velocity_y = 1200 px/s.
        scene.pointer_down(50.0, 80.0);
        let mv = scene.pointer_move(50.0, 20.0, 0.05);
        assert_eq!(mv.scroll_active, Some(sid));
        scene.advance(0.016);
        let offset_after_drag = scene.scrolls.scroll(sid).unwrap().offset_y;
        assert!((offset_after_drag - 50.0).abs() < 1e-2);
        assert!((scene.transforms.world(first_row)[5] + 50.0).abs() < 1e-2);
        assert!(
            (scene.transforms.world(indicator)[4] - 50.0).abs() < 1e-2,
            "AnimationFollow must sample live ScrollConstraint directly"
        );

        // Release -> iOS 0.998/ms inertia glides forward and reports owes_time = true.
        scene.pointer_up(50.0, 20.0);
        let glide = scene.advance(0.05);
        assert!(glide.owes_time);
        assert!(scene.scrolls.scroll(sid).unwrap().offset_y > offset_after_drag + 10.0);

        // Wheel scroll clamps cleanly to max_scroll_y = 300.
        assert!(scene.scroll_wheel(50.0, 50.0, 0.0, 500.0));
        scene.advance(0.016);
        assert!((scene.scrolls.scroll(sid).unwrap().offset_y - 300.0).abs() < 1e-3);
        assert!((scene.transforms.world(indicator)[4] - 300.0).abs() < 1e-2);
    }

    #[test]
    fn stage3_focus_text_input_and_semantics_snapshot() {
        use crate::input::{
            PROP_TEXT_INPUT_MAX_CHARS, PROP_TEXT_INPUT_MULTILINE,
            PROP_TEXT_INPUT_SELECT_ALL_ON_FOCUS, PROP_TEXT_INPUT_TEXT, TYPE_TEXT_INPUT,
        };
        use crate::semantics::{
            PROP_SEMANTIC_IS_FOCUSABLE, PROP_SEMANTIC_IS_HIDDEN, PROP_SEMANTIC_LABEL,
            PROP_SEMANTIC_ROLE, STATE_BIT_FOCUSED, TYPE_SEMANTIC_DATA,
        };

        let mut scene = Scene::with_size(400.0, 200.0);
        let mut b = NxcbBuilder::new();
        // Focusable button with SemanticData
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .create(3, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SEMANTIC_ROLE, 1)
            .set_text(ObjectRef::Id(3), PROP_SEMANTIC_LABEL, "Submit")
            .set_bool(ObjectRef::Id(3), PROP_SEMANTIC_IS_FOCUSABLE, true)
            // TextInput field (after box 1 so focus order is btn -> ti)
            .create(
                4,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(5, TYPE_TEXT_INPUT, Some(ObjectRef::Id(4)), None)
            .set_text(ObjectRef::Id(5), PROP_TEXT_INPUT_TEXT, "Hi")
            .set_bool(ObjectRef::Id(5), PROP_TEXT_INPUT_MULTILINE, false)
            .set_unsigned(ObjectRef::Id(5), PROP_TEXT_INPUT_MAX_CHARS, 8)
            .set_bool(ObjectRef::Id(5), PROP_TEXT_INPUT_SELECT_ALL_ON_FOCUS, true)
            // Hidden semantic node (must be excluded from snapshot)
            .create(
                6,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(4)),
            )
            .create(7, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(6)), None)
            .set_text(ObjectRef::Id(7), PROP_SEMANTIC_LABEL, "Secret")
            .set_bool(ObjectRef::Id(7), PROP_SEMANTIC_IS_HIDDEN, true);
        scene.apply_command_buffer(&b.finish()).expect("sem");
        scene.advance(0.0);

        let btn = scene.resolve_ref(ObjectRef::Id(1)).expect("btn");
        let ti = scene.resolve_ref(ObjectRef::Id(5)).expect("ti");

        // Tab -> button focused -> snapshot includes Submit with live focused flag & bounds.
        assert_eq!(scene.advance_focus(false), Some(btn));
        let snap = scene.semantic_snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].label, "Submit");
        assert!(snap[0].focused);
        assert_ne!(snap[0].state_flags & STATE_BIT_FOCUSED, 0);
        assert!((snap[0].bounds.max_x - 120.0).abs() < 1e-3);
        assert!((snap[0].bounds.max_y - 40.0).abs() < 1e-3);

        // Tab -> TextInput focused with select_all_on_focus; typing replaces & respects max_chars.
        assert_eq!(scene.advance_focus(false), Some(ti));
        assert!(scene.insert_text("Hello\nWorld"));
        assert_eq!(scene.text_input_value(ObjectRef::Id(5)), Some("Hello Wo"));
        assert!(scene.backspace());
        assert_eq!(scene.text_input_value(ObjectRef::Id(5)), Some("Hello W"));
    }

    #[test]
    fn stage4_sparse_rig_two_bone_ik_and_skinned_points_path() {
        use crate::rig::{
            PROP_BONE_LENGTH, PROP_CONSTRAINT_STRENGTH, PROP_IK_PARENT_BONE_COUNT,
            PROP_ROOT_BONE_X, PROP_ROOT_BONE_Y, PROP_TARGETED_TARGET_ID, PROP_TENDON_BONE_ID,
            PROP_WEIGHT_INDICES, PROP_WEIGHT_VALUES, TYPE_BONE, TYPE_IK_CONSTRAINT, TYPE_ROOT_BONE,
            TYPE_SKIN, TYPE_TENDON, TYPE_WEIGHT,
        };
        use crate::shape::{
            PROP_PATH_IS_CLOSED, PROP_SOLID_COLOR_VALUE, PROP_VERTEX_X, PROP_VERTEX_Y, TYPE_FILL,
            TYPE_POINTS_PATH, TYPE_SHAPE, TYPE_SOLID_COLOR, TYPE_STRAIGHT_VERTEX,
        };
        use nux_render_api::RecordingFactory;

        // 1. Plain UI scene keeps RigTable completely empty (0 work).
        let mut plain = Scene::with_size(200.0, 200.0);
        assert!(plain.rigs.is_empty());
        let plain_stats = plain.advance(0.016);
        assert_eq!(plain_stats.rig.bones_synced, 0);
        assert_eq!(plain_stats.rig.constraints_solved, 0);
        assert_eq!(plain_stats.rig.skins_updated, 0);

        // 2. Rigged 2-bone IK chain (L1=100, L2=100) targeting (100, 100) + skinned PointsPath.
        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // Target node at (100, 100)
            .create(2, 2, Some(ObjectRef::Id(1)), None) // Node
            .set_number(ObjectRef::Id(2), PROP_NODE_X, 100.0)
            .set_number(ObjectRef::Id(2), PROP_NODE_Y, 100.0)
            // RootBone at (0, 0) length 100 -> child Bone length 100 -> IKConstraint
            .create(3, TYPE_ROOT_BONE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(3), PROP_ROOT_BONE_X, 0.0)
            .set_number(ObjectRef::Id(3), PROP_ROOT_BONE_Y, 0.0)
            .set_number(ObjectRef::Id(3), PROP_BONE_LENGTH, 100.0)
            .create(4, TYPE_BONE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_BONE_LENGTH, 100.0)
            .create(5, TYPE_IK_CONSTRAINT, Some(ObjectRef::Id(4)), None)
            .set_id(ObjectRef::Id(5), PROP_TARGETED_TARGET_ID, ObjectRef::Id(2))
            .set_unsigned(ObjectRef::Id(5), PROP_IK_PARENT_BONE_COUNT, 1)
            .set_number(ObjectRef::Id(5), PROP_CONSTRAINT_STRENGTH, 1.0)
            // Shape -> PointsPath -> 3 StraightVertex + Skin + Tendon bound to Bone 4
            .create(10, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(11, TYPE_POINTS_PATH, Some(ObjectRef::Id(10)), None)
            .set_bool(ObjectRef::Id(11), PROP_PATH_IS_CLOSED, true)
            .create(12, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(11)), None)
            .set_number(ObjectRef::Id(12), PROP_VERTEX_X, 0.0)
            .set_number(ObjectRef::Id(12), PROP_VERTEX_Y, 0.0)
            .create(13, TYPE_WEIGHT, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_WEIGHT_INDICES, 1) // tendon 0 -> matrix index 1
            .set_unsigned(ObjectRef::Id(13), PROP_WEIGHT_VALUES, 255)
            .create(
                14,
                TYPE_STRAIGHT_VERTEX,
                Some(ObjectRef::Id(11)),
                Some(ObjectRef::Id(12)),
            )
            .set_number(ObjectRef::Id(14), PROP_VERTEX_X, 100.0)
            .set_number(ObjectRef::Id(14), PROP_VERTEX_Y, 0.0)
            .create(15, TYPE_WEIGHT, Some(ObjectRef::Id(14)), None)
            .set_unsigned(ObjectRef::Id(15), PROP_WEIGHT_INDICES, 1)
            .set_unsigned(ObjectRef::Id(15), PROP_WEIGHT_VALUES, 255)
            .create(
                16,
                TYPE_STRAIGHT_VERTEX,
                Some(ObjectRef::Id(11)),
                Some(ObjectRef::Id(14)),
            )
            .set_number(ObjectRef::Id(16), PROP_VERTEX_X, 50.0)
            .set_number(ObjectRef::Id(16), PROP_VERTEX_Y, 20.0)
            .create(17, TYPE_WEIGHT, Some(ObjectRef::Id(16)), None)
            .set_unsigned(ObjectRef::Id(17), PROP_WEIGHT_INDICES, 1)
            .set_unsigned(ObjectRef::Id(17), PROP_WEIGHT_VALUES, 255)
            .create(18, TYPE_SKIN, Some(ObjectRef::Id(11)), None)
            .create(19, TYPE_TENDON, Some(ObjectRef::Id(18)), None)
            .set_id(ObjectRef::Id(19), PROP_TENDON_BONE_ID, ObjectRef::Id(4))
            .create(20, TYPE_FILL, Some(ObjectRef::Id(10)), None)
            .create(21, TYPE_SOLID_COLOR, Some(ObjectRef::Id(20)), None)
            .set_color(ObjectRef::Id(21), PROP_SOLID_COLOR_VALUE, 0xff11_2233);

        scene.apply_command_buffer(&b.finish()).expect("rig batch");
        assert!(!scene.rigs.is_empty());

        let stats = scene.advance(0.016);
        assert_eq!(stats.rig.bones_synced, 1);
        assert_eq!(stats.rig.constraints_solved, 1);
        assert_eq!(stats.rig.skins_updated, 1);

        // Verify lower bone tip (100, 0) in bone 4 local space reaches target (100, 100)!
        let bone4 = scene.resolve_ref(ObjectRef::Id(4)).expect("bone 4");
        let tip = scene.transforms.world(bone4) * nux_kernels::math::vec2d::Vec2D::new(100.0, 0.0);
        assert!(
            (tip.x - 100.0).abs() < 1e-2 && (tip.y - 100.0).abs() < 1e-2,
            "2-bone IK tip must reach (100, 100), got ({}, {})",
            tip.x,
            tip.y
        );

        // Verify skinned PointsPath draws cleanly into RecordingFactory.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw_stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw_stats.shapes.shapes_rebuilt, 1);
        assert_eq!(draw_stats.draw.shapes_drawn, 1);
        let rec = factory.canonical_recording().stream().to_owned();
        assert!(
            rec.contains("drawPath ") && rec.contains("color=0xff112233"),
            "expected skinned PointsPath drawPath:\n{rec}"
        );
    }

    #[test]
    fn parity1_gradients_feather_trim_and_dash_effects() {
        use crate::shape::{
            PROP_DASH_LENGTH, PROP_FEATHER_OFFSET_X, PROP_FEATHER_OFFSET_Y, PROP_FEATHER_STRENGTH,
            PROP_GRADIENT_END_X, PROP_GRADIENT_END_Y, PROP_GRADIENT_START_X, PROP_GRADIENT_START_Y,
            PROP_GRADIENT_STOP_COLOR, PROP_GRADIENT_STOP_POSITION, PROP_PATH_HEIGHT,
            PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, PROP_STROKE_THICKNESS, PROP_TRIM_END,
            PROP_TRIM_START, TYPE_DASH, TYPE_DASH_PATH, TYPE_FEATHER, TYPE_FILL,
            TYPE_GRADIENT_STOP, TYPE_LINEAR_GRADIENT, TYPE_RECTANGLE, TYPE_SHAPE, TYPE_SOLID_COLOR,
            TYPE_STROKE, TYPE_TRIM_PATH,
        };
        use nux_render_api::RecordingFactory;

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // Shape 1: Rectangle with LinearGradient + Feather (offset 4, 6; strength 8)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_RECTANGLE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 100.0)
            .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 60.0)
            .create(4, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(5, TYPE_LINEAR_GRADIENT, Some(ObjectRef::Id(4)), None)
            .set_number(ObjectRef::Id(5), PROP_GRADIENT_START_X, 0.0)
            .set_number(ObjectRef::Id(5), PROP_GRADIENT_START_Y, 0.0)
            .set_number(ObjectRef::Id(5), PROP_GRADIENT_END_X, 100.0)
            .set_number(ObjectRef::Id(5), PROP_GRADIENT_END_Y, 0.0)
            .create(6, TYPE_GRADIENT_STOP, Some(ObjectRef::Id(5)), None)
            .set_number(ObjectRef::Id(6), PROP_GRADIENT_STOP_POSITION, 0.0)
            .set_color(ObjectRef::Id(6), PROP_GRADIENT_STOP_COLOR, 0xffff_0000)
            .create(
                7,
                TYPE_GRADIENT_STOP,
                Some(ObjectRef::Id(5)),
                Some(ObjectRef::Id(6)),
            )
            .set_number(ObjectRef::Id(7), PROP_GRADIENT_STOP_POSITION, 1.0)
            .set_color(ObjectRef::Id(7), PROP_GRADIENT_STOP_COLOR, 0xff00_00ff)
            .create(8, TYPE_FEATHER, Some(ObjectRef::Id(4)), None)
            .set_number(ObjectRef::Id(8), PROP_FEATHER_STRENGTH, 8.0)
            .set_number(ObjectRef::Id(8), PROP_FEATHER_OFFSET_X, 4.0)
            .set_number(ObjectRef::Id(8), PROP_FEATHER_OFFSET_Y, 6.0)
            // Stroke on same shape with TrimPath (0..0.5) + DashPath (10px dash, 5px gap)
            .create(
                9,
                TYPE_STROKE,
                Some(ObjectRef::Id(2)),
                Some(ObjectRef::Id(4)),
            )
            .set_number(ObjectRef::Id(9), PROP_STROKE_THICKNESS, 2.0)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xff00_ff00)
            .create(11, TYPE_TRIM_PATH, Some(ObjectRef::Id(9)), None)
            .set_number(ObjectRef::Id(11), PROP_TRIM_START, 0.0)
            .set_number(ObjectRef::Id(11), PROP_TRIM_END, 0.5)
            .create(12, TYPE_DASH_PATH, Some(ObjectRef::Id(9)), None)
            .create(13, TYPE_DASH, Some(ObjectRef::Id(12)), None)
            .set_number(ObjectRef::Id(13), PROP_DASH_LENGTH, 10.0)
            .create(
                14,
                TYPE_DASH,
                Some(ObjectRef::Id(12)),
                Some(ObjectRef::Id(13)),
            )
            .set_number(ObjectRef::Id(14), PROP_DASH_LENGTH, 5.0);

        scene.apply_command_buffer(&b.finish()).expect("visual fx");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(stats.draw.shapes_drawn, 1);

        let rec = factory.canonical_recording().stream().to_owned();
        assert!(
            rec.contains("feather=8") && rec.contains("shader="),
            "expected feathered gradient fill in recording:\n{rec}"
        );
        assert!(
            rec.contains("transform matrix=[1,0,0,1,4,6]"),
            "expected feather offset transform (4, 6) in recording:\n{rec}"
        );
        // Dashed + trimmed stroke emits multiple `move` segments instead of a single closed rect!
        let stroke_line = rec
            .lines()
            .find(|l| l.contains("style=stroke") && l.contains("color=0xff00ff00"))
            .expect("dashed trimmed stroke drawPath");
        assert!(
            stroke_line.matches("move").count() >= 4,
            "expected multiple dashed segments in trimmed stroke:\n{stroke_line}"
        );
    }

    #[test]
    fn parity1_clipping_shape_and_z_index_stacking_order() {
        use crate::draw_order::{PROP_CLIP_SOURCE_ID, TYPE_CLIPPING_SHAPE};
        use crate::shape::{
            PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, TYPE_ELLIPSE, TYPE_FILL,
            TYPE_SHAPE, TYPE_SOLID_COLOR,
        };
        use nux_render_api::RecordingFactory;

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        // Clip source circle shape + three z-indexed boxes created in order [z=10, z=-1, z=0].
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_ELLIPSE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 80.0)
            .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 80.0)
            // Box A: z-index = 10 (red)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::Z_INDEX, 10.0)
            .create(12, TYPE_FILL, Some(ObjectRef::Id(10)), None)
            .create(13, TYPE_SOLID_COLOR, Some(ObjectRef::Id(12)), None)
            .set_color(ObjectRef::Id(13), PROP_SOLID_COLOR_VALUE, 0xffff_0000)
            // Box B: z-index = -1 (green), clipped by ClippingShape referencing shape 2!
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::Z_INDEX, -1.0)
            .create(22, TYPE_FILL, Some(ObjectRef::Id(20)), None)
            .create(23, TYPE_SOLID_COLOR, Some(ObjectRef::Id(22)), None)
            .set_color(ObjectRef::Id(23), PROP_SOLID_COLOR_VALUE, 0xff00_ff00)
            .create(24, TYPE_CLIPPING_SHAPE, Some(ObjectRef::Id(20)), None)
            .set_id(ObjectRef::Id(24), PROP_CLIP_SOURCE_ID, ObjectRef::Id(2))
            // Box C: z-index = auto/0 (blue)
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(20)),
            )
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(32, TYPE_FILL, Some(ObjectRef::Id(30)), None)
            .create(33, TYPE_SOLID_COLOR, Some(ObjectRef::Id(32)), None)
            .set_color(ObjectRef::Id(33), PROP_SOLID_COLOR_VALUE, 0xff00_00ff);

        scene.apply_command_buffer(&b.finish()).expect("z-index");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(stats.draw.boxes_drawn, 3);
        assert!(stats.draw.clips_pushed >= 1, "expected ClippingShape clip");

        let rec = factory.canonical_recording().stream().to_owned();
        let pos_green = rec.find("color=0xff00ff00").expect("green z=-1");
        let pos_blue = rec.find("color=0xff0000ff").expect("blue z=0");
        let pos_red = rec.find("color=0xffff0000").expect("red z=10");
        assert!(
            pos_green < pos_blue && pos_blue < pos_red,
            "expected paint order z=-1 (green) < z=0 (blue) < z=10 (red):\n{rec}"
        );
    }

    #[test]
    fn parity1_text_decorations_caret_selection_and_pressable_run() {
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_DECORATION_LINE, PROP_TEXT_RUN_PRESSABLE, PROP_TEXT_RUN_STYLE_ID,
            PROP_TEXT_RUN_TEXT, PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT, TYPE_TEXT_RUN,
            TYPE_TEXT_STYLE, TYPE_TEXT_STYLE_DECORATION,
        };
        use nux_render_api::RecordingFactory;

        let font = nux_kernels::text::font_hb::HbFont::decode(include_bytes!(
            "../../../fixtures/fonts/roboto-input.ttf"
        ))
        .expect("decode roboto font");

        let mut scene = Scene::with_size(300.0, 120.0);
        scene.set_default_font(font);

        let mut b = NxcbBuilder::new();
        // Pressable outer box containing Text with a pressable underlined run ("Click")!
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 60.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::PRESSABLE, 1)
            .create(3, TYPE_TEXT, Some(ObjectRef::Id(1)), None)
            .create(4, TYPE_TEXT_STYLE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(5, TYPE_FILL, Some(ObjectRef::Id(4)), None)
            .create(6, TYPE_SOLID_COLOR, Some(ObjectRef::Id(5)), None)
            .set_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xff11_1111)
            .create(7, TYPE_TEXT_STYLE_DECORATION, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_TEXT_DECORATION_LINE, 3) // underline + strike
            .create(8, TYPE_TEXT_RUN, Some(ObjectRef::Id(3)), None)
            .set_id(ObjectRef::Id(8), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(4))
            .set_text(ObjectRef::Id(8), PROP_TEXT_RUN_TEXT, "Click here")
            .set_bool(ObjectRef::Id(8), PROP_TEXT_RUN_PRESSABLE, true);

        scene.apply_command_buffer(&b.finish()).expect("text fx");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw.draw.texts_drawn, 1);

        let text_idx = scene.resolve_ref(ObjectRef::Id(3)).expect("text");
        let run_idx = scene.resolve_ref(ObjectRef::Id(8)).expect("run");
        let text_id = TextId(scene.tree.payload(text_idx));

        // Caret & selection geometry computed directly from shaped lines.
        let c0 = scene.texts.caret_rect(text_id, 0).expect("caret 0");
        let c5 = scene.texts.caret_rect(text_id, 5).expect("caret 5");
        assert!(c5.min_x > c0.min_x);
        let sel = scene.texts.selection_rects(text_id, 0, 5);
        assert_eq!(sel.len(), 1);
        assert!(sel[0].width() > 20.0);

        // Pressable TextValueRun takes presses BEFORE its enclosing pressable box!
        let mid_x = (sel[0].min_x + sel[0].max_x) * 0.5;
        let mid_y = (sel[0].min_y + sel[0].max_y) * 0.5;
        let down = scene.pointer_down(mid_x, mid_y);
        assert_eq!(down.hit, Some(run_idx));
        assert_eq!(down.pressed_node, Some(run_idx));
        let up = scene.pointer_up(mid_x, mid_y);
        assert_eq!(up.clicked_node, Some(run_idx));
    }

    #[test]
    fn parity2_leaving_layout_state_reflows_siblings_and_drops_on_exit() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, TYPE_KEYED_OBJECT,
            TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        // Column container with two 40px rows: Row A (y=0) and Row B (y=40).
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2) // Column
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            // Row A
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 40.0)
            // Row B after Row A
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 40.0);
        scene.apply_command_buffer(&b.finish()).expect("init rows");
        scene.advance(0.0);

        let rect_a = scene.layout_rect(ObjectRef::Id(10)).expect("row A");
        let rect_b = scene.layout_rect(ObjectRef::Id(20)).expect("row B");
        assert!((rect_a.y - 0.0).abs() < 1e-3);
        assert!((rect_b.y - 40.0).abs() < 1e-3);

        // Drop Row A with a 0.5s opacity fade-out exit animation.
        let mut exit_b = NxcbBuilder::new();
        exit_b
            .create(100, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(100), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(100), PROP_ANIM_DURATION, 30)
            .create(101, TYPE_KEYED_OBJECT, None, None)
            .set_unsigned(ObjectRef::Id(101), PROP_KEYED_OBJECT_ID, 0)
            .create(102, TYPE_KEYED_PROPERTY, None, None)
            .set_unsigned(
                ObjectRef::Id(102),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_OPACITY),
            )
            .create(103, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(103), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(103), PROP_KEYFRAME_DOUBLE_VALUE, 1.0)
            .create(104, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(104), PROP_KEYFRAME_FRAME, 30)
            .set_number(ObjectRef::Id(104), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .drop_with_exit(
                ObjectRef::Id(10),
                ObjectRef::Id(100),
                &[Some(ObjectRef::Id(10))],
            );
        scene
            .apply_command_buffer(&exit_b.finish())
            .expect("drop with exit");

        // Halfway through exit (0.25s): Row A is still alive & anchored at y=0 with opacity ~0.5,
        // while Row B has ALREADY reflowed up to y=0 because Row A left parent Taffy flow!
        let mid = scene.advance(0.25);
        assert!(mid.owes_time);
        let a_idx = scene.resolve_ref(ObjectRef::Id(10)).expect("row A alive");
        assert!((scene.transforms.render_opacity(a_idx) - 0.5).abs() < 0.05);
        let rect_a_leaving = scene.layout_rect(ObjectRef::Id(10)).expect("row A rect");
        let rect_b_reflowed = scene.layout_rect(ObjectRef::Id(20)).expect("row B rect");
        assert!((rect_a_leaving.y - 0.0).abs() < 1e-3);
        assert!((rect_a_leaving.height - 40.0).abs() < 1e-3);
        assert!(
            (rect_b_reflowed.y - 0.0).abs() < 1e-3,
            "expected Row B to reflow to y=0 while Row A leaves, got y={}",
            rect_b_reflowed.y
        );

        // Complete the exit: Row A is automatically dropped.
        scene.advance(0.30);
        assert!(scene.resolve_ref(ObjectRef::Id(10)).is_none());
        assert!(scene.resolve_ref(ObjectRef::Id(20)).is_some());
    }

    #[test]
    fn parity2_state_transition_hold_pauses_and_releases_without_jump() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_CONDITION_INPUT_ID, PROP_CONDITION_OP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME,
            PROP_SM_BOOL_VALUE, PROP_TRANSITION_IS_HOLD, PROP_TRANSITION_STATE_TO_ID,
            TYPE_ANIMATION_STATE, TYPE_ENTRY_STATE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE,
            TYPE_STATE_MACHINE_BOOL, TYPE_STATE_MACHINE_LAYER, TYPE_STATE_TRANSITION,
            TYPE_TRANSITION_BOOL_CONDITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // 1s animation driving x: 0 -> 100
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .create(11, TYPE_KEYED_OBJECT, None, None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, None, None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(14, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 60)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            // StateMachine with bool `hold` input and self-transition hold on AnimState
            .create(20, TYPE_STATE_MACHINE, None, None)
            .create(21, TYPE_STATE_MACHINE_BOOL, None, None)
            .set_bool(ObjectRef::Id(21), PROP_SM_BOOL_VALUE, false)
            .create(22, TYPE_STATE_MACHINE_LAYER, None, None)
            .create(23, TYPE_ENTRY_STATE, None, None)
            .create(24, TYPE_STATE_TRANSITION, None, None)
            .set_id(
                ObjectRef::Id(24),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .create(25, TYPE_ANIMATION_STATE, None, None)
            .set_id(
                ObjectRef::Id(25),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .create(26, TYPE_STATE_TRANSITION, None, None)
            .set_id(
                ObjectRef::Id(26),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .set_bool(ObjectRef::Id(26), PROP_TRANSITION_IS_HOLD, true)
            .create(27, TYPE_TRANSITION_BOOL_CONDITION, None, None)
            .set_id(
                ObjectRef::Id(27),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(21),
            )
            .set_unsigned(ObjectRef::Id(27), PROP_CONDITION_OP, 0) // equal true
            .play(30, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))]);
        scene.apply_command_buffer(&b.finish()).expect("sm hold");

        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
        scene.advance(0.0); // enter AnimState at t=0
        scene.advance(0.25); // x = 25
        assert!((scene.transforms.x[box_idx.as_usize()] - 25.0).abs() < 0.5);

        // Turn hold ON: advance 10 seconds — x must stay frozen at 25 with zero writes!
        let mut hold_on = NxcbBuilder::new();
        hold_on.input_bool(30, 21, true);
        scene
            .apply_command_buffer(&hold_on.finish())
            .expect("hold on");
        let stats_held = scene.advance(10.0);
        assert!(stats_held.owes_time);
        assert_eq!(stats_held.motion.writes_emitted, 0);
        assert!((scene.transforms.x[box_idx.as_usize()] - 25.0).abs() < 0.5);

        // Turn hold OFF: advance 0.25s — resumes from exact paused 0.25s -> 0.50s (x = 50), no jump!
        let mut hold_off = NxcbBuilder::new();
        hold_off.input_bool(30, 21, false);
        scene
            .apply_command_buffer(&hold_off.finish())
            .expect("hold off");
        scene.advance(0.25);
        assert!(
            (scene.transforms.x[box_idx.as_usize()] - 50.0).abs() < 0.5,
            "expected x=50 after hold release, got {}",
            scene.transforms.x[box_idx.as_usize()]
        );
    }

    #[test]
    fn parity2_property_transition_easing_reversing_and_reduce_motion() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .create(2, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DURATION, 1.0)
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(2), PROP_PROP_TRANSITION_REDUCIBLE, true);
        scene.apply_command_buffer(&b.finish()).expect("pt create");

        // Before first presented step, there is no before-change style -> lands immediately.
        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 10.0);
        assert!((scene.transforms.x[box_idx.as_usize()] - 10.0).abs() < 1e-4);

        // Present first frame -> now box has a before-change style!
        scene.advance(0.0);

        // Driver write to 110.0 starts a 1.0s linear transition from 10.0 -> 110.0.
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 110.0);
        assert!((scene.transforms.x[box_idx.as_usize()] - 10.0).abs() < 1e-4);

        let mid = scene.advance(0.5);
        assert!(mid.owes_time);
        assert!((scene.transforms.x[box_idx.as_usize()] - 60.0).abs() < 0.5);

        // Reversing back to 10.0 shortens duration to 0.5s (CSS Transitions 1 rule 4.3)!
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 10.0);
        scene.advance(0.25); // halfway back: 60 -> 35
        assert!((scene.transforms.x[box_idx.as_usize()] - 35.0).abs() < 0.5);
        scene.advance(0.25); // lands at 10.0
        assert!((scene.transforms.x[box_idx.as_usize()] - 10.0).abs() < 1e-4);
        assert_eq!(scene.motions.active_property_transition_count(), 0);

        // Under reduce_motion=true, reducible transitions land immediately!
        scene.set_reduce_motion(true);
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 200.0);
        assert!((scene.transforms.x[box_idx.as_usize()] - 200.0).abs() < 1e-4);
        assert_eq!(scene.motions.active_property_transition_count(), 0);
    }

    #[test]
    fn set_property_immediate_writes_directly_without_starting_or_snapping_other_transitions() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SHAPE, TYPE_SOLID_COLOR};

        let mut scene = Scene::with_size(400.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 10.0)
            .set_number(ObjectRef::Id(1), PROP_NODE_Y, 20.0)
            .create(2, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DURATION, 1.0)
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(2), PROP_PROP_TRANSITION_REDUCIBLE, false)
            .create(3, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_Y),
            )
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DURATION, 1.0)
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(3), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .create(4, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(5, TYPE_FILL, Some(ObjectRef::Id(4)), None)
            .create(6, TYPE_SOLID_COLOR, Some(ObjectRef::Id(5)), None)
            .set_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(7, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(6)), None)
            .set_unsigned(
                ObjectRef::Id(7),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_SOLID_COLOR_VALUE),
            )
            .set_number(ObjectRef::Id(7), PROP_PROP_TRANSITION_DURATION, 1.0)
            .set_number(ObjectRef::Id(7), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(7), PROP_PROP_TRANSITION_REDUCIBLE, false);
        scene
            .apply_command_buffer(&b.finish())
            .expect("scene setup");
        scene.advance(0.0);

        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
        let color_slot = scene.command_slot(6).expect("color slot");

        // Start transitions on Y (unrelated), X (numeric), and solid color (non-reducible color).
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_Y, 120.0);
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 90.0);
        scene.set_driver_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00);
        assert_eq!(scene.motions.active_property_transition_count(), 3);

        // Incompatible value kind must return false WITHOUT canceling running transitions!
        assert!(!scene.set_property_color_immediate(ObjectRef::Id(1), PROP_NODE_X, 0xFFFF_0000));
        assert!(!scene.set_property_number_immediate(
            ObjectRef::Id(6),
            PROP_SOLID_COLOR_VALUE,
            1.0,
        ));
        assert_eq!(scene.motions.active_property_transition_count(), 3);

        // Immediate numeric scrub writing the CURRENT displayed value still cancels X's transition.
        assert!(scene.set_property_number_immediate(ObjectRef::Id(1), PROP_NODE_X, 10.0));
        assert_eq!(scene.motions.active_property_transition_count(), 2);

        // Start X transition again, then verify PROP_NODE_X_ALT alias (key 9) cancels PROP_NODE_X (key 13).
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 90.0);
        assert_eq!(scene.motions.active_property_transition_count(), 3);
        assert!(
            scene
                .motions
                .cancel_property_transition(box_idx, PROP_NODE_X_ALT)
        );
        assert_eq!(scene.motions.active_property_transition_count(), 2);

        // Standalone spring transition on X must also be canceled by immediate numeric scrub!
        scene
            .motions
            .start_spring_transition(crate::motion::SpringTransition {
                target: box_idx,
                property: PROP_NODE_X,
                from: 10.0,
                to: 250.0,
                elapsed: 0.0,
                duration: 1.0,
                spring: crate::motion::InterpolatorDef::CubicEase {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                },
            });
        // Restart X CSS transition too and scrub to 75.0: writes directly, cancels BOTH X transitions.
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 90.0);
        assert_eq!(scene.motions.active_property_transition_count(), 3);
        assert!(scene.set_property_number_immediate(ObjectRef::Id(1), PROP_NODE_X, 75.0));
        assert!((scene.transforms.x[box_idx.as_usize()] - 75.0).abs() < 1e-4);
        assert_eq!(scene.motions.active_property_transition_count(), 2);

        // Immediate color scrub cancels the active color transition and writes directly while Y stays active.
        assert!(scene.set_property_color_immediate(
            ObjectRef::Id(6),
            PROP_SOLID_COLOR_VALUE,
            0xFFAA_BBCC,
        ));
        assert_eq!(
            scene.read_property(
                color_slot,
                PROP_SOLID_COLOR_VALUE,
                DriverPropertyKind::Color,
            ),
            Some(OwnedPropertyValue::Color(0xFFAA_BBCC)),
        );
        assert_eq!(scene.motions.active_property_transition_count(), 1);

        // Advancing 0.5s progresses unrelated Y halfway while X and color stay at their scrubbed values.
        scene.advance(0.5);
        assert!((scene.transforms.x[box_idx.as_usize()] - 75.0).abs() < 1e-4);
        assert!((scene.transforms.y[box_idx.as_usize()] - 70.0).abs() < 0.5);
        assert_eq!(
            scene.read_property(
                color_slot,
                PROP_SOLID_COLOR_VALUE,
                DriverPropertyKind::Color,
            ),
            Some(OwnedPropertyValue::Color(0xFFAA_BBCC)),
        );

        // Non-finite numbers and missing targets return false cleanly.
        assert!(!scene.set_property_number_immediate(ObjectRef::Id(1), PROP_NODE_X, f32::NAN));
        assert!(!scene.set_property_number_immediate(ObjectRef::Id(999), PROP_NODE_X, 1.0));
        assert!(!scene.set_property_color_immediate(
            ObjectRef::Id(999),
            PROP_SOLID_COLOR_VALUE,
            0xFFFF_FFFF,
        ));
    }

    #[test]
    fn parity2_live_flight_nxcb_surface_flights_and_keyed_magic_move() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_CORNER_BL, PROP_LIVE_FLIGHT_CORNER_BR, PROP_LIVE_FLIGHT_CORNER_TL,
            PROP_LIVE_FLIGHT_CORNER_TR, PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY,
            PROP_LIVE_FLIGHT_PATH_X, PROP_LIVE_FLIGHT_PROGRESS, PROP_LIVE_FLIGHT_SIZE_MODE,
            TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 200.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // From box at (0,0, 100x40), To box at (200,100, 200x80), plus LiveFlight record.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), inset_left_kind, 1)
            .set_number(ObjectRef::Id(2), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), inset_top_kind, 1)
            .set_number(ObjectRef::Id(2), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLIGHT_KEY, 42)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), inset_left_kind, 1)
            .set_number(ObjectRef::Id(11), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), inset_top_kind, 1)
            .set_number(ObjectRef::Id(11), inset_top_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 80.0)
            // LiveFlight record (Scale mode, progress=0.5, pathX=10, fade=0.8, corners=12)
            .create(20, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PATH_X, 10.0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_FADE, 0.8)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_CORNER_TL, 12.0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_CORNER_TR, 12.0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_CORNER_BR, 12.0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_CORNER_BL, 12.0);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        // Begin native surface flight + sleep the `to` endpoint via TAG_SLEEP to verify pose retention!
        let mut begin = NxcbBuilder::new();
        begin
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(20),
                element: ObjectRef::Id(1),
                from: ObjectRef::Id(1),
                to: ObjectRef::Id(10),
                anchor: ObjectRef::Loaded(0),
                from_row_root: None,
                to_row_root: Some(ObjectRef::Id(10)),
            }])
            .sleep(true, &[ObjectRef::Id(10)]);
        scene
            .apply_command_buffer(&begin.finish())
            .expect("begin flights + sleep");
        scene.advance(0.016);

        let elem_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("elem");
        let w = scene.transforms.world(elem_idx);
        // Midpoint x = lerp(0, 200, 0.5) + pathX(10) = 110; y = lerp(0, 100, 0.5) = 50.
        // Scale: lerp(100, 200, 0.5) / 100 = 1.5; lerp(40, 80, 0.5) / 40 = 1.5.
        assert!((w[4] - 110.0).abs() < 0.5, "got tx={}", w[4]);
        assert!((w[5] - 50.0).abs() < 0.5, "got ty={}", w[5]);
        assert!((w[0] - 1.5).abs() < 1e-3, "got sx={}", w[0]);
        assert!((w[3] - 1.5).abs() < 1e-3, "got sy={}", w[3]);
        assert!((scene.transforms.render_opacity(elem_idx) - 0.8).abs() < 1e-3);
        let radii = scene.layout.box_radii(BoxId(scene.tree.payload(elem_idx)));
        assert!((radii[0].x - 12.0).abs() < 1e-3);

        // EndFlights restores resting pose and clears corner overrides.
        let mut end = NxcbBuilder::new();
        end.sleep(false, &[ObjectRef::Id(10)]).end_flights();
        scene
            .apply_command_buffer(&end.finish())
            .expect("end flights");
        scene.advance(0.016);
        let w_rest = scene.transforms.world(elem_idx);
        assert!((w_rest[4] - 0.0).abs() < 1e-3);
        assert!((w_rest[0] - 1.0).abs() < 1e-3);

        // Keyed Magic Move spring flight across a layout edit on flightKey=42!
        let before = scene.snapshot_flight_keys();
        let mut move_box = NxcbBuilder::new();
        move_box.set_number(ObjectRef::Id(2), inset_left_kind + 1, 100.0);
        scene
            .apply_command_buffer(&move_box.finish())
            .expect("move");
        scene.advance(0.0);
        let started = scene.start_keyed_spring_flights(
            &before,
            InterpolatorDef::Spring {
                bounce: 0.0,
                stiffness: 0.0,
                damping: 10.0,
                mass: 1.0,
            },
            0.5,
        );
        assert_eq!(started, 1);
        let mid_flight = scene.advance(0.25);
        assert!(mid_flight.owes_time);
        let tx_mid = scene.transforms.world(elem_idx)[4];
        assert!(
            tx_mid > 10.0 && tx_mid < 99.0,
            "expected spring midpoint between 0 and 100, got {tx_mid}"
        );
        scene.advance(0.5);
        assert_eq!(scene.flights.active_keyed_count(), 0);
    }

    #[test]
    fn univ_8705_multi_copy_begin_flights_samples_resting_endpoints_in_lockstep() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 200.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Copy 0 box (1) at (0, 0, 100x40), Copy 1 box (10) at (200, 100, 200x80).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), inset_left_kind, 1)
            .set_number(ObjectRef::Id(2), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), inset_top_kind, 1)
            .set_number(ObjectRef::Id(2), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), inset_left_kind, 1)
            .set_number(ObjectRef::Id(11), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), inset_top_kind, 1)
            .set_number(ObjectRef::Id(11), inset_top_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 80.0)
            // Two LiveFlight records for the lower and upper copies at progress=0.5.
            .create(20, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_FADE, 0.5)
            .create(21, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_LIVE_FLIGHT_KEY, 2)
            .set_unsigned(ObjectRef::Id(21), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(21), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(21), PROP_LIVE_FLIGHT_FADE, 0.5)
            .begin_flights(&[
                SurfaceFlightRef {
                    record: ObjectRef::Id(20),
                    element: ObjectRef::Id(1),
                    from: ObjectRef::Id(1),
                    to: ObjectRef::Id(10),
                    anchor: ObjectRef::Id(10),
                    from_row_root: None,
                    to_row_root: None,
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(21),
                    element: ObjectRef::Id(10),
                    from: ObjectRef::Id(1),
                    to: ObjectRef::Id(10),
                    anchor: ObjectRef::Id(10),
                    from_row_root: None,
                    to_row_root: None,
                },
            ]);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.016);

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("box 1");
        let idx10 = scene.resolve_ref(ObjectRef::Id(10)).expect("box 10");
        let w1 = scene.transforms.world(idx1);
        let w10 = scene.transforms.world(idx10);
        // Both copies must share the exact same midpoint (100, 50) without double-lerping copy 1!
        assert!(
            (w1[4] - 100.0).abs() < 0.5,
            "copy 0 tx={}, expected 100",
            w1[4]
        );
        assert!(
            (w1[5] - 50.0).abs() < 0.5,
            "copy 0 ty={}, expected 50",
            w1[5]
        );
        assert!(
            (w10[4] - 100.0).abs() < 0.5,
            "copy 1 tx={}, expected 100",
            w10[4]
        );
        assert!(
            (w10[5] - 50.0).abs() < 0.5,
            "copy 1 ty={}, expected 50",
            w10[5]
        );
        // Rendered width/height for both must be 150x60 (box1: 100*1.5, box10: 200*0.75).
        assert!(
            (w1[0] * 100.0 - 150.0).abs() < 0.5,
            "copy 0 width={}",
            w1[0] * 100.0
        );
        assert!(
            (w10[0] * 200.0 - 150.0).abs() < 0.5,
            "copy 1 width={}",
            w10[0] * 200.0
        );
    }

    #[test]
    fn univ_8705_centered_layout_mode_flight_preserves_resting_target_position() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Row A (1): 400x400 centered column holding hero_a (3) = 240x240 -> centered x = 80.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), inset_left_kind, 1)
            .set_number(ObjectRef::Id(2), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), inset_top_kind, 1)
            .set_number(ObjectRef::Id(2), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1) // Flex
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::ALIGN_ITEMS, 8) // Center
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 240.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 240.0)
            // Row B (10): 400x400 centered column holding hero_b (12) = 120x120 -> centered x = 140.
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), inset_left_kind, 1)
            .set_number(ObjectRef::Id(11), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(11), inset_top_kind, 1)
            .set_number(ObjectRef::Id(11), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::DISPLAY, 1) // Flex
            .set_unsigned(ObjectRef::Id(11), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::ALIGN_ITEMS, 8) // Center
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 120.0)
            // Layout-mode flight on hero_b (12) from hero_a (3) -> hero_b (12), starting at p=0.0.
            .create(20, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PROGRESS, 0.0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(20),
                element: ObjectRef::Id(12),
                from: ObjectRef::Id(3),
                to: ObjectRef::Id(12),
                anchor: ObjectRef::Id(12),
                from_row_root: Some(ObjectRef::Id(1)),
                to_row_root: Some(ObjectRef::Id(10)),
            }]);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        let idx12 = scene.resolve_ref(ObjectRef::Id(12)).expect("hero_b");
        let w0 = scene.transforms.world(idx12);
        let r0 = scene.layout.solved_rect(BoxId(scene.tree.payload(idx12)));
        assert!(
            (w0[4] - 80.0).abs() < 0.5,
            "p=0.0 tx={}, expected 80",
            w0[4]
        );
        assert!(
            (r0.width - 240.0).abs() < 0.5,
            "p=0.0 width={}, expected 240",
            r0.width
        );

        // Advance to p=0.5: x must be lerp(80, 140, 0.5) = 110 and width = 180!
        let mut step = NxcbBuilder::new();
        step.set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PROGRESS, 0.5);
        scene.apply_command_buffer(&step.finish()).expect("step");
        scene.advance(0.016);
        let w_mid = scene.transforms.world(idx12);
        let r_mid = scene.layout.solved_rect(BoxId(scene.tree.payload(idx12)));
        assert!(
            (w_mid[4] - 110.0).abs() < 0.5,
            "p=0.5 tx={}, expected 110 (resting centered target must not drift under size hold)",
            w_mid[4]
        );
        assert!(
            (r_mid.width - 180.0).abs() < 0.5,
            "p=0.5 width={}, expected 180",
            r_mid.width
        );
    }

    #[test]
    fn univ_8705_moved_carried_node_flies_from_pre_move_rect_with_zero_placeholder() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Row A (1) and Row B (10), both full-screen 400x400.
        // Carried hero (30) starts inside Row B at (200, 100, 120x120).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(30, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(31), inset_left_kind, 1)
            .set_number(ObjectRef::Id(31), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(31), inset_top_kind, 1)
            .set_number(ObjectRef::Id(31), inset_top_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 120.0);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        // Back-carry: Move (30) from Row B into Row A, change its target rect to (40, 20, 240x240),
        // and begin a single-copy flight with from == to == element == 30 at progress=0.5!
        let mut back = NxcbBuilder::new();
        back.move_element(ObjectRef::Id(30), ObjectRef::Id(1), None)
            .set_number(ObjectRef::Id(31), inset_left_kind + 1, 40.0)
            .set_number(ObjectRef::Id(31), inset_top_kind + 1, 20.0)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 240.0)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 240.0)
            .create(40, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(40), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(40), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(40), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(40), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(40),
                element: ObjectRef::Id(30),
                from: ObjectRef::Id(30),
                to: ObjectRef::Id(30),
                anchor: ObjectRef::Id(30),
                from_row_root: Some(ObjectRef::Id(10)),
                to_row_root: Some(ObjectRef::Id(1)),
            }]);
        scene
            .apply_command_buffer(&back.finish())
            .expect("back carry");
        scene.advance(0.016);

        let idx30 = scene.resolve_ref(ObjectRef::Id(30)).expect("carried hero");
        let w = scene.transforms.world(idx30);
        let r = scene.layout.solved_rect(BoxId(scene.tree.payload(idx30)));
        // Midpoint between (200, 100, 120x120) and (40, 20, 240x240) must be (120, 60, 180x180)!
        assert!((w[4] - 120.0).abs() < 0.5, "tx={}, expected 120", w[4]);
        assert!((w[5] - 60.0).abs() < 0.5, "ty={}, expected 60", w[5]);
        assert!(
            (r.width - 180.0).abs() < 0.5,
            "width={}, expected 180",
            r.width
        );
        assert!(
            (r.height - 180.0).abs() < 0.5,
            "height={}, expected 180",
            r.height
        );
        assert!((scene.transforms.render_opacity(idx30) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn univ_8705_hidden_lifted_placeholder_skips_draw_and_drop_before_move_preserves_mid_flight_pose()
     {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;
        use crate::shape::{
            PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_RECTANGLE,
            TYPE_SHAPE, TYPE_SOLID_COLOR,
        };

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Row A (1) has placeholder hero_a (3) at x=0, w=200 with a drawable shape.
        // Row B (10) has living carried hero_b (12) at x=200, w=100 with a drawable shape.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(4), inset_left_kind, 1)
            .set_number(ObjectRef::Id(4), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(5, TYPE_SHAPE, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_RECTANGLE, Some(ObjectRef::Id(5)), None)
            .set_number(ObjectRef::Id(6), PROP_PATH_WIDTH, 200.0)
            .set_number(ObjectRef::Id(6), PROP_PATH_HEIGHT, 200.0)
            .create(7, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(8, TYPE_SOLID_COLOR, Some(ObjectRef::Id(7)), None)
            .set_color(ObjectRef::Id(8), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(13), inset_left_kind, 1)
            .set_number(ObjectRef::Id(13), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 100.0)
            .create(14, TYPE_SHAPE, Some(ObjectRef::Id(12)), None)
            .create(15, TYPE_RECTANGLE, Some(ObjectRef::Id(14)), None)
            .set_number(ObjectRef::Id(15), PROP_PATH_WIDTH, 100.0)
            .set_number(ObjectRef::Id(15), PROP_PATH_HEIGHT, 100.0)
            .create(16, TYPE_FILL, Some(ObjectRef::Id(14)), None)
            .create(17, TYPE_SOLID_COLOR, Some(ObjectRef::Id(16)), None)
            .set_color(ObjectRef::Id(17), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00)
            // Forward 2-copy flight: placeholder (3) hidden at fade=0.0, living (12) visible at fade=1.0, p=0.5.
            .create(20, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(20), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(20), PROP_LIVE_FLIGHT_FADE, 0.0)
            .create(21, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_LIVE_FLIGHT_KEY, 2)
            .set_unsigned(ObjectRef::Id(21), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(21), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(21), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[
                SurfaceFlightRef {
                    record: ObjectRef::Id(20),
                    element: ObjectRef::Id(3),
                    from: ObjectRef::Id(3),
                    to: ObjectRef::Id(12),
                    anchor: ObjectRef::Id(12),
                    from_row_root: Some(ObjectRef::Id(1)),
                    to_row_root: Some(ObjectRef::Id(10)),
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(21),
                    element: ObjectRef::Id(12),
                    from: ObjectRef::Id(3),
                    to: ObjectRef::Id(12),
                    anchor: ObjectRef::Id(12),
                    from_row_root: Some(ObjectRef::Id(1)),
                    to_row_root: Some(ObjectRef::Id(10)),
                },
            ]);
        scene.apply_command_buffer(&b.finish()).expect("forward");
        scene.advance(0.016);

        // Draw must emit ONLY 1 shape (living 12), skipping hidden placeholder (3)!
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw_stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            draw_stats.draw.shapes_drawn, 1,
            "hidden fade=0.0 lifted placeholder must not draw (zero ghosting)"
        );

        let idx12 = scene.resolve_ref(ObjectRef::Id(12)).expect("hero_b");
        let w_mid = scene.transforms.world(idx12);
        assert!(
            (w_mid[4] - 100.0).abs() < 0.5,
            "mid tx={}, expected 100",
            w_mid[4]
        );

        // Mid-flight back interruption: Drop placeholder (3) BEFORE Move(12) + BeginFlights(from=12, to=12).
        // Living (12) must reverse smoothly from its exact mid-flight pose (x=100, w=150) back toward (x=0, w=200)!
        let mut interrupt = NxcbBuilder::new();
        interrupt
            .drop_element(ObjectRef::Id(3))
            .move_element(ObjectRef::Id(12), ObjectRef::Id(1), None)
            .set_number(ObjectRef::Id(13), inset_left_kind + 1, 0.0)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 200.0)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(22, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(22), PROP_LIVE_FLIGHT_KEY, 3)
            .set_unsigned(ObjectRef::Id(22), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(22), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(22), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(22),
                element: ObjectRef::Id(12),
                from: ObjectRef::Id(12),
                to: ObjectRef::Id(12),
                anchor: ObjectRef::Id(12),
                from_row_root: Some(ObjectRef::Id(10)),
                to_row_root: Some(ObjectRef::Id(1)),
            }]);
        scene
            .apply_command_buffer(&interrupt.finish())
            .expect("interrupt back");
        scene.advance(0.016);

        let w_rev = scene.transforms.world(idx12);
        let r_rev = scene.layout.solved_rect(BoxId(scene.tree.payload(idx12)));
        // Halfway from mid-flight (x=100, w=150) back to Home (x=0, w=200) -> (x=50, w=175)!
        assert!(
            (w_rev[4] - 50.0).abs() < 0.5,
            "interrupted back tx={}, expected 50",
            w_rev[4]
        );
        assert!(
            (r_rev.width - 175.0).abs() < 0.5,
            "interrupted back width={}, expected 175",
            r_rev.width
        );
    }

    #[test]
    fn univ_8730_lifted_flight_preserves_child_layout_offsets_and_nested_lifted_pose() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Lifted flex-centered container (1) at (0, 0, 200x60) containing:
        //   - non-lifted child (3) 80x20 -> centered at layout offset (60, 20)
        //   - nested lifted child (5) 20x20 with its own flight target (25) at (300, 100)
        // Target (20) for container (1) at (100, 200, 200x60).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), inset_left_kind, 1)
            .set_number(ObjectRef::Id(2), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), inset_top_kind, 1)
            .set_number(ObjectRef::Id(2), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::JUSTIFY_CONTENT, 8)
            .set_unsigned(ObjectRef::Id(2), css_keys::ALIGN_ITEMS, 8)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 60.0)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 20.0)
            .create(10, TYPE_FILL, Some(ObjectRef::Id(3)), None)
            .create(11, TYPE_SOLID_COLOR, Some(ObjectRef::Id(10)), None)
            .set_color(ObjectRef::Id(11), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00)
            // Nested lifted child (12), absolutely positioned at (0, 0) so it does not perturb (3)'s centering.
            .create(
                12,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(13), inset_left_kind, 1)
            .set_number(ObjectRef::Id(13), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(13), inset_top_kind, 1)
            .set_number(ObjectRef::Id(13), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 20.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 20.0)
            .create(14, TYPE_FILL, Some(ObjectRef::Id(12)), None)
            .create(15, TYPE_SOLID_COLOR, Some(ObjectRef::Id(14)), None)
            .set_color(ObjectRef::Id(15), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            // Container target (20) at (100, 200, 200x60)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), inset_left_kind, 1)
            .set_number(ObjectRef::Id(21), inset_left_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(21), inset_top_kind, 1)
            .set_number(ObjectRef::Id(21), inset_top_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 60.0)
            // Nested child target (25) at (300, 100, 20x20)
            .create(
                25,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(20)),
            )
            .create(
                26,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(25)),
                None,
            )
            .set_unsigned(ObjectRef::Id(26), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(26), inset_left_kind, 1)
            .set_number(ObjectRef::Id(26), inset_left_kind + 1, 300.0)
            .set_unsigned(ObjectRef::Id(26), inset_top_kind, 1)
            .set_number(ObjectRef::Id(26), inset_top_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(26), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(26), css_keys::WIDTH_KIND + 1, 20.0)
            .set_unsigned(ObjectRef::Id(26), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(26), css_keys::HEIGHT_KIND + 1, 20.0)
            // Flight records: child (12) listed BEFORE parent (1) to verify propagation order independence!
            .create(30, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_FADE, 1.0)
            .create(31, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(31), PROP_LIVE_FLIGHT_KEY, 2)
            .set_unsigned(ObjectRef::Id(31), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(31), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(31), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[
                SurfaceFlightRef {
                    record: ObjectRef::Id(30),
                    element: ObjectRef::Id(12),
                    from: ObjectRef::Id(12),
                    to: ObjectRef::Id(25),
                    anchor: ObjectRef::Id(12),
                    from_row_root: None,
                    to_row_root: None,
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(31),
                    element: ObjectRef::Id(1),
                    from: ObjectRef::Id(1),
                    to: ObjectRef::Id(20),
                    anchor: ObjectRef::Id(1),
                    from_row_root: None,
                    to_row_root: None,
                },
            ]);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.016);

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("container");
        let idx3 = scene.resolve_ref(ObjectRef::Id(3)).expect("centered child");
        let idx5 = scene.resolve_ref(ObjectRef::Id(12)).expect("nested lifted");
        let w1 = scene.transforms.world(idx1);
        let w3 = scene.transforms.world(idx3);
        let w5 = scene.transforms.world(idx5);
        assert!(
            (w1[4] - 50.0).abs() < 0.5 && (w1[5] - 100.0).abs() < 0.5,
            "expected container world (50, 100), got ({}, {})",
            w1[4],
            w1[5]
        );
        assert!(
            (w3[4] - 110.0).abs() < 0.5 && (w3[5] - 120.0).abs() < 0.5,
            "centered child must preserve layout offset (60, 20) -> world (110, 120), got ({}, {})",
            w3[4],
            w3[5]
        );
        assert!(
            (w5[4] - 150.0).abs() < 0.5 && (w5[5] - 50.0).abs() < 0.5,
            "nested lifted child must retain its own lifted pose (150, 50), got ({}, {})",
            w5[4],
            w5[5]
        );

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            stats.draw.boxes_drawn, 2,
            "nested lifted child must draw once (not double-painted inside parent flight)"
        );
        let rec = factory.canonical_recording().stream().to_owned();
        let pos_green = rec.find("color=0xff00ff00").expect("child 3 green");
        let pos_red = rec.find("color=0xffff0000").expect("nested child 5 red");
        assert!(
            pos_green < pos_red,
            "nested lifted child hoisted above lifted parent must paint after parent's content:\n{rec}"
        );
    }

    #[test]
    fn univ_8730_lifted_flights_respect_anchor_paint_order_and_escape_ancestor_clips() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Row A (1, overflow:hidden): A.plate (3) before A.sheet (5, blue).
        // Row B (10, overflow:hidden, opacity=0.5):
        //   1. B.plate (12, green, CarriedPair, pushed AFTER MovePair in BeginFlights!)
        //   2. B.sheet (16, red, MovePair [A.sheet, B.sheet], pushed FIRST in BeginFlights!)
        //   3. B.foreground (20, yellow, non-lifted sibling painted AFTER B.sheet!)
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 2)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 100.0)
            .create(
                5,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None)
            .set_unsigned(ObjectRef::Id(6), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(6), inset_top_kind, 1)
            .set_number(ObjectRef::Id(6), inset_top_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(7, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(8, TYPE_SOLID_COLOR, Some(ObjectRef::Id(7)), None)
            .set_color(ObjectRef::Id(8), PROP_SOLID_COLOR_VALUE, 0xFF00_00FF)
            // Row B (10)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .set_number(ObjectRef::Id(10), PROP_OPACITY, 0.5)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::OVERFLOW_X, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::OVERFLOW_Y, 2)
            // 1. B.plate (12, green)
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(13), inset_left_kind, 1)
            .set_number(ObjectRef::Id(13), inset_left_kind + 1, 80.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 120.0)
            .create(14, TYPE_FILL, Some(ObjectRef::Id(12)), None)
            .create(15, TYPE_SOLID_COLOR, Some(ObjectRef::Id(14)), None)
            .set_color(ObjectRef::Id(15), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00)
            // 2. B.sheet (16, red)
            .create(
                16,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(12)),
            )
            .create(
                17,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(16)),
                None,
            )
            .set_unsigned(ObjectRef::Id(17), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(17), inset_top_kind, 1)
            .set_number(ObjectRef::Id(17), inset_top_kind + 1, 100.0)
            .set_unsigned(ObjectRef::Id(17), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(17), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(17), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(17), css_keys::HEIGHT_KIND + 1, 300.0)
            .create(18, TYPE_FILL, Some(ObjectRef::Id(16)), None)
            .create(19, TYPE_SOLID_COLOR, Some(ObjectRef::Id(18)), None)
            .set_color(ObjectRef::Id(19), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            // 3. B.foreground (20, yellow, non-lifted sibling after B.sheet)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(16)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), inset_top_kind, 1)
            .set_number(ObjectRef::Id(21), inset_top_kind + 1, 150.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(22, TYPE_FILL, Some(ObjectRef::Id(20)), None)
            .create(23, TYPE_SOLID_COLOR, Some(ObjectRef::Id(22)), None)
            .set_color(ObjectRef::Id(23), PROP_SOLID_COLOR_VALUE, 0xFFFF_FF00)
            // Forward LiveFlight records: sheet MovePair (50, 51) BEFORE plate CarriedPair (52)!
            .create(50, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(50), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(50), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(50), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(50), PROP_LIVE_FLIGHT_FADE, 1.0)
            .create(51, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(51), PROP_LIVE_FLIGHT_KEY, 2)
            .set_unsigned(ObjectRef::Id(51), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(51), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(51), PROP_LIVE_FLIGHT_FADE, 1.0)
            .create(52, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(52), PROP_LIVE_FLIGHT_KEY, 3)
            .set_unsigned(ObjectRef::Id(52), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(52), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(52), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[
                SurfaceFlightRef {
                    record: ObjectRef::Id(50),
                    element: ObjectRef::Id(5),
                    from: ObjectRef::Id(5),
                    to: ObjectRef::Id(16),
                    anchor: ObjectRef::Id(16),
                    from_row_root: Some(ObjectRef::Id(1)),
                    to_row_root: Some(ObjectRef::Id(10)),
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(51),
                    element: ObjectRef::Id(16),
                    from: ObjectRef::Id(5),
                    to: ObjectRef::Id(16),
                    anchor: ObjectRef::Id(16),
                    from_row_root: Some(ObjectRef::Id(1)),
                    to_row_root: Some(ObjectRef::Id(10)),
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(52),
                    element: ObjectRef::Id(12),
                    from: ObjectRef::Id(3),
                    to: ObjectRef::Id(12),
                    anchor: ObjectRef::Id(12),
                    from_row_root: Some(ObjectRef::Id(1)),
                    to_row_root: Some(ObjectRef::Id(10)),
                },
            ]);
        scene.apply_command_buffer(&b.finish()).expect("forward");
        scene.advance(0.016);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);
        let rec = factory.canonical_recording().stream().to_owned();
        let pos_plate = rec.find("color=0xff00ff00").expect("green plate");
        let pos_sheet_a = rec.find("color=0xff0000ff").expect("blue A.sheet");
        let pos_sheet_b = rec.find("color=0xffff0000").expect("red B.sheet");
        let pos_fg = rec
            .find("color=0x80ffff00")
            .expect("yellow B.foreground at 0.5 row opacity");
        assert!(
            pos_plate < pos_sheet_a && pos_sheet_a < pos_sheet_b && pos_sheet_b < pos_fg,
            "forward flight order must be plate < A.sheet < B.sheet < B.foreground:\n{rec}"
        );
        // Verify lifted flights escaped Row B's overflow clip (restore before green plate, clipPath re-applied before yellow foreground).
        let before_plate = &rec[..pos_plate];
        let save_count_before_plate = before_plate.matches("\nsave\n").count();
        let restore_count_before_plate = before_plate.matches("\nrestore\n").count();
        // Inside `BoxPaint`, each box does its own save/restore around `drawPath`, so
        // right before `drawPath` of `plate`, clip depth must be 0 (plus 1 for BoxPaint's own save).
        assert_eq!(
            save_count_before_plate.saturating_sub(restore_count_before_plate),
            1,
            "lifted plate must draw with Row B's ancestor overflow clip temporarily restored:\n{rec}"
        );

        // Reverse (`Half::Exited`) with vacated CarriedPair: drop A.plate (3), Move B.plate (12)
        // into Row A BEFORE A.sheet (5) (so anchor = 12 sits in Row A, NOT Row B!).
        let mut rev = NxcbBuilder::new();
        rev.drop_element(ObjectRef::Id(3))
            .move_element(ObjectRef::Id(12), ObjectRef::Id(1), None)
            .begin_flights(&[
                SurfaceFlightRef {
                    record: ObjectRef::Id(50),
                    element: ObjectRef::Id(5),
                    from: ObjectRef::Id(16),
                    to: ObjectRef::Id(5),
                    anchor: ObjectRef::Id(16),
                    from_row_root: Some(ObjectRef::Id(10)),
                    to_row_root: Some(ObjectRef::Id(1)),
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(51),
                    element: ObjectRef::Id(16),
                    from: ObjectRef::Id(16),
                    to: ObjectRef::Id(5),
                    anchor: ObjectRef::Id(16),
                    from_row_root: Some(ObjectRef::Id(10)),
                    to_row_root: Some(ObjectRef::Id(1)),
                },
                SurfaceFlightRef {
                    record: ObjectRef::Id(52),
                    element: ObjectRef::Id(12),
                    from: ObjectRef::Id(12),
                    to: ObjectRef::Id(12),
                    anchor: ObjectRef::Id(12),
                    from_row_root: Some(ObjectRef::Id(10)),
                    to_row_root: Some(ObjectRef::Id(1)),
                },
            ]);
        scene.apply_command_buffer(&rev.finish()).expect("reverse");
        scene.advance(0.016);

        let mut factory_rev = nux_render_api::RecordingFactory::new();
        let mut renderer_rev = factory_rev.make_renderer();
        let _ = scene.draw(&mut renderer_rev, &mut factory_rev);
        let rec_rev = factory_rev.canonical_recording().stream().to_owned();
        let r_plate = rec_rev.find("color=0xff00ff00").expect("rev green plate");
        let r_sheet_a = rec_rev.find("color=0xff0000ff").expect("rev blue A.sheet");
        let r_sheet_b = rec_rev.find("color=0xffff0000").expect("rev red B.sheet");
        let r_fg = rec_rev
            .find("color=0x80ffff00")
            .expect("rev yellow B.foreground");
        assert!(
            r_plate < r_sheet_a && r_sheet_a < r_sheet_b && r_sheet_b < r_fg,
            "reverse vacated CarriedPair must paint before sheet and sheet before foreground:\n{rec_rev}"
        );
    }

    #[test]
    fn univ_8730_lifted_subtree_respects_internal_z_index() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        let mut scene = Scene::with_size(400.0, 400.0);
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Lifted container (1) with child A (3, red, z-index=10, first in DOM) and child B (5, blue, in-flow, second in DOM).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::Z_INDEX, 10.0)
            .create(5, TYPE_FILL, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_SOLID_COLOR, Some(ObjectRef::Id(5)), None)
            .set_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            .create(
                7,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(8, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(7)), None)
            .set_unsigned(ObjectRef::Id(8), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(8), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(7)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xFF00_00FF)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), inset_left_kind, 1)
            .set_number(ObjectRef::Id(21), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 100.0)
            .create(30, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(30),
                element: ObjectRef::Id(1),
                from: ObjectRef::Id(1),
                to: ObjectRef::Id(20),
                anchor: ObjectRef::Id(1),
                from_row_root: None,
                to_row_root: None,
            }]);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.016);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);
        let rec = factory.canonical_recording().stream().to_owned();
        let pos_blue = rec.find("color=0xff0000ff").expect("in-flow blue");
        let pos_red = rec.find("color=0xffff0000").expect("z-index=10 red");
        assert!(
            pos_blue < pos_red,
            "lifted subtree must paint in-flow blue before z-index=10 red:\n{rec}"
        );
    }

    #[test]
    fn univ_8705_layout_flight_probes_one_shot_animation_end_size_for_destination() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PROGRESS,
            PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME,
            PROP_KEYFRAME_INTERP_TYPE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 400.0);
        let mut b = NxcbBuilder::new();
        // Row A (1): centered 400x400 flex column with placeholder hero_a (3) = 240x240 -> resting x=80.
        // Row B (10): centered 400x400 flex column with carried hero_b (12) currently at 240x240,
        //   while a OneShot `carry_easing` LinearAnimation eases hero_b's width & height from 240 -> 120!
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::ALIGN_ITEMS, 8)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 240.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 240.0)
            .create(
                10,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::ALIGN_ITEMS, 8)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 400.0)
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 240.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 240.0)
            // OneShot animation (30) easing style (13) width & height 240 -> 120 over 24 frames.
            .create(30, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(30), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(30), PROP_ANIM_DURATION, 24)
            .set_unsigned(ObjectRef::Id(30), PROP_ANIM_LOOP, 0)
            .create(31, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(30)), None)
            .set_unsigned(ObjectRef::Id(31), PROP_KEYED_OBJECT_ID, 0)
            .create(32, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(31)), None)
            .set_unsigned(
                ObjectRef::Id(32),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(css_keys::WIDTH_KIND + 1),
            )
            .create(33, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(32)), None)
            .set_unsigned(ObjectRef::Id(33), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(33), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(33), PROP_KEYFRAME_DOUBLE_VALUE, 240.0)
            .create(34, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(32)), None)
            .set_unsigned(ObjectRef::Id(34), PROP_KEYFRAME_FRAME, 24)
            .set_unsigned(ObjectRef::Id(34), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(34), PROP_KEYFRAME_DOUBLE_VALUE, 120.0)
            .create(35, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(31)), None)
            .set_unsigned(
                ObjectRef::Id(35),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(css_keys::HEIGHT_KIND + 1),
            )
            .create(36, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(35)), None)
            .set_unsigned(ObjectRef::Id(36), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(36), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(36), PROP_KEYFRAME_DOUBLE_VALUE, 240.0)
            .create(37, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(35)), None)
            .set_unsigned(ObjectRef::Id(37), PROP_KEYFRAME_FRAME, 24)
            .set_unsigned(ObjectRef::Id(37), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(37), PROP_KEYFRAME_DOUBLE_VALUE, 120.0)
            .play(40, ObjectRef::Id(30), &[Some(ObjectRef::Id(13))])
            // Layout-mode flight on hero_b (12) from hero_a (3) -> hero_b (12).
            .create(50, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(50), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(50), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(50), PROP_LIVE_FLIGHT_PROGRESS, 0.0)
            .set_number(ObjectRef::Id(50), PROP_LIVE_FLIGHT_FADE, 1.0)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(50),
                element: ObjectRef::Id(12),
                from: ObjectRef::Id(3),
                to: ObjectRef::Id(12),
                anchor: ObjectRef::Id(12),
                from_row_root: Some(ObjectRef::Id(1)),
                to_row_root: Some(ObjectRef::Id(10)),
            }]);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        let idx12 = scene.resolve_ref(ObjectRef::Id(12)).expect("hero_b");
        let w0 = scene.transforms.world(idx12);
        let r0 = scene.layout.solved_rect(BoxId(scene.tree.payload(idx12)));
        assert!(
            (w0[4] - 80.0).abs() < 0.5 && (r0.width - 240.0).abs() < 0.5,
            "takeoff at p=0.0 must be x=80, w=240, got x={}, w={}",
            w0[4],
            r0.width
        );

        // Advance to p=0.5: must be x=lerp(80, 140, 0.5)=110 and w=lerp(240, 120, 0.5)=180 (centered at 200)!
        let mut mid = NxcbBuilder::new();
        mid.set_number(ObjectRef::Id(50), PROP_LIVE_FLIGHT_PROGRESS, 0.5);
        scene.apply_command_buffer(&mid.finish()).expect("mid");
        scene.advance(0.2);

        let wm = scene.transforms.world(idx12);
        let rm = scene.layout.solved_rect(BoxId(scene.tree.payload(idx12)));
        assert!(
            (wm[4] - 110.0).abs() < 0.5,
            "mid tx={}, expected 110 (probed final resting x=140 from carry_easing)",
            wm[4]
        );
        assert!(
            (rm.width - 180.0).abs() < 0.5,
            "mid width={}, expected 180",
            rm.width
        );
        assert!(
            (rm.height - 180.0).abs() < 0.5,
            "mid height={}, expected 180",
            rm.height
        );
    }

    #[test]
    fn parity3_elastic_overscroll_bounce_and_snap_to_child() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_ELASTIC_FACTOR, PROP_ELASTIC_FRICTION, PROP_SCROLL_SNAP,
            TYPE_ELASTIC_SCROLL_PHYSICS, TYPE_SCROLL_CONSTRAINT,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        scene.set_scroll_platform(crate::scroll::ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        // 200x100 viewport with 3 children of height 100 each (y=0, 100, 200; max_scroll_y=200),
        // ElasticScrollPhysics + snap = true.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .set_bool(ObjectRef::Id(3), PROP_SCROLL_SNAP, true)
            .create(4, TYPE_ELASTIC_SCROLL_PHYSICS, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_ELASTIC_FRICTION, 8.0)
            .set_number(ObjectRef::Id(4), PROP_ELASTIC_FACTOR, 0.55);

        let mut prev = None;
        for i in 0..3u64 {
            let row = 10 + i * 2;
            let css = row + 1;
            b.create(row, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), prev)
                .create(
                    css,
                    css_keys::LAYOUT_CSS_STYLE,
                    Some(ObjectRef::Id(row)),
                    None,
                )
                .set_unsigned(ObjectRef::Id(css), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(css), css_keys::WIDTH_KIND + 1, 200.0)
                .set_unsigned(ObjectRef::Id(css), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(css), css_keys::HEIGHT_KIND + 1, 100.0)
                .set_number(ObjectRef::Id(css), css_keys::FLEX_SHRINK, 0.0);
            prev = Some(ObjectRef::Id(row));
        }

        scene.apply_command_buffer(&b.finish()).expect("elastic");
        scene.advance(0.0);
        let scroller_node = scene.resolve_ref(ObjectRef::Id(1)).expect("scroller");
        let sid = scene.scrolls.scroll_for_node(scroller_node).expect("sid");

        // 1. Drag DOWN (+dy = +40) past top boundary -> negative rubber-band overscroll!
        scene.pointer_down(50.0, 20.0);
        scene.pointer_move(50.0, 26.0, 0.016); // exceeds threshold
        scene.pointer_move(50.0, 66.0, 0.016); // pulls down into negative overscroll
        let over_y = scene.scrolls.scroll(sid).expect("s").offset_y;
        assert!(
            over_y < -5.0 && over_y > -50.0,
            "expected elastic negative overscroll, got {over_y}"
        );
        scene.pointer_up(50.0, 66.0);
        let bounce_step = scene.advance(0.05);
        assert!(bounce_step.owes_time);
        for _ in 0..60 {
            scene.advance(0.03);
        }
        let settled_y = scene.scrolls.scroll(sid).expect("s").offset_y;
        assert!(
            settled_y.abs() < 0.5,
            "expected bounce-back to 0, got {settled_y}"
        );

        // 2. Drag UP slowly to offset ~65 (75px total minus 10px slop, past halfway to child 1 at y=100)
        // and release -> snaps to 100!
        scene.pointer_down(50.0, 80.0);
        scene.pointer_move(50.0, 74.0, 0.1); // slow pre-slop move (60 pt/s < 250 pt/s coast floor)
        scene.pointer_move(50.0, 5.0, 1.0); // slow drag so velocity is below coast floor, offset = 65
        scene.pointer_up(50.0, 5.0);
        for _ in 0..60 {
            scene.advance(0.03);
        }
        let snapped_y = scene.scrolls.scroll(sid).expect("s").offset_y;
        assert!(
            (snapped_y - 100.0).abs() < 1.0,
            "expected snap-to-child at y=100, got {snapped_y}"
        );
    }

    #[test]
    fn parity3_nested_scroll_arbitration_drag_and_wheel() {
        use crate::scroll::{PROP_DRAG_DIRECTION, TYPE_SCROLL_CONSTRAINT};

        let mut scene = Scene::with_size(200.0, 200.0);
        scene.set_scroll_platform(crate::scroll::ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        // Outer vertical scroller (200x100, content 300 -> max_y=200) containing:
        // - Inner vertical scroller (200x100, content 150 -> max_y=50)
        // - Trailing sibling (200x200) so outer has 200px scroll room.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            // Inner scroller (height 100, child height 150 -> max_y = 50)
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_number(ObjectRef::Id(11), css_keys::FLEX_SHRINK, 0.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::OVERFLOW_Y, 3)
            .create(12, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_DRAG_DIRECTION, 1)
            .create(13, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                14,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(13)),
                None,
            )
            .set_unsigned(ObjectRef::Id(14), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(14), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(14), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(14), css_keys::HEIGHT_KIND + 1, 150.0)
            .set_number(ObjectRef::Id(14), css_keys::FLEX_SHRINK, 0.0)
            // Outer trailing sibling (200x200)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 200.0)
            .set_number(ObjectRef::Id(21), css_keys::FLEX_SHRINK, 0.0);

        scene.apply_command_buffer(&b.finish()).expect("nested");
        scene.advance(0.0);

        let outer_sid = scene
            .scrolls
            .scroll_for_node(scene.resolve_ref(ObjectRef::Id(1)).expect("outer"))
            .expect("outer sid");
        let inner_sid = scene
            .scrolls
            .scroll_for_node(scene.resolve_ref(ObjectRef::Id(10)).expect("inner"))
            .expect("inner sid");

        // Wheel delta of +80px inside inner (max_y=50): inner consumes 50, outer receives overflow 30!
        assert!(scene.scroll_wheel(50.0, 50.0, 0.0, 80.0));
        assert!((scene.scrolls.scroll(inner_sid).expect("i").offset_y - 50.0).abs() < 1e-3);
        assert!((scene.scrolls.scroll(outer_sid).expect("o").offset_y - 30.0).abs() < 1e-3);

        // Pointer drag continuing UP by another 40px: inner is pinned at 50, outer consumes 40 - 10 slop = 30 -> 60!
        scene.pointer_down(50.0, 80.0);
        scene.pointer_move(50.0, 74.0, 0.016); // 6px under 10px slop
        scene.pointer_move(50.0, 40.0, 0.016); // crosses slop -> +30px consumed by outer -> 60
        scene.pointer_up(50.0, 40.0);
        assert!((scene.scrolls.scroll(inner_sid).expect("i").offset_y - 50.0).abs() < 1e-3);
        assert!((scene.scrolls.scroll(outer_sid).expect("o").offset_y - 60.0).abs() < 1e-3);
    }

    #[test]
    fn parity3_drag_source_64pt_swipe_and_step_report() {
        use crate::scroll::{
            PROP_DRAG_SOURCE_ARMED_NEG, PROP_DRAG_SOURCE_ARMED_POS, PROP_DRAG_SOURCE_AXIS,
            PROP_DRAG_SOURCE_TRAVEL, SwipeDirection, TYPE_DRAG_SOURCE,
        };

        let mut scene = Scene::with_size(300.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::PRESSABLE, 1)
            .create(3, TYPE_DRAG_SOURCE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_SOURCE_AXIS, 1) // X axis
            .set_bool(ObjectRef::Id(3), PROP_DRAG_SOURCE_ARMED_POS, true)
            .set_bool(ObjectRef::Id(3), PROP_DRAG_SOURCE_ARMED_NEG, false)
            .set_number(ObjectRef::Id(3), PROP_DRAG_SOURCE_TRAVEL, 200.0);
        scene.apply_command_buffer(&b.finish()).expect("drag src");
        let _ = scene.step(0.0);

        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");

        // 1. Short click reports a PressReport in StepReport (and no swipe).
        scene.pointer_down(50.0, 50.0);
        scene.pointer_up(50.0, 50.0);
        let rep1 = scene.step(0.016);
        assert_eq!(rep1.presses.len(), 1);
        assert_eq!(rep1.presses[0].node, box_idx);
        assert_eq!(rep1.presses[0].object, Some(ObjectRef::Id(1)));
        assert!(rep1.swipes.is_empty());

        // 2. Drag +40pt (< 64pt threshold) and lift -> no swipe, no press.
        scene.pointer_down(50.0, 50.0);
        scene.pointer_move(90.0, 50.0, 0.016);
        scene.pointer_up(90.0, 50.0);
        let rep2 = scene.step(0.016);
        assert!(rep2.presses.is_empty());
        assert!(rep2.swipes.is_empty());

        // 3. Drag +84pt (>= 64pt on armed +X side): presented = 64 + 0.2*(84-64) = 68.0 -> Right swipe!
        scene.pointer_down(50.0, 50.0);
        scene.pointer_move(134.0, 50.0, 0.016);
        scene.pointer_up(134.0, 50.0);
        let rep3 = scene.step(0.016);
        assert_eq!(rep3.swipes.len(), 1);
        assert_eq!(rep3.swipes[0].node, box_idx);
        assert_eq!(rep3.swipes[0].direction, SwipeDirection::Right);
        assert!((rep3.swipes[0].displacement - 68.0).abs() < 1e-3);

        // 4. Drag -80pt on UNARMED -X side -> no swipe.
        scene.pointer_down(150.0, 50.0);
        scene.pointer_move(70.0, 50.0, 0.016);
        scene.pointer_up(70.0, 50.0);
        let rep4 = scene.step(0.016);
        assert!(rep4.swipes.is_empty());
    }

    #[test]
    fn parity4_video_playback_loop_seek_poster_and_frame_draw() {
        use crate::media::PROP_IMAGE_ASSET_ID;
        use crate::video::{
            PROP_VIDEO_CAPTIONS, PROP_VIDEO_DRAWN_BY_SCRIPT, PROP_VIDEO_LOOP, PROP_VIDEO_LOOP_END,
            PROP_VIDEO_LOOP_START, PROP_VIDEO_PAUSED, PROP_VIDEO_PLAYBACK_RATE,
            PROP_VIDEO_POSITION, PROP_VIDEO_POSTER_ASSET_ID, TYPE_VIDEO, VideoAssetEntry,
            VideoDecoderAction, VideoPlaybackState,
        };
        use nux_render_api::{RecordingFactory, RenderImageSizeState};
        use std::any::Any;

        struct StubVideoFrame {
            size: RenderImageSizeState,
            w: u32,
            h: u32,
        }
        impl StubVideoFrame {
            fn new(w: u32, h: u32) -> Rc<Self> {
                Rc::new(Self {
                    size: RenderImageSizeState::default(),
                    w,
                    h,
                })
            }
        }
        impl nux_render_api::RenderImage for StubVideoFrame {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.w, self.h)
            }
            fn image_identity(&self) -> usize {
                (self.w as usize) << 16 | (self.h as usize)
            }
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
        }

        let mut factory = nux_render_api::RecordingFactory::new();
        let poster: Rc<dyn RenderImage> = StubVideoFrame::new(160, 90);
        let frame: Rc<dyn RenderImage> = StubVideoFrame::new(320, 180);

        let mut scene = Scene::with_size(320.0, 180.0);
        scene.register_video_asset(VideoAssetEntry {
            asset_id: 7,
            source_key: "cdn://intro.mp4".into(),
            content_type: "video/mp4".into(),
            duration: 10.0,
            width: 0.0,
            height: 0.0,
            encoded_bytes: None,
        });
        scene.register_video_poster(99, poster);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 180.0)
            .create(3, TYPE_VIDEO, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_IMAGE_ASSET_ID, 7)
            .set_unsigned(ObjectRef::Id(3), PROP_VIDEO_POSTER_ASSET_ID, 99)
            .set_bool(ObjectRef::Id(3), PROP_VIDEO_LOOP, true)
            .set_number(ObjectRef::Id(3), PROP_VIDEO_LOOP_START, 1.0)
            .set_number(ObjectRef::Id(3), PROP_VIDEO_LOOP_END, 3.0)
            .set_number(ObjectRef::Id(3), PROP_VIDEO_PLAYBACK_RATE, 2.0)
            .set_text(ObjectRef::Id(3), PROP_VIDEO_CAPTIONS, "{\"v\":1}")
            .set_bool(ObjectRef::Id(3), PROP_VIDEO_PAUSED, false);
        scene.apply_command_buffer(&b.finish()).expect("video");

        let video_idx = scene.resolve_ref(ObjectRef::Id(3)).expect("video idx");
        let vid = VideoId(scene.tree.payload(video_idx));
        let (actions, _, _) = scene
            .videos
            .step_host_observation(vid, 1, 0, 10.0)
            .expect("ready step")
            .expect("video exists");
        assert!(actions.contains(&VideoDecoderAction::Play));
        assert!(actions.contains(&VideoDecoderAction::Rate(2.0)));

        // Poster draws before first decoded frame arrives.
        scene.advance(0.0);
        let mut renderer = factory.make_renderer();
        let draw1 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw1.draw.videos_drawn, 1);

        // Submit decoded frame, advance 1.25s @ 2x rate -> 2.5s; then another 0.5s (+1.0s = 3.5s) wraps into [1.0, 3.0) -> 1.5s!
        assert!(scene.submit_video_frame(ObjectRef::Id(3), frame, 0.0, Some(10.0)));
        let st1 = scene.advance(1.25);
        assert!(st1.owes_time);
        assert_eq!(st1.video.playing_videos, 1);
        assert!((scene.videos.video(vid).expect("v").position - 2.5).abs() < 1e-4);
        assert_eq!(
            scene.videos.video(vid).expect("v").state,
            VideoPlaybackState::Playing
        );
        scene.advance(0.5);
        assert!((scene.videos.video(vid).expect("v").position - 1.5).abs() < 1e-4);

        // Seek via NXCB queues VideoDecoderAction::Seek with generation 1.
        let mut seek_b = NxcbBuilder::new();
        seek_b.set_number(ObjectRef::Id(3), PROP_VIDEO_POSITION, 4.0);
        scene.apply_command_buffer(&seek_b.finish()).expect("seek");
        let seek_actions = scene.videos.drain_decoder_actions(vid);
        assert!(seek_actions.contains(&VideoDecoderAction::Seek {
            seconds: 4.0,
            generation: 1
        }));

        // Sleeping suspends playback and queues Pause; drawnByScript=true skips direct video draw.
        let mut sleep_b = NxcbBuilder::new();
        sleep_b
            .set_bool(ObjectRef::Id(3), PROP_VIDEO_DRAWN_BY_SCRIPT, true)
            .sleep(true, &[ObjectRef::Id(1)]);
        scene
            .apply_command_buffer(&sleep_b.finish())
            .expect("sleep");
        let st_sleep = scene.advance(0.5);
        assert_eq!(st_sleep.video.playing_videos, 0);
        assert!(
            scene
                .videos
                .drain_decoder_actions(vid)
                .contains(&VideoDecoderAction::Pause)
        );
    }

    #[cfg(feature = "scripting-luau")]
    fn compile_luau_for_test(source: &str) -> Vec<u8> {
        use nux_luau_ast::records::parse_options::ParseOptions;
        use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
        use nux_luau_compiler::functions::compile::compile_bytes;
        use nux_luau_compiler::records::compile_options::CompileOptions;

        struct NoopEncoder;
        impl BytecodeEncoder for NoopEncoder {
            fn encode(&mut self, _data: &mut [u32]) {}
        }

        nux_luau_common::set_all_flags(true);
        let mut encoder = NoopEncoder;
        compile_bytes(
            source.as_bytes(),
            &CompileOptions::default(),
            &ParseOptions::default(),
            &mut encoder as *mut dyn BytecodeEncoder,
        )
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn parity4_luau_scripted_drawable_layout_interpolator_and_condition() {
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_BOOL_VALUE, PROP_CUSTOM_NUMBER_VALUE,
            PROP_SCRIPTED_DRAWABLE_ASSET_ID, PROP_SCRIPTED_INTERPOLATOR_ASSET_ID,
            PROP_SCRIPTED_TRANSITION_ASSET_ID, TYPE_SCRIPT_INPUT_BOOLEAN, TYPE_SCRIPT_INPUT_NUMBER,
            TYPE_SCRIPTED_DRAWABLE, TYPE_SCRIPTED_INTERPOLATOR, TYPE_SCRIPTED_LAYOUT,
            TYPE_SCRIPTED_TRANSITION_CONDITION,
        };
        use nux_render_api::RecordingFactory;

        let drawable_bc = compile_luau_for_test(
            r#"
            return function()
                return {
                    size = 10,
                    elapsed = 0,
                    init = function(self)
                        self.elapsed = 1
                    end,
                    advance = function(self, dt)
                        self.elapsed = self.elapsed + dt
                        return true
                    end,
                    draw = function(self, renderer)
                        renderer.drawRect(0, 0, self.size, self.size, 0xff00ff00)
                    end,
                }
            end
            "#,
        );
        let layout_bc = compile_luau_for_test(
            r#"
            return {
                lastW = 0,
                lastH = 0,
                measure = function(self, maxW, maxH)
                    return 120, 48
                end,
                resize = function(self, w, h)
                    self.lastW = w
                    self.lastH = h
                end,
            }
            "#,
        );
        let interp_bc = compile_luau_for_test(
            r#"
            return {
                interpolate = function(self, t)
                    return t * t
                end,
            }
            "#,
        );
        let cond_bc = compile_luau_for_test(
            r#"
            return {
                ready = false,
                evaluate = function(self)
                    return self.ready
                end,
            }
            "#,
        );

        let mut scene = Scene::with_size(300.0, 200.0);
        scene.register_script_bytecode(1, "drawable.luau", drawable_bc);
        scene.register_script_bytecode(2, "layout.luau", layout_bc);
        scene.register_script_bytecode(3, "interp.luau", interp_bc);
        scene.register_script_bytecode(4, "cond.luau", cond_bc);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1)
            .create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "size")
            .set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 24.0)
            .create(4, TYPE_SCRIPTED_LAYOUT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 2)
            .create(
                5,
                TYPE_SCRIPTED_INTERPOLATOR,
                Some(ObjectRef::Loaded(0)),
                None,
            )
            .set_unsigned(ObjectRef::Id(5), PROP_SCRIPTED_INTERPOLATOR_ASSET_ID, 3)
            .create(
                6,
                TYPE_SCRIPTED_TRANSITION_CONDITION,
                Some(ObjectRef::Loaded(0)),
                None,
            )
            .set_unsigned(ObjectRef::Id(6), PROP_SCRIPTED_TRANSITION_ASSET_ID, 4)
            .create(7, TYPE_SCRIPT_INPUT_BOOLEAN, Some(ObjectRef::Id(6)), None)
            .set_text(ObjectRef::Id(7), PROP_COMPONENT_NAME, "ready")
            .set_bool(ObjectRef::Id(7), PROP_CUSTOM_BOOL_VALUE, true)
            .create(10, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(10), css_keys::DISPLAY, 1) // Flex
            .set_unsigned(ObjectRef::Id(10), css_keys::ALIGN_ITEMS, 4); // FlexStart: keep natural height
        scene.apply_command_buffer(&b.finish()).expect("scripts");

        // Advance runs ScriptedDrawable::advance(self, 0.5) & Taffy solves ScriptedLayout::measure -> (120, 48).
        let stats = scene.advance(0.5);
        assert!(stats.owes_time);
        assert_eq!(stats.script.scripts_advanced, 1);

        let draw_sid = ScriptId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("draw")),
        );
        let elapsed = scene
            .scripts
            .read_self_number(draw_sid, "elapsed")
            .expect("elapsed");
        assert!((elapsed - 1.5).abs() < 1e-4, "init(1) + 0.5 = {elapsed}");

        let layout_rect = scene
            .layout_rect(ObjectRef::Id(4))
            .expect("scripted layout rect");
        assert!((layout_rect.width - 120.0).abs() < 1e-3);
        assert!((layout_rect.height - 48.0).abs() < 1e-3);

        let layout_sid = ScriptId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(4)).expect("layout")),
        );
        assert!(
            (scene
                .scripts
                .read_self_number(layout_sid, "lastW")
                .expect("lastW")
                - 120.0)
                .abs()
                < 1e-3
        );

        // ScriptedInterpolator & ScriptedTransitionCondition evaluate via pre-interned Luau functions.
        let eased = scene
            .evaluate_script_interpolator(ObjectRef::Id(5), 0.5)
            .expect("interp");
        assert!((eased - 0.25).abs() < 1e-4);
        assert!(
            scene
                .evaluate_script_condition(ObjectRef::Id(6))
                .expect("cond")
        );

        // ScriptedDrawable::draw emits real GPU rect draw command via RecordingFactory!
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw.draw.scripts_drawn, 1);
        let stream = factory.canonical_recording().stream().to_owned();
        assert!(
            stream.contains("color=0xff00ff00"),
            "expected green scripted rect:\n{stream}"
        );
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn parity4_luau_interrupt_budget_halts_infinite_loop() {
        use crate::script::{PROP_SCRIPTED_DRAWABLE_ASSET_ID, ScriptError, TYPE_SCRIPTED_DRAWABLE};

        let loop_bc = compile_luau_for_test(
            r#"
            return {
                advance = function(self, dt)
                    while true do end
                end,
            }
            "#,
        );
        let mut scene = Scene::with_size(100.0, 100.0);
        scene.scripts.set_step_budget(200);
        scene.register_script_bytecode(10, "hang.luau", loop_bc);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 10);
        scene.apply_command_buffer(&b.finish()).expect("hang");

        scene.advance(0.016);
        let sid = ScriptId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("s")),
        );
        assert_eq!(
            scene.scripts.script(sid).and_then(|s| s.last_error.clone()),
            Some(ScriptError::BudgetExceeded)
        );
    }

    #[test]
    fn flex_column_pressable_button_box_keeps_explicit_height_and_takes_tap() {
        let mut scene = Scene::with_size(320.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, TYPE_LAYOUT_STYLE, Some(ObjectRef::Id(10)), None)
            .create(
                12,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(11)),
            )
            .set_unsigned(ObjectRef::Id(12), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(12), css_keys::FLEX_DIRECTION, 2)
            .set_number(ObjectRef::Id(12), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(12), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(12), css_keys::HEIGHT_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(12), css_keys::HEIGHT_KIND, 1)
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(21, TYPE_LAYOUT_STYLE, Some(ObjectRef::Id(20)), None)
            .create(
                22,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                Some(ObjectRef::Id(21)),
            )
            .set_number(ObjectRef::Id(22), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(22), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(22), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(22), css_keys::HEIGHT_KIND, 1)
            .set_unsigned(ObjectRef::Id(22), css_keys::PRESSABLE, 1);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let n10 = scene.resolve_ref(ObjectRef::Id(10)).unwrap();
        let b10 = BoxId(scene.tree.payload(n10));
        let n20 = scene.resolve_ref(ObjectRef::Id(20)).unwrap();
        let b20 = BoxId(scene.tree.payload(n20));
        let r10 = scene.layout.solved_rect(b10);
        let r20 = scene.layout.solved_rect(b20);
        assert_eq!(r10.height, 200.0, "r10={r10:?} r20={r20:?}");
        assert_eq!(r20.width, 100.0, "r10={r10:?} r20={r20:?}");
        assert_eq!(r20.height, 40.0, "r10={r10:?} r20={r20:?}");
        let down = scene.pointer_down(50.0, 20.0);
        assert_eq!(down.pressed_node, Some(n20));
        let up = scene.pointer_up(50.0, 20.0);
        assert_eq!(up.clicked_node, Some(n20));
    }

    #[test]
    fn fast_schema_classification_and_css_validation_match_schema_table() {
        // Verify classify_create_kind agrees with full schema ancestor walk on EVERY schema definition.
        for def in nux_schema::generated::DEFINITIONS {
            let tk = def.type_key.int;
            let expected_kind = NodeKind::from_schema_type_key(tk).expect("defined");
            let expected = if let Some(reason) = refused_kind_for_def(def) {
                Err(BatchProblem::RefusedKind { kind: tk, reason })
            } else if !def.is_a("Component")
                && !matches!(
                    expected_kind,
                    NodeKind::ScriptedTransition | NodeKind::ScriptedInterpolator
                )
            {
                Err(BatchProblem::NotAComponent(tk))
            } else {
                Ok(expected_kind)
            };
            assert_eq!(
                classify_create_kind(tk),
                expected,
                "mismatch for schema type {} ({})",
                def.name,
                tk
            );
        }

        // Verify validate_property_value agrees with nux_schema::property_by_key_in_hierarchy
        // across the entire CSS property band on LayoutCssStyle.
        let samples = [
            BorrowedValue::Number(1.0),
            BorrowedValue::Unsigned(1),
            BorrowedValue::Bool(true),
            BorrowedValue::Color(0xFF00_0000),
            BorrowedValue::Text("x"),
            BorrowedValue::Bytes(&[]),
            BorrowedValue::Id(ObjectRef::Id(1)),
            BorrowedValue::Asset("a"),
        ];
        for prop_key in 60990u16..=61130u16 {
            for sample in &samples {
                let fast = validate_property_value(css_keys::LAYOUT_CSS_STYLE, prop_key, sample);
                let slow = match nux_schema::property_by_key_in_hierarchy(
                    css_keys::LAYOUT_CSS_STYLE,
                    prop_key,
                ) {
                    None => Err(BatchProblem::PropertyNotOnKind {
                        kind: css_keys::LAYOUT_CSS_STYLE,
                        property: prop_key,
                    }),
                    Some((_, prop)) => {
                        if value_fits_prop(prop, prop_key, sample) {
                            Ok(())
                        } else {
                            Err(BatchProblem::ValueDoesNotFit { property: prop_key })
                        }
                    }
                };
                assert_eq!(
                    fast, slow,
                    "CSS validation mismatch for key {prop_key} with value {sample:?}"
                );
            }
        }
    }

    #[test]
    fn univ_7223_island_frame_lifted_flight_escapes_clips_and_hidden_ancestors() {
        use crate::flight::{
            PROP_LIVE_FLIGHT_FADE, PROP_LIVE_FLIGHT_KEY, PROP_LIVE_FLIGHT_PATH_X,
            PROP_LIVE_FLIGHT_PROGRESS, PROP_LIVE_FLIGHT_SIZE_MODE, TYPE_LIVE_FLIGHT,
        };
        use crate::nxcb::SurfaceFlightRef;

        let mut scene = Scene::with_size(400.0, 300.0);
        let inset_top_kind = css_keys::INSET_TOP_KIND;
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        // Clipped & hidden ancestor box (1) -> lifted flight root (3) -> inner clipped wrapper (5) -> island box (7).
        // Destination target box (20) at (200, 120, 100x50).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), inset_left_kind, 1)
            .set_number(ObjectRef::Id(2), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), inset_top_kind, 1)
            .set_number(ObjectRef::Id(2), inset_top_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 2) // hidden clip
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 2) // hidden clip
            .set_unsigned(ObjectRef::Id(2), css_keys::VISIBILITY, 1) // hidden in place!
            // Lifted flight root (3)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 50.0)
            // Inner wrapper (5) inside lifted subtree with overflow: hidden
            .create(5, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(3)), None)
            .create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None)
            .set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 90.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 45.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::OVERFLOW_X, 2)
            .set_unsigned(ObjectRef::Id(6), css_keys::OVERFLOW_Y, 2)
            // Island child (7)
            .create(7, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(5)), None)
            .create(8, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(7)), None)
            .set_unsigned(ObjectRef::Id(8), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::WIDTH_KIND + 1, 60.0)
            .set_unsigned(ObjectRef::Id(8), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::HEIGHT_KIND + 1, 30.0)
            // Destination endpoint box (20) at (200, 120)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), inset_left_kind, 1)
            .set_number(ObjectRef::Id(21), inset_left_kind + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), inset_top_kind, 1)
            .set_number(ObjectRef::Id(21), inset_top_kind + 1, 120.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 50.0)
            // LiveFlight record (progress=0.5, pathX=10, fade=0.6)
            .create(30, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_KEY, 1)
            .set_unsigned(ObjectRef::Id(30), PROP_LIVE_FLIGHT_SIZE_MODE, 0)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_PATH_X, 10.0)
            .set_number(ObjectRef::Id(30), PROP_LIVE_FLIGHT_FADE, 0.6);

        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        // Before flight: hidden ancestor hides island and emits ancestor clip (1) + inner clip (5).
        let before = scene.island_frame(ObjectRef::Id(7)).expect("before");
        assert!(!before.visible);
        assert_eq!(before.clips.len(), 2);

        // Begin active surface flight lifting box 3 from (0,0) to (200,120).
        let mut fb = NxcbBuilder::new();
        fb.begin_flights(&[SurfaceFlightRef {
            record: ObjectRef::Id(30),
            element: ObjectRef::Id(3),
            from: ObjectRef::Id(3),
            to: ObjectRef::Id(20),
            anchor: ObjectRef::Loaded(0),
            from_row_root: None,
            to_row_root: None,
        }]);
        scene.apply_command_buffer(&fb.finish()).expect("begin");
        scene.advance(0.0);

        // While lifted: visible=true, lifted pose (tx = 0->200 at 0.5 + 10 = 110, ty = 60),
        // lifted opacity (0.6), and ONLY the inner clip (5), NOT the ancestor clip (1)!
        let lifted = scene.island_frame(ObjectRef::Id(7)).expect("lifted");
        assert!(
            lifted.visible,
            "island inside lifted flight must be visible"
        );
        assert!(
            (lifted.world[4] - 110.0).abs() < 0.5 && (lifted.world[5] - 60.0).abs() < 0.5,
            "expected lifted pose (110, 60), got ({}, {})",
            lifted.world[4],
            lifted.world[5]
        );
        assert!((lifted.opacity - 0.6).abs() < 1e-3);
        assert_eq!(
            lifted.clips.len(),
            1,
            "must keep only inner clip inside lifted subtree, dropping ancestor clip"
        );
        assert!((lifted.clips[0].max_x - 90.0).abs() < 1e-3);

        // Unsolvable lift: Layout-mode flight to a newly created asleep 0x0 target (31)
        // cannot capture `to`, so `currently_lifted == false` -> visible = false!
        let mut ub = NxcbBuilder::new();
        ub.end_flights()
            .create(
                31,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(20)),
            )
            .sleep(true, &[ObjectRef::Id(31)])
            .create(32, TYPE_LIVE_FLIGHT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(32), PROP_LIVE_FLIGHT_KEY, 2)
            .set_unsigned(ObjectRef::Id(32), PROP_LIVE_FLIGHT_SIZE_MODE, 1)
            .set_number(ObjectRef::Id(32), PROP_LIVE_FLIGHT_PROGRESS, 0.5)
            .begin_flights(&[SurfaceFlightRef {
                record: ObjectRef::Id(32),
                element: ObjectRef::Id(3),
                from: ObjectRef::Id(3),
                to: ObjectRef::Id(31),
                anchor: ObjectRef::Loaded(0),
                from_row_root: None,
                to_row_root: None,
            }]);
        scene
            .apply_command_buffer(&ub.finish())
            .expect("unsolvable");
        scene.advance(0.0);

        let unsolvable = scene.island_frame(ObjectRef::Id(7)).expect("unsolvable");
        assert!(
            !unsolvable.visible,
            "unsolvable active surface flight must report visible=false"
        );
    }

    #[test]
    fn univ_7520_island_natural_size_composes_with_css_layout() {
        let mut scene = Scene::with_size(400.0, 300.0);
        let pad_top = css_keys::PADDING_TOP;
        let pad_right = css_keys::PADDING_TOP + 2;
        let pad_bottom = css_keys::PADDING_TOP + 4;
        let pad_left = css_keys::PADDING_TOP + 6;
        let mut b = NxcbBuilder::new();
        // Column flex container (1) with align-items: flex-start so auto-sized children hug content.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::ALIGN_ITEMS, 4)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            // Box A (10): width: auto; height: auto + padding 10px left/right, 5px top/bottom
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_number(ObjectRef::Id(11), pad_left, 10.0)
            .set_number(ObjectRef::Id(11), pad_right, 10.0)
            .set_number(ObjectRef::Id(11), pad_top, 5.0)
            .set_number(ObjectRef::Id(11), pad_bottom, 5.0)
            // Box B (20): explicit width=150, height: auto, min-height=60, max-width=120
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 150.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::MAX_WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::MAX_WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::MIN_HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::MIN_HEIGHT_KIND + 1, 60.0);

        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        // Before setting natural size, Box A content is 0x0 (border-box 20x10 from padding).
        let a_before = scene.island_frame(ObjectRef::Id(10)).expect("a_before");
        assert!((a_before.frame.max_x - 20.0).abs() < 1e-3);
        assert!((a_before.frame.max_y - 10.0).abs() < 1e-3);

        // Set natural size (120, 44) on Box A -> content = 120x44, border-box = 140x54.
        assert_eq!(
            scene.set_island_natural_size(ObjectRef::Id(10), Some((120.0, 44.0))),
            Ok(true)
        );
        // Setting identical natural size is a no-op returning Ok(false).
        assert_eq!(
            scene.set_island_natural_size(ObjectRef::Id(10), Some((120.0, 44.0))),
            Ok(false)
        );
        // Set natural size (200, 30) on Box B -> width clamped by max-width=120, height floored by min-height=60.
        assert_eq!(
            scene.set_island_natural_size(ObjectRef::Id(20), Some((200.0, 30.0))),
            Ok(true)
        );
        scene.advance(0.0);

        let a_after = scene.island_frame(ObjectRef::Id(10)).expect("a_after");
        assert!((a_after.frame.max_x - 140.0).abs() < 1e-3);
        assert!((a_after.frame.max_y - 54.0).abs() < 1e-3);
        assert!((a_after.content.width() - 120.0).abs() < 1e-3);
        assert!((a_after.content.height() - 44.0).abs() < 1e-3);

        let b_after = scene.island_frame(ObjectRef::Id(20)).expect("b_after");
        assert!((b_after.frame.max_x - 120.0).abs() < 1e-3);
        assert!((b_after.frame.max_y - 60.0).abs() < 1e-3);

        // Clear natural size on Box A -> reverts back to 20x10 padding-only size.
        assert_eq!(
            scene.set_island_natural_size(ObjectRef::Id(10), None),
            Ok(true)
        );
        scene.advance(0.0);
        let a_cleared = scene.island_frame(ObjectRef::Id(10)).expect("a_cleared");
        assert!((a_cleared.frame.max_x - 20.0).abs() < 1e-3);
        assert!((a_cleared.frame.max_y - 10.0).abs() < 1e-3);
    }

    #[test]
    fn univ_7142_slider_pointer_capture_clamping_and_scroll_exclusion() {
        use crate::scroll::{PROP_DRAG_DIRECTION, PROP_SCROLL_INTERACTIVE, TYPE_SCROLL_CONSTRAINT};

        let mut scene = Scene::with_size(300.0, 120.0);
        let pad_right = css_keys::PADDING_TOP + 2;
        let pad_left = css_keys::PADDING_TOP + 6;
        let mut b = NxcbBuilder::new();
        // Horizontal interactive scroll container (1) holding wide content (3) and slider box (5).
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 0) // horizontal
            .set_bool(ObjectRef::Id(3), PROP_SCROLL_INTERACTIVE, true)
            // Slider box (10): width 220 with 10px left/right padding -> content width 200.
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::BOX_SIZING, 1)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 220.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_number(ObjectRef::Id(11), pad_left, 10.0)
            .set_number(ObjectRef::Id(11), pad_right, 10.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::PRESSABLE, 2) // slider track!
            // Zero-width slider box (20) to verify safe 0.0 value.
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::BOX_SIZING, 1)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 20.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 20.0)
            .set_number(ObjectRef::Id(21), pad_left, 10.0)
            .set_number(ObjectRef::Id(21), pad_right, 10.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::PRESSABLE, 2);

        scene.apply_command_buffer(&b.finish()).expect("slider");
        let _ = scene.step(0.0);

        // Tap at x=60 (local 60 -> (60-10)/200 = 0.25), drag to x=210 (1.0), drag beyond x=260 (clamped 1.0),
        // foreign pointer 99 ignored, release at x=110 (0.5).
        let down = scene.pointer_down_with_id(60.0, 20.0, 7);
        assert!(down.slide.is_some());
        let mv1 = scene.pointer_move_with_id(210.0, 80.0, 0.016, 7);
        assert!(mv1.slide.is_some());
        let mv_foreign = scene.pointer_move_with_id(10.0, 20.0, 0.016, 99);
        assert!(mv_foreign.slide.is_none());
        let mv2 = scene.pointer_move_with_id(260.0, 20.0, 0.016, 7);
        assert!(mv2.slide.is_some());
        let up = scene.pointer_up_with_id(110.0, 20.0, 7);
        assert!(up.slide.is_some());
        assert!(up.clicked_node.is_none());

        let rep = scene.step(0.016);
        assert_eq!(rep.presses.len(), 4);
        assert!(rep.presses.iter().all(|p| p.kind == EnginePressKind::Slide));
        assert!((rep.presses[0].value - 0.25).abs() < 1e-3);
        assert!((rep.presses[1].value - 1.0).abs() < 1e-3);
        assert!((rep.presses[2].value - 1.0).abs() < 1e-3);
        assert!((rep.presses[3].value - 0.5).abs() < 1e-3);

        // Parent horizontal scroll container must not have scrolled during slider drag.
        let scroll_node = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let sid = scene.scrolls.scroll_for_node(scroll_node).unwrap();
        assert_eq!(scene.scrolls.scroll(sid).unwrap().offset_x, 0.0);

        // Zero content width slider reports 0.0 safely.
        let z_idx = scene.resolve_ref(ObjectRef::Id(20)).unwrap();
        let z_world = scene.transforms.world(z_idx);
        let z_down = scene.pointer_down_with_id(z_world[4] + 10.0, z_world[5] + 10.0, 8);
        assert_eq!(z_down.slide, Some((z_idx, 0.0)));
        scene.pointer_up_with_id(z_world[4] + 10.0, z_world[5] + 10.0, 8);
    }

    #[test]
    fn univ_7170_text_input_marked_text_held_writes_blink_align_and_utf16() {
        use crate::input::{
            PROP_TEXT_INPUT_ALIGN, PROP_TEXT_INPUT_MAX_CHARS, PROP_TEXT_INPUT_MULTILINE,
            PROP_TEXT_INPUT_TEXT, TYPE_TEXT_INPUT,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT_STYLE};
        use nux_render_api::RecordingFactory;

        const TYPE_TEXT_INPUT_CURSOR: u16 = 571;
        const TYPE_TEXT_INPUT_TEXT: u16 = 572;

        let font = nux_kernels::text::font_hb::HbFont::decode(include_bytes!(
            "../../../fixtures/fonts/roboto-input.ttf"
        ))
        .expect("decode roboto");

        let mut scene = Scene::with_size(300.0, 100.0);
        scene.set_default_font(font);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .create(3, TYPE_TEXT_INPUT, Some(ObjectRef::Id(1)), None)
            .set_text(ObjectRef::Id(3), PROP_TEXT_INPUT_TEXT, "ab")
            .set_bool(ObjectRef::Id(3), PROP_TEXT_INPUT_MULTILINE, false)
            .set_unsigned(ObjectRef::Id(3), PROP_TEXT_INPUT_MAX_CHARS, 5)
            .create(4, TYPE_TEXT_STYLE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_TEXT_STYLE_FONT_SIZE, 16.0)
            .create(5, TYPE_TEXT_INPUT_TEXT, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xff112233)
            .create(8, TYPE_TEXT_INPUT_CURSOR, Some(ObjectRef::Id(3)), None)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(8)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xffff0000);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        let ti_ref = ObjectRef::Id(3);
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Focus,
        }));
        // Place caret between 'a' and 'b'.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Select { start: 1, end: 1 },
        }));

        // 1. Mark text exceeding max_characters=5 while composing: NO cut while composing!
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Mark {
                text: "123456".to_owned(),
                sel_start: 2,
                sel_end: 4,
            },
        }));
        assert_eq!(scene.text_input_value(ti_ref), Some("a123456b"));
        let st_marked = scene.text_input_state(ti_ref).expect("state");
        assert_eq!(st_marked.marked, Some((1, 7)));
        assert_eq!((st_marked.selection_start, st_marked.selection_end), (3, 5));

        // Drawing while composing emits text glyphs + composition underline in text paint color.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        scene.draw(&mut renderer, &mut factory);
        let stream = factory.canonical_recording().stream().to_owned();
        assert!(
            stream.matches("color=0xff112233").count() >= 2,
            "expected text glyphs AND composition underline draw in text paint color:\n{stream}"
        );

        // 2. Cancel composition restores pre_mark_text ("ab").
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Cancel,
        }));
        assert_eq!(scene.text_input_value(ti_ref), Some("ab"));
        assert_eq!(scene.text_input_state(ti_ref).unwrap().marked, None);

        // 3. Re-mark "123456" at offset 1 ("ab" has 2 chars, max=5 -> room=3 for committed run).
        // Commit trims ONLY the committed run to "123", leaving suffix 'b' intact -> "a123b".
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Mark {
                text: "123456".to_owned(),
                sel_start: 6,
                sel_end: 6,
            },
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Commit,
        }));
        assert_eq!(scene.text_input_value(ti_ref), Some("a123b"));

        // 4. Held outside write while composing: stashed until Commit flushes it.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Mark {
                text: "zz".to_owned(),
                sel_start: 2,
                sel_end: 2,
            },
        }));
        let mut ext = NxcbBuilder::new();
        ext.set_text(ti_ref, PROP_TEXT_INPUT_TEXT, "ext");
        scene.apply_command_buffer(&ext.finish()).expect("ext");
        // Still composing -> external write did NOT clobber active composition!
        assert_eq!(scene.text_input_value(ti_ref), Some("a123zzb"));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Commit,
        }));
        // Flushed after commit!
        assert_eq!(scene.text_input_value(ti_ref), Some("ext"));

        // 5. One-line normalization (\r\n, \n, \r -> single space ' ') + emoji UTF-16 round-trip.
        let mut uncapped = NxcbBuilder::new();
        uncapped.set_unsigned(ti_ref, PROP_TEXT_INPUT_MAX_CHARS, 0);
        scene
            .apply_command_buffer(&uncapped.finish())
            .expect("uncap");
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Replace {
                start: 0,
                end: 100,
                text: "a\r\n😀\nb\rc".to_owned(),
            },
        }));
        assert_eq!(scene.text_input_value(ti_ref), Some("a 😀 b c"));
        // UTF-16 offsets: 'a'(0..1), ' '(1..2), '😀'(2..4), ' '(4..5), 'b'(5..6), ' '(6..7), 'c'(7..8)
        let st_emoji = scene.text_input_state(ti_ref).unwrap();
        assert_eq!(st_emoji.utf16_length, 8);
        for offset in [0usize, 1, 2, 4, 5, 6, 7, 8] {
            let rect = scene.text_input_caret_rect(ti_ref, offset).unwrap();
            let hit = scene
                .text_input_offset_at(ti_ref, rect.min_x, (rect.min_y + rect.max_y) * 0.5)
                .unwrap();
            assert_eq!(hit, offset, "round-trip failed for utf16 offset {offset}");
        }
        // Mid-surrogate offset (3) snaps safely without panicking.
        let mid_rect = scene.text_input_caret_rect(ti_ref, 3).unwrap();
        let emoji_start_rect = scene.text_input_caret_rect(ti_ref, 2).unwrap();
        assert!((mid_rect.min_x - emoji_start_rect.min_x).abs() < 1e-3);

        // 6. Alignment shifts caret X cleanly (Right > Center > Left inside 200px field).
        let left_x = scene.text_input_caret_rect(ti_ref, 0).unwrap().min_x;
        let mut align_b = NxcbBuilder::new();
        align_b.set_unsigned(ti_ref, PROP_TEXT_INPUT_ALIGN, 2); // Center
        scene.apply_command_buffer(&align_b.finish()).unwrap();
        let center_x = scene.text_input_caret_rect(ti_ref, 0).unwrap().min_x;
        let mut align_r = NxcbBuilder::new();
        align_r.set_unsigned(ti_ref, PROP_TEXT_INPUT_ALIGN, 1); // Right
        scene.apply_command_buffer(&align_r.finish()).unwrap();
        let right_x = scene.text_input_caret_rect(ti_ref, 0).unwrap().min_x;
        assert!(
            left_x < center_x && center_x < right_x,
            "expected left ({left_x}) < center ({center_x}) < right ({right_x})"
        );

        // 7. Caret blink: 0.5s on / 0.5s off, reset on selection change.
        let mut f_on = RecordingFactory::new();
        let mut r_on = f_on.make_renderer();
        scene.draw(&mut r_on, &mut f_on);
        assert!(
            f_on.canonical_recording()
                .stream()
                .contains("color=0xffff0000")
        );

        scene.advance(0.6); // enters hidden phase [0.5, 1.0)
        let mut f_off = RecordingFactory::new();
        let mut r_off = f_off.make_renderer();
        scene.draw(&mut r_off, &mut f_off);
        assert!(
            !f_off
                .canonical_recording()
                .stream()
                .contains("color=0xffff0000")
        );

        // Selection change resets blink to visible immediately!
        scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Select { start: 0, end: 0 },
        });
        let mut f_reset = RecordingFactory::new();
        let mut r_reset = f_reset.make_renderer();
        scene.draw(&mut r_reset, &mut f_reset);
        assert!(
            f_reset
                .canonical_recording()
                .stream()
                .contains("color=0xffff0000")
        );
    }

    #[test]
    fn univ_7170_multiline_flip_to_single_line_while_composing_emoji_draws_safely() {
        use crate::input::{PROP_TEXT_INPUT_MULTILINE, PROP_TEXT_INPUT_TEXT, TYPE_TEXT_INPUT};
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT_STYLE};
        use nux_render_api::RecordingFactory;

        const TYPE_TEXT_INPUT_CURSOR: u16 = 571;
        const TYPE_TEXT_INPUT_TEXT: u16 = 572;

        let font = nux_kernels::text::font_hb::HbFont::decode(include_bytes!(
            "../../../fixtures/fonts/roboto-input.ttf"
        ))
        .expect("decode roboto");
        let mut scene = Scene::with_size(300.0, 100.0);
        scene.set_default_font(font);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .create(3, TYPE_TEXT_INPUT, Some(ObjectRef::Id(1)), None)
            .set_bool(ObjectRef::Id(3), PROP_TEXT_INPUT_MULTILINE, true)
            .set_text(ObjectRef::Id(3), PROP_TEXT_INPUT_TEXT, "\r\n")
            .create(4, TYPE_TEXT_STYLE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_TEXT_STYLE_FONT_SIZE, 16.0)
            .create(5, TYPE_TEXT_INPUT_TEXT, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xff112233)
            .create(8, TYPE_TEXT_INPUT_CURSOR, Some(ObjectRef::Id(3)), None)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(8)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xffff0000);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.advance(0.0);

        let ti_ref = ObjectRef::Id(3);
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Focus,
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Select { start: 2, end: 2 },
        }));
        // Mark an emoji after "\r\n" so marked_range starts at byte 2 (which becomes mid-emoji
        // after "\r\n" collapses to 1-byte " ").
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti_ref,
            kind: EngineTextEditKind::Mark {
                text: "😀".to_owned(),
                sel_start: 0,
                sel_end: 2,
            },
        }));
        assert_eq!(scene.text_input_value(ti_ref), Some("\r\n😀"));

        let mut flip = NxcbBuilder::new();
        flip.set_bool(ti_ref, PROP_TEXT_INPUT_MULTILINE, false);
        scene.apply_command_buffer(&flip.finish()).expect("flip");
        assert_eq!(scene.text_input_value(ti_ref), Some(" 😀"));
        assert_eq!(scene.text_input_state(ti_ref).unwrap().marked, None);

        // Must draw cleanly without mid-UTF-8 char-boundary panics.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        scene.draw(&mut renderer, &mut factory);
    }

    #[test]
    fn univ_7170_held_outside_text_non_commit_exit_empty_mark_blur_and_selection_blink() {
        use crate::input::{
            PROP_TEXT_INPUT_MAX_CHARS, PROP_TEXT_INPUT_MULTILINE, PROP_TEXT_INPUT_TEXT,
            TYPE_TEXT_INPUT,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT_STYLE};
        use nux_render_api::RecordingFactory;

        const TYPE_TEXT_INPUT_TEXT: u16 = 572;

        let font = nux_kernels::text::font_hb::HbFont::decode(include_bytes!(
            "../../../fixtures/fonts/roboto-input.ttf"
        ))
        .expect("decode roboto");
        let mut scene = Scene::with_size(300.0, 120.0);
        scene.set_default_font(font);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            .create(3, TYPE_TEXT_INPUT, Some(ObjectRef::Id(1)), None)
            .set_bool(ObjectRef::Id(3), PROP_TEXT_INPUT_MULTILINE, false)
            .set_text(ObjectRef::Id(3), PROP_TEXT_INPUT_TEXT, "abc")
            .create(4, TYPE_TEXT_STYLE, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_TEXT_STYLE_FONT_SIZE, 16.0)
            .create(5, TYPE_TEXT_INPUT_TEXT, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xff112233)
            // Second field (10) to test focus transfer blur-commit.
            .create(10, TYPE_TEXT_INPUT, Some(ObjectRef::Id(1)), None)
            .set_bool(ObjectRef::Id(10), PROP_TEXT_INPUT_MULTILINE, false)
            .set_text(ObjectRef::Id(10), PROP_TEXT_INPUT_TEXT, "two");
        scene.apply_command_buffer(&b.finish()).expect("setup");
        let _ = scene.step(0.0);

        let ti1 = ObjectRef::Id(3);
        let ti2 = ObjectRef::Id(10);

        // 1. Non-commit exit (Replace, Backspace, Delete, Insert, Undo) clears stale held_outside_text.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Focus,
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: "x".to_owned(),
                sel_start: 1,
                sel_end: 1,
            },
        }));
        let mut stale = NxcbBuilder::new();
        stale.set_text(ti1, PROP_TEXT_INPUT_TEXT, "stale");
        scene.apply_command_buffer(&stale.finish()).expect("stale");
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Replace {
                start: 0,
                end: 4,
                text: "fresh".to_owned(),
            },
        }));
        // A later Commit must NOT flush "stale" onto "fresh".
        assert!(!scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Commit,
        }));
        assert_eq!(scene.text_input_value(ti1), Some("fresh"));
        let _ = scene.step(0.0);

        // Same check for backspace exiting composition.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: "y".to_owned(),
                sel_start: 1,
                sel_end: 1,
            },
        }));
        let mut stale2 = NxcbBuilder::new();
        stale2.set_text(ti1, PROP_TEXT_INPUT_TEXT, "stale2");
        scene
            .apply_command_buffer(&stale2.finish())
            .expect("stale2");
        assert!(scene.backspace());
        assert!(!scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Commit,
        }));
        assert_eq!(scene.text_input_value(ti1), Some("fresh"));
        let _ = scene.step(0.0);

        // 2. Mark { text: "" } after replacing a selection emits Change, and flushing held text emits Change.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Replace {
                start: 0,
                end: 10,
                text: "abc".to_owned(),
            },
        }));
        let _ = scene.step(0.0);
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Select { start: 1, end: 2 },
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: "z".to_owned(),
                sel_start: 1,
                sel_end: 1,
            },
        }));
        assert_eq!(scene.text_input_value(ti1), Some("azc"));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: String::new(),
                sel_start: 0,
                sel_end: 0,
            },
        }));
        assert_eq!(scene.text_input_value(ti1), Some("ac"));
        let rep_empty = scene.step(0.0);
        assert!(
            rep_empty
                .presses
                .iter()
                .any(|p| p.kind == EnginePressKind::Change && p.text.as_deref() == Some("ac")),
            "expected Change(\"ac\") when empty Mark ended composition with net change"
        );

        // Empty Mark flushing held_outside_text emits Change too.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: "w".to_owned(),
                sel_start: 1,
                sel_end: 1,
            },
        }));
        let mut held = NxcbBuilder::new();
        held.set_text(ti1, PROP_TEXT_INPUT_TEXT, "flushed");
        scene.apply_command_buffer(&held.finish()).expect("held");
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: String::new(),
                sel_start: 0,
                sel_end: 0,
            },
        }));
        assert_eq!(scene.text_input_value(ti1), Some("flushed"));
        let rep_held = scene.step(0.0);
        assert!(
            rep_held
                .presses
                .iter()
                .any(|p| p.kind == EnginePressKind::Change && p.text.as_deref() == Some("flushed")),
            "expected Change(\"flushed\") when empty Mark flushed held_outside_text"
        );

        // 3. Blurring a composing field commits with max_characters cut, emits Change, and draws no underline.
        let mut cap = NxcbBuilder::new();
        cap.set_unsigned(ti1, PROP_TEXT_INPUT_MAX_CHARS, 5);
        scene.apply_command_buffer(&cap.finish()).expect("cap");
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Replace {
                start: 0,
                end: 20,
                text: "ab".to_owned(),
            },
        }));
        let _ = scene.step(0.0);
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Select { start: 1, end: 1 },
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Mark {
                text: "123456".to_owned(),
                sel_start: 6,
                sel_end: 6,
            },
        }));
        assert_eq!(scene.text_input_value(ti1), Some("a123456b"));

        // Moving focus to ti2 blurs ti1 -> commits "123456" trimmed to "123" -> "a123b".
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti2,
            kind: EngineTextEditKind::Focus,
        }));
        assert_eq!(scene.text_input_value(ti1), Some("a123b"));
        assert_eq!(scene.text_input_state(ti1).unwrap().marked, None);
        let rep_blur = scene.step(0.0);
        assert!(
            rep_blur
                .presses
                .iter()
                .any(|p| p.kind == EnginePressKind::Change && p.text.as_deref() == Some("a123b")),
            "expected Change(\"a123b\") when blur committed active composition"
        );
        // Unfocused ti1 must draw glyphs only (1 paint use, no composition underline).
        let mut f_unfocused = RecordingFactory::new();
        let mut r_unfocused = f_unfocused.make_renderer();
        scene.draw(&mut r_unfocused, &mut f_unfocused);
        assert_eq!(
            f_unfocused
                .canonical_recording()
                .stream()
                .matches("color=0xff112233")
                .count(),
            1
        );

        // 4. Caret blink does not wake (`owes_time == false`) when selection is non-empty.
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Focus,
        }));
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Select { start: 2, end: 2 },
        }));
        assert!(
            scene.advance(0.016).owes_time,
            "collapsed caret should owe time for blink"
        );
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Select { start: 1, end: 4 },
        }));
        assert!(
            !scene.advance(0.016).owes_time,
            "non-empty selection must not wake for caret blink"
        );
        assert!(
            !scene.advance(0.6).owes_time,
            "non-empty selection must stay idle across blink boundary"
        );
        assert!(scene.apply_text_edit(&EngineTextEdit {
            target: ti1,
            kind: EngineTextEditKind::Select { start: 4, end: 4 },
        }));
        assert!(
            scene.advance(0.016).owes_time,
            "collapsing selection resumes caret blink"
        );
    }

    #[test]
    #[ignore]
    fn bench_hot_loops() {
        use nux_kernels::css_layout::keys as css_keys;
        use nux_render_api::RecordingFactory;
        use std::time::Instant;

        // 1. 1,000-row flexbox list: two-row swap full frame (apply_command_buffer + advance + draw)
        let mut list_scene = Scene::new();
        list_scene.set_viewport_size(390.0, 844.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 390.0);
        let mut prev: Option<ObjectRef> = None;
        for row in 0..1000u64 {
            let rid = 100 + row * 4;
            b.create(rid, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), prev)
                .create(
                    rid + 1,
                    css_keys::LAYOUT_CSS_STYLE,
                    Some(ObjectRef::Id(rid)),
                    None,
                )
                .set_unsigned(ObjectRef::Id(rid + 1), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(rid + 1), css_keys::HEIGHT_KIND + 1, 44.0)
                .set_unsigned(ObjectRef::Id(rid + 1), css_keys::PRESSABLE, 1);
            prev = Some(ObjectRef::Id(rid));
        }
        list_scene
            .apply_command_buffer(&b.finish())
            .expect("build 1000 rows");
        list_scene.advance(0.016);
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        list_scene.draw(&mut renderer, &mut factory);

        let mut swap_a = NxcbBuilder::new();
        swap_a.move_element(
            ObjectRef::Id(100 + 999 * 4),
            ObjectRef::Id(1),
            Some(ObjectRef::Id(100)),
        );
        let swap_a_bytes = swap_a.finish();
        let mut swap_b = NxcbBuilder::new();
        swap_b.move_element(
            ObjectRef::Id(100 + 999 * 4),
            ObjectRef::Id(1),
            Some(ObjectRef::Id(100 + 998 * 4)),
        );
        let swap_b_bytes = swap_b.finish();
        let iters = 50u32;
        let t0 = Instant::now();
        for i in 0..iters {
            let bytes = if i % 2 == 0 {
                &swap_a_bytes
            } else {
                &swap_b_bytes
            };
            list_scene.apply_command_buffer(bytes).expect("swap");
            list_scene.advance(0.016);
            let mut r = factory.make_renderer();
            list_scene.draw(&mut r, &mut factory);
        }
        let swap_us = t0.elapsed().as_secs_f64() * 1e6 / f64::from(iters);

        // 2. 5,000-node idle advance(dt)
        let mut idle_scene = Scene::new();
        idle_scene.set_viewport_size(390.0, 844.0);
        let mut ib = NxcbBuilder::new();
        for i in 0..5000u64 {
            ib.create(
                10 + i,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                None,
            );
        }
        idle_scene.apply_command_buffer(&ib.finish()).expect("5k");
        idle_scene.advance(0.016);
        let t1 = Instant::now();
        for _ in 0..10_000 {
            idle_scene.advance(0.016);
        }
        let idle_us = t1.elapsed().as_secs_f64() * 1e6 / 10_000.0;

        // 3. 2,000-node dirty transform cascade (update_dirty)
        let mut xform_scene = Scene::new();
        xform_scene.set_viewport_size(390.0, 844.0);
        let mut xb = NxcbBuilder::new();
        for i in 0..2000u64 {
            xb.create(
                10 + i,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                None,
            );
        }
        xform_scene.apply_command_buffer(&xb.finish()).expect("2k");
        xform_scene.advance(0.016);
        let t2 = Instant::now();
        let mut stack = Vec::new();
        for _ in 0..500 {
            xform_scene
                .tree
                .mark_dirty(NodeIdx::ROOT, DirtyBits::WORLD_TRANSFORM);
            let n = xform_scene
                .transforms
                .update_dirty(&mut xform_scene.tree, &mut stack);
            assert!(n >= 2000);
        }
        let xform_us = t2.elapsed().as_secs_f64() * 1e6 / 500.0;

        // 4. 10,000-vertex 4-bone skeletal skinning
        let mats = [
            Mat2D::default(),
            Mat2D::new(0.866, 0.5, -0.5, 0.866, 12.0, -4.0),
            Mat2D::new(0.5, -0.866, 0.866, 0.5, -3.0, 9.0),
            Mat2D::new(1.1, 0.1, -0.1, 0.9, 2.0, 5.0),
            Mat2D::new(0.95, 0.2, -0.2, 1.05, -7.0, 1.0),
        ];
        let indices = 1u32 | (2u32 << 8) | (3u32 << 16) | (4u32 << 24);
        let weights = 100u32 | (75u32 << 8) | (50u32 << 16) | (30u32 << 24);
        let t3 = Instant::now();
        let mut acc = 0.0f32;
        for _ in 0..100 {
            for v in 0..10_000u32 {
                let p = crate::rig::deform_point_with_matrices(
                    &mats,
                    Vec2D::new(v as f32 * 0.1, v as f32 * 0.2),
                    indices,
                    weights,
                );
                acc += p.x + p.y;
            }
        }
        let skin_us = t3.elapsed().as_secs_f64() * 1e6 / 100.0;
        std::hint::black_box(acc);

        eprintln!(
            "BENCH_RESULT swap_1000_us={swap_us:.1} idle_5000_us={idle_us:.3} xform_2000_us={xform_us:.1} skin_10k_4bone_us={skin_us:.1}"
        );
    }

    #[test]
    fn animator_state_speed_scales_advance_and_owes_time() {
        use crate::motion::{
            PROP_ADVANCEABLE_STATE_SPEED, PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP,
            PROP_ANIM_STATE_ANIMATION_ID, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, PROP_TRANSITION_STATE_TO_ID,
            TYPE_ANIMATION_STATE, TYPE_ENTRY_STATE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE,
            TYPE_STATE_MACHINE_LAYER, TYPE_STATE_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // Anim: 1.0s OneShot, x: 0 -> 100
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 60)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            // SM 1: speed = 2.0
            .create(20, TYPE_STATE_MACHINE, None, None)
            .create(21, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
            .create(22, TYPE_ENTRY_STATE, Some(ObjectRef::Id(21)), None)
            .create(23, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .set_id(
                ObjectRef::Id(23),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(23), PROP_ADVANCEABLE_STATE_SPEED, 2.0)
            .create(24, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(22)), None)
            .set_id(
                ObjectRef::Id(24),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(23),
            )
            // SM 2: speed = 0.0 (paused, does not owe time)
            .create(30, TYPE_STATE_MACHINE, None, None)
            .create(31, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(30)), None)
            .create(32, TYPE_ENTRY_STATE, Some(ObjectRef::Id(31)), None)
            .create(33, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(31)), None)
            .set_id(
                ObjectRef::Id(33),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(33), PROP_ADVANCEABLE_STATE_SPEED, 0.0)
            .create(34, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(32)), None)
            .set_id(
                ObjectRef::Id(34),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(33),
            )
            // SM 3: speed = -2.0 (starts at end=100, reaches 0 at dt=0.5s)
            .create(40, TYPE_STATE_MACHINE, None, None)
            .create(41, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(40)), None)
            .create(42, TYPE_ENTRY_STATE, Some(ObjectRef::Id(41)), None)
            .create(43, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(41)), None)
            .set_id(
                ObjectRef::Id(43),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(43), PROP_ADVANCEABLE_STATE_SPEED, -2.0)
            .create(44, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(42)), None)
            .set_id(
                ObjectRef::Id(44),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(43),
            )
            .play(100, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))])
            .play(101, ObjectRef::Id(30), &[Some(ObjectRef::Id(2))])
            .play(102, ObjectRef::Id(40), &[Some(ObjectRef::Id(3))]);
        scene.apply_command_buffer(&b.finish()).expect("setup");

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("b1");
        let idx2 = scene.resolve_ref(ObjectRef::Id(2)).expect("b2");
        let idx3 = scene.resolve_ref(ObjectRef::Id(3)).expect("b3");

        // First step enters initial states with step_dt = 0.
        let r0 = scene.step(0.0);
        assert!(r0.owes_time);
        assert!((scene.transforms.x[idx1.as_usize()] - 0.0).abs() < 1e-3);
        assert!((scene.transforms.x[idx2.as_usize()] - 0.0).abs() < 1e-3);
        assert!((scene.transforms.x[idx3.as_usize()] - 100.0).abs() < 1e-3);

        // At dt = 0.25s: speed=2 -> x=50; speed=0 -> x=0; speed=-2 -> x=50.
        let r1 = scene.step(0.25);
        assert!(r1.owes_time);
        assert!((scene.transforms.x[idx1.as_usize()] - 50.0).abs() < 0.5);
        assert!((scene.transforms.x[idx2.as_usize()] - 0.0).abs() < 1e-3);
        assert!((scene.transforms.x[idx3.as_usize()] - 50.0).abs() < 0.5);

        // At dt = 0.25s more (total 0.5s): speed=2 -> x=100; speed=0 -> x=0; speed=-2 -> x=0; all settled!
        let r2 = scene.step(0.25);
        assert!(
            !r2.owes_time,
            "all three state machines should be settled at 0.5s"
        );
        assert!((scene.transforms.x[idx1.as_usize()] - 100.0).abs() < 0.5);
        assert!((scene.transforms.x[idx2.as_usize()] - 0.0).abs() < 1e-3);
        assert!((scene.transforms.x[idx3.as_usize()] - 0.0).abs() < 0.5);
    }

    #[test]
    fn animator_random_weighted_and_reset_self_transitions() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_CONDITION_INPUT_ID, PROP_EVENT_NAME, PROP_FIRE_EVENT_ID, PROP_FIRE_EVENT_OCCURS,
            PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_LAYER_STATE_FLAGS, PROP_SM_COMPONENT_NAME,
            PROP_STATE_TRANSITION_RANDOM_WEIGHT, PROP_TRANSITION_STATE_TO_ID, STATE_FLAG_RANDOM,
            STATE_FLAG_RESET, TYPE_ANIMATION_STATE, TYPE_ANY_STATE, TYPE_ENTRY_STATE, TYPE_EVENT,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
            TYPE_STATE_MACHINE, TYPE_STATE_MACHINE_FIRE_EVENT, TYPE_STATE_MACHINE_LAYER,
            TYPE_STATE_MACHINE_TRIGGER, TYPE_STATE_TRANSITION, TYPE_TRANSITION_TRIGGER_CONDITION,
        };

        // Part A: weighted random transitions are deterministic for a given motion_id
        // and distribute according to weights.
        let run_random_sample = |motion_id: u64| -> Vec<f32> {
            let mut scene = Scene::with_size(200.0, 200.0);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                // Anim A -> x = 10
                .create(10, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
                .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
                .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
                .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
                .set_unsigned(
                    ObjectRef::Id(12),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(PROP_NODE_X),
                )
                .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
                .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 10.0)
                // Anim B -> x = 20
                .create(15, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(15), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(15), PROP_ANIM_DURATION, 60)
                .create(16, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(15)), None)
                .set_unsigned(ObjectRef::Id(16), PROP_KEYED_OBJECT_ID, 0)
                .create(17, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(16)), None)
                .set_unsigned(
                    ObjectRef::Id(17),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(PROP_NODE_X),
                )
                .create(18, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(17)), None)
                .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(18), PROP_KEYFRAME_DOUBLE_VALUE, 20.0)
                // SM with AnyState having RANDOM | RESET, transitions to A (weight 1) and B (weight 9)
                .create(20, TYPE_STATE_MACHINE, None, None)
                .create(
                    21,
                    TYPE_STATE_MACHINE_TRIGGER,
                    Some(ObjectRef::Id(20)),
                    None,
                )
                .set_text(ObjectRef::Id(21), PROP_SM_COMPONENT_NAME, "roll")
                .create(22, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
                .create(23, TYPE_ENTRY_STATE, Some(ObjectRef::Id(22)), None)
                .create(24, TYPE_ANY_STATE, Some(ObjectRef::Id(22)), None)
                .set_unsigned(
                    ObjectRef::Id(24),
                    PROP_LAYER_STATE_FLAGS,
                    STATE_FLAG_RANDOM | STATE_FLAG_RESET,
                )
                .create(25, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
                .set_id(
                    ObjectRef::Id(25),
                    PROP_ANIM_STATE_ANIMATION_ID,
                    ObjectRef::Id(10),
                )
                .create(26, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
                .set_id(
                    ObjectRef::Id(26),
                    PROP_ANIM_STATE_ANIMATION_ID,
                    ObjectRef::Id(15),
                )
                .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
                .set_id(
                    ObjectRef::Id(27),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(25),
                )
                // Any -> A (weight 1)
                .create(28, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
                .set_id(
                    ObjectRef::Id(28),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(25),
                )
                .set_unsigned(ObjectRef::Id(28), PROP_STATE_TRANSITION_RANDOM_WEIGHT, 1)
                .create(
                    29,
                    TYPE_TRANSITION_TRIGGER_CONDITION,
                    Some(ObjectRef::Id(28)),
                    None,
                )
                .set_id(
                    ObjectRef::Id(29),
                    PROP_CONDITION_INPUT_ID,
                    ObjectRef::Id(21),
                )
                // Any -> B (weight 9)
                .create(30, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
                .set_id(
                    ObjectRef::Id(30),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(26),
                )
                .set_unsigned(ObjectRef::Id(30), PROP_STATE_TRANSITION_RANDOM_WEIGHT, 9)
                .create(
                    31,
                    TYPE_TRANSITION_TRIGGER_CONDITION,
                    Some(ObjectRef::Id(30)),
                    None,
                )
                .set_id(
                    ObjectRef::Id(31),
                    PROP_CONDITION_INPUT_ID,
                    ObjectRef::Id(21),
                )
                .play(motion_id, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))]);
            scene
                .apply_command_buffer(&b.finish())
                .expect("random setup");
            scene.step(0.0);
            let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
            let mut results = Vec::new();
            for _ in 0..40 {
                let mut fire = NxcbBuilder::new();
                fire.fire_trigger(motion_id, 21);
                scene.apply_command_buffer(&fire.finish()).expect("fire");
                scene.step(0.016);
                results.push(scene.transforms.x[box_idx.as_usize()]);
            }
            results
        };

        let run1 = run_random_sample(500);
        let run2 = run_random_sample(500);
        assert_eq!(
            run1, run2,
            "random transitions must be deterministic for same motion_id"
        );
        let count_a = run1.iter().filter(|&&v| (v - 10.0).abs() < 1e-3).count();
        let count_b = run1.iter().filter(|&&v| (v - 20.0).abs() < 1e-3).count();
        assert_eq!(count_a + count_b, 40);
        assert!(
            count_a > 0 && count_b > count_a,
            "expected weighted distribution favoring B(9) over A(1), got A={count_a}, B={count_b}"
        );

        // Part B: AnyState self-transition resets state_time and re-fires AtStart only with STATE_FLAG_RESET.
        let run_reset_case = |with_reset_flag: bool| -> (f32, Vec<String>) {
            let mut scene = Scene::with_size(200.0, 200.0);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(5, TYPE_EVENT, None, None)
                .set_text(ObjectRef::Id(5), PROP_EVENT_NAME, "entered_a")
                // 1.0s OneShot x: 0 -> 100
                .create(10, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
                .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
                .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
                .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
                .set_unsigned(
                    ObjectRef::Id(12),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(PROP_NODE_X),
                )
                .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
                .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
                .create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
                .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 60)
                .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
                .create(20, TYPE_STATE_MACHINE, None, None)
                .create(
                    21,
                    TYPE_STATE_MACHINE_TRIGGER,
                    Some(ObjectRef::Id(20)),
                    None,
                )
                .set_text(ObjectRef::Id(21), PROP_SM_COMPONENT_NAME, "restart")
                .create(22, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
                .create(23, TYPE_ENTRY_STATE, Some(ObjectRef::Id(22)), None)
                .create(24, TYPE_ANY_STATE, Some(ObjectRef::Id(22)), None)
                .create(25, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
                .set_id(
                    ObjectRef::Id(25),
                    PROP_ANIM_STATE_ANIMATION_ID,
                    ObjectRef::Id(10),
                );
            if with_reset_flag {
                b.set_unsigned(ObjectRef::Id(25), PROP_LAYER_STATE_FLAGS, STATE_FLAG_RESET);
            }
            b.create(
                26,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(25)),
                None,
            )
            .set_id(ObjectRef::Id(26), PROP_FIRE_EVENT_ID, ObjectRef::Id(5))
            .set_unsigned(ObjectRef::Id(26), PROP_FIRE_EVENT_OCCURS, 0)
            .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
            .set_id(
                ObjectRef::Id(27),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .create(28, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
            .set_id(
                ObjectRef::Id(28),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .create(
                29,
                TYPE_TRANSITION_TRIGGER_CONDITION,
                Some(ObjectRef::Id(28)),
                None,
            )
            .set_id(
                ObjectRef::Id(29),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(21),
            )
            .play(600, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))]);
            scene
                .apply_command_buffer(&b.finish())
                .expect("reset setup");

            let r_init = scene.step(0.0);
            assert_eq!(r_init.reported_events, vec!["entered_a".to_string()]);
            scene.step(0.5);
            let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
            assert!((scene.transforms.x[box_idx.as_usize()] - 50.0).abs() < 0.5);

            // Fire restart trigger while already in StateA.
            let mut fire = NxcbBuilder::new();
            fire.fire_trigger(600, 21);
            scene
                .apply_command_buffer(&fire.finish())
                .expect("fire restart");
            let r_after = scene.step(0.0);
            (
                scene.transforms.x[box_idx.as_usize()],
                r_after.reported_events,
            )
        };

        let (x_reset, ev_reset) = run_reset_case(true);
        assert!(
            x_reset.abs() < 1e-3,
            "expected STATE_FLAG_RESET to rewind x to 0, got {x_reset}"
        );
        assert_eq!(ev_reset, vec!["entered_a".to_string()]);

        let (x_no_reset, ev_no_reset) = run_reset_case(false);
        assert!(
            (x_no_reset - 50.0).abs() < 0.5,
            "without STATE_FLAG_RESET, AnyState self-transition must be ignored, got {x_no_reset}"
        );
        assert!(ev_no_reset.is_empty());
    }

    #[test]
    fn animator_blend_1d_direct_and_weighted_additive_layers() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_BLEND_ANIM_1D_VALUE, PROP_BLEND_ANIM_ANIMATION_ID,
            PROP_BLEND_ANIM_DIRECT_INPUT_ID, PROP_BLEND_ANIM_DIRECT_MIX_VALUE,
            PROP_BLEND_ANIM_DIRECT_SOURCE, PROP_BLEND_STATE_1D_INPUT_ID, PROP_CONDITION_INPUT_ID,
            PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_SM_COMPONENT_NAME, PROP_SM_LAYER_BLEND_MODE,
            PROP_SM_LAYER_MIX_INPUT_ID, PROP_SM_LAYER_MIX_VALUE, PROP_SM_NUMBER_VALUE,
            PROP_TRANSITION_DURATION, PROP_TRANSITION_STATE_TO_ID, TYPE_ANIMATION_STATE,
            TYPE_BLEND_ANIMATION_1D, TYPE_BLEND_ANIMATION_DIRECT, TYPE_BLEND_STATE_1D_INPUT,
            TYPE_BLEND_STATE_DIRECT, TYPE_ENTRY_STATE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE,
            TYPE_STATE_MACHINE_BOOL, TYPE_STATE_MACHINE_LAYER, TYPE_STATE_MACHINE_NUMBER,
            TYPE_STATE_TRANSITION, TYPE_TRANSITION_BOOL_CONDITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // Helper animations on slot 0 (x):
            // id=10: x=0, id=15: x=100, id=20: x=300
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 1)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(15, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(15), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(15), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(15), PROP_ANIM_LOOP, 1)
            .create(16, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(15)), None)
            .set_unsigned(ObjectRef::Id(16), PROP_KEYED_OBJECT_ID, 0)
            .create(17, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(16)), None)
            .set_unsigned(
                ObjectRef::Id(17),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(18, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(17)), None)
            .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(18), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            .create(20, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_LOOP, 1)
            .create(21, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_KEYED_OBJECT_ID, 0)
            .create(22, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(21)), None)
            .set_unsigned(
                ObjectRef::Id(22),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(23, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(23), PROP_KEYFRAME_DOUBLE_VALUE, 300.0)
            // Anim id=25 on slot 0 (x=40) for additive layer
            .create(25, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(25), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(25), PROP_ANIM_DURATION, 60)
            .create(26, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(25)), None)
            .set_unsigned(ObjectRef::Id(26), PROP_KEYED_OBJECT_ID, 0)
            .create(27, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(26)), None)
            .set_unsigned(
                ObjectRef::Id(27),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(28, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(27)), None)
            .set_unsigned(ObjectRef::Id(28), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(28), PROP_KEYFRAME_DOUBLE_VALUE, 40.0)
            // SM 1 (box 1): BlendState1D (children out-of-order: 100, 0, 50) + cross-fade to AnimationState
            .create(40, TYPE_STATE_MACHINE, None, None)
            .create(41, TYPE_STATE_MACHINE_NUMBER, Some(ObjectRef::Id(40)), None)
            .set_text(ObjectRef::Id(41), PROP_SM_COMPONENT_NAME, "blend")
            .set_number(ObjectRef::Id(41), PROP_SM_NUMBER_VALUE, 25.0)
            .create(42, TYPE_STATE_MACHINE_BOOL, Some(ObjectRef::Id(40)), None)
            .set_text(ObjectRef::Id(42), PROP_SM_COMPONENT_NAME, "to_anim")
            .create(43, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(40)), None)
            .create(44, TYPE_ENTRY_STATE, Some(ObjectRef::Id(43)), None)
            .create(45, TYPE_BLEND_STATE_1D_INPUT, Some(ObjectRef::Id(43)), None)
            .set_id(
                ObjectRef::Id(45),
                PROP_BLEND_STATE_1D_INPUT_ID,
                ObjectRef::Id(41),
            )
            // Unsorted stops: 100->300, 0->0, 50->100
            .create(46, TYPE_BLEND_ANIMATION_1D, Some(ObjectRef::Id(45)), None)
            .set_id(
                ObjectRef::Id(46),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            .set_number(ObjectRef::Id(46), PROP_BLEND_ANIM_1D_VALUE, 100.0)
            .create(47, TYPE_BLEND_ANIMATION_1D, Some(ObjectRef::Id(45)), None)
            .set_id(
                ObjectRef::Id(47),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(47), PROP_BLEND_ANIM_1D_VALUE, 0.0)
            .create(48, TYPE_BLEND_ANIMATION_1D, Some(ObjectRef::Id(45)), None)
            .set_id(
                ObjectRef::Id(48),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(15),
            )
            .set_number(ObjectRef::Id(48), PROP_BLEND_ANIM_1D_VALUE, 50.0)
            .create(49, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(43)), None)
            .set_id(
                ObjectRef::Id(49),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            .create(50, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(44)), None)
            .set_id(
                ObjectRef::Id(50),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(45),
            )
            // Cross-fade 1000ms from Blend1D -> Anim(x=300)
            .create(51, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(45)), None)
            .set_id(
                ObjectRef::Id(51),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(49),
            )
            .set_unsigned(ObjectRef::Id(51), PROP_TRANSITION_DURATION, 1000)
            .create(
                52,
                TYPE_TRANSITION_BOOL_CONDITION,
                Some(ObjectRef::Id(51)),
                None,
            )
            .set_id(
                ObjectRef::Id(52),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(42),
            )
            // SM 2 (box 2): 3 layers -> Layer 0 BlendDirect (static 100% anim15=100 + input direct_w anim20=300),
            // Layer 1 Override (mixValue=0.25 -> anim10=0), Layer 2 Additive (mixInputId=add_w -> anim25=40).
            .create(60, TYPE_STATE_MACHINE, None, None)
            .create(61, TYPE_STATE_MACHINE_NUMBER, Some(ObjectRef::Id(60)), None)
            .set_text(ObjectRef::Id(61), PROP_SM_COMPONENT_NAME, "direct_w")
            .set_number(ObjectRef::Id(61), PROP_SM_NUMBER_VALUE, 50.0)
            .create(62, TYPE_STATE_MACHINE_NUMBER, Some(ObjectRef::Id(60)), None)
            .set_text(ObjectRef::Id(62), PROP_SM_COMPONENT_NAME, "add_w")
            .set_number(ObjectRef::Id(62), PROP_SM_NUMBER_VALUE, 0.5)
            // Layer 0: BlendDirect
            .create(63, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(60)), None)
            .create(64, TYPE_ENTRY_STATE, Some(ObjectRef::Id(63)), None)
            .create(65, TYPE_BLEND_STATE_DIRECT, Some(ObjectRef::Id(63)), None)
            .create(
                66,
                TYPE_BLEND_ANIMATION_DIRECT,
                Some(ObjectRef::Id(65)),
                None,
            )
            .set_id(
                ObjectRef::Id(66),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(15),
            )
            .set_unsigned(ObjectRef::Id(66), PROP_BLEND_ANIM_DIRECT_SOURCE, 1)
            .set_number(ObjectRef::Id(66), PROP_BLEND_ANIM_DIRECT_MIX_VALUE, 100.0)
            .create(
                67,
                TYPE_BLEND_ANIMATION_DIRECT,
                Some(ObjectRef::Id(65)),
                None,
            )
            .set_id(
                ObjectRef::Id(67),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            .set_unsigned(ObjectRef::Id(67), PROP_BLEND_ANIM_DIRECT_SOURCE, 0)
            .set_id(
                ObjectRef::Id(67),
                PROP_BLEND_ANIM_DIRECT_INPUT_ID,
                ObjectRef::Id(61),
            )
            .create(68, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(64)), None)
            .set_id(
                ObjectRef::Id(68),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(65),
            )
            // Layer 1: Override with static mixValue = 0.25 toward x=0
            .create(70, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(60)), None)
            .set_unsigned(ObjectRef::Id(70), PROP_SM_LAYER_BLEND_MODE, 0)
            .set_number(ObjectRef::Id(70), PROP_SM_LAYER_MIX_VALUE, 0.25)
            .create(71, TYPE_ENTRY_STATE, Some(ObjectRef::Id(70)), None)
            .create(72, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(70)), None)
            .set_id(
                ObjectRef::Id(72),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .create(73, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(71)), None)
            .set_id(
                ObjectRef::Id(73),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(72),
            )
            // Layer 2: Additive with dynamic mixInputId = add_w (0.5) on x=40
            .create(75, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(60)), None)
            .set_unsigned(ObjectRef::Id(75), PROP_SM_LAYER_BLEND_MODE, 1)
            .set_id(
                ObjectRef::Id(75),
                PROP_SM_LAYER_MIX_INPUT_ID,
                ObjectRef::Id(62),
            )
            .create(76, TYPE_ENTRY_STATE, Some(ObjectRef::Id(75)), None)
            .create(77, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(75)), None)
            .set_id(
                ObjectRef::Id(77),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(25),
            )
            .create(78, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(76)), None)
            .set_id(
                ObjectRef::Id(78),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(77),
            )
            .play(200, ObjectRef::Id(40), &[Some(ObjectRef::Id(1))])
            .play(201, ObjectRef::Id(60), &[Some(ObjectRef::Id(2))]);
        scene
            .apply_command_buffer(&b.finish())
            .expect("blend setup");

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("b1");
        let idx2 = scene.resolve_ref(ObjectRef::Id(2)).expect("b2");

        // Initial step:
        // Box 1 Blend1D at input=25 -> halfway between stop 0 (0) and stop 50 (100) => x = 50.
        // Box 2 Layer 0 BlendDirect: lerp(100, 300, 0.5) = 200;
        //       Layer 1 Override(0.25) toward 0: lerp(200, 0, 0.25) = 150;
        //       Layer 2 Additive(0.5) of +40: 150 + 40*0.5 = 170!
        scene.step(0.0);
        assert!(
            (scene.transforms.x[idx1.as_usize()] - 50.0).abs() < 1e-3,
            "Blend1D at 25 expected 50, got {}",
            scene.transforms.x[idx1.as_usize()]
        );
        assert!(
            (scene.transforms.x[idx2.as_usize()] - 170.0).abs() < 1e-3,
            "BlendDirect + Override + Additive expected 170, got {}",
            scene.transforms.x[idx2.as_usize()]
        );

        // Test Blend1D upper bracket (75 -> halfway between 100 and 300 = 200) and clamping,
        // plus updating dynamic additive mix input to 1.0 and direct_w to 0.0.
        let mut upd = NxcbBuilder::new();
        upd.input_number(200, 41, 75.0)
            .input_number(201, 61, 0.0)
            .input_number(201, 62, 1.0);
        scene
            .apply_command_buffer(&upd.finish())
            .expect("update inputs");
        scene.step(0.016);
        assert!(
            (scene.transforms.x[idx1.as_usize()] - 200.0).abs() < 1e-3,
            "Blend1D at 75 expected 200, got {}",
            scene.transforms.x[idx1.as_usize()]
        );
        // Box 2: Layer 0 = 100 (direct_w=0 skipped), Layer 1 lerp(100, 0, 0.25) = 75, Layer 2 +40*1.0 = 115.
        assert!(
            (scene.transforms.x[idx2.as_usize()] - 115.0).abs() < 1e-3,
            "expected 115 after input update, got {}",
            scene.transforms.x[idx2.as_usize()]
        );

        // Clamp below min (-10 -> 0) and above max (150 -> 300).
        let mut clamp_lo = NxcbBuilder::new();
        clamp_lo.input_number(200, 41, -10.0);
        scene
            .apply_command_buffer(&clamp_lo.finish())
            .expect("clamp lo");
        scene.step(0.016);
        assert!((scene.transforms.x[idx1.as_usize()] - 0.0).abs() < 1e-3);

        // Cross-fade from Blend1D (at x=0) to AnimationState (x=300) over 1.0s -> halfway at dt=0.5s is 150!
        let mut xfade = NxcbBuilder::new();
        xfade.input_bool(200, 42, true);
        scene.apply_command_buffer(&xfade.finish()).expect("xfade");
        scene.step(0.5);
        assert!(
            (scene.transforms.x[idx1.as_usize()] - 150.0).abs() < 1.0,
            "Blend1D -> Anim cross-fade at 0.5s expected 150, got {}",
            scene.transforms.x[idx1.as_usize()]
        );
    }

    #[test]
    fn property_transition_end_event_normal_batch_and_reduce_motion() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .set_number(ObjectRef::Id(1), PROP_NODE_Y, 0.0)
            // Transition on X (0.2s, reducible=true, endEvent="#t 1 transitionend")
            .create(2, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DURATION, 0.2)
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(2), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend",
            )
            // Transition on Y (0.4s, reducible=true, same endEvent="#t 1 transitionend")
            .create(3, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_Y),
            )
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DURATION, 0.4)
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(3), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend",
            );
        scene.apply_command_buffer(&b.finish()).expect("pt setup");
        scene.step(0.0); // establish before-change style

        // 1. Batch multi-property settle: start both X (0.2s) and Y (0.4s).
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0);
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_Y, 80.0);

        // At 0.25s: X finished, Y still active -> endEvent MUST NOT fire yet!
        let r1 = scene.step(0.25);
        assert!(
            r1.reported_events.is_empty(),
            "got early {:?}",
            r1.reported_events
        );

        // At +0.20s (0.45s total): Y finishes -> endEvent fires ONCE!
        let r2 = scene.step(0.20);
        assert_eq!(r2.reported_events, vec!["#t 1 transitionend".to_string()]);

        // Next step does not re-emit.
        let r3 = scene.step(0.1);
        assert!(r3.reported_events.is_empty());

        // 2. Simultaneous settle on the same step fires ONCE, not twice.
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 10.0);
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_Y, 20.0);
        let r_both = scene.step(0.5);
        assert_eq!(
            r_both.reported_events,
            vec!["#t 1 transitionend".to_string()]
        );

        // 3. Reduced-motion early settle mid-flight lands both and fires ONCE.
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 90.0);
        scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_Y, 120.0);
        let r_mid = scene.step(0.05);
        assert!(r_mid.reported_events.is_empty());
        scene.set_reduce_motion(true);
        let r_reduced = scene.step(0.0);
        assert_eq!(
            r_reduced.reported_events,
            vec!["#t 1 transitionend".to_string()]
        );
    }

    #[test]
    fn keyed_flight_completion_emits_moveend_event() {
        let mut scene = Scene::with_size(400.0, 200.0);
        let inset_left_kind = css_keys::INSET_TOP_KIND + 9;
        let mut b = NxcbBuilder::new();
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), inset_left_kind, 1)
            .set_number(ObjectRef::Id(11), inset_left_kind + 1, 0.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::FLIGHT_KEY, 77);
        scene.apply_command_buffer(&b.finish()).expect("setup");
        scene.step(0.0);

        let before = scene.snapshot_flight_keys();
        let mut mv = NxcbBuilder::new();
        mv.set_number(ObjectRef::Id(11), inset_left_kind + 1, 160.0);
        scene.apply_command_buffer(&mv.finish()).expect("move");
        scene.step(0.0);

        let started = scene.start_keyed_spring_flights(
            &before,
            InterpolatorDef::Spring {
                bounce: 0.0,
                stiffness: 0.0,
                damping: 10.0,
                mass: 1.0,
            },
            0.2,
        );
        assert_eq!(started, 1);

        let mid = scene.step(0.1);
        assert!(mid.owes_time);
        assert!(mid.reported_events.is_empty());

        let end = scene.step(0.15);
        assert!(!end.owes_time);
        assert_eq!(end.reported_events, vec!["#f 10 moveend".to_string()]);

        let after = scene.step(0.1);
        assert!(after.reported_events.is_empty());
    }

    #[test]
    fn negative_speed_exit_time_and_reverse_callbacks() {
        use crate::motion::{
            PROP_ADVANCEABLE_STATE_SPEED, PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP,
            PROP_ANIM_STATE_ANIMATION_ID, PROP_EVENT_NAME, PROP_EVENT_TRIGGER, PROP_FIRE_EVENT_ID,
            PROP_FIRE_EVENT_OCCURS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_FRAME, PROP_TRANSITION_EXIT_TIME, PROP_TRANSITION_FLAGS,
            PROP_TRANSITION_STATE_TO_ID, TYPE_ANIMATION_STATE, TYPE_ENTRY_STATE, TYPE_EVENT,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_CALLBACK, TYPE_LINEAR_ANIMATION,
            TYPE_STATE_MACHINE, TYPE_STATE_MACHINE_FIRE_EVENT, TYPE_STATE_MACHINE_LAYER,
            TYPE_STATE_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(2), PROP_EVENT_NAME, "cue_start")
            .create(3, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(3), PROP_EVENT_NAME, "cue_mid")
            .create(4, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(4), PROP_EVENT_NAME, "cue_end")
            .create(5, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(5), PROP_EVENT_NAME, "done")
            // 1.0s OneShot (60 frames @ 60fps) with callbacks at frames 0, 30, 60
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 1)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_EVENT_TRIGGER),
            )
            .create(13, TYPE_KEYFRAME_CALLBACK, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .create(14, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYED_OBJECT_ID, 2)
            .create(15, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(14)), None)
            .set_unsigned(
                ObjectRef::Id(15),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_EVENT_TRIGGER),
            )
            .create(16, TYPE_KEYFRAME_CALLBACK, Some(ObjectRef::Id(15)), None)
            .set_unsigned(ObjectRef::Id(16), PROP_KEYFRAME_FRAME, 30)
            .create(17, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(17), PROP_KEYED_OBJECT_ID, 3)
            .create(18, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(17)), None)
            .set_unsigned(
                ObjectRef::Id(18),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_EVENT_TRIGGER),
            )
            .create(19, TYPE_KEYFRAME_CALLBACK, Some(ObjectRef::Id(18)), None)
            .set_unsigned(ObjectRef::Id(19), PROP_KEYFRAME_FRAME, 60)
            // SM: Entry -> RevState (speed = -1.0) -> exit_time 100% -> DoneState (fires "done")
            .create(20, TYPE_STATE_MACHINE, None, None)
            .create(21, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
            .create(22, TYPE_ENTRY_STATE, Some(ObjectRef::Id(21)), None)
            .create(23, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .set_id(
                ObjectRef::Id(23),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(23), PROP_ADVANCEABLE_STATE_SPEED, -1.0)
            .create(24, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .create(
                25,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(24)),
                None,
            )
            .set_id(ObjectRef::Id(25), PROP_FIRE_EVENT_ID, ObjectRef::Id(5))
            .set_unsigned(ObjectRef::Id(25), PROP_FIRE_EVENT_OCCURS, 0)
            .create(26, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(22)), None)
            .set_id(
                ObjectRef::Id(26),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(23),
            )
            .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
            .set_id(
                ObjectRef::Id(27),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(24),
            )
            // ENABLE_EXIT_TIME (1<<2) | EXIT_TIME_IS_PERCENTAGE (1<<3)
            .set_unsigned(
                ObjectRef::Id(27),
                PROP_TRANSITION_FLAGS,
                (1 << 2) | (1 << 3),
            )
            .set_unsigned(ObjectRef::Id(27), PROP_TRANSITION_EXIT_TIME, 100)
            .play(
                100,
                ObjectRef::Id(20),
                &[
                    Some(ObjectRef::Id(1)),
                    Some(ObjectRef::Id(2)),
                    Some(ObjectRef::Id(3)),
                    Some(ObjectRef::Id(4)),
                ],
            );
        scene.apply_command_buffer(&b.finish()).expect("rev setup");

        // Enter RevState at t = 1.0: fires cue_end once, does NOT exit early!
        let r0 = scene.step(0.0);
        assert_eq!(r0.reported_events, vec!["cue_end".to_string()]);
        assert!(r0.owes_time);

        // Advance 0.6s (1.0 -> 0.4): fires cue_mid once, does NOT duplicate cue_end, does NOT exit!
        let r1 = scene.step(0.6);
        assert_eq!(r1.reported_events, vec!["cue_mid".to_string()]);
        assert!(r1.owes_time);

        // Advance 0.5s (0.4 -> 0.0): fires cue_start once AND exits to DoneState firing "done"!
        let r2 = scene.step(0.5);
        assert_eq!(
            r2.reported_events,
            vec!["cue_start".to_string(), "done".to_string()]
        );
    }

    #[test]
    fn any_state_reset_requires_trigger_and_step4_does_not_burn_rng() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_CONDITION_INPUT_ID, PROP_EVENT_NAME, PROP_FIRE_EVENT_ID, PROP_FIRE_EVENT_OCCURS,
            PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_LAYER_STATE_FLAGS, PROP_SM_BOOL_VALUE,
            PROP_SM_COMPONENT_NAME, PROP_STATE_TRANSITION_RANDOM_WEIGHT,
            PROP_TRANSITION_STATE_TO_ID, STATE_FLAG_RANDOM, STATE_FLAG_RESET, TYPE_ANIMATION_STATE,
            TYPE_ANY_STATE, TYPE_ENTRY_STATE, TYPE_EVENT, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE,
            TYPE_STATE_MACHINE_BOOL, TYPE_STATE_MACHINE_FIRE_EVENT, TYPE_STATE_MACHINE_LAYER,
            TYPE_STATE_MACHINE_TRIGGER, TYPE_STATE_TRANSITION, TYPE_TRANSITION_BOOL_CONDITION,
            TYPE_TRANSITION_TRIGGER_CONDITION,
        };

        // Part A: Unconditional and persistent-bool AnyState transitions with STATE_FLAG_RESET
        // must NOT self-reset in an infinite loop on subsequent steps.
        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(5, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(5), PROP_EVENT_NAME, "entered_a")
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 0.0)
            .create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 60)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 100.0)
            .create(20, TYPE_STATE_MACHINE, None, None)
            .create(21, TYPE_STATE_MACHINE_BOOL, Some(ObjectRef::Id(20)), None)
            .set_text(ObjectRef::Id(21), PROP_SM_COMPONENT_NAME, "always_on")
            .set_bool(ObjectRef::Id(21), PROP_SM_BOOL_VALUE, true)
            .create(22, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
            .create(23, TYPE_ENTRY_STATE, Some(ObjectRef::Id(22)), None)
            .create(24, TYPE_ANY_STATE, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(24), PROP_LAYER_STATE_FLAGS, STATE_FLAG_RESET)
            .create(25, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
            .set_id(
                ObjectRef::Id(25),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_unsigned(ObjectRef::Id(25), PROP_LAYER_STATE_FLAGS, STATE_FLAG_RESET)
            .create(
                26,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(25)),
                None,
            )
            .set_id(ObjectRef::Id(26), PROP_FIRE_EVENT_ID, ObjectRef::Id(5))
            .set_unsigned(ObjectRef::Id(26), PROP_FIRE_EVENT_OCCURS, 0)
            .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
            .set_id(
                ObjectRef::Id(27),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            // Unconditional Any -> StateA
            .create(28, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
            .set_id(
                ObjectRef::Id(28),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            // Persistent-bool Any -> StateA
            .create(29, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
            .set_id(
                ObjectRef::Id(29),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .create(
                30,
                TYPE_TRANSITION_BOOL_CONDITION,
                Some(ObjectRef::Id(29)),
                None,
            )
            .set_id(
                ObjectRef::Id(30),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(21),
            )
            .play(700, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))]);
        scene.apply_command_buffer(&b.finish()).expect("setup");

        let r0 = scene.step(0.0);
        assert_eq!(r0.reported_events, vec!["entered_a".to_string()]);
        let r1 = scene.step(0.5);
        assert!(
            r1.reported_events.is_empty(),
            "non-trigger AnyState must not self-reset, got {:?}",
            r1.reported_events
        );
        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
        assert!((scene.transforms.x[box_idx.as_usize()] - 50.0).abs() < 0.5);

        // Part B: Triggered AnyState RANDOM sequence must be identical for dt=0.0 vs dt=0.016
        // (proving Step 4 does not re-poll any_state or burn an extra RNG draw when dt > 0).
        let run_seq = |step_dt: f32, weight_a: u32, weight_b: u32| -> Vec<f32> {
            let mut s = Scene::with_size(200.0, 200.0);
            let mut nb = NxcbBuilder::new();
            nb.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(10, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
                .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
                .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
                .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
                .set_unsigned(
                    ObjectRef::Id(12),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(PROP_NODE_X),
                )
                .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
                .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 10.0)
                .create(15, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(15), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(15), PROP_ANIM_DURATION, 60)
                .create(16, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(15)), None)
                .set_unsigned(ObjectRef::Id(16), PROP_KEYED_OBJECT_ID, 0)
                .create(17, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(16)), None)
                .set_unsigned(
                    ObjectRef::Id(17),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(PROP_NODE_X),
                )
                .create(18, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(17)), None)
                .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(18), PROP_KEYFRAME_DOUBLE_VALUE, 20.0)
                .create(20, TYPE_STATE_MACHINE, None, None)
                .create(
                    21,
                    TYPE_STATE_MACHINE_TRIGGER,
                    Some(ObjectRef::Id(20)),
                    None,
                )
                .set_text(ObjectRef::Id(21), PROP_SM_COMPONENT_NAME, "go")
                .create(22, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
                .create(23, TYPE_ENTRY_STATE, Some(ObjectRef::Id(22)), None)
                .create(24, TYPE_ANY_STATE, Some(ObjectRef::Id(22)), None)
                .set_unsigned(
                    ObjectRef::Id(24),
                    PROP_LAYER_STATE_FLAGS,
                    STATE_FLAG_RANDOM | STATE_FLAG_RESET,
                )
                .create(25, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
                .set_id(
                    ObjectRef::Id(25),
                    PROP_ANIM_STATE_ANIMATION_ID,
                    ObjectRef::Id(10),
                )
                .create(26, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(22)), None)
                .set_id(
                    ObjectRef::Id(26),
                    PROP_ANIM_STATE_ANIMATION_ID,
                    ObjectRef::Id(15),
                )
                .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
                .set_id(
                    ObjectRef::Id(27),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(25),
                )
                .create(28, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
                .set_id(
                    ObjectRef::Id(28),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(25),
                )
                .set_unsigned(
                    ObjectRef::Id(28),
                    PROP_STATE_TRANSITION_RANDOM_WEIGHT,
                    weight_a,
                )
                .create(
                    29,
                    TYPE_TRANSITION_TRIGGER_CONDITION,
                    Some(ObjectRef::Id(28)),
                    None,
                )
                .set_id(
                    ObjectRef::Id(29),
                    PROP_CONDITION_INPUT_ID,
                    ObjectRef::Id(21),
                )
                .create(30, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(24)), None)
                .set_id(
                    ObjectRef::Id(30),
                    PROP_TRANSITION_STATE_TO_ID,
                    ObjectRef::Id(26),
                )
                .set_unsigned(
                    ObjectRef::Id(30),
                    PROP_STATE_TRANSITION_RANDOM_WEIGHT,
                    weight_b,
                )
                .create(
                    31,
                    TYPE_TRANSITION_TRIGGER_CONDITION,
                    Some(ObjectRef::Id(30)),
                    None,
                )
                .set_id(
                    ObjectRef::Id(31),
                    PROP_CONDITION_INPUT_ID,
                    ObjectRef::Id(21),
                )
                .play(777, ObjectRef::Id(20), &[Some(ObjectRef::Id(1))]);
            s.apply_command_buffer(&nb.finish()).expect("rng setup");
            s.step(0.0);
            let bi = s.resolve_ref(ObjectRef::Id(1)).expect("b");
            let mut out = Vec::new();
            for _ in 0..16 {
                let mut f = NxcbBuilder::new();
                f.fire_trigger(777, 21);
                s.apply_command_buffer(&f.finish()).expect("fire");
                s.step(step_dt);
                out.push(s.transforms.x[bi.as_usize()]);
            }
            out
        };

        let seq_zero_dt = run_seq(0.0, 1, 1);
        let seq_pos_dt = run_seq(0.016, 1, 1);
        assert_eq!(
            seq_zero_dt, seq_pos_dt,
            "Step 4 must not burn an extra RNG draw when dt > 0"
        );

        // Zero-weight transitions must be skipped (never selected, no panic).
        let seq_zero_w = run_seq(0.016, 0, 0);
        assert!(
            seq_zero_w.iter().all(|&v| (v - 10.0).abs() < 1e-3),
            "all-zero random weights must skip selection and stay on initial state A"
        );
    }

    #[test]
    fn blend_state_exit_time_standalone_additive_gate_and_zero_duration_loop() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_BLEND_ANIM_1D_VALUE, PROP_BLEND_ANIM_ANIMATION_ID, PROP_BLEND_STATE_1D_INPUT_ID,
            PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_BOOL_VALUE,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, PROP_SM_COMPONENT_NAME,
            PROP_SM_LAYER_BLEND_MODE, PROP_SM_LAYER_MIX_VALUE, PROP_SM_NUMBER_VALUE,
            PROP_TRANSITION_EXIT_TIME, PROP_TRANSITION_FLAGS, PROP_TRANSITION_STATE_TO_ID,
            TYPE_ANIMATION_STATE, TYPE_BLEND_ANIMATION_1D, TYPE_BLEND_STATE_1D_INPUT,
            TYPE_BLEND_STATE_TRANSITION, TYPE_ENTRY_STATE, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_BOOL, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE,
            TYPE_STATE_MACHINE_LAYER, TYPE_STATE_MACHINE_NUMBER, TYPE_STATE_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_bool(ObjectRef::Id(2), PROP_LAYOUT_CLIP, false)
            .set_bool(ObjectRef::Id(3), PROP_LAYOUT_CLIP, false)
            // Anim 10: 1.0s OneShot x=10
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 10.0)
            // Anim 15: 1.0s OneShot x=999 (exit target state)
            .create(15, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(15), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(15), PROP_ANIM_DURATION, 60)
            .create(16, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(15)), None)
            .set_unsigned(ObjectRef::Id(16), PROP_KEYED_OBJECT_ID, 0)
            .create(17, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(16)), None)
            .set_unsigned(
                ObjectRef::Id(17),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_NODE_X),
            )
            .create(18, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(17)), None)
            .set_unsigned(ObjectRef::Id(18), PROP_KEYFRAME_FRAME, 0)
            .set_number(ObjectRef::Id(18), PROP_KEYFRAME_DOUBLE_VALUE, 999.0)
            // Anim 20: zero-duration Loop setting clip=true
            .create(20, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_DURATION, 0)
            .set_unsigned(ObjectRef::Id(20), PROP_ANIM_LOOP, 1)
            .create(21, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_KEYED_OBJECT_ID, 0)
            .create(22, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(21)), None)
            .set_unsigned(
                ObjectRef::Id(22),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_LAYOUT_CLIP),
            )
            .create(23, TYPE_KEYFRAME_BOOL, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_FRAME, 0)
            .set_bool(ObjectRef::Id(23), PROP_KEYFRAME_BOOL_VALUE, true)
            // SM 1 (box 1): BlendState1DInput -> BlendStateTransition(exit_time=500ms) -> AnimState(999)
            .create(30, TYPE_STATE_MACHINE, None, None)
            .create(31, TYPE_STATE_MACHINE_NUMBER, Some(ObjectRef::Id(30)), None)
            .set_text(ObjectRef::Id(31), PROP_SM_COMPONENT_NAME, "v")
            .set_number(ObjectRef::Id(31), PROP_SM_NUMBER_VALUE, 0.0)
            .create(32, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(30)), None)
            .create(33, TYPE_ENTRY_STATE, Some(ObjectRef::Id(32)), None)
            .create(34, TYPE_BLEND_STATE_1D_INPUT, Some(ObjectRef::Id(32)), None)
            .set_id(
                ObjectRef::Id(34),
                PROP_BLEND_STATE_1D_INPUT_ID,
                ObjectRef::Id(31),
            )
            .create(35, TYPE_BLEND_ANIMATION_1D, Some(ObjectRef::Id(34)), None)
            .set_id(
                ObjectRef::Id(35),
                PROP_BLEND_ANIM_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .set_number(ObjectRef::Id(35), PROP_BLEND_ANIM_1D_VALUE, 0.0)
            .create(36, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(32)), None)
            .set_id(
                ObjectRef::Id(36),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(15),
            )
            .create(37, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(33)), None)
            .set_id(
                ObjectRef::Id(37),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(34),
            )
            .create(
                38,
                TYPE_BLEND_STATE_TRANSITION,
                Some(ObjectRef::Id(34)),
                None,
            )
            .set_id(
                ObjectRef::Id(38),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(36),
            )
            .set_unsigned(ObjectRef::Id(38), PROP_TRANSITION_FLAGS, 1 << 2)
            .set_unsigned(ObjectRef::Id(38), PROP_TRANSITION_EXIT_TIME, 500)
            // SM 2 (box 2): standalone Additive layer with weight=0.4 (< 0.5) on zero-duration Loop bool
            .create(40, TYPE_STATE_MACHINE, None, None)
            .create(41, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(40)), None)
            .set_unsigned(ObjectRef::Id(41), PROP_SM_LAYER_BLEND_MODE, 1)
            .set_number(ObjectRef::Id(41), PROP_SM_LAYER_MIX_VALUE, 0.4)
            .create(42, TYPE_ENTRY_STATE, Some(ObjectRef::Id(41)), None)
            .create(43, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(41)), None)
            .set_id(
                ObjectRef::Id(43),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            .create(44, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(42)), None)
            .set_id(
                ObjectRef::Id(44),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(43),
            )
            // SM 3 (box 3): standalone Additive layer with weight=0.5 (>= 0.5) on zero-duration Loop bool
            .create(50, TYPE_STATE_MACHINE, None, None)
            .create(51, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(50)), None)
            .set_unsigned(ObjectRef::Id(51), PROP_SM_LAYER_BLEND_MODE, 1)
            .set_number(ObjectRef::Id(51), PROP_SM_LAYER_MIX_VALUE, 0.5)
            .create(52, TYPE_ENTRY_STATE, Some(ObjectRef::Id(51)), None)
            .create(53, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(51)), None)
            .set_id(
                ObjectRef::Id(53),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(20),
            )
            .create(54, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(52)), None)
            .set_id(
                ObjectRef::Id(54),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(53),
            )
            .play(800, ObjectRef::Id(30), &[Some(ObjectRef::Id(1))])
            .play(801, ObjectRef::Id(40), &[Some(ObjectRef::Id(2))])
            .play(802, ObjectRef::Id(50), &[Some(ObjectRef::Id(3))]);
        scene.apply_command_buffer(&b.finish()).expect("setup");

        let idx1 = scene.resolve_ref(ObjectRef::Id(1)).expect("b1");
        let idx2 = scene.resolve_ref(ObjectRef::Id(2)).expect("b2");
        let idx3 = scene.resolve_ref(ObjectRef::Id(3)).expect("b3");

        // At t=0: BlendState1DInput must stay at x=10 (not exit at t=0!).
        // Standalone Additive bool: weight=0.4 gated off (clip=false), weight=0.5 applied (clip=true).
        scene.step(0.0);
        assert!((scene.transforms.x[idx1.as_usize()] - 10.0).abs() < 1e-3);
        assert!(!scene.tree.flags(idx2).contains(NodeFlags::CLIPS));
        assert!(scene.tree.flags(idx3).contains(NodeFlags::CLIPS));

        // At t=0.3s: still below 500ms exit time.
        scene.step(0.3);
        assert!((scene.transforms.x[idx1.as_usize()] - 10.0).abs() < 1e-3);

        // At t=0.6s: crosses 500ms exit time -> transitions to AnimState (x=999)!
        scene.step(0.3);
        assert!((scene.transforms.x[idx1.as_usize()] - 999.0).abs() < 1e-3);

        // After SM1 finishes its 1.0s OneShot, the two zero-duration Loop SMs must NOT owe time!
        let settled = scene.step(1.5);
        assert!(
            !settled.owes_time,
            "zero-duration Loop animations must not keep owes_time true"
        );
    }

    fn build_minimal_rstb_with_nxif(
        hook_kind: u8,
        uses_time: bool,
        uses_pointer: bool,
        uses_layer: bool,
    ) -> Vec<u8> {
        let mut nxif = Vec::new();
        nxif.extend_from_slice(b"NXIF");
        nxif.push(1); // version
        nxif.push(hook_kind);
        nxif.push(0); // Quad
        let flags =
            u8::from(uses_time) | (u8::from(uses_pointer) << 1) | (u8::from(uses_layer) << 2);
        nxif.push(flags);
        nxif.extend_from_slice(&32u32.to_le_bytes()); // ubo_size = 32
        nxif.push(2); // 2 uniform fields
        nxif.push(0); // 0 textures

        // Field 0: intensity: f32 @ 0 (default=0.25, range=0..1)
        nxif.extend_from_slice(&9u16.to_le_bytes());
        nxif.extend_from_slice(b"intensity");
        nxif.push(0); // F32
        nxif.push(0x03); // default + range
        nxif.extend_from_slice(&0u32.to_le_bytes());
        nxif.extend_from_slice(&4u32.to_le_bytes());
        for v in [0.25f32, 0.0, 0.0, 0.0] {
            nxif.extend_from_slice(&v.to_le_bytes());
        }
        nxif.extend_from_slice(&0.0f32.to_le_bytes());
        nxif.extend_from_slice(&1.0f32.to_le_bytes());

        // Field 1: tint: Color @ 16 (default=[1, 1, 1, 1])
        nxif.extend_from_slice(&4u16.to_le_bytes());
        nxif.extend_from_slice(b"tint");
        nxif.push(4); // Color
        nxif.push(0x01); // default only
        nxif.extend_from_slice(&16u32.to_le_bytes());
        nxif.extend_from_slice(&16u32.to_le_bytes());
        for v in [1.0f32, 1.0, 1.0, 1.0] {
            nxif.extend_from_slice(&v.to_le_bytes());
        }

        // Unsigned envelope (0x00) + RSTB v4 header with 0 variants, 1 NXIF section (tag 129).
        let mut out = vec![0u8];
        out.extend_from_slice(&nux_render_api::shader_asset::RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&nux_render_api::shader_asset::RSTB_VERSION.to_le_bytes());
        out.push(0); // variant_count
        out.push(1); // section_count
        out.push(nux_render_api::NUX_INTERFACE_SECTION);
        out.extend_from_slice(&(nxif.len() as u16).to_le_bytes());
        out.extend_from_slice(&nxif);
        out
    }

    #[test]
    fn declarative_shader_zero_idle_cost_animated_clock_ubo_packing_and_effect() {
        use crate::shader::{
            PROP_COMPONENT_NAME, PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_DRAWABLE_PAUSED,
            PROP_SHADER_DRAWABLE_TIME_SCALE, PROP_SHADER_EFFECT_ASSET_ID,
            PROP_SHADER_EFFECT_ENABLED, PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET,
            PROP_SHADER_INPUT_COLOR_VALUE, PROP_SHADER_INPUT_FLOAT_VALUE, TYPE_SHADER_DRAWABLE,
            TYPE_SHADER_EFFECT, TYPE_SHADER_INPUT_COLOR, TYPE_SHADER_INPUT_FLOAT,
        };

        let mut scene = Scene::with_size(320.0, 200.0);

        // Register a static Surface shader (uses_time = false) and an animated Surface shader (uses_time = true),
        // plus a static LayerEffect shader.
        let static_rstb = build_minimal_rstb_with_nxif(0, false, false, false);
        let anim_rstb = build_minimal_rstb_with_nxif(0, true, true, false);
        let effect_rstb = build_minimal_rstb_with_nxif(1, false, false, true);

        let iface_static = scene
            .register_shader_asset(100, "shaders/static.wgsl", static_rstb)
            .expect("static NXIF");
        assert!(!iface_static.reads.uses_time);
        let iface_anim = scene
            .register_shader_asset(101, "shaders/aurora.wgsl", anim_rstb)
            .expect("anim NXIF");
        assert!(iface_anim.reads.uses_time);
        assert!(iface_anim.reads.uses_pointer);
        let iface_eff = scene
            .register_shader_asset(102, "shaders/glass.wgsl", effect_rstb)
            .expect("effect NXIF");
        assert!(iface_eff.reads.uses_layer);

        // 1. Static shader only -> advance must NOT tick or owe time!
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 100)
            .create(3, TYPE_SHADER_INPUT_FLOAT, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "intensity")
            .set_number(ObjectRef::Id(3), PROP_SHADER_INPUT_FLOAT_VALUE, 0.75)
            .create(4, TYPE_SHADER_INPUT_COLOR, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "tint")
            .set_color(ObjectRef::Id(4), PROP_SHADER_INPUT_COLOR_VALUE, 0xFF33_6699)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 200.0);
        scene
            .apply_command_buffer(&b.finish())
            .expect("static shader");

        let adv_static = scene.advance(0.016);
        assert_eq!(adv_static.shader.ticked, 0);
        assert!(!adv_static.shader.needs_redraw);
        assert!(!adv_static.owes_time);

        let sid_static = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("shader")),
        );
        let (frame, ubo) = scene
            .shaders
            .pack_frame_and_inputs(sid_static, 320.0, 200.0)
            .expect("pack UBO");
        assert_eq!(frame.size, [320.0, 200.0]);
        assert_eq!(frame.time, 0.0);
        assert_eq!(ubo.len(), 32);
        assert_eq!(f32::from_le_bytes(ubo[0..4].try_into().unwrap()), 0.75);
        assert!(
            (f32::from_le_bytes(ubo[16..20].try_into().unwrap()) - (0x33 as f32 / 255.0)).abs()
                < 1e-6
        );

        // 2. Switch asset to animated shader (101) + attach ShaderEffect (102) to box 1.
        let mut b2 = NxcbBuilder::new();
        b2.set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 101)
            .set_number(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_TIME_SCALE, 2.0)
            .create(6, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(6), PROP_SHADER_EFFECT_ASSET_ID, 102)
            .set_number(ObjectRef::Id(6), PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET, 12.0);
        scene
            .apply_command_buffer(&b2.finish())
            .expect("anim + effect");

        let adv_anim = scene.advance(0.25);
        assert_eq!(adv_anim.shader.ticked, 1);
        assert!(adv_anim.shader.needs_redraw);
        assert!(adv_anim.owes_time);
        assert!((scene.shaders.shader(sid_static).expect("s").time - 0.5).abs() < 1e-5);

        // Draw headlessly (no ORE context): shader draw runs & increments draw_count,
        // while `shaders_drawn` / `shader_effects_applied` only count real GPU composites.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw_stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw_stats.draw.shaders_drawn, 0);
        assert_eq!(draw_stats.draw.shader_effects_applied, 0);
        assert_eq!(scene.shaders.shader(sid_static).expect("s").draw_count, 1);

        // 3. Pausing shader stops clock ticks; disabling ShaderEffect bypasses effect draw.
        let mut b3 = NxcbBuilder::new();
        b3.set_bool(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_PAUSED, true)
            .set_bool(ObjectRef::Id(6), PROP_SHADER_EFFECT_ENABLED, false);
        scene
            .apply_command_buffer(&b3.finish())
            .expect("pause + disable");

        let adv_paused = scene.advance(0.5);
        assert_eq!(adv_paused.shader.ticked, 0);
        assert!(!adv_paused.owes_time);
        assert!((scene.shaders.shader(sid_static).expect("s").time - 0.5).abs() < 1e-5);

        let draw_bypass = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw_bypass.draw.shaders_drawn, 0);
        assert_eq!(draw_bypass.draw.shader_effects_applied, 0);
        assert_eq!(scene.shaders.shader(sid_static).expect("s").draw_count, 2);
    }

    #[test]
    fn native_model3d_glb_zero_idle_cost_auto_rotate_and_orbit_inertia() {
        use crate::model3d::{
            PROP_MODEL3D_ASSET_ID, PROP_MODEL3D_AUTO_ROTATE_SPEED, PROP_MODEL3D_ORBIT_ENABLED,
            PROP_MODEL3D_PAUSED, PROP_MODEL3D_YAW, TYPE_MODEL3D,
        };

        // Build minimal valid GLB with 1 triangle.
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let mut scene = Scene::with_size(320.0, 320.0);
        let parsed = scene
            .register_model3d_asset(200, "models/trophy.glb", &glb)
            .expect("valid GLB");
        assert_eq!(parsed.meshes.len(), 1);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, 200)
            .set_number(ObjectRef::Id(2), PROP_MODEL3D_YAW, 15.0)
            .set_bool(ObjectRef::Id(2), PROP_MODEL3D_ORBIT_ENABLED, true)
            .create(3, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(3), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(3), css_keys::WIDTH_KIND + 1, 240.0)
            .set_unsigned(ObjectRef::Id(3), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(3), css_keys::HEIGHT_KIND + 1, 240.0);
        scene.apply_command_buffer(&b.finish()).expect("model3d");

        // Static model pays zero idle ticks!
        let adv_static = scene.advance(0.016);
        assert_eq!(adv_static.model3d.ticked, 0);
        assert!(!adv_static.owes_time);

        // Headless `RecordingFactory` has no ORE GPU device, so `draw_model`
        // records a draw attempt without emitting a composite image (`models_drawn == 0`).
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = scene.draw(&mut renderer, &mut factory);
        assert_eq!(draw.draw.models_drawn, 0);
        let mid_check = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("model")),
        );
        assert_eq!(scene.models.model(mid_check).expect("m").draw_count, 1);

        // Auto-rotate advances yaw cleanly and wakes frame loop.
        let mut b2 = NxcbBuilder::new();
        b2.set_number(ObjectRef::Id(2), PROP_MODEL3D_AUTO_ROTATE_SPEED, 30.0);
        scene
            .apply_command_buffer(&b2.finish())
            .expect("auto rotate");
        let adv_rot = scene.advance(0.5);
        assert_eq!(adv_rot.model3d.ticked, 1);
        assert!(adv_rot.owes_time);
        let mid = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("model")),
        );
        assert!((scene.models.model(mid).expect("m").yaw - 30.0).abs() < 1e-4);

        // Pausing stops auto-rotation immediately.
        let mut b3 = NxcbBuilder::new();
        b3.set_bool(ObjectRef::Id(2), PROP_MODEL3D_PAUSED, true);
        scene.apply_command_buffer(&b3.finish()).expect("pause");
        let adv_paused = scene.advance(0.5);
        assert_eq!(adv_paused.model3d.ticked, 0);
        assert!(!adv_paused.owes_time);
    }

    #[test]
    fn shader_effect_captures_subtree_into_offscreen_render_canvas_and_falls_back_unshaded() {
        use std::cell::Cell;
        use std::rc::Rc;

        use nux_render_api::{
            BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler,
            Mat2D as RenderMat2D, RawPath as ApiRawPath, RecordingFactory, RecordingRenderer,
            RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderPaint, RenderPath,
            RenderShader, Renderer, ShaderHookKind, ShaderInterface,
        };

        use crate::shader::{
            PROP_SHADER_EFFECT_ASSET_ID, PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET, TYPE_SHADER_EFFECT,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        struct StubImage(u32, u32, nux_render_api::RenderImageSizeState);
        impl StubImage {
            fn new(w: u32, h: u32) -> Self {
                Self(w, h, nux_render_api::RenderImageSizeState::default())
            }
        }
        impl RenderImage for StubImage {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
                &self.2
            }
            fn as_any(&self) -> &(dyn std::any::Any + 'static) {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self::new(self.0, self.1))
            }
            fn image_identity(&self) -> usize {
                self as *const Self as usize
            }
        }

        struct MockCanvasFrame {
            inner: RecordingRenderer,
            finished: Rc<Cell<u32>>,
            child_paths: Rc<Cell<u32>>,
        }
        impl Renderer for MockCanvasFrame {
            fn save(&mut self) {
                self.inner.save();
            }
            fn restore(&mut self) {
                self.inner.restore();
            }
            fn transform(&mut self, transform: RenderMat2D) {
                self.inner.transform(transform);
            }
            fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
                self.child_paths.set(self.child_paths.get() + 1);
                self.inner.draw_path(path, paint);
            }
            fn clip_path(&mut self, path: &dyn RenderPath) {
                self.inner.clip_path(path);
            }
            fn modulate_opacity(&mut self, opacity: f32) {
                self.inner.modulate_opacity(opacity);
            }
            fn draw_image(
                &mut self,
                image: Option<&dyn RenderImage>,
                sampler: ImageSampler,
                blend_mode: BlendMode,
                opacity: f32,
            ) {
                self.inner.draw_image(image, sampler, blend_mode, opacity);
            }
            fn draw_image_mesh(
                &mut self,
                image: Option<&dyn RenderImage>,
                sampler: ImageSampler,
                vertices: Option<&dyn RenderBuffer>,
                uvs: Option<&dyn RenderBuffer>,
                indices: Option<&dyn RenderBuffer>,
                vertex_count: u32,
                index_count: u32,
                blend_mode: BlendMode,
                opacity: f32,
            ) {
                self.inner.draw_image_mesh(
                    image,
                    sampler,
                    vertices,
                    uvs,
                    indices,
                    vertex_count,
                    index_count,
                    blend_mode,
                    opacity,
                );
            }
        }
        impl RenderCanvasFrame for MockCanvasFrame {
            fn renderer(&mut self) -> &mut dyn Renderer {
                self
            }
            fn finish(self: Box<Self>) -> Result<(), RenderCanvasError> {
                self.finished.set(self.finished.get() + 1);
                Ok(())
            }
        }

        struct MockCanvas {
            w: u32,
            h: u32,
            finished: Rc<Cell<u32>>,
            child_paths: Rc<Cell<u32>>,
        }
        impl RenderCanvas for MockCanvas {
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(StubImage::new(self.w, self.h))
            }
            fn begin_frame_with_mode(
                &mut self,
                _clear_color: ColorInt,
                _mode: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                let rec = RecordingFactory::new();
                Ok(Box::new(MockCanvasFrame {
                    inner: rec.make_renderer(),
                    finished: Rc::clone(&self.finished),
                    child_paths: Rc::clone(&self.child_paths),
                }))
            }
        }

        struct MockContentHost {
            canvases_created: Rc<Cell<u32>>,
            last_canvas_dims: Rc<Cell<(u32, u32)>>,
            frames_finished: Rc<Cell<u32>>,
            captured_child_paths: Rc<Cell<u32>>,
        }
        impl nux_render_api::DeferredCanvasHost for MockContentHost {
            fn make_content_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Option<nux_render_api::RenderCanvasHandle> {
                self.canvases_created.set(self.canvases_created.get() + 1);
                self.last_canvas_dims.set((width, height));
                Some(Rc::new(std::cell::RefCell::new(Box::new(MockCanvas {
                    w: width,
                    h: height,
                    finished: Rc::clone(&self.frames_finished),
                    child_paths: Rc::clone(&self.captured_child_paths),
                })
                    as Box<dyn RenderCanvas>)))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &nux_render_api::RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _canvas: nux_render_api::RenderCanvasHandle,
                _clear_color: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                let rec = RecordingFactory::new();
                Some(Box::new(MockCanvasFrame {
                    inner: rec.make_renderer(),
                    finished: Rc::clone(&self.frames_finished),
                    child_paths: Rc::clone(&self.captured_child_paths),
                }))
            }
            fn end_canvas_content(&mut self, _canvas: &nux_render_api::RenderCanvasHandle) {
                self.frames_finished.set(self.frames_finished.get() + 1);
            }
        }

        struct CanvasCapableFactory {
            inner: RecordingFactory,
            canvases_created: Rc<Cell<u32>>,
            last_canvas_dims: Rc<Cell<(u32, u32)>>,
            frames_finished: Rc<Cell<u32>>,
            captured_child_paths: Rc<Cell<u32>>,
        }
        impl Factory for CanvasCapableFactory {
            fn canvas_content_host(&mut self) -> Option<nux_render_api::DeferredCanvasHostHandle> {
                Some(Rc::new(std::cell::RefCell::new(MockContentHost {
                    canvases_created: Rc::clone(&self.canvases_created),
                    last_canvas_dims: Rc::clone(&self.last_canvas_dims),
                    frames_finished: Rc::clone(&self.frames_finished),
                    captured_child_paths: Rc::clone(&self.captured_child_paths),
                })))
            }
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size_in_bytes: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size_in_bytes)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw_path: ApiRawPath,
                fill_rule: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(raw_path, fill_rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                self.canvases_created.set(self.canvases_created.get() + 1);
                self.last_canvas_dims.set((width, height));
                Ok(Box::new(MockCanvas {
                    w: width,
                    h: height,
                    finished: Rc::clone(&self.frames_finished),
                    child_paths: Rc::clone(&self.captured_child_paths),
                }))
            }
        }

        let rstb = build_minimal_rstb_with_nxif(1, false, false, true);

        let mut scene = Scene::with_size(200.0, 200.0);
        let iface: ShaderInterface = scene
            .register_shader_asset(300, "shaders/blur.wgsl", rstb)
            .expect("register layer effect");
        assert_eq!(iface.hook_kind, ShaderHookKind::LayerEffect);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 80.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(1)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xff22_4466)
            .create(5, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(5), PROP_SHADER_EFFECT_ASSET_ID, 300)
            .set_number(ObjectRef::Id(5), PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET, 10.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let canvases_created = Rc::new(Cell::new(0));
        let last_canvas_dims = Rc::new(Cell::new((0, 0)));
        let frames_finished = Rc::new(Cell::new(0));
        let captured_child_paths = Rc::new(Cell::new(0));
        let mut factory = CanvasCapableFactory {
            inner: RecordingFactory::new(),
            canvases_created: Rc::clone(&canvases_created),
            last_canvas_dims: Rc::clone(&last_canvas_dims),
            frames_finished: Rc::clone(&frames_finished),
            captured_child_paths: Rc::clone(&captured_child_paths),
        };
        struct FallbackCountRenderer {
            inner: nux_render_api::RecordingRenderer,
            image_draws: usize,
        }
        impl Renderer for FallbackCountRenderer {
            fn save(&mut self) {
                self.inner.save();
            }
            fn restore(&mut self) {
                self.inner.restore();
            }
            fn transform(&mut self, transform: RenderMat2D) {
                self.inner.transform(transform);
            }
            fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
                self.inner.draw_path(path, paint);
            }
            fn clip_path(&mut self, path: &dyn RenderPath) {
                self.inner.clip_path(path);
            }
            fn modulate_opacity(&mut self, opacity: f32) {
                self.inner.modulate_opacity(opacity);
            }
            fn draw_image(
                &mut self,
                image: Option<&dyn RenderImage>,
                sampler: ImageSampler,
                blend_mode: BlendMode,
                opacity: f32,
            ) {
                self.image_draws += 1;
                self.inner.draw_image(image, sampler, blend_mode, opacity);
            }
            fn draw_image_mesh(
                &mut self,
                image: Option<&dyn RenderImage>,
                sampler: ImageSampler,
                vertices: Option<&dyn RenderBuffer>,
                uvs: Option<&dyn RenderBuffer>,
                indices: Option<&dyn RenderBuffer>,
                vertex_count: u32,
                index_count: u32,
                blend_mode: BlendMode,
                opacity: f32,
            ) {
                self.inner.draw_image_mesh(
                    image,
                    sampler,
                    vertices,
                    uvs,
                    indices,
                    vertex_count,
                    index_count,
                    blend_mode,
                    opacity,
                );
            }
        }
        let mut renderer = FallbackCountRenderer {
            inner: factory.inner.make_renderer(),
            image_draws: 0,
        };

        // First frame: allocates offscreen canvas via `canvas_content_host()` sized
        // (100+20, 80+20) = (120, 100), captures the box fill inside `begin_canvas_content`,
        // ends content cleanly, and when headless ORE returns no composite, draws the
        // captured subtree unshaded via `draw_image` so UI never disappears.
        let stats1 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(canvases_created.get(), 1);
        assert_eq!(last_canvas_dims.get(), (120, 100));
        assert_eq!(frames_finished.get(), 1);
        assert_eq!(captured_child_paths.get(), 1);
        assert_eq!(stats1.draw.shader_effects_applied, 0);
        assert_eq!(
            renderer.image_draws, 1,
            "captured subtree must composite unshaded when effect produces no output"
        );

        let _stats2 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(frames_finished.get(), 2);
        assert_eq!(captured_child_paths.get(), 2);
        assert_eq!(renderer.image_draws, 2);
    }

    #[test]
    fn shader_paint_attaches_to_borderless_box_and_clips_to_box_path() {
        use crate::shader::{PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_PAINT};
        use nux_render_api::{RecordingFactory, ShaderHookKind, ShaderInterface};

        let rstb = build_minimal_rstb_with_nxif(2, false, false, false);

        let mut scene = Scene::with_size(200.0, 200.0);
        let iface: ShaderInterface = scene
            .register_shader_asset(400, "shaders/foil.wgsl", rstb)
            .expect("register paint shader");
        assert_eq!(iface.hook_kind, ShaderHookKind::Paint);

        // Box with NO solid fill and NO border — only a ShaderPaint child!
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 48.0)
            .create(3, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_PAINT_ASSET_ID, 400);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box node");
        let paint_idx = scene.resolve_ref(ObjectRef::Id(3)).expect("paint node");
        let paint_sid = crate::id::ShaderId(scene.tree.payload(paint_idx));
        assert!(scene.tree.flags(box_idx).contains(NodeFlags::HAS_BOX_PAINT));
        let _stats1 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            scene.shaders.shader(paint_sid).expect("paint").draw_count,
            1
        );

        // Retiring the ShaderPaint clears HAS_BOX_PAINT so the empty box stops drawing.
        let mut b2 = NxcbBuilder::new();
        b2.drop_element(ObjectRef::Id(3));
        scene.apply_command_buffer(&b2.finish()).expect("destroy");
        scene.advance(0.0);
        assert!(!scene.tree.flags(box_idx).contains(NodeFlags::HAS_BOX_PAINT));
        let stats2 = scene.draw(&mut renderer, &mut factory);
        assert_eq!(stats2.draw.shaders_drawn, 0);
        assert_eq!(stats2.draw.boxes_drawn, 0);
    }

    #[test]
    fn shader_and_model3d_inherit_parent_transform_opacity_and_guard_invalid_inputs() {
        use crate::model3d::TYPE_MODEL3D;
        use crate::shader::{
            PROP_COMPONENT_NAME, PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_INPUT_FLOAT_VALUE,
            PROP_SHADER_INPUT_VIDEO_ASSET_ID, TYPE_SHADER_DRAWABLE, TYPE_SHADER_INPUT_FLOAT,
            TYPE_SHADER_INPUT_VIDEO, TYPE_SHADER_PASS,
        };

        let anim_rstb = build_minimal_rstb_with_nxif(0, true, false, false);
        let mut scene = Scene::with_size(300.0, 300.0);
        scene
            .register_shader_asset(500, "shaders/anim.wgsl", anim_rstb)
            .expect("register anim");

        // Box 1 at x=40, y=60, opacity=0.5 containing a ShaderDrawable (id 3),
        // a Model3d (id 4), a valid ShaderInputFloat (id 5), a ShaderInputVideo (id 6),
        // and an invalid ShaderInputFloat (id 7) + ShaderPass (id 8) parented to Box 1.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_text(ObjectRef::Id(1), PROP_COMPONENT_NAME, "card")
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 40.0)
            .set_number(ObjectRef::Id(1), PROP_NODE_Y, 60.0)
            .set_number(ObjectRef::Id(1), PROP_OPACITY, 0.5)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 80.0)
            .create(3, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_DRAWABLE_ASSET_ID, 500)
            .create(4, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .create(5, TYPE_SHADER_INPUT_FLOAT, Some(ObjectRef::Id(3)), None)
            .set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "speed")
            .set_number(ObjectRef::Id(5), PROP_SHADER_INPUT_FLOAT_VALUE, 1.5)
            .create(6, TYPE_SHADER_INPUT_VIDEO, Some(ObjectRef::Id(3)), None)
            .set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "clip")
            .set_asset(ObjectRef::Id(6), PROP_SHADER_INPUT_VIDEO_ASSET_ID, "bg.mp4")
            // Invalid parents inside a separate box 10: must get sentinel u32::MAX
            // and NOT clobber slot 0 on creation, property write, or retirement!
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, TYPE_SHADER_INPUT_FLOAT, Some(ObjectRef::Id(10)), None)
            .set_number(ObjectRef::Id(11), PROP_SHADER_INPUT_FLOAT_VALUE, 99.0)
            .create(12, TYPE_SHADER_PASS, Some(ObjectRef::Id(10)), None);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        let adv_awake = scene.advance(0.016);
        assert!(adv_awake.owes_time);

        let shader_node = scene.resolve_ref(ObjectRef::Id(3)).expect("shader");
        let model_node = scene.resolve_ref(ObjectRef::Id(4)).expect("model3d");
        let shader_world = scene.transforms.world(shader_node);
        let model_world = scene.transforms.world(model_node);
        assert!((shader_world.values()[4] - 40.0).abs() < 1e-3);
        assert!((shader_world.values()[5] - 60.0).abs() < 1e-3);
        assert!((scene.transforms.render_opacity(shader_node) - 0.5).abs() < 1e-3);
        assert!((model_world.values()[4] - 40.0).abs() < 1e-3);
        assert!((model_world.values()[5] - 60.0).abs() < 1e-3);
        assert!((scene.transforms.render_opacity(model_node) - 0.5).abs() < 1e-3);

        // Slot 0 of shader 3 must still be 1.5 (not overwritten by invalid input 7).
        let sid = crate::id::ShaderId(scene.tree.payload(shader_node));
        let inputs = scene.shaders.collect_uniform_inputs(sid);
        assert_eq!(
            inputs.get("speed"),
            Some(&nux_render_api::ShaderUniformValue::Float(1.5))
        );

        // ShaderInputVideo allocated a dedicated live VideoTable playback entry.
        assert_eq!(scene.videos.live_videos().count(), 1);

        // Dropping box 10 retires invalid nodes 7 & 8 without touching shader 3's slot 0.
        let mut b2 = NxcbBuilder::new();
        b2.drop_element(ObjectRef::Id(10));
        scene
            .apply_command_buffer(&b2.finish())
            .expect("drop box 10");
        assert_eq!(scene.videos.live_videos().count(), 1);
        assert_eq!(
            scene.shaders.collect_uniform_inputs(sid).get("speed"),
            Some(&nux_render_api::ShaderUniformValue::Float(1.5))
        );

        // Putting ancestor Box 1 to sleep stops animated shader ticks and hides it from bounds report.
        assert!(scene.shaders.has_active_time_shaders(&scene.tree));
        assert!(
            scene
                .element_bounds_report()
                .iter()
                .any(|e| e.name == "card")
        );
        let box_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("box");
        scene.tree.set_sleep(box_idx, true);
        let adv_asleep = scene.advance(0.1);
        assert_eq!(adv_asleep.shader.ticked, 0);
        assert!(!adv_asleep.owes_time);
        assert!(!scene.shaders.has_active_time_shaders(&scene.tree));
        assert!(
            !scene
                .element_bounds_report()
                .iter()
                .any(|e| e.name == "card")
        );

        // Dropping Box 1 retires its ShaderInputVideo playback entry cleanly.
        let mut b3 = NxcbBuilder::new();
        b3.drop_element(ObjectRef::Id(1));
        scene
            .apply_command_buffer(&b3.finish())
            .expect("drop box 1");
        assert_eq!(scene.videos.live_videos().count(), 0);
    }

    #[test]
    fn pointer_dispatch_drives_model3d_orbit_drag_and_shader_pointer_uniforms() {
        use crate::model3d::{PROP_MODEL3D_ASSET_ID, PROP_MODEL3D_ORBIT_ENABLED, TYPE_MODEL3D};
        use crate::shader::{PROP_SHADER_DRAWABLE_ASSET_ID, TYPE_SHADER_DRAWABLE};

        // Build a minimal valid GLB triangle.
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        // Pointer-reading Surface shader (uses_pointer = true).
        let pointer_shader = build_minimal_rstb_with_nxif(0, false, true, false);

        let mut scene = Scene::with_size(400.0, 200.0);
        scene
            .register_shader_asset(500, "shaders/ripple.wgsl", pointer_shader)
            .expect("register pointer shader");
        scene
            .register_model3d_asset(501, "models/tri.glb", &glb)
            .expect("register glb");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 0) // row
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            // Left 200x200 box: pointer-reactive shader
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(12, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_SHADER_DRAWABLE_ASSET_ID, 500)
            // Right 200x200 box: orbitable Model3d
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(22, TYPE_MODEL3D, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(22), PROP_MODEL3D_ASSET_ID, 501)
            .set_bool(ObjectRef::Id(22), PROP_MODEL3D_ORBIT_ENABLED, true);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        // 1. Pointer down + move inside the left shader box updates normalized UV & down state.
        let shader_id = crate::id::ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
        );
        scene.pointer_down(100.0, 50.0);
        let (frame_down, _) = scene
            .shaders
            .pack_frame_and_inputs(shader_id, 200.0, 200.0)
            .unwrap();
        assert!(
            (frame_down.pointer[0] - 0.5).abs() < 1e-3,
            "expected pointer[0]=0.5, got {:?} (down={})",
            frame_down.pointer,
            frame_down.pointer_down
        );
        assert!((frame_down.pointer[1] - 0.25).abs() < 1e-3);
        assert_eq!(frame_down.pointer_down, 1.0);
        scene.pointer_up(100.0, 50.0);
        let (frame_up, _) = scene
            .shaders
            .pack_frame_and_inputs(shader_id, 200.0, 200.0)
            .unwrap();
        assert_eq!(frame_up.pointer_down, 0.0);

        // 2. Pointer drag inside the right Model3d box engages orbit, rotates yaw, and coasts on release!
        let model_id = crate::id::Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(22)).unwrap()),
        );
        let down = scene.pointer_down(300.0, 100.0);
        assert!(down.orbit_active.is_some());
        assert!(down.is_interactive_hit());
        let mv = scene.pointer_move(350.0, 100.0, 0.05);
        assert!(mv.orbit_active.is_some());
        let yaw_after_drag = scene.models.model(model_id).unwrap().yaw;
        assert!(
            yaw_after_drag > 50.0,
            "expected yaw rotation from drag, got {yaw_after_drag}"
        );
        scene.pointer_up(350.0, 100.0);
        let adv = scene.advance(0.05);
        assert!(
            adv.model3d.needs_redraw,
            "expected post-release orbit inertia redraw"
        );
        let yaw_after_coast = scene.models.model(model_id).unwrap().yaw;
        assert!(
            yaw_after_coast > yaw_after_drag,
            "expected inertia coasting"
        );
    }

    #[test]
    fn element_bounds_report_measures_inside_clipped_and_offscreen_boxes() {
        use crate::shader::PROP_COMPONENT_NAME;
        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 0) // row
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 450.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            // Fully inside: x=0..150
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .set_text(ObjectRef::Id(10), PROP_COMPONENT_NAME, "cta")
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 150.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 100.0)
            // Half clipped: x=150..250 (50% inside 0..200)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .set_text(ObjectRef::Id(20), PROP_COMPONENT_NAME, "edge")
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 100.0)
            // Fully off-screen: x=250..350 (0% inside 0..200)
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(20)),
            )
            .set_text(ObjectRef::Id(30), PROP_COMPONENT_NAME, "offscreen")
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 100.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let report = scene.element_bounds_report();
        let find = |name: &str| report.iter().find(|e| e.name == name).expect("entry");
        assert!((find("cta").viewport_inside - 1.0).abs() < 1e-3);
        assert!((find("edge").viewport_inside - 0.5).abs() < 1e-3);
        assert!((find("offscreen").viewport_inside - 0.0).abs() < 1e-3);
    }

    #[test]
    fn bypassed_shader_effect_preserves_positive_z_index_paint_order() {
        use crate::draw_order::InterleavedDrawOp;
        use crate::shader::{PROP_SHADER_EFFECT_ENABLED, TYPE_SHADER_EFFECT};

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // First child box (no stacking context) with a positive-z child AND a disabled effect.
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(2)), None)
            .set_bool(ObjectRef::Id(3), PROP_SHADER_EFFECT_ENABLED, false)
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(2)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(5), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::Z_INDEX, 10.0)
            // Later sibling box (in-flow).
            .create(
                6,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let z_child = scene.resolve_ref(ObjectRef::Id(4)).unwrap();
        let sibling = scene.resolve_ref(ObjectRef::Id(6)).unwrap();
        let ops = scene.draw_order.collect_interleaved_ops(
            &scene.tree,
            &scene.layout,
            &scene.flights,
            &scene.shaders,
            &[],
        );
        let pos_z = ops
            .iter()
            .position(|op| matches!(op, InterleavedDrawOp::EnterContainer(n) if *n == z_child))
            .expect("z-index child entered");
        let pos_sib = ops
            .iter()
            .position(|op| matches!(op, InterleavedDrawOp::EnterContainer(n) if *n == sibling))
            .expect("later sibling entered");
        assert!(
            pos_z > pos_sib,
            "disabled ShaderEffect must not trap z-index child below later sibling ({pos_z} vs {pos_sib})"
        );
    }

    #[test]
    fn occluded_model3d_does_not_steal_orbit_and_zero_dt_reports_active_motion() {
        use crate::model3d::{
            PROP_MODEL3D_AUTO_ROTATE_SPEED, PROP_MODEL3D_ORBIT_ENABLED, PROP_MODEL3D_YAW,
            TYPE_MODEL3D,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(3, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_bool(ObjectRef::Id(3), PROP_MODEL3D_ORBIT_ENABLED, true)
            .set_number(ObjectRef::Id(3), PROP_MODEL3D_AUTO_ROTATE_SPEED, 30.0)
            .set_number(ObjectRef::Id(3), PROP_MODEL3D_YAW, 42.0)
            // Covering overlay box painted after the model.
            .create(
                4,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 200.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let zero_step = scene.advance(0.0);
        assert!(
            zero_step.owes_time,
            "zero-dt settle must report owes_time for active auto-rotating model"
        );
        // Pointer down on the covering overlay must NOT start orbit on the occluded model.
        let down = scene.pointer_down(100.0, 100.0);
        assert!(
            down.orbit_active.is_none(),
            "occluded model3d must not steal pointer from covering box"
        );
        // read_property must return live model yaw.
        let model_idx = scene.resolve_ref(ObjectRef::Id(3)).unwrap();
        assert_eq!(
            scene.read_property(model_idx.0, PROP_MODEL3D_YAW, DriverPropertyKind::Number),
            Some(OwnedPropertyValue::Number(42.0))
        );
    }

    #[test]
    fn tier1_declarative_shader_and_model3d_scene_runs_without_luau() {
        use crate::model3d::{
            PROP_MODEL3D_ASSET_ID, PROP_MODEL3D_AUTO_ROTATE_SPEED, PROP_MODEL3D_YAW, TYPE_MODEL3D,
        };
        use crate::shader::{
            PROP_COMPONENT_NAME, PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_EFFECT_ASSET_ID,
            PROP_SHADER_INPUT_FLOAT_VALUE, PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_DRAWABLE,
            TYPE_SHADER_EFFECT, TYPE_SHADER_INPUT_FLOAT, TYPE_SHADER_PAINT,
        };

        // Build minimal valid GLB with one triangle.
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let mut scene = Scene::with_size(320.0, 240.0);
        let anim_rstb = build_minimal_rstb_with_nxif(0, true, false, false);
        let effect_rstb = build_minimal_rstb_with_nxif(1, false, false, true);
        let paint_rstb = build_minimal_rstb_with_nxif(2, false, false, false);
        scene
            .register_shader_asset(10, "shaders/surface.wgsl", anim_rstb)
            .expect("surface shader");
        scene
            .register_shader_asset(11, "shaders/effect.wgsl", effect_rstb)
            .expect("effect shader");
        scene
            .register_shader_asset(12, "shaders/paint.wgsl", paint_rstb)
            .expect("paint shader");
        let parsed = scene
            .register_model3d_asset(20, "models/badge.glb", &glb)
            .expect("valid GLB");
        assert_eq!(parsed.meshes.len(), 1);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 240.0)
            .create(3, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_DRAWABLE_ASSET_ID, 10)
            .create(4, TYPE_SHADER_INPUT_FLOAT, Some(ObjectRef::Id(3)), None)
            .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "intensity")
            .set_number(ObjectRef::Id(4), PROP_SHADER_INPUT_FLOAT_VALUE, 0.5)
            .create(5, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(5), PROP_SHADER_EFFECT_ASSET_ID, 11)
            .create(6, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(6), PROP_SHADER_PAINT_ASSET_ID, 12)
            .create(7, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_MODEL3D_ASSET_ID, 20)
            .set_number(ObjectRef::Id(7), PROP_MODEL3D_YAW, 10.0)
            .set_number(ObjectRef::Id(7), PROP_MODEL3D_AUTO_ROTATE_SPEED, 40.0);
        scene
            .apply_command_buffer(&b.finish())
            .expect("apply Tier 1 shader + model3d batch");

        let adv = scene.advance(0.25);
        assert_eq!(adv.shader.ticked, 1);
        assert_eq!(adv.model3d.ticked, 1);
        assert!(adv.owes_time);

        let sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(3)).expect("shader")),
        );
        let (frame, ubo) = scene
            .shaders
            .pack_frame_and_inputs(sid, 320.0, 240.0)
            .expect("pack UBO");
        assert!((frame.time - 0.25).abs() < 1e-5);
        assert_eq!(f32::from_le_bytes(ubo[0..4].try_into().unwrap()), 0.5);

        let mid = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(7)).expect("model")),
        );
        assert!((scene.models.model(mid).expect("model").yaw - 20.0).abs() < 1e-4);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = scene.draw(&mut renderer, &mut factory);
        // RecordingFactory has no GPU ORE device, so no composite image is emitted
        // (`models_drawn == 0`), while the model still executes its draw pass cleanly.
        assert_eq!(draw.draw.models_drawn, 0);
        assert_eq!(scene.models.model(mid).expect("model").draw_count, 1);
        assert_eq!(scene.shaders.shader(sid).expect("shader").draw_count, 1);

        // When built without `scripting-luau`, attempting to validate or instantiate
        // a Luau script without an external backend cleanly reports Unsupported.
        #[cfg(not(feature = "scripting-luau"))]
        {
            use crate::script::{
                PROP_SCRIPTED_DRAWABLE_ASSET_ID, ScriptError, ScriptTable, TYPE_SCRIPTED_DRAWABLE,
            };

            assert!(!ScriptTable::validate_bytecode(&[0, 6, 0]));
            scene.register_script_bytecode(99, "disabled.luau", vec![0, 6, 0]);
            let mut sb = NxcbBuilder::new();
            sb.create(49, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(50, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(49)), None)
                .set_unsigned(ObjectRef::Id(50), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 99);
            scene
                .apply_command_buffer(&sb.finish())
                .expect("script node creation still succeeds");
            assert!(!scene.scripts.has_initialized_script());
            let script_id = ScriptId(
                scene
                    .tree
                    .payload(scene.resolve_ref(ObjectRef::Id(50)).expect("script")),
            );
            assert_eq!(
                scene
                    .scripts
                    .script(script_id)
                    .and_then(|s| s.last_error.clone()),
                Some(ScriptError::Unsupported)
            );
        }
    }

    fn build_minimal_glb_triangle() -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn shader_only_video_autoplays_reports_visible_and_late_asset_rebinds_cleanly() {
        use crate::model3d::{PROP_MODEL3D_ASSET_ID, TYPE_MODEL3D};
        use crate::player::EngineFile;
        use crate::shader::{
            PROP_COMPONENT_NAME, PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_EFFECT_ASSET_ID,
            PROP_SHADER_INPUT_VIDEO_ASSET_ID, PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_DRAWABLE,
            TYPE_SHADER_EFFECT, TYPE_SHADER_INPUT_VIDEO, TYPE_SHADER_PAINT,
        };
        use crate::video::VideoAssetEntry;
        use nux_render_api::RecordingFactory;

        let mut scene = Scene::with_size(300.0, 200.0);

        // Create ShaderDrawable (by id 700), ShaderEffect (by name), ShaderPaint (by name),
        // ShaderInputVideo (by name), and Model3d (by id 800 & by name) BEFORE registering assets.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 80.0)
            .create(3, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_DRAWABLE_ASSET_ID, 700)
            .create(4, TYPE_SHADER_INPUT_VIDEO, Some(ObjectRef::Id(3)), None)
            .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "video_tex")
            .set_asset(
                ObjectRef::Id(4),
                PROP_SHADER_INPUT_VIDEO_ASSET_ID,
                "shader_bg.mp4",
            )
            .create(5, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(5),
                PROP_SHADER_EFFECT_ASSET_ID,
                "shaders/fx.wgsl",
            )
            .create(6, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(6),
                PROP_SHADER_PAINT_ASSET_ID,
                "shaders/paint.wgsl",
            )
            .create(7, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_MODEL3D_ASSET_ID, 800)
            .create(8, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_asset(ObjectRef::Id(8), PROP_MODEL3D_ASSET_ID, "models/late.glb");
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        // Late-register video asset: ShaderInputVideo auto-binds and auto-plays without a <video> node.
        let rev_before_vid = scene.revision();
        scene.register_named_video_asset(
            "shader_bg.mp4",
            VideoAssetEntry {
                asset_id: 901,
                source_key: "shader_bg.mp4".to_owned(),
                content_type: "video/mp4".to_owned(),
                duration: 10.0,
                width: 120.0,
                height: 80.0,
                encoded_bytes: None,
            },
        );
        assert!(scene.revision() > rev_before_vid);
        let (vid, entry) = scene.videos.live_videos().next().expect("shader video");
        assert_eq!(entry.asset_id, 901);
        assert!(!entry.paused && entry.looping && entry.muted);
        assert!(entry.wants_play());

        let viewport = Aabb::new(0.0, 0.0, 300.0, 200.0);
        assert_eq!(scene.video_is_visible_in(vid, viewport), Some(true));
        let vis = scene.visible_videos(viewport);
        assert_eq!(
            vis.len(),
            1,
            "ShaderInputVideo must appear in visible_videos"
        );
        assert_eq!(vis[0].video_id, vid);
        assert_eq!(vis[0].source_key, "shader_bg.mp4");

        let adv = scene.advance(0.25);
        assert!(adv.owes_time);
        assert_eq!(adv.video.playing_videos, 1);
        assert!(scene.videos.video(vid).unwrap().position >= 0.24);

        // Submitting a decoded frame via ObjectRef targets ShaderInputVideo cleanly and dirties owner shader.
        let mut factory = nux_render_api::RecordingFactory::new();
        let frame_img: std::rc::Rc<dyn nux_render_api::RenderImage> =
            std::rc::Rc::from(factory.decode_image(&[0u8; 4]).unwrap());
        let shader_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(3)).unwrap()),
        );
        scene.shaders.shader_mut(shader_sid).unwrap().dirty = false;
        assert!(scene.submit_video_frame(ObjectRef::Id(4), frame_img, 0.25, Some(10.0)));
        assert!(scene.shaders.shader(shader_sid).unwrap().dirty);

        // Late-register shaders (by id & by name) and models (by id & by name):
        // must immediately re-resolve and mark scene dirty without another property write.
        let surf_rstb = build_minimal_rstb_with_nxif(0, false, false, false);
        let fx_rstb = build_minimal_rstb_with_nxif(1, false, false, true);
        let paint_rstb = build_minimal_rstb_with_nxif(2, false, false, false);
        let glb = build_minimal_glb_triangle();

        let fx_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(5)).unwrap()),
        );
        let paint_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(6)).unwrap()),
        );
        let m_by_id = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(7)).unwrap()),
        );
        let m_by_name = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(8)).unwrap()),
        );
        assert!(!scene.shaders.is_effect_active(fx_sid));
        assert!(scene.models.model(m_by_name).unwrap().asset_id.is_none());

        let rev_before = scene.revision();
        scene
            .register_shader_asset(700, "shaders/surf.wgsl", surf_rstb.clone())
            .expect("late surf");
        scene
            .register_shader_asset(701, "shaders/fx.wgsl", fx_rstb.clone())
            .expect("late fx");
        scene
            .register_shader_asset(702, "shaders/paint.wgsl", paint_rstb.clone())
            .expect("late paint");
        scene
            .register_model3d_asset(800, "models/by_id.glb", &glb)
            .expect("late model by id");
        scene
            .register_model3d_asset(801, "models/late.glb", &glb)
            .expect("late model by name");

        assert!(scene.revision() >= rev_before + 5);
        assert!(scene.shaders.is_effect_active(fx_sid));
        assert_eq!(scene.shaders.shader(paint_sid).unwrap().asset_id, Some(702));
        assert!(scene.shaders.shader(shader_sid).unwrap().dirty);
        assert_eq!(scene.models.model(m_by_id).unwrap().asset_id, Some(800));
        assert_eq!(scene.models.model(m_by_name).unwrap().asset_id, Some(801));
        assert!(scene.models.model(m_by_id).unwrap().dirty);
        assert!(scene.models.model(m_by_name).unwrap().dirty);

        // Next draw executes newly bound shaders and models without another set_property call.
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(scene.shaders.shader(shader_sid).unwrap().draw_count, 1);
        assert_eq!(scene.shaders.shader(paint_sid).unwrap().draw_count, 1);
        assert_eq!(scene.models.model(m_by_id).unwrap().draw_count, 1);
        assert_eq!(scene.models.model(m_by_name).unwrap().draw_count, 1);

        // Verify raw unframed RSTB matches normalized stored bytes in `asset_matches`
        // so subsequent asset-store revisions do not invalidate GPU shader pipelines.
        let raw_surf_rstb = surf_rstb[1..].to_vec();
        assert_eq!(&raw_surf_rstb[..4], b"BTSR");
        let mut scene_raw = Scene::with_size(200.0, 200.0);
        scene_raw
            .register_shader_asset(710, "raw/surf.wgsl", raw_surf_rstb.clone())
            .expect("raw surf");
        assert!(
            scene_raw
                .shaders
                .asset_matches(710, "raw/surf.wgsl", &raw_surf_rstb, None),
            "asset_matches must match raw unframed RSTB against normalized unsigned envelope"
        );

        // Verify late video asset rebinding also matches `entry.source_key` when `name != source_key`.
        let mut b_vid_src = NxcbBuilder::new();
        b_vid_src
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(21, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(20)), None)
            .create(22, TYPE_SHADER_INPUT_VIDEO, Some(ObjectRef::Id(21)), None)
            .set_asset(
                ObjectRef::Id(22),
                PROP_SHADER_INPUT_VIDEO_ASSET_ID,
                "cdn://videos/alt_source.mp4",
            );
        scene_raw
            .apply_command_buffer(&b_vid_src.finish())
            .expect("apply");
        let src_slot = scene_raw
            .tree
            .payload(scene_raw.resolve_ref(ObjectRef::Id(22)).unwrap());
        let src_vid = scene_raw
            .shaders
            .input_video_id(src_slot)
            .expect("shader input video id");
        assert_eq!(scene_raw.videos.video(src_vid).unwrap().asset_id, u32::MAX);
        scene_raw.register_named_video_asset(
            "display_name.mp4",
            VideoAssetEntry {
                asset_id: 905,
                source_key: "cdn://videos/alt_source.mp4".to_owned(),
                content_type: "video/mp4".to_owned(),
                duration: 3.0,
                width: 64.0,
                height: 64.0,
                encoded_bytes: None,
            },
        );
        assert_eq!(
            scene_raw.videos.video(src_vid).unwrap().asset_id,
            905,
            "late video asset registration must resolve references matching entry.source_key"
        );

        // Verify framed `[0x00, b'B', b'T', b'S', b'R', ...]` bytes flow cleanly from
        // `EngineFile::register_shader` -> `EnginePlayer::sync_assets` -> `Scene::shaders`.
        let mut file = EngineFile::new_empty(200.0, 200.0).expect("file");
        assert_eq!(&surf_rstb[..5], &[0x00, b'B', b'T', b'S', b'R']);
        file.register_shader("framed/surf.wgsl", surf_rstb);
        file.register_shader("framed/fx.wgsl", fx_rstb);
        file.register_shader("framed/paint.wgsl", paint_rstb);
        let mut player = file.instantiate(0).expect("player");
        let mut pb = NxcbBuilder::new();
        pb.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(2),
                PROP_SHADER_DRAWABLE_ASSET_ID,
                "framed/surf.wgsl",
            )
            .create(3, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(3),
                PROP_SHADER_EFFECT_ASSET_ID,
                "framed/fx.wgsl",
            )
            .create(4, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(4),
                PROP_SHADER_PAINT_ASSET_ID,
                "framed/paint.wgsl",
            );
        player.apply_command_buffer(&pb.finish()).expect("apply");
        let p_surf = ShaderId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(2)).unwrap()),
        );
        let p_fx = ShaderId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(3)).unwrap()),
        );
        let p_paint = ShaderId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(4)).unwrap()),
        );
        assert!(
            player
                .scene
                .shaders
                .shader(p_surf)
                .unwrap()
                .asset_id
                .is_some()
        );
        assert!(player.scene.shaders.is_effect_active(p_fx));
        assert!(
            player
                .scene
                .shaders
                .shader(p_paint)
                .unwrap()
                .asset_id
                .is_some()
        );
    }

    #[test]
    fn reduced_motion_freezes_shader_time_and_step_zero_preserves_nux_dt() {
        use crate::shader::{PROP_SHADER_DRAWABLE_ASSET_ID, TYPE_SHADER_DRAWABLE};

        let anim_rstb = build_minimal_rstb_with_nxif(0, true, false, false);
        let mut scene = Scene::with_size(200.0, 200.0);
        scene
            .register_shader_asset(100, "shaders/clock.wgsl", anim_rstb)
            .expect("register");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 100);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).unwrap()),
        );

        // Normal presentation frame advances time and records last_dt.
        let adv1 = scene.advance(0.016);
        assert!(adv1.owes_time);
        assert_eq!(adv1.shader.ticked, 1);
        let (frame1, _) = scene
            .shaders
            .pack_frame_and_inputs(sid, 100.0, 100.0)
            .unwrap();
        assert!((frame1.time - 0.016).abs() < 1e-6);
        assert!((frame1.dt - 0.016).abs() < 1e-6);

        // Intra-frame step(0.0) settle must NOT overwrite nux.dt with 0.0.
        let settle = scene.step(0.0);
        assert!(settle.owes_time);
        let (frame_settle, _) = scene
            .shaders
            .pack_frame_and_inputs(sid, 100.0, 100.0)
            .unwrap();
        assert!((frame_settle.time - 0.016).abs() < 1e-6);
        assert!(
            (frame_settle.dt - 0.016).abs() < 1e-6,
            "step(0.0) must preserve presentation-frame nux.dt, got {}",
            frame_settle.dt
        );

        // Reduced motion freezes continuous shader time and clears owes_time for uses_time-only shaders.
        scene.set_reduce_motion(true);
        let adv_rm = scene.advance(0.05);
        assert_eq!(adv_rm.shader.ticked, 0);
        assert!(!adv_rm.shader.needs_redraw);
        assert!(
            !adv_rm.owes_time,
            "reduced_motion must not report owes_time solely for uses_time shader"
        );
        let (frame_rm, _) = scene
            .shaders
            .pack_frame_and_inputs(sid, 100.0, 100.0)
            .unwrap();
        assert!((frame_rm.time - 0.016).abs() < 1e-6);

        // Disabling reduced_motion resumes shader time advancement.
        scene.set_reduce_motion(false);
        let adv_resumed = scene.advance(0.02);
        assert!(adv_resumed.owes_time);
        assert_eq!(adv_resumed.shader.ticked, 1);
        let (frame_resumed, _) = scene
            .shaders
            .pack_frame_and_inputs(sid, 100.0, 100.0)
            .unwrap();
        assert!((frame_resumed.time - 0.036).abs() < 1e-5);
        assert!((frame_resumed.dt - 0.02).abs() < 1e-6);
    }

    #[test]
    fn shader_effect_one_axis_overflow_clip_preserves_visible_axis_and_unifies_64mib_budget() {
        use std::cell::Cell;
        use std::rc::Rc;

        use crate::shader::{
            PROP_SHADER_EFFECT_ASSET_ID, PROP_SHADER_PASS_ASSET_ID,
            PROP_SHADER_PASS_RESOLUTION_SCALE, TYPE_SHADER_EFFECT, TYPE_SHADER_PASS,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_SOLID_COLOR};
        use nux_render_api::{
            BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler,
            Mat2D as RenderMat2D, RawPath as ApiRawPath, RecordingFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderPaint, RenderPath,
            RenderShader, Renderer,
        };

        struct DummyImage(u32, u32, nux_render_api::RenderImageSizeState);
        impl DummyImage {
            fn new(w: u32, h: u32) -> Self {
                Self(w, h, nux_render_api::RenderImageSizeState::default())
            }
        }
        impl RenderImage for DummyImage {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
                &self.2
            }
            fn as_any(&self) -> &(dyn std::any::Any + 'static) {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self::new(self.0, self.1))
            }
            fn image_identity(&self) -> usize {
                self as *const Self as usize
            }
        }
        struct MockCanvasFrame(nux_render_api::RecordingRenderer);
        impl Renderer for MockCanvasFrame {
            fn save(&mut self) {
                self.0.save();
            }
            fn restore(&mut self) {
                self.0.restore();
            }
            fn transform(&mut self, t: RenderMat2D) {
                self.0.transform(t);
            }
            fn draw_path(&mut self, p: &dyn RenderPath, paint: &dyn RenderPaint) {
                self.0.draw_path(p, paint);
            }
            fn clip_path(&mut self, p: &dyn RenderPath) {
                self.0.clip_path(p);
            }
            fn modulate_opacity(&mut self, o: f32) {
                self.0.modulate_opacity(o);
            }
            fn draw_image(
                &mut self,
                i: Option<&dyn RenderImage>,
                s: ImageSampler,
                bm: BlendMode,
                o: f32,
            ) {
                self.0.draw_image(i, s, bm, o);
            }
            fn draw_image_mesh(
                &mut self,
                i: Option<&dyn RenderImage>,
                s: ImageSampler,
                v: Option<&dyn RenderBuffer>,
                u: Option<&dyn RenderBuffer>,
                idx: Option<&dyn RenderBuffer>,
                vc: u32,
                ic: u32,
                bm: BlendMode,
                o: f32,
            ) {
                self.0.draw_image_mesh(i, s, v, u, idx, vc, ic, bm, o);
            }
        }
        impl RenderCanvasFrame for MockCanvasFrame {
            fn renderer(&mut self) -> &mut dyn Renderer {
                self
            }
            fn finish(self: Box<Self>) -> Result<(), RenderCanvasError> {
                Ok(())
            }
        }
        struct MockCanvas {
            w: u32,
            h: u32,
        }
        impl RenderCanvas for MockCanvas {
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(DummyImage::new(self.w, self.h))
            }
            fn begin_frame(
                &mut self,
                _clear_color: ColorInt,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Ok(Box::new(MockCanvasFrame(
                    RecordingFactory::new().make_renderer(),
                )))
            }
            fn begin_frame_with_mode(
                &mut self,
                clear_color: ColorInt,
                _mode: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                self.begin_frame(clear_color)
            }
        }
        struct MockHost {
            created: Rc<Cell<u32>>,
            last_dims: Rc<Cell<(u32, u32)>>,
            ended: Rc<Cell<u32>>,
        }
        impl nux_render_api::DeferredCanvasHost for MockHost {
            fn max_canvas_dim(&self) -> u32 {
                4096
            }
            fn make_content_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Option<nux_render_api::RenderCanvasHandle> {
                self.created.set(self.created.get() + 1);
                self.last_dims.set((width, height));
                Some(Rc::new(std::cell::RefCell::new(Box::new(MockCanvas {
                    w: width,
                    h: height,
                })
                    as Box<dyn RenderCanvas>)))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &nux_render_api::RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _canvas: nux_render_api::RenderCanvasHandle,
                _clear_color: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                Some(Box::new(RecordingFactory::new().make_renderer()))
            }
            fn end_canvas_content(&mut self, _canvas: &nux_render_api::RenderCanvasHandle) {
                self.ended.set(self.ended.get() + 1);
            }
        }
        struct CaptureFactory {
            inner: RecordingFactory,
            created: Rc<Cell<u32>>,
            last_dims: Rc<Cell<(u32, u32)>>,
            ended: Rc<Cell<u32>>,
        }
        impl Factory for CaptureFactory {
            fn canvas_content_host(&mut self) -> Option<nux_render_api::DeferredCanvasHostHandle> {
                Some(Rc::new(std::cell::RefCell::new(MockHost {
                    created: Rc::clone(&self.created),
                    last_dims: Rc::clone(&self.last_dims),
                    ended: Rc::clone(&self.ended),
                })))
            }
            fn make_render_buffer(
                &mut self,
                k: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(k, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(&mut self, p: ApiRawPath, fr: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(&mut self, d: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(d)
            }
            fn make_render_canvas(
                &mut self,
                w: u32,
                h: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(MockCanvas { w, h }))
            }
        }
        struct PathCountRenderer {
            inner: nux_render_api::RecordingRenderer,
            path_draws: usize,
        }
        impl Renderer for PathCountRenderer {
            fn save(&mut self) {
                self.inner.save();
            }
            fn restore(&mut self) {
                self.inner.restore();
            }
            fn transform(&mut self, t: RenderMat2D) {
                self.inner.transform(t);
            }
            fn draw_path(&mut self, p: &dyn RenderPath, paint: &dyn RenderPaint) {
                self.path_draws += 1;
                self.inner.draw_path(p, paint);
            }
            fn clip_path(&mut self, p: &dyn RenderPath) {
                self.inner.clip_path(p);
            }
            fn modulate_opacity(&mut self, o: f32) {
                self.inner.modulate_opacity(o);
            }
            fn draw_image(
                &mut self,
                i: Option<&dyn RenderImage>,
                s: ImageSampler,
                bm: BlendMode,
                o: f32,
            ) {
                self.inner.draw_image(i, s, bm, o);
            }
            fn draw_image_mesh(
                &mut self,
                i: Option<&dyn RenderImage>,
                s: ImageSampler,
                v: Option<&dyn RenderBuffer>,
                u: Option<&dyn RenderBuffer>,
                idx: Option<&dyn RenderBuffer>,
                vc: u32,
                ic: u32,
                bm: BlendMode,
                o: f32,
            ) {
                self.inner.draw_image_mesh(i, s, v, u, idx, vc, ic, bm, o);
            }
        }

        let fx_rstb = build_minimal_rstb_with_nxif(1, false, false, true);
        let mut scene = Scene::with_size(400.0, 400.0);
        scene
            .register_shader_asset(300, "shaders/fx.wgsl", fx_rstb)
            .expect("register");

        // Box 1: 100x50 with overflow-x: clip (1), overflow-y: visible (0), and child 5000x140.
        // The clipped X axis (5000px) must be clamped to 100px while visible Y expands to 140px.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_X, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 0)
            .create(3, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_EFFECT_ASSET_ID, 300)
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 5000.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 140.0)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(4)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xffaa_bbcc);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let created = Rc::new(Cell::new(0));
        let last_dims = Rc::new(Cell::new((0, 0)));
        let ended = Rc::new(Cell::new(0));
        let mut factory = CaptureFactory {
            inner: RecordingFactory::new(),
            created: Rc::clone(&created),
            last_dims: Rc::clone(&last_dims),
            ended: Rc::clone(&ended),
        };
        let mut renderer = PathCountRenderer {
            inner: factory.inner.make_renderer(),
            path_draws: 0,
        };
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(created.get(), 1);
        assert_eq!(ended.get(), 1);
        assert_eq!(
            last_dims.get(),
            (100, 140),
            "overflow-x: clip + overflow-y: visible must clamp clipped X to 100 while preserving visible Y=140"
        );

        // Interleaved mode with a Marker inside the ShaderEffect subtree omits capture
        // bracketing; interleaved single-op execution without ORE bypasses offscreen capture
        // so recording callbacks fire directly on the caller's renderer.
        let child_box = scene.resolve_ref(ObjectRef::Id(4)).unwrap();
        let ops_with_marker = scene.prepare_interleaved_draw_ops(&[child_box], &mut factory);
        assert!(
            !ops_with_marker.iter().any(|op| matches!(
                op,
                crate::draw_order::InterleavedDrawOp::Op(
                    crate::draw_order::DrawOp::PushShaderEffect { .. }
                        | crate::draw_order::DrawOp::PopShaderEffect { .. }
                )
            )),
            "ShaderEffect wrapping an interleaved marker must omit capture brackets"
        );
        let created_before_interleaved = created.get();
        let ops_no_marker = scene.prepare_interleaved_draw_ops(&[], &mut factory);
        let mut rec_renderer = PathCountRenderer {
            inner: factory.inner.make_renderer(),
            path_draws: 0,
        };
        for op in ops_no_marker {
            if let crate::draw_order::InterleavedDrawOp::Op(draw_op) = op {
                scene.execute_draw_op(draw_op, &mut rec_renderer, &mut factory);
            }
        }
        assert_eq!(
            created.get(),
            created_before_interleaved,
            "interleaved single-op execution without ORE must not hijack into offscreen capture"
        );
        assert!(
            rec_renderer.path_draws > 0,
            "recording renderer must receive direct draw_path callbacks"
        );

        // Now clip BOTH axes: capture height must tighten back to 50.
        let mut b_both = NxcbBuilder::new();
        b_both.set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 1);
        scene.apply_command_buffer(&b_both.finish()).expect("apply");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            last_dims.get(),
            (100, 50),
            "clipping BOTH axes must tighten capture to box bounds"
        );

        // Unified 64 MiB capture + per-pass target budget: create a 1800x1800 box
        // (~12.96 MiB capture) with a ShaderEffect and two 2.0x ShaderPass children
        // (~103.68 MiB total > 64 MiB). Preflight must refuse capture allocation cleanly.
        let mut b_big = NxcbBuilder::new();
        b_big
            .drop_element(ObjectRef::Id(1))
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 1800.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 1800.0)
            .create(22, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(22), PROP_SHADER_EFFECT_ASSET_ID, 300)
            .create(23, TYPE_SHADER_PASS, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_SHADER_PASS_ASSET_ID, 300)
            .set_number(ObjectRef::Id(23), PROP_SHADER_PASS_RESOLUTION_SCALE, 2.0)
            .create(24, TYPE_SHADER_PASS, Some(ObjectRef::Id(22)), None)
            .set_unsigned(ObjectRef::Id(24), PROP_SHADER_PASS_ASSET_ID, 300)
            .set_number(ObjectRef::Id(24), PROP_SHADER_PASS_RESOLUTION_SCALE, 2.0);
        scene.apply_command_buffer(&b_big.finish()).expect("apply");
        scene.advance(0.0);
        let fx_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(22)).unwrap()),
        );
        let est = scene
            .shaders
            .estimate_total_target_bytes(fx_sid, 1800.0, 1800.0, Some((1800, 1800)))
            .expect("estimate");
        assert!(est > crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES);
        let created_before_big = created.get();
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            created.get(),
            created_before_big,
            "capture + multi-pass exceeding 64 MiB must skip offscreen allocation"
        );

        // Unresolved child passes (asset not registered) must NOT count toward the target byte budget.
        let mut b_unres = NxcbBuilder::new();
        b_unres
            .set_unsigned(ObjectRef::Id(23), PROP_SHADER_PASS_ASSET_ID, 99_999)
            .set_unsigned(ObjectRef::Id(24), PROP_SHADER_PASS_ASSET_ID, 99_998);
        scene
            .apply_command_buffer(&b_unres.finish())
            .expect("apply");
        let est_unres = scene
            .shaders
            .estimate_total_target_bytes(fx_sid, 1800.0, 1800.0, Some((1800, 1800)))
            .expect("estimate");
        assert_eq!(
            est_unres,
            1800u64 * 1800 * 4,
            "unresolved child passes must be excluded from target byte budget"
        );
    }

    #[test]
    fn cross_step_orbit_inertia_preserves_angular_velocity_and_decays_after_hold() {
        use crate::model3d::{PROP_MODEL3D_ASSET_ID, PROP_MODEL3D_ORBIT_ENABLED, TYPE_MODEL3D};

        let glb = build_minimal_glb_triangle();
        let mut scene = Scene::with_size(200.0, 200.0);
        scene
            .register_model3d_asset(600, "models/tri.glb", &glb)
            .expect("register glb");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(3, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_MODEL3D_ASSET_ID, 600)
            .set_bool(ObjectRef::Id(3), PROP_MODEL3D_ORBIT_ENABLED, true);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mid = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(3)).unwrap()),
        );

        // Cross-step C API pattern: Down in step 1, Move (dt=0.0) in step 2,
        // brief 1-frame gap in step 3, Up in step 4 -> must still coast smoothly!
        assert!(scene.pointer_down(100.0, 100.0).orbit_active.is_some());
        scene.advance(0.016);
        assert!(scene.pointer_move(140.0, 100.0, 0.0).orbit_active.is_some());
        scene.advance(0.016);
        // One extra frame before pointer_up (within recency window) must NOT zero angular velocity.
        scene.advance(0.016);
        let yaw_before_up = scene.models.model(mid).unwrap().yaw;
        assert!(yaw_before_up > 50.0);
        scene.pointer_up(140.0, 100.0);
        let coast = scene.advance(0.05);
        assert!(coast.model3d.needs_redraw);
        assert!(coast.owes_time);
        assert!(
            scene.models.model(mid).unwrap().yaw > yaw_before_up,
            "cross-step orbit inertia must coast after pointer_up"
        );

        // Long stationary hold (> 150ms recency window) before pointer_up zeroes velocity.
        assert!(scene.pointer_down(100.0, 100.0).orbit_active.is_some());
        scene.advance(0.016);
        assert!(
            scene
                .pointer_move(140.0, 100.0, 0.016)
                .orbit_active
                .is_some()
        );
        scene.advance(0.016);
        scene.advance(0.25);
        scene.pointer_up(140.0, 100.0);
        let after_hold = scene.advance(0.05);
        assert!(
            !after_hold.model3d.needs_redraw,
            "stationary hold past recency window must not coast after release"
        );
    }

    #[test]
    fn property_transition_end_event_dedups_across_distinct_targets() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };

        let mut scene = Scene::with_size(200.0, 200.0);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_NODE_X, 0.0)
            // Shorter reducible transition on node 1 sharing the same end_event
            .create(3, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DURATION, 0.2)
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(3), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend 1",
            )
            // Longer non-reducible transition on node 2 with the same end_event
            .create(4, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(2)), None)
            .set_unsigned(
                ObjectRef::Id(4),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DURATION, 0.4)
            .set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(4), PROP_PROP_TRANSITION_REDUCIBLE, false)
            .set_text(
                ObjectRef::Id(4),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend 1",
            );
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.step(0.0);

        // Start transitions on both distinct target nodes simultaneously.
        assert!(scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0));
        assert!(scene.set_driver_number(ObjectRef::Id(2), PROP_NODE_X, 80.0));

        // After 0.25s, node 1 has finished but node 2 is still running: must not fire yet.
        let r1 = scene.step(0.25);
        assert!(
            r1.reported_events.is_empty(),
            "event must not fire while another target with the same end_event is still active: {:?}",
            r1.reported_events
        );

        // After another 0.20s (0.45s total), node 2 finishes and fires the event once.
        let r2 = scene.step(0.20);
        assert_eq!(r2.reported_events, vec!["#t 1 transitionend 1".to_string()]);

        // Verify reduce-motion early drain also waits for non-reducible sibling target.
        assert!(scene.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 0.0));
        assert!(scene.set_driver_number(ObjectRef::Id(2), PROP_NODE_X, 0.0));
        scene.set_reduce_motion(true);
        let r3 = scene.step(0.0);
        assert!(
            r3.reported_events.is_empty(),
            "reducible drain must wait for active non-reducible sibling target: {:?}",
            r3.reported_events
        );
        let r4 = scene.step(0.45);
        assert_eq!(r4.reported_events, vec!["#t 1 transitionend 1".to_string()]);
    }

    #[test]
    fn text_shader_paint_collects_exact_multiline_multirun_glyph_meta_and_falls_back_headlessly() {
        use crate::shader::{PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_PAINT};
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT, PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT,
            TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
        };
        use nux_kernels::math::raw_path::RawPath;
        use nux_kernels::math::vec2d::Vec2D;
        use nux_kernels::text::text_engine::{
            Axis, Coord, Feature, Font, FontBase, FontRef, GlyphId, GlyphRun, LineMetrics,
            Paragraph, TextRun, Unichar,
        };
        use nux_render_api::RecordingFactory;
        use std::sync::Arc;

        struct MultiLineRunMonoFont {
            base: FontBase,
        }
        impl Font for MultiLineRunMonoFont {
            fn base(&self) -> &FontBase {
                &self.base
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn get_weight(&self) -> u16 {
                400
            }
            fn is_italic(&self) -> bool {
                false
            }
            fn features(&self) -> Vec<u32> {
                Vec::new()
            }
            fn has_glyph(&self, _value: Unichar) -> bool {
                true
            }
            fn codepoints(&self) -> Vec<Unichar> {
                Vec::new()
            }
            fn get_axis(&self, _index: u16) -> Axis {
                Axis {
                    tag: 0,
                    min: 0.0,
                    def: 0.0,
                    max: 0.0,
                }
            }
            fn get_axis_count(&self) -> u16 {
                0
            }
            fn get_axis_value(&self, _axis_tag: u32) -> f32 {
                0.0
            }
            fn get_feature_value(&self, _feature_tag: u32) -> u32 {
                0
            }
            fn with_options(&self, _coords: &[Coord], _features: &[Feature]) -> FontRef {
                Arc::new(Self {
                    base: FontBase::new(*self.base.line_metrics()),
                })
            }
            fn get_path(&self, glyph: GlyphId) -> RawPath {
                // Whitespace/newlines have no outline path; visible glyphs get a positive inset
                // box so adjacent glyphs have strictly non-overlapping bounds.
                if glyph <= b' ' as u16 {
                    return RawPath::default();
                }
                let mut p = RawPath::default();
                p.move_to(0.05, -0.7);
                p.line_to(0.45, -0.7);
                p.line_to(0.45, 0.0);
                p.line_to(0.05, 0.0);
                p.close();
                p
            }
            fn on_shape_text(
                &self,
                text: &[Unichar],
                runs: &[TextRun],
                _text_direction_flag: i32,
            ) -> Vec<Paragraph> {
                // Split into paragraphs after '\n' (including '\n' as a zero-width whitespace
                // glyph so `Font::shape_text` closes word breaks at the paragraph boundary,
                // matching HarfRust shaping).
                let mut paragraphs: Vec<Paragraph> = Vec::new();
                let mut current_runs: Vec<GlyphRun> = Vec::new();
                let mut cp_cursor = 0usize;
                for tr in runs {
                    let run_end = (cp_cursor + tr.unichar_count as usize).min(text.len());
                    let mut seg_start = cp_cursor;
                    while seg_start < run_end {
                        let nl = text[seg_start..run_end]
                            .iter()
                            .position(|&cp| cp == '\n' as u32);
                        let seg_end = nl.map_or(run_end, |rel| seg_start + rel + 1);
                        if seg_end > seg_start {
                            let count = seg_end - seg_start;
                            let mut gr = GlyphRun::new(count);
                            gr.font = tr.font.clone();
                            gr.size = tr.size;
                            gr.line_height = tr.line_height;
                            gr.letter_spacing = tr.letter_spacing;
                            gr.style_id = tr.style_id;
                            let adv = tr.size * 0.5;
                            let mut x = 0.0f32;
                            gr.xpos[0] = 0.0;
                            for (i, cp_idx) in (seg_start..seg_end).enumerate() {
                                let cp = text[cp_idx];
                                let g_adv = if cp == '\n' as u32 { 0.0 } else { adv };
                                gr.glyphs[i] = (cp as u16).max(1);
                                gr.text_indices[i] = cp_idx as u32;
                                gr.advances[i] = g_adv;
                                gr.offsets[i] = Vec2D::default();
                                x += g_adv;
                                gr.xpos[i + 1] = x;
                            }
                            current_runs.push(gr);
                        }
                        if nl.is_some() {
                            paragraphs.push(Paragraph {
                                runs: std::mem::take(&mut current_runs),
                                level: 0,
                            });
                        }
                        seg_start = seg_end;
                    }
                    cp_cursor = run_end;
                }
                if !current_runs.is_empty() {
                    paragraphs.push(Paragraph {
                        runs: current_runs,
                        level: 0,
                    });
                }
                paragraphs
            }
        }

        let font: FontRef = Arc::new(MultiLineRunMonoFont {
            base: FontBase::new(LineMetrics {
                ascent: -0.8,
                descent: 0.2,
                cap_height: 0.7,
                x_height: 0.5,
            }),
        });

        let rstb = build_minimal_rstb_with_nxif(2, false, false, false);
        let mut scene = Scene::with_size(300.0, 200.0);
        scene.set_default_font(font);
        scene
            .register_shader_asset(501, "shaders/text_wave.wgsl", rstb)
            .expect("register paint shader");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            // Style 0 + fallback fill
            .create(2, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFF22_3344)
            // Style 1 + fallback fill
            .create(5, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(5), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xFF44_5566)
            // Run 0 (line 0: "AB CD", line 1 prefix: "EF")
            .create(8, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(8), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(8), PROP_TEXT_RUN_TEXT, "AB CD\nEF")
            // Run 1 (line 1 suffix: "GH")
            .create(9, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(9), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(5))
            .set_text(ObjectRef::Id(9), PROP_TEXT_RUN_TEXT, "GH")
            // ShaderPaint attached directly to the Text owner
            .create(10, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(10), PROP_SHADER_PAINT_ASSET_ID, 501);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw_stats = scene.draw(&mut renderer, &mut factory);

        let text_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("text node");
        let text_id = TextId(scene.tree.payload(text_idx));
        let paint_idx = scene.resolve_ref(ObjectRef::Id(10)).expect("paint node");
        let paint_sid = crate::id::ShaderId(scene.tree.payload(paint_idx));

        // Headless draw attempts the ShaderPaint once and cleanly falls back to normal text fill.
        assert_eq!(
            scene.shaders.shader(paint_sid).expect("paint").draw_count,
            1
        );
        assert_eq!(draw_stats.draw.texts_drawn, 1);

        // Verify collected per-glyph metadata across 2 lines and 2 runs:
        // Line 0: A, B, C, D (4 glyphs, run 0)
        // Line 1: E, F (run 0), G, H (run 1) (4 glyphs, index_in_line resets to 0!)
        let items = scene.texts.collect_glyph_paint_items(text_id);
        assert_eq!(items.len(), 8);
        let expected: [(u32, u32, u32, u32, u32); 8] = [
            // (glyph_index, glyph_count, line_index, index_in_line, run_index)
            (0, 8, 0, 0, 0),
            (1, 8, 0, 1, 0),
            (2, 8, 0, 2, 0),
            (3, 8, 0, 3, 0),
            (4, 8, 1, 0, 0),
            (5, 8, 1, 1, 0),
            (6, 8, 1, 2, 1),
            (7, 8, 1, 3, 1),
        ];
        for (i, (item, exp)) in items.iter().zip(expected.iter()).enumerate() {
            assert_eq!(
                (
                    item.meta.glyph_index,
                    item.meta.glyph_count,
                    item.meta.line_index,
                    item.meta.index_in_line,
                    item.meta.run_index,
                ),
                *exp,
                "glyph {i} metadata mismatch"
            );
            let [gx, gy, gw, gh] = item.meta.glyph_box;
            assert!(
                gw > 0.0 && gh > 0.0,
                "glyph {i} must have positive box, got {:?}",
                item.meta.glyph_box
            );
            assert!(gx.is_finite() && gy.is_finite());
        }
        // Verify non-overlapping glyph boxes on each line and across lines.
        for i in 0..items.len() {
            let [ax, ay, aw, ah] = items[i].meta.glyph_box;
            for j in (i + 1)..items.len() {
                let [bx, by, bw, bh] = items[j].meta.glyph_box;
                let sep_x = (ax + aw) <= bx || (bx + bw) <= ax;
                let sep_y = (ay + ah) <= by || (by + bh) <= ay;
                assert!(
                    sep_x || sep_y,
                    "glyphs {i} ({:?}) and {j} ({:?}) must not overlap",
                    items[i].meta.glyph_box,
                    items[j].meta.glyph_box
                );
            }
        }
        // Line 1 sits strictly below line 0.
        let line0_bottom = items[0].meta.glyph_box[1] + items[0].meta.glyph_box[3];
        let line1_top = items[4].meta.glyph_box[1];
        assert!(
            line1_top > line0_bottom,
            "line 1 ({line1_top}) must sit below line 0 ({line0_bottom})"
        );
    }

    #[test]
    fn shape_stroked_shader_paint_draws_open_line_via_stroke_ribbon() {
        use crate::shader::{PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_PAINT};
        use crate::shape::{
            PROP_PATH_IS_CLOSED, PROP_STROKE_THICKNESS, PROP_VERTEX_X, PROP_VERTEX_Y,
            TYPE_POINTS_PATH, TYPE_SHAPE, TYPE_STRAIGHT_VERTEX, TYPE_STROKE,
        };
        use nux_render_api::RecordingFactory;

        let rstb = build_minimal_rstb_with_nxif(2, false, false, false);
        let mut scene = Scene::with_size(200.0, 100.0);
        scene
            .register_shader_asset(502, "shaders/glow_stroke.wgsl", rstb)
            .expect("register stroke paint shader");

        // Horizontal open line (10, 50) -> (150, 50): centerline bounds have height == 0,
        // so only the stroke ribbon path expands bounds and dispatches the stroked ShaderPaint.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_POINTS_PATH, Some(ObjectRef::Id(2)), None)
            .set_bool(ObjectRef::Id(3), PROP_PATH_IS_CLOSED, false)
            .create(4, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_VERTEX_X, 10.0)
            .set_number(ObjectRef::Id(4), PROP_VERTEX_Y, 50.0)
            .create(5, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(5), PROP_VERTEX_X, 150.0)
            .set_number(ObjectRef::Id(5), PROP_VERTEX_Y, 50.0)
            .create(6, TYPE_STROKE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(6), PROP_STROKE_THICKNESS, 8.0)
            .create(7, TYPE_SHADER_PAINT, Some(ObjectRef::Id(2)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_SHADER_PAINT_ASSET_ID, 502);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _stats = scene.draw(&mut renderer, &mut factory);

        let paint_idx = scene.resolve_ref(ObjectRef::Id(7)).expect("paint node");
        let paint_sid = crate::id::ShaderId(scene.tree.payload(paint_idx));
        assert_eq!(
            scene.shaders.shader(paint_sid).expect("paint").draw_count,
            1
        );
    }

    #[test]
    fn text_shader_paint_aggregate_64mib_budget_preflight_rejects_oversized_glyph_batch() {
        use crate::shader::{
            MAX_SHADER_AGGREGATE_TARGET_BYTES, PROP_SHADER_PAINT_ASSET_ID, TYPE_SHADER_PAINT,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_DECORATION_LINE, PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT,
            PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT, TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
            TYPE_TEXT_STYLE_DECORATION,
        };
        use nux_kernels::math::raw_path::RawPath;
        use nux_kernels::math::vec2d::Vec2D;
        use nux_kernels::text::text_engine::{
            Axis, Coord, Feature, Font, FontBase, FontRef, GlyphId, GlyphRun, LineMetrics,
            Paragraph, TextRun, Unichar,
        };
        use nux_render_api::{RecordingFactory, ShaderHookSurfaceState};
        use std::sync::Arc;

        struct BigGlyphFont {
            base: FontBase,
        }
        impl Font for BigGlyphFont {
            fn base(&self) -> &FontBase {
                &self.base
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn get_weight(&self) -> u16 {
                400
            }
            fn is_italic(&self) -> bool {
                false
            }
            fn features(&self) -> Vec<u32> {
                Vec::new()
            }
            fn has_glyph(&self, _value: Unichar) -> bool {
                true
            }
            fn codepoints(&self) -> Vec<Unichar> {
                Vec::new()
            }
            fn get_axis(&self, _index: u16) -> Axis {
                Axis {
                    tag: 0,
                    min: 0.0,
                    def: 0.0,
                    max: 0.0,
                }
            }
            fn get_axis_count(&self) -> u16 {
                0
            }
            fn get_axis_value(&self, _axis_tag: u32) -> f32 {
                0.0
            }
            fn get_feature_value(&self, _feature_tag: u32) -> u32 {
                0
            }
            fn with_options(&self, _coords: &[Coord], _features: &[Feature]) -> FontRef {
                Arc::new(Self {
                    base: FontBase::new(*self.base.line_metrics()),
                })
            }
            fn get_path(&self, _glyph: GlyphId) -> RawPath {
                let mut p = RawPath::default();
                p.move_to(0.0, -1.0);
                p.line_to(1.0, -1.0);
                p.line_to(1.0, 0.0);
                p.line_to(0.0, 0.0);
                p.close();
                p
            }
            fn on_shape_text(
                &self,
                text: &[Unichar],
                runs: &[TextRun],
                _text_direction_flag: i32,
            ) -> Vec<Paragraph> {
                let Some(first) = runs.first() else {
                    return Vec::new();
                };
                let mut gr = GlyphRun::new(text.len());
                gr.font = first.font.clone();
                gr.size = first.size;
                gr.line_height = first.line_height;
                gr.letter_spacing = first.letter_spacing;
                gr.style_id = first.style_id;
                let adv = first.size;
                let mut x = 0.0f32;
                gr.xpos[0] = 0.0;
                for (i, &cp) in text.iter().enumerate() {
                    gr.glyphs[i] = (cp as u16).max(1);
                    gr.text_indices[i] = i as u32;
                    gr.advances[i] = adv;
                    gr.offsets[i] = Vec2D::default();
                    x += adv;
                    gr.xpos[i + 1] = x;
                }
                vec![Paragraph {
                    runs: vec![gr],
                    level: 0,
                }]
            }
        }

        let font: FontRef = Arc::new(BigGlyphFont {
            base: FontBase::new(LineMetrics {
                ascent: -1.0,
                descent: 0.0,
                cap_height: 1.0,
                x_height: 0.7,
            }),
        });

        // Paint shader; 20 glyphs at 1000x1000 px * 4 bytes = 80_000_000 bytes > 64 MiB.
        let rstb_paint = build_minimal_rstb_with_nxif(2, false, false, false);
        let mut scene = Scene::with_size(24000.0, 2000.0);
        scene.set_default_font(font);
        scene
            .register_shader_asset(510, "shaders/feedback_text.wgsl", rstb_paint)
            .expect("register paint shader");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_TEXT_STYLE_FONT_SIZE, 1000.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(5, TYPE_TEXT_STYLE_DECORATION, Some(ObjectRef::Id(2)), None)
            .set_unsigned(ObjectRef::Id(5), PROP_TEXT_DECORATION_LINE, 3)
            .create(6, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(6), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(6), PROP_TEXT_RUN_TEXT, "01234567890123456789")
            .create(7, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_SHADER_PAINT_ASSET_ID, 510);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let text_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("text node");
        let text_id = TextId(scene.tree.payload(text_idx));
        let paint_idx = scene.resolve_ref(ObjectRef::Id(7)).expect("paint node");
        let paint_sid = crate::id::ShaderId(scene.tree.payload(paint_idx));

        // Seed stale glyph states to prove preflight rejection releases them.
        scene
            .shaders
            .shader_mut(paint_sid)
            .expect("paint")
            .glyph_states
            .resize_with(4, ShaderHookSurfaceState::default);

        // Preflight estimate sums across all 20 glyphs (80_000_000 bytes), and doubles
        // when feedback ping-pong targets are active (160_000_000 bytes).
        let huge_boxes = [[0.0, 0.0, 1000.0, 1000.0]; 20];
        let est = scene
            .shaders
            .estimate_glyph_batch_target_bytes(paint_sid, &huge_boxes)
            .expect("estimate");
        assert_eq!(est, 80_000_000);
        assert!(est > MAX_SHADER_AGGREGATE_TARGET_BYTES);
        scene.shaders.shader_mut(paint_sid).unwrap().has_feedback = true;
        assert_eq!(
            scene
                .shaders
                .estimate_glyph_batch_target_bytes(paint_sid, &huge_boxes),
            Some(160_000_000)
        );
        scene.shaders.shader_mut(paint_sid).unwrap().has_feedback = false;

        // Draw rejects the oversized batch before per-glyph execution, releases glyph_states,
        // records budget error, and falls back to normal text drawing.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let stats = scene.draw(&mut renderer, &mut factory);
        assert_eq!(stats.draw.texts_drawn, 1);
        let paint_entry = scene.shaders.shader(paint_sid).expect("paint");
        assert!(
            paint_entry
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("budget")),
            "expected budget error, got {:?}",
            paint_entry.last_error
        );
        assert!(
            paint_entry.glyph_states.is_empty(),
            "oversized glyph batch must clear retained glyph states"
        );

        // Verify authored underline + line-through decoration geometry is collected for ShaderPaint texts.
        let decos = scene.texts.collect_decoration_paths(text_id);
        assert_eq!(decos.len(), 1);
        assert!(!decos[0].raw_path.empty());

        // Emptying the text run must unconditionally trim retained glyph_states to 0.
        scene
            .shaders
            .shader_mut(paint_sid)
            .expect("paint")
            .glyph_states
            .resize_with(3, ShaderHookSurfaceState::default);
        let mut b2 = NxcbBuilder::new();
        b2.set_text(ObjectRef::Id(6), PROP_TEXT_RUN_TEXT, "");
        scene.apply_command_buffer(&b2.finish()).expect("clear");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert!(
            scene
                .shaders
                .shader(paint_sid)
                .expect("paint")
                .glyph_states
                .is_empty(),
            "empty text must trim retained glyph states to 0"
        );
    }

    #[test]
    fn shape_zero_width_stroke_and_non_paint_chained_pass_handled_cleanly() {
        use crate::shader::{
            PROP_SHADER_PAINT_ASSET_ID, PROP_SHADER_PASS_ASSET_ID, TYPE_SHADER_PAINT,
            TYPE_SHADER_PASS,
        };
        use crate::shape::{
            PROP_PATH_IS_CLOSED, PROP_STROKE_THICKNESS, PROP_VERTEX_X, PROP_VERTEX_Y,
            TYPE_POINTS_PATH, TYPE_SHAPE, TYPE_STRAIGHT_VERTEX, TYPE_STROKE,
        };
        use nux_render_api::RecordingFactory;

        let rstb_paint = build_minimal_rstb_with_nxif(2, false, false, false);
        let rstb_surface = build_minimal_rstb_with_nxif(0, false, false, false);
        let mut scene = Scene::with_size(200.0, 100.0);
        scene
            .register_shader_asset(520, "shaders/stroke_paint.wgsl", rstb_paint)
            .expect("register paint");
        scene
            .register_shader_asset(521, "shaders/surface_pass.wgsl", rstb_surface)
            .expect("register surface pass");

        // 1. Authored stroke with thickness == 0.0 must skip stroked ShaderPaint completely.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_POINTS_PATH, Some(ObjectRef::Id(2)), None)
            .set_bool(ObjectRef::Id(3), PROP_PATH_IS_CLOSED, false)
            .create(4, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(4), PROP_VERTEX_X, 10.0)
            .set_number(ObjectRef::Id(4), PROP_VERTEX_Y, 50.0)
            .create(5, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(5), PROP_VERTEX_X, 150.0)
            .set_number(ObjectRef::Id(5), PROP_VERTEX_Y, 50.0)
            .create(6, TYPE_STROKE, Some(ObjectRef::Id(2)), None)
            .set_number(ObjectRef::Id(6), PROP_STROKE_THICKNESS, 0.0)
            .create(7, TYPE_SHADER_PAINT, Some(ObjectRef::Id(2)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_SHADER_PAINT_ASSET_ID, 520);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);
        let paint_sid = crate::id::ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(7)).unwrap()),
        );
        assert_eq!(
            scene.shaders.shader(paint_sid).expect("paint").draw_count,
            0,
            "zero-width authored stroke must not draw with fallback thickness 2.0"
        );

        // 2. A stroked shape whose ShaderPaint has a non-Paint child ShaderPass must refuse
        //    to draw an unclipped full quad outside stroke coverage and report an error.
        let mut b2 = NxcbBuilder::new();
        b2.create(8, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(9, TYPE_SHAPE, Some(ObjectRef::Id(8)), None)
            .create(10, TYPE_POINTS_PATH, Some(ObjectRef::Id(9)), None)
            .set_bool(ObjectRef::Id(10), PROP_PATH_IS_CLOSED, false)
            .create(11, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(10)), None)
            .set_number(ObjectRef::Id(11), PROP_VERTEX_X, 10.0)
            .set_number(ObjectRef::Id(11), PROP_VERTEX_Y, 50.0)
            .create(12, TYPE_STRAIGHT_VERTEX, Some(ObjectRef::Id(10)), None)
            .set_number(ObjectRef::Id(12), PROP_VERTEX_X, 150.0)
            .set_number(ObjectRef::Id(12), PROP_VERTEX_Y, 50.0)
            .create(13, TYPE_STROKE, Some(ObjectRef::Id(9)), None)
            .set_number(ObjectRef::Id(13), PROP_STROKE_THICKNESS, 6.0)
            .create(14, TYPE_SHADER_PAINT, Some(ObjectRef::Id(9)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_SHADER_PAINT_ASSET_ID, 520)
            .create(15, TYPE_SHADER_PASS, Some(ObjectRef::Id(14)), None)
            .set_unsigned(ObjectRef::Id(15), PROP_SHADER_PASS_ASSET_ID, 521);
        scene.apply_command_buffer(&b2.finish()).expect("apply2");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        let paint2_sid = crate::id::ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(14)).unwrap()),
        );
        let paint_entry = scene.shaders.shader(paint2_sid).expect("paint2");
        assert!(
            paint_entry
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("non-paint")),
            "expected non-paint chained pass refusal, got {:?}",
            paint_entry.last_error
        );
    }

    #[test]
    fn text_shader_paint_separate_glyphs_splits_ligatures_and_invalidates_shaping() {
        use crate::shader::{
            PROP_SHADER_PAINT_ASSET_ID, PROP_SHADER_PASS_ASSET_ID, TYPE_SHADER_PAINT,
            TYPE_SHADER_PASS,
        };
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT, PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT,
            TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
        };
        use nux_kernels::math::raw_path::RawPath;
        use nux_kernels::math::vec2d::Vec2D;
        use nux_kernels::text::text_engine::{
            Axis, Coord, Feature, Font, FontBase, FontRef, GlyphId, GlyphRun, LineMetrics,
            Paragraph, TextRun, Unichar,
        };
        use nux_render_api::RecordingFactory;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        struct LigatureTestFont {
            base: FontBase,
            with_options_calls: Arc<AtomicUsize>,
        }
        impl Font for LigatureTestFont {
            fn base(&self) -> &FontBase {
                &self.base
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn get_weight(&self) -> u16 {
                400
            }
            fn is_italic(&self) -> bool {
                false
            }
            fn features(&self) -> Vec<u32> {
                Vec::new()
            }
            fn has_glyph(&self, _value: Unichar) -> bool {
                true
            }
            fn codepoints(&self) -> Vec<Unichar> {
                Vec::new()
            }
            fn get_axis(&self, _index: u16) -> Axis {
                Axis {
                    tag: 0,
                    min: 0.0,
                    def: 0.0,
                    max: 0.0,
                }
            }
            fn get_axis_count(&self) -> u16 {
                0
            }
            fn get_axis_value(&self, _axis_tag: u32) -> f32 {
                0.0
            }
            fn get_feature_value(&self, _feature_tag: u32) -> u32 {
                1
            }
            fn with_options(&self, _coords: &[Coord], _features: &[Feature]) -> FontRef {
                self.with_options_calls.fetch_add(1, Ordering::SeqCst);
                Arc::new(Self {
                    base: FontBase::new(*self.base.line_metrics()),
                    with_options_calls: Arc::clone(&self.with_options_calls),
                })
            }
            fn get_path(&self, _glyph: GlyphId) -> RawPath {
                let mut p = RawPath::default();
                p.move_to(0.0, -0.8);
                p.line_to(0.6, -0.8);
                p.line_to(0.6, 0.0);
                p.line_to(0.0, 0.0);
                p.close();
                p
            }
            fn on_shape_text(
                &self,
                text: &[Unichar],
                runs: &[TextRun],
                _text_direction_flag: i32,
            ) -> Vec<Paragraph> {
                let Some(run) = runs.first() else {
                    return Vec::new();
                };
                let adv = run.size * 0.6;
                let mut glyphs = Vec::new();
                let mut text_indices = Vec::new();
                let mut advances = Vec::new();
                let mut xpos = vec![0.0f32];
                let mut offsets = Vec::new();
                let mut x = 0.0f32;
                let mut i = 0usize;
                while i < text.len() {
                    if !run.disable_ligatures
                        && i + 1 < text.len()
                        && text[i] == u32::from('f')
                        && text[i + 1] == u32::from('i')
                    {
                        // Collapse "fi" into a single ligature glyph.
                        glyphs.push(999);
                        text_indices.push(i as u32);
                        advances.push(adv);
                        x += adv;
                        xpos.push(x);
                        offsets.push(Vec2D::default());
                        i += 2;
                    } else {
                        glyphs.push((text[i] as u16).max(1));
                        text_indices.push(i as u32);
                        advances.push(adv);
                        x += adv;
                        xpos.push(x);
                        offsets.push(Vec2D::default());
                        i += 1;
                    }
                }
                let mut gr = GlyphRun::from_arrays(glyphs, text_indices, advances, xpos, offsets);
                gr.font = run.font.clone();
                gr.size = run.size;
                gr.line_height = run.line_height;
                gr.letter_spacing = run.letter_spacing;
                gr.style_id = run.style_id;
                gr.disable_ligatures = run.disable_ligatures;
                vec![Paragraph {
                    runs: vec![gr],
                    level: 0,
                }]
            }
        }

        let build_paint_rstb = |separate_glyphs: bool| -> Vec<u8> {
            let mut rstb = build_minimal_rstb_with_nxif(2, false, false, false);
            // Byte offset inside RSTB: 1 envelope + 4 magic + 2 version + 1 variant_count
            // + 1 section_count + 1 tag + 2 len + 4 "NXIF" + 1 ver + 1 hook_kind + 1 geom = 19.
            if separate_glyphs {
                rstb[19] |= 1 << 5;
            }
            rstb
        };

        let with_options_calls = Arc::new(AtomicUsize::new(0));
        let font: FontRef = Arc::new(LigatureTestFont {
            base: FontBase::new(LineMetrics {
                ascent: -0.8,
                descent: 0.2,
                cap_height: 0.7,
                x_height: 0.5,
            }),
            with_options_calls: Arc::clone(&with_options_calls),
        });

        let mut scene = Scene::with_size(200.0, 100.0);
        scene.set_default_font(font);
        scene
            .register_shader_asset(601, "shaders/plain_paint.wgsl", build_paint_rstb(false))
            .expect("register non-glyph paint");
        scene
            .register_shader_asset(602, "shaders/per_glyph_paint.wgsl", build_paint_rstb(true))
            .expect("register per-glyph paint");

        // Text 1 owns Style 2; Text 10 shares Style 2 without any ShaderPaint.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(5, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(5), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(5), PROP_TEXT_RUN_TEXT, "fi")
            .create(10, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            .create(11, TYPE_TEXT_RUN, Some(ObjectRef::Id(10)), None)
            .set_id(ObjectRef::Id(11), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(11), PROP_TEXT_RUN_TEXT, "fi");
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);

        let text1_id = TextId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(1)).unwrap()),
        );
        let text10_id = TextId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(10)).unwrap()),
        );

        // 1. Plain texts retain the "fi" ligature as a single glyph.
        assert_eq!(scene.texts.collect_glyph_paint_items(text1_id).len(), 1);
        assert_eq!(scene.texts.collect_glyph_paint_items(text10_id).len(), 1);

        // 2. Attaching a ShaderPaint with separate_glyphs == false (even with a child ShaderPass
        //    whose asset has separate_glyphs == true, which text never runs) keeps ligatures intact.
        let mut b2 = NxcbBuilder::new();
        b2.create(12, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_SHADER_PAINT_ASSET_ID, 601)
            .create(13, TYPE_SHADER_PASS, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_SHADER_PASS_ASSET_ID, 602);
        scene
            .apply_command_buffer(&b2.finish())
            .expect("attach plain paint + child pass");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(scene.texts.collect_glyph_paint_items(text1_id).len(), 1);

        // 3. Switching the ShaderPaint to asset 602 (separate_glyphs == true) splits "fi" into 2
        //    glyphs on Text 1 without calling with_options (preserving host outlines) AND without
        //    splitting ligatures on Text 10 (which shares Style 2).
        let mut b3 = NxcbBuilder::new();
        b3.set_unsigned(ObjectRef::Id(12), PROP_SHADER_PAINT_ASSET_ID, 602);
        scene
            .apply_command_buffer(&b3.finish())
            .expect("switch to glyph paint");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        let split_items = scene.texts.collect_glyph_paint_items(text1_id);
        assert_eq!(split_items.len(), 2);
        assert_eq!(split_items[0].meta.glyph_index, 0);
        assert_eq!(split_items[1].meta.glyph_index, 1);
        assert_eq!(
            scene.texts.collect_glyph_paint_items(text10_id).len(),
            1,
            "unpainted Text sharing the same TextStyle must keep ligatures intact"
        );
        assert_eq!(
            with_options_calls.load(Ordering::SeqCst),
            0,
            "separate_glyphs must apply at shaping time without creating a font variant"
        );

        // 4. Dropping the ShaderPaint restores normal ligature shaping (1 glyph again).
        let mut b4 = NxcbBuilder::new();
        b4.drop_element(ObjectRef::Id(12));
        scene
            .apply_command_buffer(&b4.finish())
            .expect("drop paint");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(scene.texts.collect_glyph_paint_items(text1_id).len(), 1);

        // 5. Sleep/wake + late asset registration: sleeping ShaderPaint keeps ligatures intact,
        //    updating its asset to separate_glyphs=true while asleep stays 1 glyph, and waking it
        //    via set_sleep(false) resyncs and splits into 2 glyphs.
        let mut b5 = NxcbBuilder::new();
        b5.create(14, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(14), PROP_SHADER_PAINT_ASSET_ID, 601);
        scene
            .apply_command_buffer(&b5.finish())
            .expect("attach 601");
        assert!(scene.set_sleep(ObjectRef::Id(14), true));
        scene
            .register_shader_asset(601, "shaders/plain_paint.wgsl", build_paint_rstb(true))
            .expect("replace 601 while asleep");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            scene.texts.collect_glyph_paint_items(text1_id).len(),
            1,
            "sleeping ShaderPaint must not split ligatures"
        );
        assert!(scene.set_sleep(ObjectRef::Id(14), false));
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        assert_eq!(
            scene.texts.collect_glyph_paint_items(text1_id).len(),
            2,
            "waking ShaderPaint must resync separate_glyphs and split ligatures"
        );
    }

    #[test]
    fn text_ellipsis_in_multi_run_paragraph_assigns_consistent_truncated_run_metadata() {
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_HEIGHT, PROP_TEXT_OVERFLOW, PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT,
            PROP_TEXT_SIZING, PROP_TEXT_STYLE_FONT_SIZE, PROP_TEXT_WIDTH, PROP_TEXT_WRAP,
            TYPE_TEXT, TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
        };
        use nux_kernels::math::raw_path::RawPath;
        use nux_kernels::math::vec2d::Vec2D;
        use nux_kernels::text::text_engine::{
            Axis, Coord, Feature, Font, FontBase, FontRef, GlyphId, GlyphRun, LineMetrics,
            Paragraph, TextRun, Unichar,
        };
        use nux_render_api::RecordingFactory;
        use std::sync::Arc;

        struct MultiRunFixedFont {
            base: FontBase,
        }
        impl Font for MultiRunFixedFont {
            fn base(&self) -> &FontBase {
                &self.base
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn get_weight(&self) -> u16 {
                400
            }
            fn is_italic(&self) -> bool {
                false
            }
            fn features(&self) -> Vec<u32> {
                Vec::new()
            }
            fn has_glyph(&self, _value: Unichar) -> bool {
                true
            }
            fn codepoints(&self) -> Vec<Unichar> {
                Vec::new()
            }
            fn get_axis(&self, _index: u16) -> Axis {
                Axis {
                    tag: 0,
                    min: 0.0,
                    def: 0.0,
                    max: 0.0,
                }
            }
            fn get_axis_count(&self) -> u16 {
                0
            }
            fn get_axis_value(&self, _axis_tag: u32) -> f32 {
                0.0
            }
            fn get_feature_value(&self, _feature_tag: u32) -> u32 {
                0
            }
            fn with_options(&self, _coords: &[Coord], _features: &[Feature]) -> FontRef {
                Arc::new(Self {
                    base: FontBase::new(*self.base.line_metrics()),
                })
            }
            fn get_path(&self, _glyph: GlyphId) -> RawPath {
                let mut p = RawPath::default();
                p.move_to(0.0, -0.8);
                p.line_to(0.8, -0.8);
                p.line_to(0.8, 0.0);
                p.line_to(0.0, 0.0);
                p.close();
                p
            }
            fn on_shape_text(
                &self,
                text: &[Unichar],
                runs: &[TextRun],
                _text_direction_flag: i32,
            ) -> Vec<Paragraph> {
                let mut out_runs = Vec::new();
                let mut offset = 0usize;
                for run in runs {
                    let count = run.unichar_count as usize;
                    let end = (offset + count).min(text.len());
                    let slice = &text[offset..end];
                    let mut gr = GlyphRun::new(slice.len());
                    gr.font = run.font.clone();
                    gr.size = run.size;
                    gr.line_height = run.line_height;
                    gr.letter_spacing = run.letter_spacing;
                    gr.style_id = run.style_id;
                    let adv = run.size * 0.5; // 10px per glyph at size=20
                    let mut x = 0.0f32;
                    gr.xpos[0] = 0.0;
                    for (i, &cp) in slice.iter().enumerate() {
                        gr.glyphs[i] = (cp as u16).max(1);
                        gr.text_indices[i] = (offset + i) as u32;
                        gr.advances[i] = adv;
                        x += adv;
                        gr.xpos[i + 1] = x;
                        gr.offsets[i] = Vec2D::default();
                    }
                    out_runs.push(gr);
                    offset = end;
                }
                vec![Paragraph {
                    runs: out_runs,
                    level: 0,
                }]
            }
        }

        let font: FontRef = Arc::new(MultiRunFixedFont {
            base: FontBase::new(LineMetrics {
                ascent: -0.8,
                descent: 0.2,
                cap_height: 0.7,
                x_height: 0.5,
            }),
        });

        let mut scene = Scene::with_size(75.0, 100.0);
        scene.set_default_font(font);

        // Run 0: "AB" (style 0, width 20px, cp 0..2)
        // Run 1: "CDEFGHIJ" (style 1, width 80px, cp 2..10)
        // Fixed width = 75px, NoWrap, Ellipsis:
        // "AB" (20) + "CD" (20) + "..." (30) = 70 <= 75; 'E' overflows (80 > 75).
        // Truncates inside Run 1 -> all 3 ellipsis dots must receive run_index == 1 and style 1.
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            .set_unsigned(ObjectRef::Id(1), PROP_TEXT_SIZING, 2) // Fixed
            .set_number(ObjectRef::Id(1), PROP_TEXT_WIDTH, 75.0)
            .set_number(ObjectRef::Id(1), PROP_TEXT_HEIGHT, 30.0)
            .set_unsigned(ObjectRef::Id(1), PROP_TEXT_WRAP, 1) // NoWrap
            .set_unsigned(ObjectRef::Id(1), PROP_TEXT_OVERFLOW, 3) // Ellipsis
            .create(2, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(5, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(5), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(6, TYPE_FILL, Some(ObjectRef::Id(5)), None)
            .create(7, TYPE_SOLID_COLOR, Some(ObjectRef::Id(6)), None)
            .set_color(ObjectRef::Id(7), PROP_SOLID_COLOR_VALUE, 0xFF44_5566)
            .create(8, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(8), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(8), PROP_TEXT_RUN_TEXT, "AB")
            .create(9, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(9), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(5))
            .set_text(ObjectRef::Id(9), PROP_TEXT_RUN_TEXT, "CDEFGHIJ");
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = scene.draw(&mut renderer, &mut factory);

        let text_idx = scene.resolve_ref(ObjectRef::Id(1)).expect("text node");
        let text_id = TextId(scene.tree.payload(text_idx));
        let style0_id = crate::id::TextStyleId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).unwrap()),
        );
        let style1_id = crate::id::TextStyleId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(5)).unwrap()),
        );

        let items = scene.texts.collect_glyph_paint_items(text_id);
        assert_eq!(items.len(), 7, "expected A, B, C, D, ., ., .");
        assert_eq!(items[0].meta.run_index, 0);
        assert_eq!(items[1].meta.run_index, 0);
        assert_eq!(items[0].style_id, style0_id);
        assert_eq!(items[1].style_id, style0_id);
        for (i, item) in items[2..7].iter().enumerate() {
            assert_eq!(
                item.meta.run_index,
                1,
                "glyph {} (including ellipsis dots) must belong to truncated run 1, not run 0",
                i + 2
            );
            assert_eq!(
                item.style_id,
                style1_id,
                "glyph {} (including ellipsis dots) must preserve truncated run's style",
                i + 2
            );
        }

        // Also verify when Run 0 and Run 1 share the SAME TextStyle (style 0):
        // ellipsis dots must STILL resolve to run_index == 1 (not 0).
        let mut b2 = NxcbBuilder::new();
        b2.set_id(ObjectRef::Id(9), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2));
        scene
            .apply_command_buffer(&b2.finish())
            .expect("share style");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        let shared_items = scene.texts.collect_glyph_paint_items(text_id);
        assert_eq!(shared_items.len(), 7);
        assert_eq!(shared_items[0].meta.run_index, 0);
        assert_eq!(shared_items[1].meta.run_index, 0);
        for (i, item) in shared_items[2..7].iter().enumerate() {
            assert_eq!(
                item.meta.run_index,
                1,
                "shared-style ellipsis glyph {} must still resolve to run_index 1",
                i + 2
            );
            assert_eq!(item.style_id, style0_id);
        }

        // Verify synthetic ellipsis dots NEVER extend pressable hit boxes — neither onto
        // Run 0 (whose codepoints 0..4 previously collided with buffer-local 0, 1, 2!) nor
        // onto a completely hidden pressable Run 1.
        let mut b3 = NxcbBuilder::new();
        b3.set_text(ObjectRef::Id(8), PROP_TEXT_RUN_TEXT, "ABCD") // 40px (fits with 30px "...")
            .set_bool(ObjectRef::Id(8), crate::text::PROP_TEXT_RUN_PRESSABLE, true)
            .set_text(ObjectRef::Id(9), PROP_TEXT_RUN_TEXT, "EFGHIJ") // completely truncated
            .set_bool(ObjectRef::Id(9), crate::text::PROP_TEXT_RUN_PRESSABLE, true);
        scene
            .apply_command_buffer(&b3.finish())
            .expect("truncate pressable runs");
        scene.advance(0.0);
        let _ = scene.draw(&mut renderer, &mut factory);
        let hidden_press_items = scene.texts.collect_glyph_paint_items(text_id);
        assert_eq!(hidden_press_items.len(), 7, "expected A, B, C, D, ., ., .");
        let run0_idx = scene.resolve_ref(ObjectRef::Id(8)).expect("run 0 node");
        let run1_idx = scene.resolve_ref(ObjectRef::Id(9)).expect("run 1 node");
        let press_bounds = &scene
            .texts
            .text(text_id)
            .expect("text")
            .pressable_run_bounds;
        assert_eq!(
            press_bounds.len(),
            1,
            "only visible pressable run 0 must have a pressable hit box, got {press_bounds:?}"
        );
        assert_eq!(press_bounds[0].0, run0_idx);
        assert!(
            (press_bounds[0].1.max_x - 40.0).abs() < 1e-3,
            "ellipsis dots must not extend run 0 pressable max_x past 40.0, got {}",
            press_bounds[0].1.max_x
        );
        // Visible Run 0 glyph (x = 15, y = 10) IS clickable.
        assert_eq!(scene.hit_test(15.0, 10.0), Some(run0_idx));
        // Synthetic ellipsis dots (x = 55, y = 10) must NOT hit Run 0 OR hidden Run 1.
        assert_ne!(scene.hit_test(55.0, 10.0), Some(run0_idx));
        assert_ne!(scene.hit_test(55.0, 10.0), Some(run1_idx));
    }

    fn build_rstb_from_nxif_interface(iface: &nux_render_api::ShaderInterface) -> Vec<u8> {
        let nxif = nux_render_api::encode_shader_interface(iface).expect("encode NXIF");
        let mut out = vec![0u8];
        out.extend_from_slice(&nux_render_api::shader_asset::RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&nux_render_api::shader_asset::RSTB_VERSION.to_le_bytes());
        out.push(0); // variant_count
        out.push(1); // section_count
        out.push(nux_render_api::NUX_INTERFACE_SECTION);
        out.extend_from_slice(&(nxif.len() as u16).to_le_bytes());
        out.extend_from_slice(&nxif);
        out
    }

    #[test]
    fn shader_drawable_depth_property_and_budget_propagation() {
        use crate::shader::{
            PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_DRAWABLE_DEPTH,
            PROP_SHADER_DRAWABLE_GEOMETRY_KIND, PROP_SHADER_DRAWABLE_VERTEX_COUNT,
            TYPE_SHADER_DRAWABLE,
        };

        let mut scene = Scene::with_size(200.0, 100.0);
        let rstb = build_minimal_rstb_with_nxif(0, false, false, false);
        scene
            .register_shader_asset(500, "shaders/prism.wgsl", rstb)
            .expect("register prism");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 500)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_GEOMETRY_KIND, 2)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_VERTEX_COUNT, 36)
            .set_bool(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_DEPTH, true);
        scene
            .apply_command_buffer(&b.finish())
            .expect("create ShaderDrawable with depth=true");

        let node_idx = scene.resolve_ref(ObjectRef::Id(2)).expect("shader node");
        let sid = ShaderId(scene.tree.payload(node_idx));
        assert!(scene.shaders.shader(sid).expect("shader").depth);
        assert_eq!(
            scene.read_property(
                node_idx.0,
                PROP_SHADER_DRAWABLE_DEPTH,
                DriverPropertyKind::Bool
            ),
            Some(OwnedPropertyValue::Bool(true))
        );

        // 200x100 color (80_000 bytes) + depth32float (80_000 bytes) = 160_000 bytes.
        assert_eq!(
            scene
                .shaders
                .estimate_total_target_bytes(sid, 200.0, 100.0, None),
            Some(160_000)
        );

        // Toggling depth back to false via host driver shrinks budget to color-only (80_000 bytes).
        assert!(scene.set_driver_bool(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_DEPTH, false));
        assert!(!scene.shaders.shader(sid).expect("shader").depth);
        assert_eq!(
            scene.read_property(
                node_idx.0,
                PROP_SHADER_DRAWABLE_DEPTH,
                DriverPropertyKind::Bool
            ),
            Some(OwnedPropertyValue::Bool(false))
        );
        assert_eq!(
            scene
                .shaders
                .estimate_total_target_bytes(sid, 200.0, 100.0, None),
            Some(80_000)
        );
    }

    #[test]
    fn multipass_nxif_dag_budget_feedback_and_sleep_release() {
        use crate::shader::{
            PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_EFFECT_ASSET_ID, TYPE_SHADER_DRAWABLE,
            TYPE_SHADER_EFFECT,
        };
        use nux_render_api::{
            NUX_PASS_INPUT_LAYER, NUX_PASS_INPUT_PREV, ShaderGeometryKind, ShaderHookKind,
            ShaderInterface, ShaderPassSpec, ShaderReadFlags,
        };

        let mut scene = Scene::with_size(400.0, 400.0);

        // Multi-pass bloom DAG with a dead 2x pass that also reads nux_prev.
        let bloom_iface = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::LayerEffect,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags {
                uses_layer: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "extract".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_extract".to_owned(),
                    reads: vec![NUX_PASS_INPUT_LAYER.to_owned()],
                },
                ShaderPassSpec {
                    name: "dead_debug".to_owned(),
                    scale: 2.0,
                    entry_point: "fs_dead".to_owned(),
                    reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
                },
                ShaderPassSpec {
                    name: "blur_h".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_blur_h".to_owned(),
                    reads: vec!["extract".to_owned()],
                },
                ShaderPassSpec {
                    name: "blur_v".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_blur_v".to_owned(),
                    reads: vec!["blur_h".to_owned()],
                },
                ShaderPassSpec {
                    name: "composite".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_composite".to_owned(),
                    reads: vec![NUX_PASS_INPUT_LAYER.to_owned(), "blur_v".to_owned()],
                },
            ],
        };
        let bloom_rstb = build_rstb_from_nxif_interface(&bloom_iface);
        let registered = scene
            .register_shader_asset(600, "shaders/bloom.wgsl", bloom_rstb)
            .expect("register multipass bloom");
        assert_eq!(registered.passes.len(), 5);
        assert!(
            !registered.effective_uses_prev(),
            "unreachable dead_debug reading nux_prev must be pruned"
        );

        // Feedback multi-pass DAG where a reachable pass reads nux_prev.
        let trail_iface = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "sim".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_sim".to_owned(),
                    reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
                },
                ShaderPassSpec {
                    name: "present".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_present".to_owned(),
                    reads: vec!["sim".to_owned()],
                },
            ],
        };
        let trail_rstb = build_rstb_from_nxif_interface(&trail_iface);
        let trail_reg = scene
            .register_shader_asset(601, "shaders/trail.wgsl", trail_rstb)
            .expect("register multipass trail");
        assert!(trail_reg.effective_uses_prev());

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_EFFECT_ASSET_ID, 600)
            .create(3, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_DRAWABLE_ASSET_ID, 600);
        scene
            .apply_command_buffer(&b.finish())
            .expect("apply multipass scene");

        let fx_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).unwrap()),
        );
        let surf_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(3)).unwrap()),
        );

        // Static bloom DAG (dead_debug pruned) must NOT owe time on advance.
        let adv_static = scene.advance(0.016);
        assert!(!adv_static.shader.needs_redraw);
        assert!(!adv_static.owes_time);

        // Budget for 400x400 bloom DAG (excluding dead_debug):
        // extract (400^2*4) + blur_h (200^2*4) + blur_v (200^2*4) + composite (400^2*4)
        // = 640_000 + 160_000 + 160_000 + 640_000 = 1_600_000 bytes.
        assert_eq!(
            scene
                .shaders
                .estimate_total_target_bytes(surf_sid, 400.0, 400.0, None),
            Some(1_600_000)
        );
        // Over-64MiB draw on 4096x4096 is rejected cleanly by budget preflight.
        assert!(
            scene
                .shaders
                .estimate_total_target_bytes(surf_sid, 4096.0, 4096.0, None)
                .unwrap()
                > crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES
        );

        // Switch surface to feedback trail DAG (601): reachable pass reads nux_prev -> owes time!
        let mut b2 = NxcbBuilder::new();
        b2.set_unsigned(ObjectRef::Id(3), PROP_SHADER_DRAWABLE_ASSET_ID, 601);
        scene
            .apply_command_buffer(&b2.finish())
            .expect("switch to trail");
        let adv_fb = scene.advance(0.016);
        assert!(adv_fb.shader.needs_redraw);
        assert!(adv_fb.owes_time);

        // Seed cached offscreen targets (effect_canvas, pass_states, glyph_states) on the
        // ShaderEffect, then Sleep Box 1 via CommandRecord::Sleep: all offscreen targets must
        // be released and the shader marked dirty for wake-up!
        struct DummyImage(nux_render_api::RenderImageSizeState);
        impl nux_render_api::RenderImage for DummyImage {
            fn width(&self) -> u32 {
                128
            }
            fn height(&self) -> u32 {
                128
            }
            fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
                &self.0
            }
            fn as_any(&self) -> &(dyn std::any::Any + 'static) {
                self
            }
            fn retain_image(&self) -> std::rc::Rc<dyn nux_render_api::RenderImage> {
                std::rc::Rc::new(Self(nux_render_api::RenderImageSizeState::default()))
            }
            fn image_identity(&self) -> usize {
                self as *const Self as usize
            }
        }
        struct DummyCanvas;
        impl nux_render_api::RenderCanvas for DummyCanvas {
            fn width(&self) -> u32 {
                128
            }
            fn height(&self) -> u32 {
                128
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> std::rc::Rc<dyn nux_render_api::RenderImage> {
                std::rc::Rc::new(DummyImage(nux_render_api::RenderImageSizeState::default()))
            }
            fn begin_frame_with_mode(
                &mut self,
                _clear_color: nux_render_api::ColorInt,
                _mode: nux_render_api::RenderCanvasFrameMode,
            ) -> Result<Box<dyn nux_render_api::RenderCanvasFrame>, nux_render_api::RenderCanvasError>
            {
                Err(nux_render_api::RenderCanvasError::unsupported())
            }
        }
        {
            let fx_entry = scene.shaders.shader_mut(fx_sid).unwrap();
            fx_entry.effect_canvas = Some(std::rc::Rc::new(std::cell::RefCell::new(Box::new(
                DummyCanvas,
            )
                as Box<dyn nux_render_api::RenderCanvas>)));
            fx_entry
                .pass_states
                .insert(0, nux_render_api::ShaderHookSurfaceState::default());
            fx_entry
                .glyph_states
                .push(nux_render_api::ShaderHookSurfaceState::default());
            fx_entry.dirty = false;
        }
        assert!(
            scene
                .shaders
                .shader(fx_sid)
                .unwrap()
                .effect_canvas
                .is_some()
        );
        assert!(!scene.shaders.shader(fx_sid).unwrap().pass_states.is_empty());
        assert!(
            !scene
                .shaders
                .shader(fx_sid)
                .unwrap()
                .glyph_states
                .is_empty()
        );

        let mut sleep_cmd = NxcbBuilder::new();
        sleep_cmd.sleep(true, &[ObjectRef::Id(1)]);
        scene
            .apply_command_buffer(&sleep_cmd.finish())
            .expect("sleep box 1");
        let fx_after = scene.shaders.shader(fx_sid).unwrap();
        assert!(
            fx_after.effect_canvas.is_none(),
            "Sleep must release cached effect_canvas GPU targets"
        );
        assert!(
            fx_after.pass_states.is_empty(),
            "Sleep must release cached multi-pass targets"
        );
        assert!(
            fx_after.glyph_states.is_empty(),
            "Sleep must release cached glyph targets"
        );
        assert!(
            fx_after.dirty,
            "Sleep release must mark shader dirty so wake-up re-renders"
        );

        // While asleep, feedback trail shader must NOT owe time.
        let adv_asleep = scene.advance(0.016);
        assert!(!adv_asleep.shader.needs_redraw);
        assert!(!adv_asleep.owes_time);
    }

    #[test]
    fn motion_table_animates_shader_inputs_effects_paints_and_model3d() {
        use crate::model3d::{
            PROP_MODEL3D_ANIMATION_TIME, PROP_MODEL3D_ASSET_ID, PROP_MODEL3D_AUTO_ROTATE_SPEED,
            PROP_MODEL3D_DISTANCE, PROP_MODEL3D_EXPOSURE, PROP_MODEL3D_FOV, PROP_MODEL3D_PAUSED,
            PROP_MODEL3D_PITCH, PROP_MODEL3D_YAW, TYPE_MODEL3D,
        };
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_BOOL_VALUE, PROP_KEYFRAME_COLOR_VALUE, PROP_KEYFRAME_DOUBLE_VALUE,
            PROP_KEYFRAME_FRAME, PROP_KEYFRAME_INTERP_TYPE, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_KEY, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_BOOL,
            TYPE_KEYFRAME_COLOR, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
            TYPE_PROPERTY_TRANSITION,
        };
        use crate::shader::{
            PROP_COMPONENT_NAME, PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_DRAWABLE_PAUSED,
            PROP_SHADER_DRAWABLE_TIME_SCALE, PROP_SHADER_EFFECT_ASSET_ID,
            PROP_SHADER_EFFECT_ENABLED, PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET,
            PROP_SHADER_EFFECT_RESOLUTION_SCALE, PROP_SHADER_EFFECT_TIME_SCALE,
            PROP_SHADER_INPUT_BOOL_VALUE, PROP_SHADER_INPUT_COLOR_VALUE,
            PROP_SHADER_INPUT_FLOAT_VALUE, PROP_SHADER_INPUT_INT_VALUE, PROP_SHADER_INPUT_VEC2_X,
            PROP_SHADER_INPUT_VEC2_Y, PROP_SHADER_INPUT_VEC3_Z, PROP_SHADER_INPUT_VEC4_W,
            PROP_SHADER_PAINT_ASSET_ID, PROP_SHADER_PAINT_OPACITY, PROP_SHADER_PAINT_PAUSED,
            PROP_SHADER_PAINT_TIME_SCALE, TYPE_SHADER_DRAWABLE, TYPE_SHADER_EFFECT,
            TYPE_SHADER_INPUT_BOOL, TYPE_SHADER_INPUT_COLOR, TYPE_SHADER_INPUT_FLOAT,
            TYPE_SHADER_INPUT_INT, TYPE_SHADER_INPUT_VEC2, TYPE_SHADER_INPUT_VEC3,
            TYPE_SHADER_INPUT_VEC4, TYPE_SHADER_PAINT,
        };
        use nux_render_api::{
            ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderReadFlags, UniformField,
            UniformFieldKind,
        };

        let mut scene = Scene::with_size(320.0, 240.0);

        // Register a static shader interface with float, vec2, vec3, vec4, color, bool, int fields.
        let iface = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 96,
            fields: vec![
                UniformField {
                    name: "intensity".to_owned(),
                    kind: UniformFieldKind::F32,
                    byte_offset: 0,
                    byte_size: 4,
                    default: Some([0.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "offset".to_owned(),
                    kind: UniformFieldKind::Vec2,
                    byte_offset: 8,
                    byte_size: 8,
                    default: Some([0.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "dir".to_owned(),
                    kind: UniformFieldKind::Vec3,
                    byte_offset: 16,
                    byte_size: 12,
                    default: Some([0.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "rect".to_owned(),
                    kind: UniformFieldKind::Vec4,
                    byte_offset: 32,
                    byte_size: 16,
                    default: Some([0.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "tint".to_owned(),
                    kind: UniformFieldKind::Color,
                    byte_offset: 48,
                    byte_size: 16,
                    default: Some([1.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "active".to_owned(),
                    kind: UniformFieldKind::Bool,
                    byte_offset: 64,
                    byte_size: 4,
                    default: Some([0.0; 4]),
                    range: None,
                },
                UniformField {
                    name: "steps".to_owned(),
                    kind: UniformFieldKind::I32,
                    byte_offset: 68,
                    byte_size: 4,
                    default: Some([0.0; 4]),
                    range: None,
                },
            ],
            textures: Vec::new(),
            passes: Vec::new(),
        };
        scene
            .register_shader_asset(
                700,
                "shaders/motion.wgsl",
                build_rstb_from_nxif_interface(&iface),
            )
            .expect("register motion shader");
        scene
            .register_shader_asset(
                701,
                "shaders/effect.wgsl",
                build_minimal_rstb_with_nxif(1, false, false, true),
            )
            .expect("register effect");
        scene
            .register_shader_asset(
                702,
                "shaders/paint.wgsl",
                build_minimal_rstb_with_nxif(2, false, false, false),
            )
            .expect("register paint");
        scene
            .register_shader_asset(
                703,
                "shaders/time.wgsl",
                build_minimal_rstb_with_nxif(0, true, false, false),
            )
            .expect("register time shader");
        scene
            .register_model3d_asset(800, "models/tri.glb", &build_minimal_glb_triangle())
            .expect("register glb");

        // Build scene tree:
        // 1: Box
        // 2: ShaderDrawable (700)
        // 3..=9: ShaderInputFloat, Vec2, Vec3, Vec4, Color, Bool, Int
        // 10: ShaderEffect (701)
        // 11: ShaderPaint (702)
        // 12: Model3d (800)
        // 13: ShaderDrawable (703, uses_time=true, initially paused=true)
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 700)
            .create(3, TYPE_SHADER_INPUT_FLOAT, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "intensity")
            .create(4, TYPE_SHADER_INPUT_VEC2, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "offset")
            .create(5, TYPE_SHADER_INPUT_VEC3, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "dir")
            .create(6, TYPE_SHADER_INPUT_VEC4, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "rect")
            .create(7, TYPE_SHADER_INPUT_COLOR, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(7), PROP_COMPONENT_NAME, "tint")
            .create(8, TYPE_SHADER_INPUT_BOOL, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(8), PROP_COMPONENT_NAME, "active")
            .create(9, TYPE_SHADER_INPUT_INT, Some(ObjectRef::Id(2)), None)
            .set_text(ObjectRef::Id(9), PROP_COMPONENT_NAME, "steps")
            .create(10, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(10), PROP_SHADER_EFFECT_ASSET_ID, 701)
            .create(11, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_SHADER_PAINT_ASSET_ID, 702)
            .create(12, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_MODEL3D_ASSET_ID, 800)
            .create(13, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_SHADER_DRAWABLE_ASSET_ID, 703)
            .set_bool(ObjectRef::Id(13), PROP_SHADER_DRAWABLE_PAUSED, true);

        // Helper to append a 2-keyframe linear double track on a keyed object.
        let mut next_id = 100u64;
        let mut alloc = || {
            let id = next_id;
            next_id += 1;
            id
        };
        let anim_id = alloc();
        b.create(anim_id, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(anim_id), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(anim_id), PROP_ANIM_DURATION, 60);

        let add_double_track = |b: &mut NxcbBuilder,
                                alloc: &mut dyn FnMut() -> u64,
                                ko_id: u64,
                                prop_key: u16,
                                start: f32,
                                end: f32| {
            let kp = alloc();
            let k0 = alloc();
            let k1 = alloc();
            b.create(kp, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(ko_id)), None)
                .set_unsigned(
                    ObjectRef::Id(kp),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(prop_key),
                )
                .create(k0, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(kp)), None)
                .set_unsigned(ObjectRef::Id(k0), PROP_KEYFRAME_FRAME, 0)
                .set_unsigned(ObjectRef::Id(k0), PROP_KEYFRAME_INTERP_TYPE, 1)
                .set_number(ObjectRef::Id(k0), PROP_KEYFRAME_DOUBLE_VALUE, start)
                .create(k1, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(kp)), None)
                .set_unsigned(ObjectRef::Id(k1), PROP_KEYFRAME_FRAME, 60)
                .set_unsigned(ObjectRef::Id(k1), PROP_KEYFRAME_INTERP_TYPE, 1)
                .set_number(ObjectRef::Id(k1), PROP_KEYFRAME_DOUBLE_VALUE, end);
        };
        let add_bool_track = |b: &mut NxcbBuilder,
                              alloc: &mut dyn FnMut() -> u64,
                              ko_id: u64,
                              prop_key: u16,
                              f0: u32,
                              v0: bool,
                              f1: u32,
                              v1: bool| {
            let kp = alloc();
            let k0 = alloc();
            let k1 = alloc();
            b.create(kp, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(ko_id)), None)
                .set_unsigned(
                    ObjectRef::Id(kp),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(prop_key),
                )
                .create(k0, TYPE_KEYFRAME_BOOL, Some(ObjectRef::Id(kp)), None)
                .set_unsigned(ObjectRef::Id(k0), PROP_KEYFRAME_FRAME, f0)
                .set_bool(ObjectRef::Id(k0), PROP_KEYFRAME_BOOL_VALUE, v0)
                .create(k1, TYPE_KEYFRAME_BOOL, Some(ObjectRef::Id(kp)), None)
                .set_unsigned(ObjectRef::Id(k1), PROP_KEYFRAME_FRAME, f1)
                .set_bool(ObjectRef::Id(k1), PROP_KEYFRAME_BOOL_VALUE, v1);
        };

        // Target slot mapping:
        // 0 -> ShaderDrawable (2)
        // 1 -> ShaderInputFloat (3)
        // 2 -> ShaderInputVec2 (4)
        // 3 -> ShaderInputVec3 (5)
        // 4 -> ShaderInputVec4 (6)
        // 5 -> ShaderInputColor (7)
        // 6 -> ShaderInputBool (8)
        // 7 -> ShaderInputInt (9)
        // 8 -> ShaderEffect (10)
        // 9 -> ShaderPaint (11)
        // 10 -> Model3d (12)
        // 11 -> time ShaderDrawable (13)

        // Slot 0: ShaderDrawable (opacity, time_scale, paused)
        let ko0 = alloc();
        b.create(ko0, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko0), PROP_KEYED_OBJECT_ID, 0);
        add_double_track(&mut b, &mut alloc, ko0, PROP_OPACITY, 0.2, 1.0);
        add_double_track(
            &mut b,
            &mut alloc,
            ko0,
            PROP_SHADER_DRAWABLE_TIME_SCALE,
            1.0,
            3.0,
        );
        add_bool_track(
            &mut b,
            &mut alloc,
            ko0,
            PROP_SHADER_DRAWABLE_PAUSED,
            0,
            false,
            30,
            true,
        );

        // Slot 1: ShaderInputFloat
        let ko1 = alloc();
        b.create(ko1, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko1), PROP_KEYED_OBJECT_ID, 1);
        add_double_track(
            &mut b,
            &mut alloc,
            ko1,
            PROP_SHADER_INPUT_FLOAT_VALUE,
            0.0,
            1.0,
        );

        // Slot 2: ShaderInputVec2
        let ko2 = alloc();
        b.create(ko2, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko2), PROP_KEYED_OBJECT_ID, 2);
        add_double_track(&mut b, &mut alloc, ko2, PROP_SHADER_INPUT_VEC2_X, 0.0, 10.0);
        add_double_track(&mut b, &mut alloc, ko2, PROP_SHADER_INPUT_VEC2_Y, 2.0, 6.0);

        // Slot 3: ShaderInputVec3
        let ko3 = alloc();
        b.create(ko3, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko3), PROP_KEYED_OBJECT_ID, 3);
        add_double_track(&mut b, &mut alloc, ko3, PROP_SHADER_INPUT_VEC3_Z, 0.0, 4.0);

        // Slot 4: ShaderInputVec4
        let ko4 = alloc();
        b.create(ko4, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko4), PROP_KEYED_OBJECT_ID, 4);
        add_double_track(&mut b, &mut alloc, ko4, PROP_SHADER_INPUT_VEC4_W, 1.0, 5.0);

        // Slot 5: ShaderInputColor (interpolates blue 0xFF00_00FF -> red 0xFFFF_0000)
        let ko5 = alloc();
        let kp_col = alloc();
        let kc0 = alloc();
        let kc1 = alloc();
        b.create(ko5, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko5), PROP_KEYED_OBJECT_ID, 5)
            .create(kp_col, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(ko5)), None)
            .set_unsigned(
                ObjectRef::Id(kp_col),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_SHADER_INPUT_COLOR_VALUE),
            )
            .create(kc0, TYPE_KEYFRAME_COLOR, Some(ObjectRef::Id(kp_col)), None)
            .set_unsigned(ObjectRef::Id(kc0), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(kc0), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_color(ObjectRef::Id(kc0), PROP_KEYFRAME_COLOR_VALUE, 0xFF00_00FF)
            .create(kc1, TYPE_KEYFRAME_COLOR, Some(ObjectRef::Id(kp_col)), None)
            .set_unsigned(ObjectRef::Id(kc1), PROP_KEYFRAME_FRAME, 60)
            .set_unsigned(ObjectRef::Id(kc1), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_color(ObjectRef::Id(kc1), PROP_KEYFRAME_COLOR_VALUE, 0xFFFF_0000);

        // Slot 6: ShaderInputBool
        let ko6 = alloc();
        b.create(ko6, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko6), PROP_KEYED_OBJECT_ID, 6);
        add_bool_track(
            &mut b,
            &mut alloc,
            ko6,
            PROP_SHADER_INPUT_BOOL_VALUE,
            0,
            false,
            30,
            true,
        );

        // Slot 7: ShaderInputInt
        let ko7 = alloc();
        b.create(ko7, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko7), PROP_KEYED_OBJECT_ID, 7);
        add_double_track(
            &mut b,
            &mut alloc,
            ko7,
            PROP_SHADER_INPUT_INT_VALUE,
            0.0,
            10.0,
        );

        // Slot 8: ShaderEffect (max_sample_offset, time_scale, resolution_scale, enabled)
        let ko8 = alloc();
        b.create(ko8, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko8), PROP_KEYED_OBJECT_ID, 8);
        add_double_track(
            &mut b,
            &mut alloc,
            ko8,
            PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET,
            0.0,
            24.0,
        );
        add_double_track(
            &mut b,
            &mut alloc,
            ko8,
            PROP_SHADER_EFFECT_TIME_SCALE,
            1.0,
            2.0,
        );
        add_double_track(
            &mut b,
            &mut alloc,
            ko8,
            PROP_SHADER_EFFECT_RESOLUTION_SCALE,
            0.5,
            1.5,
        );
        add_bool_track(
            &mut b,
            &mut alloc,
            ko8,
            PROP_SHADER_EFFECT_ENABLED,
            0,
            true,
            60,
            false,
        );

        // Slot 9: ShaderPaint (opacity, time_scale, paused)
        let ko9 = alloc();
        b.create(ko9, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko9), PROP_KEYED_OBJECT_ID, 9);
        add_double_track(&mut b, &mut alloc, ko9, PROP_SHADER_PAINT_OPACITY, 0.0, 1.0);
        add_double_track(
            &mut b,
            &mut alloc,
            ko9,
            PROP_SHADER_PAINT_TIME_SCALE,
            0.5,
            2.5,
        );
        add_bool_track(
            &mut b,
            &mut alloc,
            ko9,
            PROP_SHADER_PAINT_PAUSED,
            0,
            false,
            30,
            true,
        );

        // Slot 10: Model3d (yaw, pitch, distance, fov, auto_rotate_speed, exposure, animation_time, paused)
        let ko10 = alloc();
        b.create(ko10, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko10), PROP_KEYED_OBJECT_ID, 10);
        add_double_track(&mut b, &mut alloc, ko10, PROP_MODEL3D_YAW, 0.0, 180.0);
        add_double_track(&mut b, &mut alloc, ko10, PROP_MODEL3D_PITCH, -20.0, 40.0);
        add_double_track(&mut b, &mut alloc, ko10, PROP_MODEL3D_DISTANCE, 2.0, 6.0);
        add_double_track(&mut b, &mut alloc, ko10, PROP_MODEL3D_FOV, 30.0, 60.0);
        add_double_track(
            &mut b,
            &mut alloc,
            ko10,
            PROP_MODEL3D_AUTO_ROTATE_SPEED,
            0.0,
            0.0,
        );
        add_double_track(&mut b, &mut alloc, ko10, PROP_MODEL3D_EXPOSURE, 1.0, 3.0);
        add_double_track(
            &mut b,
            &mut alloc,
            ko10,
            PROP_MODEL3D_ANIMATION_TIME,
            0.0,
            2.0,
        );
        add_bool_track(
            &mut b,
            &mut alloc,
            ko10,
            PROP_MODEL3D_PAUSED,
            0,
            true,
            30,
            false,
        );

        // Slot 11: unpauses time-driven ShaderDrawable on the final frame (60)
        let ko11 = alloc();
        b.create(ko11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(anim_id)), None)
            .set_unsigned(ObjectRef::Id(ko11), PROP_KEYED_OBJECT_ID, 11);
        add_bool_track(
            &mut b,
            &mut alloc,
            ko11,
            PROP_SHADER_DRAWABLE_PAUSED,
            0,
            true,
            60,
            false,
        );

        let motion_id = alloc();
        b.play(
            motion_id,
            ObjectRef::Id(anim_id),
            &[
                Some(ObjectRef::Id(2)),
                Some(ObjectRef::Id(3)),
                Some(ObjectRef::Id(4)),
                Some(ObjectRef::Id(5)),
                Some(ObjectRef::Id(6)),
                Some(ObjectRef::Id(7)),
                Some(ObjectRef::Id(8)),
                Some(ObjectRef::Id(9)),
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(11)),
                Some(ObjectRef::Id(12)),
                Some(ObjectRef::Id(13)),
            ],
        );

        scene
            .apply_command_buffer(&b.finish())
            .expect("apply motion tracks batch");

        let surf_node = scene.resolve_ref(ObjectRef::Id(2)).unwrap();
        let surf_sid = ShaderId(scene.tree.payload(surf_node));
        let fx_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(10)).unwrap()),
        );
        let paint_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(11)).unwrap()),
        );
        let model_id = Model3dId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
        );

        // Clear dirty flags and capture initial revision + camera matrix before advancing.
        scene.shaders.shader_mut(surf_sid).unwrap().dirty = false;
        scene.shaders.shader_mut(fx_sid).unwrap().dirty = false;
        scene.shaders.shader_mut(paint_sid).unwrap().dirty = false;
        scene.models.model_mut(model_id).unwrap().dirty = false;
        let rev_before = scene.revision();
        let cam_before = nux_model3d::bake::orbit_camera_matrices(0.0, -20.0, 2.0, 30.0, 1.0);

        // Advance to midpoint (t = 0.5s, frame 30).
        let adv_mid = scene.advance(0.5);
        assert!(adv_mid.motion.writes_emitted > 0);
        assert!(adv_mid.owes_time);
        assert!(
            scene.revision() > rev_before,
            "MotionTable writes to shader/Model3d must bump scene.revision()"
        );
        assert!(scene.shaders.shader(surf_sid).unwrap().dirty);
        assert!(scene.shaders.shader(fx_sid).unwrap().dirty);
        assert!(scene.shaders.shader(paint_sid).unwrap().dirty);
        assert!(scene.models.model(model_id).unwrap().dirty);

        // Verify packed UBO reflects midpoint animated ShaderInput* values!
        let (_, ubo) = scene
            .shaders
            .pack_frame_and_inputs(surf_sid, 320.0, 240.0)
            .expect("pack UBO");
        let read_f32 = |off: usize| f32::from_le_bytes(ubo[off..off + 4].try_into().unwrap());
        let read_u32 = |off: usize| u32::from_le_bytes(ubo[off..off + 4].try_into().unwrap());
        let read_i32 = |off: usize| i32::from_le_bytes(ubo[off..off + 4].try_into().unwrap());
        assert!(
            (read_f32(0) - 0.5).abs() < 1e-4,
            "intensity={}",
            read_f32(0)
        );
        assert!((read_f32(8) - 5.0).abs() < 1e-4, "offset.x={}", read_f32(8));
        assert!(
            (read_f32(12) - 4.0).abs() < 1e-4,
            "offset.y={}",
            read_f32(12)
        );
        assert!((read_f32(24) - 2.0).abs() < 1e-4, "dir.z={}", read_f32(24));
        assert!((read_f32(44) - 3.0).abs() < 1e-4, "rect.w={}", read_f32(44));
        // Color interpolation midpoint between 0xFF00_00FF and 0xFFFF_0000 -> r ~ 128/255, g = 0, b ~ 128/255, a = 1
        assert!(
            (read_f32(48) - (128.0 / 255.0)).abs() < 1e-2,
            "tint.r={}",
            read_f32(48)
        );
        assert!(read_f32(52).abs() < 1e-4, "tint.g={}", read_f32(52));
        assert!(
            (read_f32(56) - (128.0 / 255.0)).abs() < 1e-2,
            "tint.b={}",
            read_f32(56)
        );
        assert!((read_f32(60) - 1.0).abs() < 1e-4, "tint.a={}", read_f32(60));
        assert_eq!(read_u32(64), 1, "active bool must flip true at frame 30");
        assert_eq!(read_i32(68), 5, "steps int must reach 5 at midpoint");

        // Verify ShaderDrawable, ShaderEffect, ShaderPaint animated fields!
        assert!((scene.transforms.opacity[surf_node.as_usize()] - 0.6).abs() < 1e-4);
        assert!((scene.shaders.shader(surf_sid).unwrap().time_scale - 2.0).abs() < 1e-4);
        assert!(scene.shaders.shader(surf_sid).unwrap().paused);

        let fx = scene.shaders.shader(fx_sid).unwrap();
        assert!((fx.max_sample_offset - 12.0).abs() < 1e-4);
        assert!((fx.time_scale - 1.5).abs() < 1e-4);
        assert!((fx.resolution_scale - 1.0).abs() < 1e-4);
        assert!(fx.enabled);

        let paint = scene.shaders.shader(paint_sid).unwrap();
        assert!((paint.opacity - 0.5).abs() < 1e-4);
        assert!((paint.time_scale - 1.5).abs() < 1e-4);
        assert!(paint.paused);

        // Verify Model3d animated pose & camera matrices!
        let m = scene.models.model(model_id).unwrap();
        assert!((m.yaw - 90.0).abs() < 1e-3);
        assert!((m.pitch - 10.0).abs() < 1e-3);
        assert!((m.distance - 4.0).abs() < 1e-3);
        assert!((m.fov - 45.0).abs() < 1e-3);
        assert!((m.exposure - 2.0).abs() < 1e-3);
        assert!((m.animation_time - 1.0).abs() < 1e-3);
        assert!(!m.paused);
        let cam_mid =
            nux_model3d::bake::orbit_camera_matrices(m.yaw, m.pitch, m.distance, m.fov, 1.0);
        assert_ne!(
            cam_mid.0, cam_before.0,
            "animated yaw/pitch/distance must move camera"
        );

        // Advance to end (t = 1.0s, frame 60): unpausing time ShaderDrawable (13) on the
        // final frame must keep `owes_time == true` cleanly!
        let adv_end = scene.advance(0.5);
        assert!(!scene.shaders.shader(fx_sid).unwrap().enabled);
        assert!(
            adv_end.shader.needs_redraw && adv_end.owes_time,
            "unpausing uses_time shader on final keyframe must wake continuous redraws"
        );

        // Also verify PropertyTransition smoothly interpolates ShaderInputFloat & Model3d::yaw!
        let pt_float = alloc();
        let pt_yaw = alloc();
        let mut b_pt = NxcbBuilder::new();
        b_pt.create(
            pt_float,
            TYPE_PROPERTY_TRANSITION,
            Some(ObjectRef::Id(3)),
            None,
        )
        .set_unsigned(
            ObjectRef::Id(pt_float),
            PROP_PROP_TRANSITION_KEY,
            u32::from(PROP_SHADER_INPUT_FLOAT_VALUE),
        )
        .set_number(ObjectRef::Id(pt_float), PROP_PROP_TRANSITION_DURATION, 1.0)
        .create(
            pt_yaw,
            TYPE_PROPERTY_TRANSITION,
            Some(ObjectRef::Id(12)),
            None,
        )
        .set_unsigned(
            ObjectRef::Id(pt_yaw),
            PROP_PROP_TRANSITION_KEY,
            u32::from(PROP_MODEL3D_YAW),
        )
        .set_number(ObjectRef::Id(pt_yaw), PROP_PROP_TRANSITION_DURATION, 1.0);
        scene
            .apply_command_buffer(&b_pt.finish())
            .expect("attach PropertyTransition");
        // Establish before-change style tick.
        scene.advance(0.0);
        assert!(scene.set_driver_number(ObjectRef::Id(3), PROP_SHADER_INPUT_FLOAT_VALUE, 0.0));
        assert!(scene.set_driver_number(ObjectRef::Id(12), PROP_MODEL3D_YAW, 0.0));
        scene.advance(0.5);
        let (_, ubo_tr) = scene
            .shaders
            .pack_frame_and_inputs(surf_sid, 320.0, 240.0)
            .expect("pack UBO after transition");
        let mid_intensity = f32::from_le_bytes(ubo_tr[0..4].try_into().unwrap());
        let mid_yaw = scene.models.model(model_id).unwrap().yaw;
        assert!(
            mid_intensity > 0.05 && mid_intensity < 0.95,
            "PropertyTransition must interpolate ShaderInputFloat smoothly, got {mid_intensity}"
        );
        assert!(
            mid_yaw > 10.0 && mid_yaw < 170.0,
            "PropertyTransition must interpolate Model3d::yaw smoothly, got {mid_yaw}"
        );
    }

    #[test]
    fn child_pass_dag_budget_glyph_batch_depth_and_pruned_prev_flag() {
        use crate::shader::{
            PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_DRAWABLE_DEPTH, PROP_SHADER_EFFECT_ASSET_ID,
            PROP_SHADER_PAINT_ASSET_ID, PROP_SHADER_PASS_ASSET_ID, PROP_SHADER_PASS_ORDER,
            TYPE_SHADER_DRAWABLE, TYPE_SHADER_EFFECT, TYPE_SHADER_PAINT, TYPE_SHADER_PASS,
        };
        use nux_render_api::{
            NUX_PASS_INPUT_PREV, ShaderGeometryKind, ShaderHookKind, ShaderInterface,
            ShaderPassSpec, ShaderReadFlags,
        };

        let mut scene = Scene::with_size(2400.0, 2400.0);

        // Two-stage full-res DAG asset (stage0 -> stage1), PLUS top-level uses_prev=true
        // coming ONLY from a pruned stage.
        let two_stage_dag = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags {
                uses_prev: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "pruned_prev".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_pruned".to_owned(),
                    reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
                },
                ShaderPassSpec {
                    name: "stage0".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_stage0".to_owned(),
                    reads: vec![],
                },
                ShaderPassSpec {
                    name: "stage1".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_stage1".to_owned(),
                    reads: vec!["stage0".to_owned()],
                },
            ],
        };
        scene
            .register_shader_asset(
                900,
                "shaders/two_stage.wgsl",
                build_rstb_from_nxif_interface(&two_stage_dag),
            )
            .expect("register two_stage");
        scene
            .register_shader_asset(
                901,
                "shaders/single.wgsl",
                build_minimal_rstb_with_nxif(0, false, false, false),
            )
            .expect("register single");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // ShaderEffect with child ShaderPass carrying two-stage DAG (900)
            .create(2, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_EFFECT_ASSET_ID, 901)
            .create(3, TYPE_SHADER_PASS, Some(ObjectRef::Id(2)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_PASS_ASSET_ID, 900)
            .set_unsigned(ObjectRef::Id(3), PROP_SHADER_PASS_ORDER, 0)
            // ShaderDrawable with depth=true delegating to 2 child ShaderPass nodes
            .create(4, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(4), PROP_SHADER_DRAWABLE_ASSET_ID, 901)
            .set_bool(ObjectRef::Id(4), PROP_SHADER_DRAWABLE_DEPTH, true)
            .create(5, TYPE_SHADER_PASS, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), PROP_SHADER_PASS_ASSET_ID, 901)
            .set_unsigned(ObjectRef::Id(5), PROP_SHADER_PASS_ORDER, 0)
            .create(6, TYPE_SHADER_PASS, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(6), PROP_SHADER_PASS_ASSET_ID, 901)
            .set_unsigned(ObjectRef::Id(6), PROP_SHADER_PASS_ORDER, 1)
            // ShaderPaint carrying two-stage DAG (900)
            .create(7, TYPE_SHADER_PAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(7), PROP_SHADER_PAINT_ASSET_ID, 900);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let fx_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(2)).unwrap()),
        );
        let surf_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(4)).unwrap()),
        );
        let paint_sid = ShaderId(
            scene
                .tree
                .payload(scene.resolve_ref(ObjectRef::Id(7)).unwrap()),
        );

        // 1. Pruned stage reading nux_prev must NOT wake continuous redraws even with top-level flag set.
        let adv = scene.advance(0.016);
        assert!(!adv.shader.needs_redraw);
        assert!(!adv.owes_time);

        // 2. 2400x2400 capture (23.04 MB) + child 2-stage DAG (2 * 23.04 MB) = 69.12 MB > 64 MiB!
        let fx_bytes = scene
            .shaders
            .effect_total_target_bytes(fx_sid, 2400.0, 2400.0, 2400, 2400);
        assert_eq!(fx_bytes, 2400 * 2400 * 4 * 3);
        assert!(fx_bytes > crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES);

        // 3. ShaderDrawable with depth=true and 2 child passes at 100x100:
        // pass 0 (color + depth32float = 80_000) + pass 1 (color = 40_000) = 120_000 bytes.
        assert_eq!(
            scene
                .shaders
                .estimate_total_target_bytes(surf_sid, 100.0, 100.0, None),
            Some(120_000)
        );

        // 4. Glyph batch with 2-stage DAG counts both reachable stages per glyph:
        // 2 glyphs of 50x50 -> 2 * (2 * 50*50*4) = 40_000 bytes.
        assert_eq!(
            scene.shaders.estimate_glyph_batch_target_bytes(
                paint_sid,
                &[[0.0, 0.0, 50.0, 50.0], [60.0, 0.0, 50.0, 50.0]]
            ),
            Some(40_000)
        );
    }

    #[test]
    fn univ_8587_box_border_ring_reverses_hole_winding_and_never_mutates_submitted_paths() {
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use nux_render_api::{
            BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler,
            Mat2D as RenderMat2D, PathVerb as ApiVerb, RawPath as ApiRawPath, RawPathRef,
            RecordingFactory, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderImage,
            RenderPaint, RenderPath, RenderShader, Renderer,
        };
        use std::any::Any;
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        #[derive(Clone)]
        struct RecordedPathData {
            id: usize,
            fill_rule: FillRule,
            verbs: Vec<ApiVerb>,
            points: Vec<(f32, f32)>,
        }

        struct LockCheckingPath {
            id: usize,
            locked: Cell<bool>,
            data: RefCell<RecordedPathData>,
        }

        impl LockCheckingPath {
            fn assert_unlocked(&self, op: &str) {
                assert!(
                    !self.locked.get(),
                    "RenderPath {} mutated via `{op}` after submission before flush",
                    self.id
                );
            }
        }

        impl RenderPath for LockCheckingPath {
            fn rewind(&mut self) {
                self.assert_unlocked("rewind");
                let mut d = self.data.borrow_mut();
                d.verbs.clear();
                d.points.clear();
            }
            fn fill_rule(&mut self, value: FillRule) {
                self.assert_unlocked("fill_rule");
                self.data.borrow_mut().fill_rule = value;
            }
            fn add_raw_path(&mut self, path: RawPathRef<'_>) {
                self.assert_unlocked("add_raw_path");
                let mut d = self.data.borrow_mut();
                d.verbs.extend_from_slice(path.verbs());
                d.points.extend(path.points().iter().map(|p| (p.x, p.y)));
            }
            fn add_render_path(&mut self, _path: &dyn RenderPath, _transform: RenderMat2D) {
                self.assert_unlocked("add_render_path");
            }
            fn add_render_path_backwards(
                &mut self,
                _path: &dyn RenderPath,
                _transform: RenderMat2D,
            ) {
                self.assert_unlocked("add_render_path_backwards");
            }
            fn add_render_path_self(&mut self, _transform: RenderMat2D) {
                self.assert_unlocked("add_render_path_self");
            }
            fn move_to(&mut self, x: f32, y: f32) {
                self.assert_unlocked("move_to");
                let mut d = self.data.borrow_mut();
                d.verbs.push(ApiVerb::Move);
                d.points.push((x, y));
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.assert_unlocked("line_to");
                let mut d = self.data.borrow_mut();
                d.verbs.push(ApiVerb::Line);
                d.points.push((x, y));
            }
            fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
                self.assert_unlocked("cubic_to");
                let mut d = self.data.borrow_mut();
                d.verbs.push(ApiVerb::Cubic);
                d.points.push((ox, oy));
                d.points.push((ix, iy));
                d.points.push((x, y));
            }
            fn close(&mut self) {
                self.assert_unlocked("close");
                self.data.borrow_mut().verbs.push(ApiVerb::Close);
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }

        struct LockCheckingFactory {
            inner: RecordingFactory,
            next_id: usize,
        }

        impl Factory for LockCheckingFactory {
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(&mut self, p: ApiRawPath, fr: FillRule) -> Box<dyn RenderPath> {
                let id = self.next_id;
                self.next_id += 1;
                let mut rp = LockCheckingPath {
                    id,
                    locked: Cell::new(false),
                    data: RefCell::new(RecordedPathData {
                        id,
                        fill_rule: fr,
                        verbs: Vec::new(),
                        points: Vec::new(),
                    }),
                };
                rp.add_raw_path(p.as_ref());
                Box::new(rp)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                let id = self.next_id;
                self.next_id += 1;
                Box::new(LockCheckingPath {
                    id,
                    locked: Cell::new(false),
                    data: RefCell::new(RecordedPathData {
                        id,
                        fill_rule: FillRule::NonZero,
                        verbs: Vec::new(),
                        points: Vec::new(),
                    }),
                })
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(&mut self, d: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(d)
            }
        }

        struct LockCheckingRenderer {
            submitted: Rc<RefCell<Vec<RecordedPathData>>>,
        }

        impl Renderer for LockCheckingRenderer {
            fn save(&mut self) {}
            fn restore(&mut self) {}
            fn transform(&mut self, _t: RenderMat2D) {}
            fn draw_path(&mut self, path: &dyn RenderPath, _paint: &dyn RenderPaint) {
                if let Some(lp) = path.as_any().downcast_ref::<LockCheckingPath>() {
                    lp.locked.set(true);
                    self.submitted.borrow_mut().push(lp.data.borrow().clone());
                }
            }
            fn clip_path(&mut self, path: &dyn RenderPath) {
                if let Some(lp) = path.as_any().downcast_ref::<LockCheckingPath>() {
                    lp.locked.set(true);
                }
            }
            fn modulate_opacity(&mut self, _o: f32) {}
            fn draw_image(
                &mut self,
                _i: Option<&dyn RenderImage>,
                _s: ImageSampler,
                _bm: BlendMode,
                _o: f32,
            ) {
            }
            fn draw_image_mesh(
                &mut self,
                _i: Option<&dyn RenderImage>,
                _s: ImageSampler,
                _v: Option<&dyn RenderBuffer>,
                _u: Option<&dyn RenderBuffer>,
                _idx: Option<&dyn RenderBuffer>,
                _vc: u32,
                _ic: u32,
                _bm: BlendMode,
                _o: f32,
            ) {
            }
        }

        // Compute signed area per closed contour (positive = CW in y-down screen coords,
        // negative = CCW).
        fn contour_signed_areas(verbs: &[ApiVerb], points: &[(f32, f32)]) -> Vec<f32> {
            let mut areas = Vec::new();
            let mut contour: Vec<(f32, f32)> = Vec::new();
            let mut pi = 0usize;
            for &verb in verbs {
                match verb {
                    ApiVerb::Move => {
                        contour.clear();
                        contour.push(points[pi]);
                        pi += 1;
                    }
                    ApiVerb::Line => {
                        contour.push(points[pi]);
                        pi += 1;
                    }
                    ApiVerb::Quad => {
                        contour.push(points[pi + 1]);
                        pi += 2;
                    }
                    ApiVerb::Cubic => {
                        contour.push(points[pi + 2]);
                        pi += 3;
                    }
                    ApiVerb::Close => {
                        let mut area2 = 0.0f32;
                        for w in contour.windows(2) {
                            area2 += w[0].0 * w[1].1 - w[1].0 * w[0].1;
                        }
                        if let (Some(&first), Some(&last)) = (contour.first(), contour.last()) {
                            area2 += last.0 * first.1 - first.0 * last.1;
                        }
                        areas.push(area2 * 0.5);
                        contour.clear();
                    }
                }
            }
            areas
        }

        let mut scene = Scene::with_size(300.0, 200.0);
        let mut b = NxcbBuilder::new();
        // Two sibling boxes, each with a 4px border ring and rounded corners.
        for (idx, top_y) in [(10u64, 10.0f32), (20u64, 90.0f32)] {
            b.create(idx, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(
                    idx + 1,
                    css_keys::LAYOUT_CSS_STYLE,
                    Some(ObjectRef::Id(idx)),
                    None,
                )
                .set_unsigned(ObjectRef::Id(idx + 1), css_keys::POSITION, 1)
                .set_unsigned(ObjectRef::Id(idx + 1), css_keys::INSET_TOP_KIND, 1)
                .set_number(ObjectRef::Id(idx + 1), css_keys::INSET_TOP_KIND + 1, top_y)
                .set_unsigned(ObjectRef::Id(idx + 1), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(idx + 1), css_keys::WIDTH_KIND + 1, 120.0)
                .set_unsigned(ObjectRef::Id(idx + 1), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(idx + 1), css_keys::HEIGHT_KIND + 1, 60.0)
                .set_number(ObjectRef::Id(idx + 1), css_keys::BORDER_TOP, 4.0)
                .set_number(ObjectRef::Id(idx + 1), css_keys::BORDER_TOP + 1, 4.0)
                .set_number(ObjectRef::Id(idx + 1), css_keys::BORDER_TOP + 2, 4.0)
                .set_number(ObjectRef::Id(idx + 1), css_keys::BORDER_TOP + 3, 4.0)
                .set_number(
                    ObjectRef::Id(idx + 1),
                    css_keys::RADIUS_TOP_LEFT_PERCENT,
                    10.0,
                )
                .set_number(
                    ObjectRef::Id(idx + 1),
                    css_keys::RADIUS_TOP_LEFT_PERCENT + 1,
                    10.0,
                )
                .set_number(
                    ObjectRef::Id(idx + 1),
                    css_keys::RADIUS_TOP_LEFT_PERCENT + 2,
                    10.0,
                )
                .set_number(
                    ObjectRef::Id(idx + 1),
                    css_keys::RADIUS_TOP_LEFT_PERCENT + 3,
                    10.0,
                )
                // Border paint (Fill + SolidColor + BoxBorder).
                .create(idx + 2, TYPE_FILL, Some(ObjectRef::Id(idx)), None)
                .create(
                    idx + 3,
                    TYPE_SOLID_COLOR,
                    Some(ObjectRef::Id(idx + 2)),
                    None,
                )
                .set_color(ObjectRef::Id(idx + 3), PROP_SOLID_COLOR_VALUE, 0xFF_DDE3_E0)
                .create(
                    idx + 4,
                    css_keys::BOX_BORDER,
                    Some(ObjectRef::Id(idx + 2)),
                    None,
                );
        }
        scene
            .apply_command_buffer(&b.finish())
            .expect("apply bordered boxes");
        scene.advance(0.016);

        let submitted = Rc::new(RefCell::new(Vec::new()));
        let mut factory = LockCheckingFactory {
            inner: RecordingFactory::new(),
            next_id: 1,
        };
        let mut renderer = LockCheckingRenderer {
            submitted: Rc::clone(&submitted),
        };
        // Drawing both bordered boxes in the same frame must not mutate any submitted path.
        scene.draw(&mut renderer, &mut factory);

        let paths = submitted.borrow();
        assert_eq!(
            paths.len(),
            2,
            "expected 2 border ring draws, got {}",
            paths.len()
        );
        assert_ne!(
            paths[0].id, paths[1].id,
            "each bordered box in one frame must submit a distinct RenderPath"
        );
        for p in paths.iter() {
            assert_eq!(
                p.fill_rule,
                FillRule::NonZero,
                "border ring must use NonZero (compatible with Clockwise fill override)"
            );
            let areas = contour_signed_areas(&p.verbs, &p.points);
            assert_eq!(
                areas.len(),
                2,
                "border ring must contain outline and hole contours, got {areas:?}"
            );
            assert!(
                areas[0] > 0.0,
                "outer border outline must wind clockwise (+area), got {}",
                areas[0]
            );
            assert!(
                areas[1] < 0.0,
                "inner border hole must wind counter-clockwise (-area) to cut out interior under clockwise fill, got {}",
                areas[1]
            );
            assert!(
                areas[0] > -areas[1],
                "outer outline area ({}) must exceed inner hole area ({})",
                areas[0],
                -areas[1]
            );
        }
    }

    #[test]
    fn univ_8588_reveal_semantic_node_animates_across_frames_and_snaps_on_reduce_motion() {
        use crate::scroll::{PROP_DRAG_DIRECTION, TYPE_SCROLL_CONSTRAINT};
        use crate::semantics::{PROP_SEMANTIC_LABEL, PROP_SEMANTIC_ROLE, TYPE_SEMANTIC_DATA};

        let build_scroll_scene = || {
            let mut scene = Scene::with_size(300.0, 200.0);
            let mut b = NxcbBuilder::new();
            // Viewport box (height 200) with ScrollConstraint + tall content (child at y=500).
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
                .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
                .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
                .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
                .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
                .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
                .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
                // Spacer pushing target button well below the 200px viewport.
                .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
                .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
                .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 300.0)
                .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 500.0)
                .set_number(ObjectRef::Id(5), css_keys::FLEX_SHRINK, 0.0)
                // Target button at y = 500..540.
                .create(
                    6,
                    TYPE_LAYOUT_COMPONENT,
                    Some(ObjectRef::Id(1)),
                    Some(ObjectRef::Id(4)),
                )
                .create(7, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(6)), None)
                .set_unsigned(ObjectRef::Id(7), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(7), css_keys::WIDTH_KIND + 1, 200.0)
                .set_unsigned(ObjectRef::Id(7), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(7), css_keys::HEIGHT_KIND + 1, 40.0)
                .set_number(ObjectRef::Id(7), css_keys::FLEX_SHRINK, 0.0)
                .create(8, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(6)), None)
                .set_unsigned(ObjectRef::Id(8), PROP_SEMANTIC_ROLE, 1)
                .set_text(ObjectRef::Id(8), PROP_SEMANTIC_LABEL, "Restore");
            scene
                .apply_command_buffer(&b.finish())
                .expect("apply scroll scene");
            scene.advance(0.0);
            let sem_id = scene
                .semantic_id_for_object(ObjectRef::Id(6))
                .expect("semantic id");
            let scroll_owner = scene.resolve_ref(ObjectRef::Id(1)).expect("scroll owner");
            let scroll_id = scene
                .scrolls
                .scroll_for_node(scroll_owner)
                .expect("scroll id");
            (scene, sem_id, scroll_id)
        };

        // 1. Normal mode (`reduce_motion == false`): multi-frame animated reveal with owes_time=true.
        let (mut scene, sem_id, scroll_id) = build_scroll_scene();
        assert_eq!(scene.reveal_semantic_node(sem_id), Some(true));
        // Region scroll reports destination target immediately while offset animates.
        let regions = scene.scroll_regions();
        assert!(
            (regions[0].scroll_y - 340.0).abs() < 1.0,
            "expected scroll region target ~340, got {}",
            regions[0].scroll_y
        );

        let mut in_flight_frames = 0usize;
        let mut prev_offset = 0.0f32;
        for _ in 0..30 {
            let st = scene.advance(1.0 / 60.0);
            let cur = scene.scrolls.scroll(scroll_id).unwrap().offset_y;
            assert!(
                cur >= prev_offset - 1e-4,
                "reveal offset must progress monotonically"
            );
            prev_offset = cur;
            if st.owes_time {
                in_flight_frames += 1;
                assert!(
                    cur > 0.0 && cur < 340.0,
                    "in-flight offset should be intermediate: {cur}"
                );
            } else {
                break;
            }
        }
        assert!(
            in_flight_frames >= 5,
            "reveal should animate across multiple frames, got {in_flight_frames}"
        );
        assert!(
            (scene.scrolls.scroll(scroll_id).unwrap().offset_y - 340.0).abs() < 0.5,
            "reveal should converge to 340"
        );
        assert!(
            !scene.advance(1.0 / 60.0).owes_time,
            "must settle after reaching target"
        );

        // 2. User wheel input mid-reveal cancels the reveal cleanly.
        let (mut scene_cancel, sem_id_c, scroll_id_c) = build_scroll_scene();
        assert_eq!(scene_cancel.reveal_semantic_node(sem_id_c), Some(true));
        assert!(scene_cancel.advance(1.0 / 60.0).owes_time);
        assert!(
            scene_cancel
                .scrolls
                .scroll(scroll_id_c)
                .unwrap()
                .has_active_reveal()
        );
        assert!(scene_cancel.scrolls.scroll_wheel(scroll_id_c, 0.0, 10.0));
        assert!(
            !scene_cancel
                .scrolls
                .scroll(scroll_id_c)
                .unwrap()
                .has_active_reveal()
        );
        assert!(!scene_cancel.advance(1.0 / 60.0).owes_time);

        // 3. `reduce_motion == true`: reveal snaps immediately in 1 frame (`owes_time == false`).
        let (mut scene_rm, sem_id_rm, scroll_id_rm) = build_scroll_scene();
        scene_rm.set_reduce_motion(true);
        assert_eq!(scene_rm.reveal_semantic_node(sem_id_rm), Some(true));
        let st_rm = scene_rm.advance(1.0 / 60.0);
        assert!(
            !st_rm.owes_time,
            "reduce_motion reveal must settle immediately without owes_time"
        );
        assert!(
            (scene_rm.scrolls.scroll(scroll_id_rm).unwrap().offset_y - 340.0).abs() < 0.5,
            "reduce_motion reveal must land directly at target offset"
        );
    }

    #[test]
    fn univ_8590_hit_test_respects_stacking_context_z_index_and_tie_breaks_by_tree_order() {
        let mut scene = Scene::with_size(300.0, 200.0);
        let mut b = NxcbBuilder::new();
        // Bottom row created first under ROOT (z-index: auto).
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 200.0)
            // Overlay row prepended BEFORE Bottom (after: None -> first_child) with z-index: 2.
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::Z_INDEX, 2.0);
        scene.apply_command_buffer(&b.finish()).expect("apply rows");
        scene.advance(0.0);

        let bottom_idx = scene.resolve_ref(ObjectRef::Id(10)).expect("bottom");
        let overlay_idx = scene.resolve_ref(ObjectRef::Id(20)).expect("overlay");
        // Verify Overlay is indeed earlier in sibling order than Bottom.
        assert_eq!(scene.tree.first_child(NodeIdx::ROOT), overlay_idx);
        assert_eq!(scene.tree.last_child(NodeIdx::ROOT), bottom_idx);

        // Prepended Overlay(z=2) must win hit-testing over later Bottom(z=auto).
        assert_eq!(
            scene.hit_test(100.0, 100.0),
            Some(overlay_idx),
            "prepended z-index: 2 overlay must beat later z-index: auto sibling"
        );

        // Tie at equal z-index: 2 must still hit the later sibling in tree order (Bottom).
        let mut tie_b = NxcbBuilder::new();
        tie_b
            .set_unsigned(ObjectRef::Id(11), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::Z_INDEX, 2.0);
        scene
            .apply_command_buffer(&tie_b.finish())
            .expect("tie z-index");
        scene.advance(0.0);
        assert_eq!(
            scene.hit_test(100.0, 100.0),
            Some(bottom_idx),
            "equal z-index tie must fall back to later sibling in tree order"
        );
    }

    #[test]
    fn univ_8590_negative_z_index_child_hits_behind_parent_and_hoisted_descendant_wins() {
        // 1. Single z-index: -1 child (child_count == 1) inside a pressable stacking-context
        //    parent box: parent must beat the negative z-index child inside parent bounds,
        //    while points outside parent bounds still hit an overflowing negative z-index child.
        let mut scene1 = Scene::with_size(300.0, 200.0);
        let mut b1 = NxcbBuilder::new();
        b1.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::Z_INDEX, 0.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::PRESSABLE, 1)
            // Single child at z-index: -1 extending to 150x100.
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(
                13,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(12)),
                None,
            )
            .set_unsigned(ObjectRef::Id(13), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(13), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::WIDTH_KIND + 1, 150.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(13), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(13), css_keys::Z_INDEX, -1.0);
        scene1
            .apply_command_buffer(&b1.finish())
            .expect("apply 1-child");
        scene1.advance(0.0);

        let parent1 = scene1.resolve_ref(ObjectRef::Id(10)).expect("parent1");
        let neg_child1 = scene1.resolve_ref(ObjectRef::Id(12)).expect("neg_child1");
        assert_eq!(
            scene1.hit_test(50.0, 50.0),
            Some(parent1),
            "pressable parent must beat single z-index: -1 child"
        );
        assert_eq!(
            scene1.hit_test(125.0, 50.0),
            Some(neg_child1),
            "overflowing z-index: -1 child must still be hit outside parent bounds"
        );

        // 2. Adding a second sibling (child_count == 2) beside the z-index: -1 child:
        //    normal child wins where it covers, parent wins over z-index: -1 where normal misses.
        let mut b1_extra = NxcbBuilder::new();
        b1_extra
            .create(
                14,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(12)),
            )
            .create(
                15,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(14)),
                None,
            )
            .set_unsigned(ObjectRef::Id(15), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(15), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(15), css_keys::WIDTH_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(15), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(15), css_keys::HEIGHT_KIND + 1, 40.0);
        scene1
            .apply_command_buffer(&b1_extra.finish())
            .expect("apply 2nd child");
        scene1.advance(0.0);
        let normal_child = scene1.resolve_ref(ObjectRef::Id(14)).expect("normal_child");
        assert_eq!(scene1.hit_test(20.0, 20.0), Some(normal_child));
        assert_eq!(
            scene1.hit_test(75.0, 75.0),
            Some(parent1),
            "parent must beat z-index: -1 child when child_count >= 2"
        );

        // 3. Hoisted stacking-context descendant: Root -> Wrapper(!stacking) -> Overlay(z=10)
        //    must beat later SiblingB(z=auto) in Root.
        let mut scene2 = Scene::with_size(300.0, 200.0);
        let mut b2 = NxcbBuilder::new();
        b2.create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 200.0)
            // Hoisted Overlay(z=10) inside non-stacking Wrapper 20.
            .create(22, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(20)), None)
            .create(
                23,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(22)),
                None,
            )
            .set_unsigned(ObjectRef::Id(23), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(23), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(23), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(23), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(23), css_keys::HEIGHT_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(23), css_keys::Z_INDEX_KIND, 1)
            .set_number(ObjectRef::Id(23), css_keys::Z_INDEX, 10.0)
            // Later sibling SiblingB(z=auto) under Root covering the same region.
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(20)),
            )
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::POSITION, 2)
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 200.0);
        scene2
            .apply_command_buffer(&b2.finish())
            .expect("apply hoisted");
        scene2.advance(0.0);

        let overlay = scene2.resolve_ref(ObjectRef::Id(22)).expect("overlay");
        let sibling_b = scene2.resolve_ref(ObjectRef::Id(30)).expect("sibling_b");
        assert_eq!(
            scene2.hit_test(60.0, 60.0),
            Some(overlay),
            "hoisted Overlay(z=10) inside non-stacking wrapper must beat later SiblingB"
        );
        assert_eq!(
            scene2.hit_test(160.0, 160.0),
            Some(sibling_b),
            "outside hoisted Overlay, later SiblingB must still win over Wrapper"
        );
    }

    #[test]
    fn univ_8588_reveal_clamps_on_content_shrink_and_cancels_on_visible_refocus() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_PHYSICS_TYPE, ScrollPlatform, TYPE_SCROLL_CONSTRAINT,
        };
        use crate::semantics::{PROP_SEMANTIC_LABEL, PROP_SEMANTIC_ROLE, TYPE_SEMANTIC_DATA};

        let mut scene = Scene::with_size(300.0, 200.0);
        scene.set_scroll_platform(ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .set_unsigned(ObjectRef::Id(3), PROP_SCROLL_PHYSICS_TYPE, 0)
            // Top visible button at y = 0..40.
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_number(ObjectRef::Id(11), css_keys::FLEX_SHRINK, 0.0)
            .create(12, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_SEMANTIC_ROLE, 1)
            .set_text(ObjectRef::Id(12), PROP_SEMANTIC_LABEL, "Top")
            // Spacer height 500.
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 500.0)
            .set_number(ObjectRef::Id(21), css_keys::FLEX_SHRINK, 0.0)
            // Bottom button at y = 540..580.
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(20)),
            )
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_number(ObjectRef::Id(31), css_keys::FLEX_SHRINK, 0.0)
            .create(32, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(30)), None)
            .set_unsigned(ObjectRef::Id(32), PROP_SEMANTIC_ROLE, 1)
            .set_text(ObjectRef::Id(32), PROP_SEMANTIC_LABEL, "Bottom");
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let top_sem = scene.semantic_id_for_object(ObjectRef::Id(10)).unwrap();
        let bottom_sem = scene.semantic_id_for_object(ObjectRef::Id(30)).unwrap();
        let scroll_owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let scroll_id = scene.scrolls.scroll_for_node(scroll_owner).unwrap();

        // Start revealing Bottom; before it finishes, refocusing already-visible Top cancels it.
        assert_eq!(scene.reveal_semantic_node(bottom_sem), Some(true));
        assert!(scene.scrolls.scroll(scroll_id).unwrap().has_active_reveal());
        assert_eq!(scene.reveal_semantic_node(top_sem), Some(false));
        assert!(
            !scene.scrolls.scroll(scroll_id).unwrap().has_active_reveal(),
            "refocusing an already-visible node must cancel any stale in-flight reveal"
        );
        assert!(!scene.advance(1.0 / 60.0).owes_time);

        // Scroll down to 380, start revealing Top (start_y=380 -> target_y=0), then shrink content
        // so max_scroll_y drops to 100 mid-reveal: live offset must clamp to <= max_scroll_y.
        scene.scrolls.set_content_offset(scroll_id, 0.0, 380.0);
        scene.advance(0.0);
        assert_eq!(scene.reveal_semantic_node(top_sem), Some(true));
        let mut shrink = NxcbBuilder::new();
        shrink.set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 220.0);
        scene
            .apply_command_buffer(&shrink.finish())
            .expect("shrink");
        let st = scene.advance(1.0 / 60.0);
        let s = scene.scrolls.scroll(scroll_id).unwrap();
        let max_y = s.max_scroll_y();
        assert!(
            s.offset_y <= max_y + 1e-4,
            "mid-reveal offset {} must not exceed shrunk max_scroll_y {}",
            s.offset_y,
            max_y
        );
        assert!(st.owes_time);
    }

    #[test]
    fn per_pass_prev_feedback_wakes_owes_time_budgets_two_surfaces_and_ignores_pruned() {
        use crate::shader::{PROP_SHADER_DRAWABLE_ASSET_ID, TYPE_SHADER_DRAWABLE};
        use nux_render_api::{
            ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderPassSpec, ShaderReadFlags,
        };

        let mut scene = Scene::with_size(400.0, 400.0);

        // 1. Reachable `<pass>.prev` self-feedback pass (`sim` reads `sim.prev`, `present` reads `sim`).
        let sim_iface = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(), // uses_time = false, uses_prev = false
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "sim".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_sim".to_owned(),
                    reads: vec!["sim.prev".to_owned()],
                },
                ShaderPassSpec {
                    name: "present".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_present".to_owned(),
                    reads: vec!["sim".to_owned()],
                },
            ],
        };
        let sim_rstb = build_rstb_from_nxif_interface(&sim_iface);
        let sim_reg = scene
            .register_shader_asset(701, "shaders/sim.wgsl", sim_rstb)
            .expect("register sim.prev shader");
        assert!(sim_reg.uses_feedback());

        // 2. Pruned unreachable `<pass>.prev` pass -> MUST NOT wake continuous frames!
        let pruned_iface = ShaderInterface {
            material_flags: nux_render_api::Material3dFlags::default(),
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "dead_sim".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_dead".to_owned(),
                    reads: vec!["dead_sim.prev".to_owned()],
                },
                ShaderPassSpec {
                    name: "present".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_present".to_owned(),
                    reads: vec![],
                },
            ],
        };
        let pruned_rstb = build_rstb_from_nxif_interface(&pruned_iface);
        let pruned_reg = scene
            .register_shader_asset(702, "shaders/pruned_sim.wgsl", pruned_rstb)
            .expect("register pruned sim.prev shader");
        assert!(!pruned_reg.uses_feedback());

        // Mount ONLY the pruned shader first -> owes_time must be false!
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 702);
        scene
            .apply_command_buffer(&b.finish())
            .expect("apply pruned");
        assert!(
            !scene.advance(1.0 / 60.0).owes_time,
            "pruned unreachable <pass>.prev must not wake continuous frames"
        );

        // Switch asset to reachable `sim.prev` -> owes_time must be true and budget counts 2x sim + 1x present!
        let mut b2 = NxcbBuilder::new();
        b2.set_unsigned(ObjectRef::Id(2), PROP_SHADER_DRAWABLE_ASSET_ID, 701);
        scene
            .apply_command_buffer(&b2.finish())
            .expect("switch to live sim.prev");
        assert!(
            scene.advance(1.0 / 60.0).owes_time,
            "reachable <pass>.prev must wake continuous frames"
        );

        let shader_node = scene.resolve_ref(ObjectRef::Id(2)).unwrap();
        let shader_id = crate::id::ShaderId(scene.tree.payload(shader_node));
        // At 200x200: sim (scale 0.5) = 100x100x4 x 2 = 80_000; present = 200x200x4 x 1 = 160_000 => 240_000.
        assert_eq!(
            scene
                .shaders
                .estimate_total_target_bytes(shader_id, 200.0, 200.0, None),
            Some(240_000)
        );
    }

    #[test]
    fn model3d_shadow_sunset_neon_presets_and_animated_morph_targets() {
        use crate::model3d::{
            Model3dEnvironmentPreset, PROP_MODEL3D_ANIMATION_CLIP, PROP_MODEL3D_ASSET_ID,
            PROP_MODEL3D_ENVIRONMENT_PRESET, PROP_MODEL3D_SHADOW, TYPE_MODEL3D,
        };

        // Build a valid GLB with 1 morph target and a 1.0s `weights` animation clip named "pulse".
        let mut bin = Vec::new();
        let mut push_f32s = |vals: &[f32]| -> (usize, usize) {
            let off = bin.len();
            for &f in vals {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            (off, bin.len() - off)
        };
        let (pos_off, pos_len) = push_f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let (dp_off, dp_len) = push_f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        let (t_off, t_len) = push_f32s(&[0.0, 1.0]);
        let (w_off, w_len) = push_f32s(&[0.0, 1.0]);
        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},
                {{"buffer":0,"byteOffset":{dp_off},"byteLength":{dp_len}}},
                {{"buffer":0,"byteOffset":{t_off},"byteLength":{t_len}}},
                {{"buffer":0,"byteOffset":{w_off},"byteLength":{w_len}}}
              ],
              "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":2,"componentType":5126,"count":2,"type":"SCALAR"}},
                {{"bufferView":3,"componentType":5126,"count":2,"type":"SCALAR"}}
              ],
              "meshes":[{{"weights":[0.0],"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}}]}}]}}],
              "nodes":[{{"mesh":0}}],
              "animations":[{{
                "name":"pulse",
                "samplers":[{{"input":2,"output":3,"interpolation":"LINEAR"}}],
                "channels":[{{"sampler":0,"target":{{"node":0,"path":"weights"}}}}]
              }}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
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
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let mut scene = Scene::with_size(320.0, 240.0);
        scene
            .register_model3d_asset(800, "models/morph.glb", &glb)
            .expect("register morphed GLB");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, 800)
            .set_unsigned(ObjectRef::Id(2), PROP_MODEL3D_ENVIRONMENT_PRESET, 4)
            .set_bool(ObjectRef::Id(2), PROP_MODEL3D_SHADOW, true)
            .set_text(ObjectRef::Id(2), PROP_MODEL3D_ANIMATION_CLIP, "pulse");
        scene
            .apply_command_buffer(&b.finish())
            .expect("apply model3d");

        let node = scene.resolve_ref(ObjectRef::Id(2)).unwrap();
        let mid = crate::id::Model3dId(scene.tree.payload(node));
        {
            let m = scene.models.model(mid).unwrap();
            assert_eq!(m.environment_preset, Model3dEnvironmentPreset::Sunset);
            assert!(m.shadow);
        }
        assert_eq!(
            scene.read_property(2, PROP_MODEL3D_SHADOW, DriverPropertyKind::Bool),
            Some(OwnedPropertyValue::Bool(true))
        );
        assert_eq!(
            scene.read_property(
                2,
                PROP_MODEL3D_ENVIRONMENT_PRESET,
                DriverPropertyKind::Unsigned
            ),
            Some(OwnedPropertyValue::Unsigned(4))
        );

        // Toggle shadow off and switch to Neon (5) via driver setters.
        assert!(scene.set_driver_bool(ObjectRef::Id(2), PROP_MODEL3D_SHADOW, false));
        assert_eq!(
            scene.read_property(2, PROP_MODEL3D_SHADOW, DriverPropertyKind::Bool),
            Some(OwnedPropertyValue::Bool(false))
        );
        let mut b_neon = NxcbBuilder::new();
        b_neon
            .set_unsigned(ObjectRef::Id(2), PROP_MODEL3D_ENVIRONMENT_PRESET, 5)
            .set_bool(ObjectRef::Id(2), PROP_MODEL3D_SHADOW, true);
        scene
            .apply_command_buffer(&b_neon.finish())
            .expect("set neon + shadow");
        assert_eq!(
            scene.models.model(mid).unwrap().environment_preset,
            Model3dEnvironmentPreset::Neon
        );

        // Morph clip "pulse" advances time and reports owes_time = true.
        let step = scene.advance(0.25);
        assert!(step.owes_time);
        assert!((scene.models.model(mid).unwrap().animation_time - 0.25).abs() < 1e-5);

        // Verify the exact FrameDrawPlan submitted to `Model3dGpuCache::execute_pass`:
        // 1. With `shadow == true` and morph clip at t=0.25, BOTH the morphed model draw
        //    (with deformed dynamic vertex bytes at z = 0.25) AND the contact shadow draw
        //    reach `Model3dPassDraw`.
        let plan_with_shadow = scene
            .models
            .build_frame_plan(mid, 320.0 / 240.0)
            .expect("frame draw plan with shadow");
        assert_eq!(
            plan_with_shadow.items.len(),
            2,
            "model + contact shadow draw"
        );
        assert_eq!(plan_with_shadow.dynamic_vertex_streams.len(), 1);
        let model_item = &plan_with_shadow.items[0];
        let dyn_slot = model_item
            .dynamic_vertex_slot
            .expect("animated morph draw must submit dynamic vertex stream");
        let dyn_bytes = &plan_with_shadow.dynamic_vertex_streams[dyn_slot];
        // Vertex 0 position is at bytes 0..12 (z = bytes 8..12) -> morphed to z = 0.25!
        let v0_z = f32::from_le_bytes(dyn_bytes[8..12].try_into().unwrap());
        assert!(
            (v0_z - 0.25).abs() < 1e-5,
            "expected deformed dynamic vertex z=0.25, got {v0_z}"
        );

        // Contact shadow draw checks:
        let shadow_item = &plan_with_shadow.items[1];
        assert_eq!(shadow_item.mesh_index, plan_with_shadow.shadow_prim_index);
        assert!(shadow_item.alpha_blend);
        assert!(!shadow_item.double_sided);
        assert_eq!(
            shadow_item.base_color_texture,
            Some(plan_with_shadow.shadow_texture_index)
        );
        let shadow_exposure =
            f32::from_le_bytes(shadow_item.ubo_bytes[35 * 4..36 * 4].try_into().unwrap());
        let shadow_alpha_mode =
            f32::from_le_bytes(shadow_item.ubo_bytes[47 * 4..48 * 4].try_into().unwrap());
        assert_eq!(shadow_exposure, 0.0);
        assert_eq!(shadow_alpha_mode, 2.0);

        // Advancing further to t=0.75 moves vertex 0 toward +Z (closer to +Z camera),
        // which strictly decreases `sort_depth` (transparent sorting uses deformed center!).
        let _ = scene.advance(0.5);
        let plan_t75 = scene
            .models
            .build_frame_plan(mid, 320.0 / 240.0)
            .expect("frame draw plan at t=0.75");
        assert!(
            plan_t75.items[0].sort_depth < model_item.sort_depth,
            "deformed morph moving toward +Z camera must reduce sort_depth ({} vs {})",
            plan_t75.items[0].sort_depth,
            model_item.sort_depth
        );

        // Turning `shadow` off omits the contact shadow draw cleanly.
        assert!(scene.set_driver_bool(ObjectRef::Id(2), PROP_MODEL3D_SHADOW, false));
        let plan_no_shadow = scene
            .models
            .build_frame_plan(mid, 320.0 / 240.0)
            .expect("frame draw plan without shadow");
        assert_eq!(plan_no_shadow.items.len(), 1);

        // Draw on RecordingFactory executes cleanly as well.
        let mut factory = nux_render_api::RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        scene.draw(&mut renderer, &mut factory);
        assert!(scene.models.model(mid).unwrap().last_error.is_none());
    }

    #[test]
    fn ios_scroll_slop_angle_gate_fit_behavior_and_hold_then_lift() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_PHYSICS_TYPE, TYPE_SCROLL_CONSTRAINT,
        };

        let make_vertical_scroller = |viewport_h: f32, content_h: f32| {
            let mut scene = Scene::with_size(390.0, viewport_h);
            scene.set_scroll_platform(crate::scroll::ScrollPlatform::Ios);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
                .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
                .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 390.0)
                .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, viewport_h)
                .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
                .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
                .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
                .set_unsigned(ObjectRef::Id(3), PROP_SCROLL_PHYSICS_TYPE, 0)
                .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
                .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
                .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 390.0)
                .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, content_h)
                .set_number(ObjectRef::Id(5), css_keys::FLEX_SHRINK, 0.0);
            scene.apply_command_buffer(&b.finish()).expect("scroll");
            scene.advance(0.0);
            let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
            let sid = scene.scrolls.scroll_for_node(owner).unwrap();
            (scene, sid)
        };

        // 1. Content that fits (nothing to scroll) stays completely still (no stretch).
        let (mut short_scene, short_sid) = make_vertical_scroller(844.0, 500.0);
        short_scene.pointer_down(200.0, 400.0);
        let mv = short_scene.pointer_move(200.0, 200.0, 0.05);
        assert_eq!(mv.scroll_active, None, "non-scrollable box must stay still");
        assert_eq!(short_scene.scrolls.scroll(short_sid).unwrap().offset_y, 0.0);
        short_scene.pointer_up(200.0, 200.0);

        // 2. Single-axis 60° gate: 65° off vertical is refused; 55° off vertical scrolls.
        let (mut scene, sid) = make_vertical_scroller(844.0, 4000.0);
        scene.pointer_down(100.0, 400.0);
        // 65° off vertical: dx = 25.0, dy = -10.0 (atan(25/10) = 68.2° > 60°) -> refused!
        let refused = scene.pointer_move(125.0, 390.0, 0.016);
        assert_eq!(
            refused.scroll_active, None,
            "65° off-axis drag must be refused"
        );
        assert_eq!(scene.scrolls.scroll(sid).unwrap().offset_y, 0.0);
        scene.pointer_up(125.0, 390.0);

        // 55° off vertical: dx = 14.0, dy = -12.0 (atan(14/12) = 49.4° < 60°) -> starts & trails by 10 pt slop!
        scene.pointer_down(100.0, 400.0);
        let accepted = scene.pointer_move(114.0, 388.0, 0.016);
        assert_eq!(accepted.scroll_active, Some(sid));
        let off = scene.scrolls.scroll(sid).unwrap().offset_y;
        assert!(
            (off - 2.0).abs() < 1e-3,
            "12 pt move minus 10 pt slop must trail at 2.0 pt, got {off}"
        );
        scene.pointer_up(114.0, 388.0);
        scene.advance(0.016);

        // 3. Hold-then-lift via `pointer_up_with_id_and_idle` zeroes coast velocity.
        let (mut hold_scene, hold_sid) = make_vertical_scroller(844.0, 4000.0);
        hold_scene.pointer_down(200.0, 600.0);
        hold_scene.pointer_move(200.0, 560.0, 0.016);
        hold_scene.pointer_move(200.0, 520.0, 0.016);
        let off_before_up = hold_scene.scrolls.scroll(hold_sid).unwrap().offset_y;
        hold_scene.pointer_up_with_id_and_idle(200.0, 520.0, 0, 0.15);
        let st = hold_scene.advance(0.05);
        assert!(!st.owes_time, "150ms hold before lift must not coast");
        assert!(
            (hold_scene.scrolls.scroll(hold_sid).unwrap().offset_y - off_before_up).abs() < 1e-3
        );
    }

    #[test]
    fn ios_scroll_fast_flick_chain_catch_to_stop_and_content_shrink() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_PHYSICS_TYPE, TYPE_SCROLL_CONSTRAINT,
        };

        let mut scene = Scene::with_size(390.0, 844.0);
        scene.set_scroll_platform(crate::scroll::ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 844.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .set_unsigned(ObjectRef::Id(3), PROP_SCROLL_PHYSICS_TYPE, 0)
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 25_000.0)
            .set_number(ObjectRef::Id(5), css_keys::FLEX_SHRINK, 0.0);
        scene.apply_command_buffer(&b.finish()).expect("scroll");
        scene.advance(0.0);
        let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let sid = scene.scrolls.scroll_for_node(owner).unwrap();

        let do_fast_flick = |scene: &mut Scene| {
            scene.pointer_down(200.0, 600.0);
            for i in 1..=6 {
                scene.pointer_move(200.0, 600.0 - (i as f32) * 32.0, 0.016);
                scene.advance(0.016);
            }
            scene.pointer_up(200.0, 600.0 - 192.0);
            scene.advance(0.016);
        };

        // Flicks 1..=3 keep multiplier == 1.0, incrementing fast_flick_count to 3.
        for expected_count in 1..=3 {
            do_fast_flick(&mut scene);
            let s = scene.scrolls.scroll(sid).unwrap();
            assert_eq!(s.fast_flick_count(), expected_count);
            assert!((s.fast_flick_multiplier() - 1.0).abs() < 1e-6);
            scene.advance(0.1);
        }

        // Flick 4 within 1.0 s ramps multiplier > 1.0 and coasts farther!
        let start_y4 = scene.scrolls.scroll(sid).unwrap().offset_y;
        do_fast_flick(&mut scene);
        let mult4 = scene.scrolls.scroll(sid).unwrap().fast_flick_multiplier();
        assert!(
            mult4 > 1.5,
            "4th rapid flick must ramp fast_flick_multiplier > 1.5, got {mult4}"
        );
        let after_drag4 = scene.scrolls.scroll(sid).unwrap().offset_y;
        scene.advance(0.2);
        let coast4 = scene.scrolls.scroll(sid).unwrap().offset_y - after_drag4;
        assert!(coast4 > 300.0 && after_drag4 > start_y4);

        // Touch down catches the coasting scroll and stops inertia immediately.
        scene.pointer_down(200.0, 400.0);
        assert!(!scene.scrolls.scroll(sid).unwrap().is_decelerating());
        scene.pointer_up(200.0, 400.0);
        assert!(!scene.advance(0.016).owes_time);

        // Waiting > 1.0 s resets the fast-flick chain on the next drag.
        scene.advance(1.2);
        do_fast_flick(&mut scene);
        assert_eq!(scene.scrolls.scroll(sid).unwrap().fast_flick_count(), 1);
        assert!((scene.scrolls.scroll(sid).unwrap().fast_flick_multiplier() - 1.0).abs() < 1e-6);

        // Stop scroll, settle at y=2000, then shrink content height to 1200 (max=356):
        // stationary scroll must clamp cleanly to 356 instead of staying stranded at 2000.
        scene.scrolls.set_content_offset(sid, 0.0, 2000.0);
        scene.advance(0.016);
        let mut shrink = NxcbBuilder::new();
        shrink.set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 1200.0);
        scene
            .apply_command_buffer(&shrink.finish())
            .expect("shrink");
        scene.advance(0.016);
        let clamped_y = scene.scrolls.scroll(sid).unwrap().offset_y;
        assert!(
            (clamped_y - 356.0).abs() < 0.5,
            "shrinking content must clamp stationary scroll to 356, got {clamped_y}"
        );
    }

    #[test]
    fn ios_scroll_reveal_curve_univ_7080_and_retina_pixel_snap() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_PHYSICS_TYPE, ScrollPlatform, TYPE_SCROLL_CONSTRAINT,
        };
        use crate::semantics::{PROP_SEMANTIC_LABEL, PROP_SEMANTIC_ROLE, TYPE_SEMANTIC_DATA};

        let mut scene = Scene::with_size(300.0, 200.0);
        scene.set_scroll_platform(ScrollPlatform::Ios);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .set_unsigned(ObjectRef::Id(3), PROP_SCROLL_PHYSICS_TYPE, 0)
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 400.0)
            .set_number(ObjectRef::Id(5), css_keys::FLEX_SHRINK, 0.0)
            .create(
                6,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(4)),
            )
            .create(7, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(6)), None)
            .set_unsigned(ObjectRef::Id(7), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(7), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(7), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(7), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_number(ObjectRef::Id(7), css_keys::FLEX_SHRINK, 0.0)
            .create(8, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(6)), None)
            .set_unsigned(ObjectRef::Id(8), PROP_SEMANTIC_ROLE, 1)
            .set_text(ObjectRef::Id(8), PROP_SEMANTIC_LABEL, "Mid")
            .create(
                9,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(6)),
            )
            .create(10, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(9)), None)
            .set_unsigned(ObjectRef::Id(10), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(10), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(10), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(10), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_number(ObjectRef::Id(10), css_keys::FLEX_SHRINK, 0.0)
            .create(11, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(9)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_SEMANTIC_ROLE, 1)
            .set_text(ObjectRef::Id(11), PROP_SEMANTIC_LABEL, "Bottom");
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);

        let mid_sem = scene.semantic_id_for_object(ObjectRef::Id(6)).unwrap();
        let bot_sem = scene.semantic_id_for_object(ObjectRef::Id(9)).unwrap();
        let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let sid = scene.scrolls.scroll_for_node(owner).unwrap();
        let spacer = scene.resolve_ref(ObjectRef::Id(4)).unwrap();

        // Screen reader page scroll animates on 0.3 s sin^2(pi*t/2): at t=0.15 s it is at 50%.
        assert!(scene.scroll_region_by(sid, 0.0, -200.0));
        let mid_step = scene.advance(0.15);
        assert!(mid_step.owes_time);
        let at_half = scene.scrolls.scroll(sid).unwrap().offset_y;
        assert!(
            (at_half - 100.0).abs() < 0.5,
            "at 0.15 s of 0.3 s sin^2 curve expected 100.0, got {at_half}"
        );
        let done_step = scene.advance(0.15);
        assert!(!done_step.owes_time);
        assert!((scene.scrolls.scroll(sid).unwrap().offset_y - 200.0).abs() < 1e-3);

        // UNIV-7080: second reveal while first reveal is mid-animation must NOT overshoot target (280).
        scene.scrolls.set_content_offset(sid, 0.0, 0.0);
        scene.advance(0.0);
        assert_eq!(scene.reveal_semantic_node(mid_sem), Some(true));
        scene.advance(0.1);
        assert_eq!(scene.reveal_semantic_node(bot_sem), Some(true));
        let mut max_seen = 0.0f32;
        for _ in 0..30 {
            let st = scene.advance(1.0 / 60.0);
            max_seen = max_seen.max(scene.scrolls.scroll(sid).unwrap().offset_y);
            if !st.owes_time {
                break;
            }
        }
        assert!(
            max_seen <= 280.1 && (scene.scrolls.scroll(sid).unwrap().offset_y - 280.0).abs() < 0.5,
            "second mid-animation reveal must not overshoot 280 (max_seen={max_seen})"
        );

        // Retina pixel scale (3x) snaps drawn child transform to 1/3 pt pixels.
        scene.set_pixel_ratio(3.0);
        scene.scrolls.set_content_offset(sid, 0.0, 10.2);
        scene.advance(0.0);
        let drawn_y = -scene.transforms.world(spacer)[5];
        assert!(
            (drawn_y - (10.0 + 1.0 / 3.0)).abs() < 1e-3,
            "3x pixel scale should snap drawn offset 10.2 -> 10.333, got {drawn_y}"
        );
    }

    fn build_vertical_scroll_scene(viewport_h: f32, content_h: f32, elastic: bool) -> Scene {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_PHYSICS_TYPE, TYPE_SCROLL_CONSTRAINT,
        };
        let mut scene = Scene::with_size(390.0, viewport_h);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, viewport_h)
            .set_unsigned(ObjectRef::Id(2), css_keys::OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .set_unsigned(
                ObjectRef::Id(3),
                PROP_SCROLL_PHYSICS_TYPE,
                if elastic { 0 } else { 1 },
            )
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, content_h)
            .set_number(ObjectRef::Id(5), css_keys::FLEX_SHRINK, 0.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        scene.advance(0.0);
        scene
    }

    #[test]
    fn android_scroll_slop_no_angle_gate_and_content_fit() {
        use crate::scroll::ScrollPlatform;

        // 1. Non-scrollable content that fits stays completely still with zero stretch.
        let mut fit_scene = build_vertical_scroll_scene(200.0, 180.0, true);
        fit_scene.set_scroll_platform(ScrollPlatform::Android);
        let fit_owner = fit_scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let fit_sid = fit_scene.scrolls.scroll_for_node(fit_owner).unwrap();
        fit_scene.pointer_down(100.0, 100.0);
        fit_scene.pointer_move(100.0, 40.0, 0.016);
        fit_scene.advance(0.016);
        let s_fit = fit_scene.scrolls.scroll(fit_sid).unwrap();
        assert_eq!(s_fit.offset_y, 0.0);
        assert_eq!(s_fit.android_stretch_vector(), (0.0, 0.0));

        // 2. Touch slop is 8 dp (vs 10 pt on iOS): a 9 dp drag moves by 1 dp.
        let mut scene = build_vertical_scroll_scene(200.0, 2000.0, true);
        scene.set_scroll_platform(ScrollPlatform::Android);
        let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let sid = scene.scrolls.scroll_for_node(owner).unwrap();
        scene.pointer_down(100.0, 120.0);
        scene.pointer_move(100.0, 113.0, 0.016); // 7 dp < 8 dp slop
        assert_eq!(scene.scrolls.scroll(sid).unwrap().offset_y, 0.0);
        scene.pointer_move(100.0, 111.0, 0.016); // 9 dp total -> 1 dp after 8 dp slop removal
        assert!(
            (scene.scrolls.scroll(sid).unwrap().offset_y - 1.0).abs() < 1e-3,
            "Android 8 dp slop should yield 1 dp offset after 9 dp drag, got {}",
            scene.scrolls.scroll(sid).unwrap().offset_y
        );
        scene.pointer_up(100.0, 111.0);

        // 3. No 60° single-axis angle gate on Android: 65° off vertical still scrolls vertically.
        let mut diag = build_vertical_scroll_scene(200.0, 2000.0, true);
        diag.set_scroll_platform(ScrollPlatform::Android);
        let diag_owner = diag.resolve_ref(ObjectRef::Id(1)).unwrap();
        let diag_sid = diag.scrolls.scroll_for_node(diag_owner).unwrap();
        diag.pointer_down(100.0, 150.0);
        diag.pointer_move(122.0, 140.0, 0.016); // dx=22, dy=-10 (~65.5° off vertical)
        assert!(
            (diag.scrolls.scroll(diag_sid).unwrap().offset_y - 2.0).abs() < 1e-3,
            "Android vertical scroller must not reject 65° diagonal once |dy| >= 8 dp, got {}",
            diag.scrolls.scroll(diag_sid).unwrap().offset_y
        );
    }

    #[test]
    fn android_scroll_spline_fling_edge_absorb_and_stretch_transform() {
        use crate::scroll::ScrollPlatform;

        let mut scene = build_vertical_scroll_scene(200.0, 600.0, true); // max_scroll = 400
        scene.set_scroll_platform(ScrollPlatform::Android);
        scene.set_pixel_ratio(2.0);
        let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let content = scene.resolve_ref(ObjectRef::Id(4)).unwrap();
        let sid = scene.scrolls.scroll_for_node(owner).unwrap();

        // Fast flick downward toward bottom edge (max_scroll = 400).
        scene.pointer_down(100.0, 180.0);
        scene.pointer_move(100.0, 150.0, 0.008);
        scene.pointer_move(100.0, 110.0, 0.008);
        scene.pointer_move(100.0, 70.0, 0.008);
        scene.pointer_up(100.0, 70.0);
        assert!(scene.scrolls.scroll(sid).unwrap().is_decelerating());

        // Step until bottom edge impact triggers EdgeEffect stretch (offset stays clamped at 400).
        let mut saw_bottom_stretch = false;
        let mut max_offset = 0.0f32;
        for _ in 0..240 {
            let st = scene.advance(1.0 / 120.0);
            let s = scene.scrolls.scroll(sid).unwrap();
            max_offset = max_offset.max(s.offset_y);
            let (_, vec_y) = s.android_stretch_vector();
            if vec_y < -0.001 {
                saw_bottom_stretch = true;
                // Viewport owner itself remains unscaled; child_transform applies bottom-anchored scale.
                let owner_world = scene.transforms.world(owner);
                assert!((owner_world[3] - 1.0).abs() < 1e-6);
                let ct = scene
                    .transforms
                    .child_transform(owner)
                    .expect("active bottom stretch must set child_transform");
                assert!(ct[3] > 1.0 && ct[5] < 0.0, "bottom stretch mat={ct:?}");
                assert!(scene.transforms.world(content)[3] > 1.0);
            }
            if !st.owes_time {
                break;
            }
        }
        assert!(
            max_offset <= 400.001,
            "Android scroll offset must never exceed max_scroll=400 (no iOS rubber-band offset): {max_offset}"
        );
        assert!(
            saw_bottom_stretch,
            "fast fling hitting bottom edge must trigger Android EdgeEffect::onAbsorb stretch"
        );
        // Once settled, stretch clears cleanly back to identity.
        let s_done = scene.scrolls.scroll(sid).unwrap();
        assert_eq!(s_done.android_stretch_vector(), (0.0, 0.0));
        assert!(scene.transforms.child_transform(owner).is_none());
        assert!((scene.transforms.world(content)[3] - 1.0).abs() < 1e-6);

        // Hold still >= 40 ms before lift produces zero fling velocity.
        let mut hold = build_vertical_scroll_scene(200.0, 2000.0, true);
        hold.set_scroll_platform(ScrollPlatform::Android);
        let hold_owner = hold.resolve_ref(ObjectRef::Id(1)).unwrap();
        let hold_sid = hold.scrolls.scroll_for_node(hold_owner).unwrap();
        hold.pointer_down(100.0, 180.0);
        hold.pointer_move(100.0, 120.0, 0.016);
        let off_before_up = hold.scrolls.scroll(hold_sid).unwrap().offset_y;
        hold.pointer_up_with_id_and_idle(100.0, 120.0, 0, 0.050);
        assert!(!hold.scrolls.scroll(hold_sid).unwrap().is_decelerating());
        hold.advance(0.1);
        assert!(
            (hold.scrolls.scroll(hold_sid).unwrap().offset_y - off_before_up).abs() < 1e-3,
            "holding >= 40 ms before lift must not coast on Android"
        );
    }

    #[test]
    fn android_scroll_pull_stretch_destretch_before_scroll_and_250ms_reveal() {
        use crate::scroll::ScrollPlatform;

        let mut scene = build_vertical_scroll_scene(200.0, 1000.0, true);
        scene.set_scroll_platform(ScrollPlatform::Android);
        let owner = scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let sid = scene.scrolls.scroll_for_node(owner).unwrap();

        // Pull down at top edge (offset_y == 0) -> stretches top edge while offset_y stays 0.
        scene.pointer_down(100.0, 50.0);
        scene.pointer_move(100.0, 158.0, 0.016); // +108 down -> 100 dp after 8 dp slop -> top distance = 0.5
        scene.advance(0.0);
        {
            let s = scene.scrolls.scroll(sid).unwrap();
            assert_eq!(s.offset_y, 0.0);
            let (_, _, top_d, bottom_d) = s.android_edge_distances();
            assert!(
                (top_d - 0.5).abs() < 1e-3,
                "expected top_d=0.5, got {top_d}"
            );
            assert_eq!(bottom_d, 0.0);
            let (_, vec_y) = s.android_stretch_vector();
            assert!(vec_y > 0.02, "expected positive top stretch, got {vec_y}");
            let ct = scene
                .transforms
                .child_transform(owner)
                .expect("top stretch mat");
            assert!(
                ct[3] > 1.0 && ct[5].abs() < 1e-6,
                "top stretch anchored at y=0: {ct:?}"
            );
        }

        // Reversing drag upward by 60 dp consumes stretch (0.5 -> 0.2) BEFORE scrolling offset_y!
        scene.pointer_move(100.0, 98.0, 0.016);
        {
            let s = scene.scrolls.scroll(sid).unwrap();
            assert_eq!(
                s.offset_y, 0.0,
                "pull-back must destretch top edge before moving offset_y"
            );
            let (_, _, top_d, _) = s.android_edge_distances();
            assert!(
                (top_d - 0.2).abs() < 1e-3,
                "expected top_d=0.2, got {top_d}"
            );
        }

        // Pulling upward another 80 dp finishes destretching (40 dp) and then scrolls 40 dp!
        scene.pointer_move(100.0, 18.0, 0.016);
        {
            let s = scene.scrolls.scroll(sid).unwrap();
            assert!(
                (s.offset_y - 40.0).abs() < 1e-3,
                "expected offset_y=40, got {}",
                s.offset_y
            );
            assert_eq!(s.android_edge_distances().2, 0.0);
        }
        scene.pointer_up_with_id_and_idle(100.0, 18.0, 0, 0.050);

        // Animated scroll_region_by uses Android's 250 ms ViscousFluidInterpolator curve.
        scene.scrolls.set_content_offset(sid, 0.0, 0.0);
        scene.advance(0.0);
        assert!(scene.scroll_region_by(sid, 0.0, -200.0));
        let mid_step = scene.advance(0.125); // 50% of 250 ms
        assert!(mid_step.owes_time);
        let mid_y = scene.scrolls.scroll(sid).unwrap().offset_y;
        assert!(
            mid_y > 150.0 && mid_y < 198.0,
            "at 125 ms of 250 ms ViscousFluid curve expected > 75% of 200, got {mid_y}"
        );
        let done_step = scene.advance(0.125);
        assert!(!done_step.owes_time);
        assert!((scene.scrolls.scroll(sid).unwrap().offset_y - 200.0).abs() < 1e-3);

        // Reduce motion snaps immediately.
        scene.set_reduce_motion(true);
        assert!(scene.scroll_region_by(sid, 0.0, -100.0));
        assert!((scene.scrolls.scroll(sid).unwrap().offset_y - 300.0).abs() < 1e-3);
        assert!(!scene.advance(0.0).owes_time);
    }

    #[test]
    fn scroll_codex_round1_regressions() {
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_DRAG_MULTIPLIER, PROP_SCROLL_OFFSET_X,
            PROP_SCROLL_VELOCITY_X, PROP_SCROLL_VELOCITY_Y, ScrollPlatform, round_px,
        };

        // 1. Fractional pixel scale rounding is strictly monotonic (e.g. Android 2.625x).
        assert!(round_px(10.99, 2.625) <= round_px(11.0, 2.625));

        // 2. iOS hold-then-jitter discards stale velocity history.
        let mut est = crate::scroll::VelocityEstimator::default();
        est.record_drag_update(0.0, 40.0, 0.016); // fast 2500 pt/s
        est.record_idle_frame(1.0); // 1 s hold
        est.record_drag_update(0.0, 1.0, 0.016); // tiny 1 pt micro-jitter (62.5 pt/s < 250 floor)
        let (_, vy_jitter, _) = est.release_velocity(false, 0.0);
        assert_eq!(
            vy_jitter, 0.0,
            "hold-then-jitter must not revive stale pre-hold fling velocity: {vy_jitter}"
        );

        // 3. Catching a bouncing iOS scroller holds overscroll under the finger until lift.
        let mut catch_scene = build_vertical_scroll_scene(200.0, 600.0, true);
        catch_scene.set_scroll_platform(ScrollPlatform::Ios);
        let catch_owner = catch_scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let catch_sid = catch_scene.scrolls.scroll_for_node(catch_owner).unwrap();
        catch_scene.pointer_down(100.0, 50.0);
        catch_scene.pointer_move(100.0, 130.0, 0.016); // overscroll past top
        catch_scene.pointer_up(100.0, 130.0);
        catch_scene.advance(0.016);
        let caught_offset = catch_scene.scrolls.scroll(catch_sid).unwrap().offset_y;
        assert!(
            caught_offset < -10.0,
            "expected overscroll < -10, got {caught_offset}"
        );
        catch_scene.pointer_down(100.0, 130.0);
        catch_scene.advance(0.016);
        assert!(
            (catch_scene.scrolls.scroll(catch_sid).unwrap().offset_y - caught_offset).abs() < 1e-3,
            "touching a bouncing scroller must hold overscroll under the finger instead of snapping to 0"
        );
        catch_scene.pointer_up(100.0, 130.0);
        assert!(
            catch_scene
                .scrolls
                .scroll(catch_sid)
                .unwrap()
                .is_decelerating()
        );

        // 4. Disabled-axis Android fling aborts cleanly; pre-layout Android velocity projects after layout;
        //    writing PROP_SCROLL_OFFSET_X preserves active vertical fling.
        let mut a_scene = build_vertical_scroll_scene(200.0, 1000.0, true);
        a_scene.set_scroll_platform(ScrollPlatform::Android);
        let a_owner = a_scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        let a_sid = a_scene.scrolls.scroll_for_node(a_owner).unwrap();
        // Writing X velocity on a vertical scroller must not schedule forever.
        a_scene.scrolls.set_scroll_property(
            a_sid,
            PROP_SCROLL_VELOCITY_X,
            BorrowedValue::Number(1000.0),
        );
        assert!(!a_scene.advance(0.016).owes_time);
        // Writing Y velocity projects after layout and writing OFFSET_X preserves Y fling.
        a_scene.scrolls.set_scroll_property(
            a_sid,
            PROP_SCROLL_VELOCITY_Y,
            BorrowedValue::Number(1000.0),
        );
        a_scene.scrolls.set_scroll_property(
            a_sid,
            PROP_SCROLL_OFFSET_X,
            BorrowedValue::Number(0.0),
        );
        assert!(a_scene.scrolls.scroll(a_sid).unwrap().is_decelerating());
        for _ in 0..80 {
            a_scene.advance(0.016);
        }
        assert!(
            (a_scene.scrolls.scroll(a_sid).unwrap().offset_y - 194.31).abs() < 2.0,
            "Android velocity write should project ~194.3 dp even after OFFSET_X write, got {}",
            a_scene.scrolls.scroll(a_sid).unwrap().offset_y
        );
        // Switching direction mid-fling aborts the now-disabled axis cleanly.
        a_scene.scrolls.set_content_offset(a_sid, 0.0, 0.0);
        a_scene.scrolls.set_scroll_property(
            a_sid,
            PROP_SCROLL_VELOCITY_Y,
            BorrowedValue::Number(1000.0),
        );
        a_scene.advance(0.016);
        a_scene
            .scrolls
            .set_scroll_property(a_sid, PROP_DRAG_DIRECTION, BorrowedValue::Unsigned(0)); // horizontal only
        assert!(!a_scene.advance(0.016).owes_time);

        // 5. Zero drag_multiplier scales pre-slop samples so lift does not launch a phantom fling.
        let mut zero_mult = build_vertical_scroll_scene(200.0, 1000.0, true);
        zero_mult.set_scroll_platform(ScrollPlatform::Android);
        let z_owner = zero_mult.resolve_ref(ObjectRef::Id(1)).unwrap();
        let z_sid = zero_mult.scrolls.scroll_for_node(z_owner).unwrap();
        zero_mult.scrolls.set_scroll_property(
            z_sid,
            PROP_SCROLL_DRAG_MULTIPLIER,
            BorrowedValue::Number(0.0),
        );
        zero_mult.pointer_down(100.0, 150.0);
        zero_mult.pointer_move(100.0, 143.0, 0.016);
        zero_mult.pointer_move(100.0, 130.0, 0.016);
        zero_mult.pointer_up(100.0, 130.0);
        assert!(!zero_mult.scrolls.scroll(z_sid).unwrap().is_decelerating());

        // 6. Clamped scroll_region_by moves immediately (preserving C ABI contract).
        let mut clamped = build_vertical_scroll_scene(200.0, 1000.0, false);
        clamped.set_scroll_platform(ScrollPlatform::Ios);
        let c_owner = clamped.resolve_ref(ObjectRef::Id(1)).unwrap();
        let c_sid = clamped.scrolls.scroll_for_node(c_owner).unwrap();
        assert!(clamped.scroll_region_by(c_sid, 0.0, -120.0));
        assert!((clamped.scrolls.scroll(c_sid).unwrap().offset_y - 120.0).abs() < 1e-3);
        assert!(!clamped.advance(0.0).owes_time);
    }
}
