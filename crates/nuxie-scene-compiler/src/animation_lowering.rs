use crate::video::VideoBindingTarget;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::document_lowering::{
    DocumentRow, DocumentSource, SceneScriptInput, document_node_kind, script_inputs_from_payload,
};

const RIVE_LAYOUT_WIDTH_PROPERTY_KEY: u16 = 7;
const RIVE_LAYOUT_HEIGHT_PROPERTY_KEY: u16 = 8;
const RIVE_TRANSLATE_X_PROPERTY_KEY: u16 = 13;
const RIVE_TRANSLATE_Y_PROPERTY_KEY: u16 = 14;
const RIVE_ROTATION_PROPERTY_KEY: u16 = 15;
const RIVE_SCALE_X_PROPERTY_KEY: u16 = 16;
const RIVE_SCALE_Y_PROPERTY_KEY: u16 = 17;
const RIVE_WORLD_OPACITY_PROPERTY_KEY: u16 = 18;
const RIVE_PATH_WIDTH_PROPERTY_KEY: u16 = 20;
const RIVE_PATH_HEIGHT_PROPERTY_KEY: u16 = 21;
const RIVE_RECTANGLE_CORNER_RADIUS_TOP_LEFT_PROPERTY_KEY: u16 = 31;
const RIVE_COLOR_VALUE_PROPERTY_KEY: u16 = 37;
const RIVE_STROKE_THICKNESS_PROPERTY_KEY: u16 = 47;
const RIVE_RECTANGLE_CORNER_RADIUS_TOP_RIGHT_PROPERTY_KEY: u16 = 161;
const RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_LEFT_PROPERTY_KEY: u16 = 162;
const RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_RIGHT_PROPERTY_KEY: u16 = 163;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneAnimationLowering {
    /// Durable ProjectDO converter definitions. These remain semantic until a
    /// concrete scene sink materializes native Rive data-converter records.
    pub converters: Vec<SceneDataConverter>,
    pub view_models: Vec<SceneViewModel>,
    pub artboard_view_model_defaults: Vec<SceneArtboardViewModelAssignment>,
    pub animation_trees: Vec<SceneAnimationTree>,
    /// Authored ProjectDO/Journey press hosts for pointer listeners that this
    /// lowering actually emitted. This provenance is semantic compiler output,
    /// not a reconstruction from generated machine names.
    pub authored_press_targets: Vec<SceneAuthoredPressTarget>,
    pub generated_property_owners: Vec<SceneGeneratedPropertyOwner>,
    pub diagnostics: Vec<SceneAnimationLoweringDiagnostic>,
}

/// Property writers actually emitted for interaction visuals. Layer identity
/// survives composition; machine and order describe the final compiled owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneGeneratedPropertyOwner {
    pub artboard_id: String,
    pub authored_host_node_id: String,
    pub target: SceneAnimationTarget,
    pub property: SceneAnimationProperty,
    pub animation_id: String,
    pub machine_id: String,
    pub layer_id: String,
    pub layer_order: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneAuthoredPressTarget {
    pub artboard_id: String,
    pub target_node_id: String,
    pub authored_host_node_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneDataConverter {
    pub node_id: String,
    pub output_type: Option<SceneConverterOutputType>,
    pub kind: SceneDataConverterKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterOutputType {
    String,
    Number,
    Boolean,
    Color,
    Enum,
    List,
    ListIndex,
    Object,
    Image,
    Trigger,
    ViewModel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneDataConverterKind {
    Template {
        template: String,
    },
    Validate {
        rule: SceneConverterValidationRule,
        args: Map<String, Value>,
        invert: bool,
    },
    ListCount,
    Format {
        format: SceneConverterFormat,
        locale: Option<String>,
        time_zone: Option<String>,
        options: Map<String, Value>,
        trim_zeros: Option<bool>,
        commas: Option<bool>,
        decimals: Option<f64>,
    },
    Map {
        cases: Map<String, Value>,
        reverse_map: Option<Map<String, Value>>,
    },
    Math {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        op: SceneConverterMathOperation,
        value: Option<f64>,
        value_path: Option<SceneConverterValuePath>,
    },
    SystemDegsToRads { op: SceneConverterMathOperation, value: f64, parameter_bindings: Vec<(String, SceneConverterValuePath)> },
    SystemNormalizer { op: SceneConverterMathOperation, value: f64, parameter_bindings: Vec<(String, SceneConverterValuePath)> },
    RangeMap {
        easing: Option<SceneConverterEasing>,
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        min_input: f64,
        max_input: f64,
        min_output: f64,
        max_output: f64,
        clamp: Option<SceneConverterRangeClamp>,
        reverse: bool,
        modulo: bool,
    },
    ToNumber,
    Rounder {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        decimals: f64,
    },
    StringRemoveZeros,
    ToString {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        color_format: Option<String>,
        locale: Option<String>,
        decimals: Option<f64>,
        trim_zeros: Option<bool>,
        commas: Option<bool>,
    },
    StringTrim {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        mode: SceneConverterStringTrimMode,
    },
    BooleanNot,
    Trigger,
    Group {
        items: Vec<String>,
    },
    Formula {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        expression: String,
        random_mode: SceneConverterFormulaRandomMode,
    },
    Interpolate {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        duration_ms: f64,
        easing: Option<SceneConverterEasing>,
    },
    StringPad {
        parameter_bindings: Vec<(String, SceneConverterValuePath)>,
        length: f64,
        text: String,
        side: SceneConverterStringPadSide,
    },
    NumberToList {
        view_model_id: String,
    },
    Scripted {
        script_asset_id: String,
        script_inputs: Vec<SceneScriptInput>,
        input_bindings: Vec<(String, SceneConverterValuePath)>,
        input_bindings_once: bool,
    },
}

impl SceneDataConverterKind {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Template { .. } => "template",
            Self::Validate { .. } => "validate",
            Self::ListCount => "list_count",
            Self::Format { .. } => "format",
            Self::Map { .. } => "map",
            Self::Math { .. } => "math",
            Self::SystemDegsToRads { .. } => "system_degs_to_rads",
            Self::SystemNormalizer { .. } => "system_normalizer",
            Self::RangeMap { .. } => "range_map",
            Self::ToNumber => "to_number",
            Self::Rounder { .. } => "rounder",
            Self::StringRemoveZeros => "string_remove_zeros",
            Self::ToString { .. } => "to_string",
            Self::StringTrim { .. } => "string_trim",
            Self::BooleanNot => "boolean_not",
            Self::Trigger => "trigger",
            Self::Group { .. } => "group",
            Self::Formula { .. } => "formula",
            Self::Interpolate { .. } => "interpolate",
            Self::StringPad { .. } => "string_pad",
            Self::NumberToList { .. } => "number_to_list",
            Self::Scripted { .. } => "scripted",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterValidationRule {
    NonEmpty,
    Min,
    Max,
    Range,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterFormat {
    Currency,
    Date,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterMathOperation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Round,
    Floor,
    Ceil,
    Sqrt,
    Power,
    Exp,
    Log,
    Cos,
    Sin,
    Tan,
    Acos,
    Asin,
    Atan,
    Atan2,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneConverterValuePath {
    /// Compiler-resolved consuming model; never an authored path syntax.
    Scoped {
        view_model_node_id: String,
        path: Box<SceneConverterValuePath>,
    },
    Ids {
        path_ids: Vec<f64>,
        is_relative: Option<bool>,
        name_based: Option<bool>,
    },
    Path {
        path: String,
        view_model_name: Option<String>,
        is_relative: Option<bool>,
    },
}

impl SceneConverterValuePath {
    pub fn uses_binding_context(&self) -> bool {
        match self {
            Self::Scoped { .. } => false,
            Self::Ids { is_relative, .. } => *is_relative == Some(true),
            Self::Path { is_relative, view_model_name, .. } =>
                *is_relative == Some(true) || view_model_name.is_none(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterRangeClamp {
    None,
    Lower,
    Upper,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterStringTrimMode {
    Start,
    End,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SceneConverterEasing {
    Hold,
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Cubic {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterFormulaRandomMode {
    Cached,
    Always,
    SourceChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneConverterStringPadSide {
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationTree {
    pub node_id: String,
    pub artboard_id: Option<String>,
    pub default_state_machine_id: Option<String>,
    pub linear_animations: Vec<SceneLinearAnimation>,
    pub events: Vec<SceneAnimationEvent>,
    pub state_machines: Vec<SceneStateMachine>,
    pub data_binds: Vec<SceneDataBind>,
    /// The constraints on the bones drawn in the tree's artboard (file
    /// format decision 139). Each joins a bone's copies to a target that
    /// another row draws, so the tree that already joins rows mounts them.
    pub rig_constraints: Vec<SceneRigConstraintMount>,
    /// Rive's joysticks, each holding a timeline per axis at the moment a
    /// view-model number picks (file format decision 141).
    pub joysticks: Vec<SceneJoystick>,
}

/// One constraint on a rig's bone, as the animation tree mounts it: a Rive
/// constraint under each copy of the bone, following the target's shape.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneRigConstraintMount {
    /// `{svg row}::constraint/{n}`, the constraint's place in its rig.
    pub node_id: String,
    /// The bone it moves, by position in the rig.
    pub bone: usize,
    /// The `<svg>`'s row and every row whose copy of the bone carries it.
    pub copies: Vec<String>,
    /// The row that draws its target.
    pub target: Option<String>,
    pub constraint: crate::SceneRigConstraint,
}

/// One Rive `Joystick`: every frame, after the artboard's machines, it
/// holds each axis's timeline at the moment its number picks, -1 the
/// start, 0 the middle and 1 the end.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneJoystick {
    pub name: String,
    pub x: SceneJoystickAxis,
    pub y: SceneJoystickAxis,
}

/// One axis of a joystick: the timeline it holds, if any, and the number
/// that picks the moment, if any, which otherwise rests at 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneJoystickAxis {
    pub animation_id: Option<String>,
    pub value: Option<SceneViewModelNumberRef>,
    pub invert: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneViewModel {
    /// Global models bind by name through the runtime global slots.
    pub is_global: bool,
    pub node_id: String,
    pub name: String,
    pub view_model_path_id: u32,
    pub number_properties: Vec<SceneViewModelNumberProperty>,
    pub boolean_properties: Vec<SceneViewModelBooleanProperty>,
    pub string_properties: Vec<SceneViewModelStringProperty>,
    pub color_properties: Vec<SceneViewModelColorProperty>,
    pub image_properties: Vec<SceneViewModelImageProperty>,
    pub enum_properties: Vec<SceneViewModelEnumProperty>,
    pub trigger_properties: Vec<SceneViewModelTriggerProperty>,
    pub list_index_properties: Vec<SceneViewModelListIndexProperty>,
    pub child_properties: Vec<SceneViewModelChildProperty>,
    pub list_properties: Vec<SceneViewModelListProperty>,
    pub instances: Vec<SceneViewModelInstance>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelNumberProperty {
    pub name: String,
    pub property_id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelBooleanProperty {
    pub name: String,
    pub property_id: u32,
    pub default_value: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelStringProperty {
    pub name: String,
    pub property_id: u32,
    pub default_value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelColorProperty {
    pub name: String,
    pub property_id: u32,
    pub default_value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelImageProperty {
    pub name: String,
    pub property_id: u32,
    /// Durable ProjectDO asset id. The editor sink resolves it to one private
    /// Rive file-asset identity during retained mounting.
    pub default_asset_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelEnumProperty {
    pub name: String,
    pub property_id: u32,
    pub values: Vec<String>,
    pub default_value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelTriggerProperty {
    pub name: String,
    pub property_id: u32,
    pub default_value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelListIndexProperty {
    pub name: String,
    pub property_id: u32,
    pub default_value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelChildProperty {
    pub name: String,
    pub property_id: u32,
    pub child_view_model_node_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelListProperty {
    pub name: String,
    pub property_id: u32,
    pub item_view_model_node_id: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneViewModelInstance {
    pub node_id: String,
    pub name: Option<String>,
    pub number_values: Vec<SceneViewModelNumberValue>,
    pub boolean_values: Vec<SceneViewModelBooleanValue>,
    pub string_values: Vec<SceneViewModelStringValue>,
    pub color_values: Vec<SceneViewModelColorValue>,
    pub image_values: Vec<SceneViewModelImageValue>,
    pub enum_values: Vec<SceneViewModelEnumValue>,
    pub trigger_values: Vec<SceneViewModelTriggerValue>,
    pub list_index_values: Vec<SceneViewModelListIndexValue>,
    pub child_values: Vec<SceneViewModelChildValue>,
    pub list_values: Vec<SceneViewModelListValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneViewModelNumberValue {
    pub property_id: u32,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelBooleanValue {
    pub property_id: u32,
    pub value: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelStringValue {
    pub property_id: u32,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelColorValue {
    pub property_id: u32,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelImageValue {
    pub property_id: u32,
    pub asset_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelEnumValue {
    pub property_id: u32,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelTriggerValue {
    pub property_id: u32,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelListIndexValue {
    pub property_id: u32,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelChildValue {
    pub property_id: u32,
    pub instance_node_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelListValue {
    pub property_id: u32,
    pub item_instance_node_ids: Vec<String>,
}

/// A typed ViewModel catalog cannot be represented by the compiler graph
/// without dropping or coercing authored state. Public callers can construct
/// these semantic inputs directly, so the bridge rejects every lossy case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationGraphViewModelInstanceValuesError {
    pub code: String,
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for AnimationGraphViewModelInstanceValuesError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} at {}: {}",
            self.code, self.path, self.message
        )
    }
}

impl std::error::Error for AnimationGraphViewModelInstanceValuesError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneArtboardViewModelDefaults {
    pub view_model_node_id: String,
    pub instance_node_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneArtboardViewModelAssignment {
    pub artboard_id: String,
    pub defaults: SceneArtboardViewModelDefaults,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneDataBind {
    pub node_id: String,
    pub source: SceneViewModelNumberRef,
    pub target: SceneDataBindTarget,
    pub direction: SceneDataBindDirection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelNumberRef {
    pub view_model_node_id: String,
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneDataBindTarget {
    TransitionDuration {
        transition_node_id: String,
    },
    KeyedProperty {
        object_key: String,
        property_key: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneDataBindDirection {
    ToTarget,
    ToSource,
}

/// One semantic Rive event declared by durable ProjectDO animation data.
///
/// The document stores and addresses this identity without a compiler object
/// key. Compatibility `eventObjectKey` strings are normalized while lowering
/// and never escape this module.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationEvent {
    pub event_id: String,
    pub open_url: Option<SceneAnimationOpenUrl>,
    pub name: Option<String>,
    pub string_properties: Vec<SceneAnimationEventStringProperty>,
    /// Its number and yes/no properties.
    pub value_properties: Vec<SceneAnimationEventValueProperty>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationEventValueProperty {
    pub property_id: String,
    pub name: String,
    pub value: SceneAnimationEventValue,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SceneAnimationEventValue {
    Number(f32),
    Boolean(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneAnimationOpenUrl {
    pub url: String,
    pub target: String,
    pub value_from: Option<SceneViewModelPropertyRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneAnimationEventStringProperty {
    pub property_id: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneStateMachine {
    pub node_id: String,
    pub name: Option<String>,
    /// Transient runtime lifecycle intent for machines that must run inside
    /// every nested occurrence of their owning artboard. Durable ProjectDO
    /// state machines remain opt-in through authored instance bindings.
    pub instantiate_on_nested_occurrence: bool,
    pub inputs: Vec<SceneStateMachineInput>,
    pub listeners: Vec<SceneStateMachineListener>,
    pub layers: Vec<SceneStateMachineLayer>,
}

/// One ProjectDO-owned listener. Its target and typed source remain semantic
/// until retained mounting or cold publication resolves runtime identities.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneStateMachineListener {
    pub listener_id: String,
    pub name: Option<String>,
    pub target: SceneAnimationTarget,
    pub listener_type: SceneMachineListenerType,
    pub actions: Vec<SceneMachineListenerAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneMachineListenerType {
    KeyDown,
    KeyUp,
    Focus,
    Blur,
    TextInput,
    Keyboard,
    Enter,
    Exit,
    Down,
    Up,
    Move,
    Click,
    DragStart,
    DragEnd,
    Drag,
    Event { event_id: String },
    /// An event fired inside the component whose instance the listener
    /// targets (`sourceArtboardId` names the component's artboard). Upstream
    /// Rive delivers it when the instance's nested machine reports it
    /// (`StateMachineInstance::notifyEventListeners`, `source == target`).
    NestedEvent {
        artboard_id: String,
        event_id: String,
        /// The event's name, which the runtime matches in the component's
        /// artboard; filled once every tree is lowered.
        event_name: String,
    },
    ViewModel { source: SceneViewModelPropertyRef },
    Semantic { action: SceneSemanticAction },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneSemanticAction {
    Tap,
    Increase,
    Decrease,
}

impl SceneSemanticAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Tap => "tap",
            Self::Increase => "increase",
            Self::Decrease => "decrease",
        }
    }
}

impl SceneMachineListenerType {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Exit => "exit",
            Self::Down => "down",
            Self::Up => "up",
            Self::Move => "move",
            Self::TextInput => "textInput",
            Self::Keyboard => "keyboard",
            Self::KeyDown => "keydown",
            Self::KeyUp => "keyup",
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::Click => "click",
            Self::DragStart => "dragStart",
            Self::DragEnd => "dragEnd",
            Self::Drag => "drag",
            Self::Event { .. } | Self::NestedEvent { .. } => "event",
            Self::ViewModel { .. } => "viewModel",
            Self::Semantic { .. } => "semantic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelPropertyRef {
    pub view_model_node_id: String,
    /// Root model path id followed by child property ids, preserving the
    /// occurrence through which the scalar is reached.
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    pub kind: SceneViewModelPropertyKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneViewModelPropertyKind {
    Number,
    Boolean,
    String,
    Color,
    Image,
    Enum,
    Trigger,
    ListIndex,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneViewModelChangeValue {
    Number(f32),
    Boolean(bool),
    String(String),
    Color(u32),
    ImageAsset(String),
    Enum(u32),
    Trigger,
    ListIndex(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneViewModelChangeGuard {
    /// Boolean source whose negated live value feeds the listener action's
    /// bindable property before the action writes to `source`.
    pub disabled_source: SceneViewModelPropertyRef,
    pub boolean_not_converter_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneListenerBooleanValue {
    Set(bool),
    Toggle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneMachineListenerAction {
    FocusTarget { action_id: String },
    Scripted {
        action_id: String,
        script_asset_id: String,
        script_name: String,
    },
    Trigger {
        action_id: String,
        input_id: String,
    },
    Boolean {
        action_id: String,
        input_id: String,
        value: SceneListenerBooleanValue,
    },
    Number {
        action_id: String,
        input_id: String,
        value: f32,
    },
    FireEvent {
        action_id: String,
        event_id: String,
    },
    ViewModelChange {
        action_id: String,
        source: SceneViewModelPropertyRef,
        value: SceneViewModelChangeValue,
        guard: Option<SceneViewModelChangeGuard>,
    },
    /// Writes to `source` the live value of `from`, through `converter_id`
    /// when given (`valueFrom` in the document): upstream Rive's listener
    /// action with its value data-bound, for a set from another path, a
    /// computed set and a toggle.
    ViewModelChangeFrom {
        action_id: String,
        source: SceneViewModelPropertyRef,
        from: SceneViewModelPropertyRef,
        converter_id: Option<String>,
    },
    /// Writes to `source` what the event that fired the listener carries,
    /// through `converter_id` when given (`valueFrom.input` in the
    /// document): upstream Rive's `ListenerViewModelChange` with its
    /// `inputValue`, for a handler that reads the finger.
    ViewModelChangeInput {
        action_id: String,
        source: SceneViewModelPropertyRef,
        input: SceneListenerInputValue,
        converter_id: Option<String>,
    },
}

/// Unit playback owns physical input and local machine inputs. Host events,
/// scripts and authored model writes execute on the source Screen.
pub fn listener_action_is_local_motion(action_type: &str) -> bool {
    matches!(action_type, "focusTarget" | "triggerChange" | "boolChange" | "numberChange")
}

impl SceneMachineListenerAction {
    pub fn is_local_motion(&self) -> bool {
        // Use the normal row writer's vocabulary for both durable and lowered actions.
        let value = animation_graph_listener_action_value(self);
        listener_action_is_local_motion(value["type"].as_str().unwrap())
    }
}

/// Upstream Rive's `ListenerInputValue` entries a listener action reads from
/// the pointer event that fired it, in the state machine artboard's space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneListenerInputValue {
    PointerX,
    PointerY,
    PointerDeltaX,
    PointerDeltaY,
}

impl SceneListenerInputValue {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "pointerX" => Self::PointerX,
            "pointerY" => Self::PointerY,
            "pointerDeltaX" => Self::PointerDeltaX,
            "pointerDeltaY" => Self::PointerDeltaY,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::PointerX => "pointerX",
            Self::PointerY => "pointerY",
            Self::PointerDeltaX => "pointerDeltaX",
            Self::PointerDeltaY => "pointerDeltaY",
        }
    }

    /// The value of upstream `ListenerViewModelChange::inputValue`.
    pub fn wire_value(self) -> u32 {
        match self {
            Self::PointerX => 1,
            Self::PointerY => 2,
            Self::PointerDeltaX => 3,
            Self::PointerDeltaY => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneStateMachineInput {
    Number {
        input_id: String,
        name: String,
        default_value: f32,
    },
    Boolean {
        input_id: String,
        name: String,
        default_value: bool,
    },
    Trigger {
        input_id: String,
        name: String,
    },
}

impl SceneStateMachineInput {
    pub fn input_id(&self) -> &str {
        match self {
            Self::Number { input_id, .. }
            | Self::Boolean { input_id, .. }
            | Self::Trigger { input_id, .. } => input_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneStateMachineLayer {
    pub node_id: String,
    pub name: Option<String>,
    pub states: Vec<SceneLayerState>,
    pub transitions: Vec<SceneStateTransition>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneLayerState {
    Entry(SceneLayerStateBase),
    Any(SceneLayerStateBase),
    Exit(SceneLayerStateBase),
    Compatibility(SceneLayerStateBase),
    EmptyAnimation {
        base: SceneLayerStateBase,
        speed: f32,
    },
    Animation {
        base: SceneLayerStateBase,
        animation_id: String,
        speed: f32,
    },
    Blend1D {
        base: SceneLayerStateBase,
        value: SceneBlendValueSource,
        animations: Vec<SceneBlendAnimation1D>,
    },
    BlendDirect {
        base: SceneLayerStateBase,
        animations: Vec<SceneBlendAnimationDirect>,
    },
}

impl SceneLayerState {
    /// The state's kind, as the hold rule reads it.
    pub fn kind(&self) -> StateKind {
        match self {
            Self::Entry(_) => StateKind::Entry,
            Self::Any(_) => StateKind::Any,
            Self::Exit(_) => StateKind::Exit,
            Self::Compatibility(_)
            | Self::EmptyAnimation { .. }
            | Self::Animation { .. }
            | Self::Blend1D { .. }
            | Self::BlendDirect { .. } => StateKind::Other,
        }
    }

    pub fn node_id(&self) -> &str {
        match self {
            Self::Entry(base)
            | Self::Any(base)
            | Self::Exit(base)
            | Self::Compatibility(base)
            | Self::EmptyAnimation { base, .. }
            | Self::Animation { base, .. }
            | Self::Blend1D { base, .. }
            | Self::BlendDirect { base, .. } => &base.node_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneBlendValueSource {
    Literal(f32),
    StateMachineInput { input_id: String },
    ViewModelNumber(SceneViewModelNumberRef),
    /// A blend with no number to follow (a 1D blend's only): Rive's blend
    /// with no input, which plays as if the number were 0.
    Unset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneBlendAnimation1D {
    pub node_id: String,
    pub animation_id: String,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneBlendAnimationDirect {
    pub node_id: String,
    pub animation_id: String,
    pub mix: SceneBlendValueSource,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneLayerStateBase {
    pub node_id: String,
    pub random: bool,
    pub reset: bool,
    pub fire_actions: Vec<SceneStateFireAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneStateFireOccurs {
    AtStart,
    AtEnd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneStateFireAction {
    BooleanOnEntry {
        action_id: String,
        source: SceneViewModelPropertyRef,
        value: bool,
    },
    FireEvent {
        action_id: String,
        event_id: String,
        occurs: SceneStateFireOccurs,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneStateTransition {
    pub node_id: String,
    pub from_state_id: String,
    pub to_state_id: String,
    pub conditions: Vec<SceneStateTransitionCondition>,
    pub fire_actions: Vec<SceneStateFireAction>,
    pub mix: f32,
    pub mix_time_mode: SceneTransitionTimeMode,
    pub exit_time: Option<f32>,
    pub exit_time_mode: SceneTransitionTimeMode,
    pub random_weight: f32,
    pub enable_exit_time: bool,
    pub pause_on_exit: bool,
    pub enable_early_exit: bool,
    /// A hold (UNIV-5820): a transition to its own state that the layer
    /// stands still on while its conditions pass.
    pub hold: bool,
}

/// What kind of state a hold leaves, as the runtime's hold rule reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    Entry,
    Any,
    Exit,
    /// Every state that can play: an animation, a blend, an empty or a
    /// compatibility state.
    Other,
}

/// The first rule of the runtime's hold (docs/live-moves.md, "State holds")
/// that a transition flagged as a hold breaks, in that rule's words; None
/// when the runtime takes it. A hold goes from a state to itself, sits on no
/// Any, Entry or Exit state, enables no exit time and has at least one
/// condition. The animation graph checks the same rule.
pub fn hold_problem(
    from: &str,
    to: &str,
    from_kind: StateKind,
    exit_time: bool,
    conditions: usize,
) -> Option<&'static str> {
    if from != to {
        return Some("a hold goes from a state to itself");
    }
    if from_kind != StateKind::Other {
        return Some("a hold sits on no Any, Entry or Exit state");
    }
    if exit_time {
        return Some("a hold enables no exit time");
    }
    if conditions == 0 {
        return Some("a hold has at least one condition");
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneTransitionTimeMode {
    Milliseconds,
    Normalized,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneStateTransitionCondition {
    Trigger {
        input_id: String,
    },
    BooleanEquals {
        input_id: String,
        value: bool,
    },
    Number {
        input_id: String,
        comparator: SceneNumberComparator,
        value: f32,
    },
    ViewModelBooleanEquals {
        view_model_path_ids: Vec<u32>,
        property_id: u32,
        value: bool,
    },
    ViewModelStringComparison {
        view_model_path_ids: Vec<u32>,
        property_id: u32,
        comparator: SceneEqualityComparator,
        value: String,
    },
    ViewModelEnumEquals {
        view_model_path_ids: Vec<u32>,
        property_id: u32,
        value: u32,
    },
    ViewModelNumberComparison {
        view_model_path_ids: Vec<u32>,
        property_id: u32,
        comparator: SceneNumberComparator,
        value: f32,
    },
    ViewModelPropertyComparison {
        left: SceneViewModelPropertyRef,
        right: SceneViewModelPropertyRef,
        comparator: SceneNumberComparator,
    },
    ViewModelTrigger {
        view_model_path_ids: Vec<u32>,
        property_id: u32,
    },
}

/// Comparisons supported by non-ordered values such as strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneEqualityComparator {
    Eq,
    Neq,
}

impl SceneEqualityComparator {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
        }
    }
}

/// Closed ProjectDO/Rive number-condition vocabulary.
///
/// The semantic comparator survives document lowering without exposing the
/// runtime's encoded `opValue`; retained and cold adapters map it independently
/// to the same typed runtime primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneNumberComparator {
    Eq,
    Neq,
    Lte,
    Gte,
    Lt,
    Gt,
}

impl SceneNumberComparator {
    fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
            Self::Lte => "lte",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Gt => "gt",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneLinearAnimation {
    pub node_id: String,
    pub name: Option<String>,
    pub fps: f32,
    pub duration: f32,
    pub speed: f32,
    pub loop_value: u8,
    pub enable_work_area: Option<bool>,
    pub work_start: Option<f32>,
    pub work_end: Option<f32>,
    pub quantize: Option<bool>,
    pub tracks: Vec<SceneAnimationTrack>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationTrack {
    pub node_id: String,
    /// Compiler-owned tracks may target container roots unavailable to authored motion.
    pub generated: bool,
    pub target: SceneAnimationTarget,
    pub properties: Vec<SceneAnimationPropertyTrack>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneAnimationTarget {
    View {
        node_id: String,
        role: SceneAnimationTargetRole,
    },
    Compatibility {
        object_key: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SceneAnimationTargetRole {
    /// Generated opacity on the owning Screen artboard, including its backing.
    ScreenOpacity,
    TextInput,
    LayoutStyle,
    Layout,
    Text,
    TextStyle(usize),
    TextRun(usize),
    Gradient,
    GradientStop(usize),
    BoxGradient,
    Shape,
    Rectangle,
    FillColor,
    TextFillColor,
    Stroke,
    StrokeColor,
    Video,
    /// A scripted drawable tree's drawable, whose number inputs its
    /// tracks key by name.
    Script,
    /// A recording layer's custom properties (`CustomPropertyNumber` and
    /// `CustomPropertyBoolean`), on the layer's own row, which its tracks
    /// key by name.
    CustomProperty,
    /// A flight record (`LiveFlight`) on the Screen artboard the target's
    /// node names, by its key.
    LiveFlight(u32),
    /// A text's `TextModifierGroup`, by its position among the text's
    /// groups: its pose numbers.
    TextModifier(usize),
    /// A `TextModifierRange`, by its group's position and its own within
    /// the group: its window numbers.
    TextModifierRange(usize, usize),
    /// A bone of an `<svg>`'s rig, by its position in the rig. On the
    /// `<svg>` it is the bone the files key; on a part that follows the rig
    /// it is that part's copy, which lowering keys alike.
    Bone(usize),
    /// The node at the middle of a shape's box that a bone constraint
    /// follows (file format decision 139). Nothing keys it.
    RigTarget,
    /// The Rive `Shape` whose paths a follow-path constraint follows; a
    /// laid-out shape's `Shape` role keys its layout box instead. Nothing
    /// keys it.
    RigPath,
}

impl SceneAnimationTargetRole {
    fn from_str(value: &str) -> Option<Self> {
        match value {
            "screen_opacity" => Some(Self::ScreenOpacity),
            "gradient" => Some(Self::Gradient),
            "box_gradient" => Some(Self::BoxGradient),
            value if value.starts_with("gradient_stop:") => {
                value[14..].parse().ok().map(Self::GradientStop)
            }
            "script" => Some(Self::Script),
            "custom_property" => Some(Self::CustomProperty),
            "layout_style" => Some(Self::LayoutStyle),
            "layout" => Some(Self::Layout),
            "shape" => Some(Self::Shape),
            "rectangle" => Some(Self::Rectangle),
            "fill_color" => Some(Self::FillColor),
            "text_fill_color" => Some(Self::TextFillColor),
            "stroke" => Some(Self::Stroke),
            "stroke_color" => Some(Self::StrokeColor),
            "video" => Some(Self::Video),
            value => {
                if let Some(positions) = value.strip_prefix("text_modifier_range:") {
                    let (group, range) = text_modifier_range_positions(positions)?;
                    Some(Self::TextModifierRange(group, range))
                } else if let Some(bone) = value.strip_prefix("bone:") {
                    position(bone).map(Self::Bone)
                } else {
                    position(value.strip_prefix("text_modifier:")?).map(Self::TextModifier)
                }
            }
        }
    }
}

/// A position written in digits alone, as an object key and a role write
/// it.
fn position(text: &str) -> Option<usize> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// A range's `<group>:<range>` positions, one segment of its object key.
fn text_modifier_range_positions(text: &str) -> Option<(usize, usize)> {
    let (group, range) = text.split_once(':')?;
    Some((position(group)?, position(range)?))
}

/// The prefixes of a text modifier's object keys, each followed by the
/// positions segment and the text's row.
pub const TEXT_MODIFIER_OBJECT_KEY_PREFIX: &str = "view_text_modifier/";
pub const TEXT_MODIFIER_RANGE_OBJECT_KEY_PREFIX: &str = "view_text_modifier_range/";

/// The prefix of a bone's object key, followed by its position in the rig
/// and the `<svg>`'s row.
pub const BONE_OBJECT_KEY_PREFIX: &str = "view_bone/";

/// The text modifier or bone target an object key names, read back from
/// the key alone: a duplicated timeline's rows hold nothing else.
pub fn positional_target_from_object_key(object_key: &str) -> Option<SceneAnimationTarget> {
    let (role, rest) = if let Some(rest) = object_key.strip_prefix(BONE_OBJECT_KEY_PREFIX) {
        let (bone, node) = rest.split_once('/')?;
        (SceneAnimationTargetRole::Bone(position(bone)?), node)
    } else if let Some(rest) = object_key.strip_prefix(TEXT_MODIFIER_RANGE_OBJECT_KEY_PREFIX) {
        let (positions, node) = rest.split_once('/')?;
        let (group, range) = text_modifier_range_positions(positions)?;
        (SceneAnimationTargetRole::TextModifierRange(group, range), node)
    } else {
        let rest = object_key.strip_prefix(TEXT_MODIFIER_OBJECT_KEY_PREFIX)?;
        let (group, node) = rest.split_once('/')?;
        (SceneAnimationTargetRole::TextModifier(position(group)?), node)
    };
    (!rest.is_empty()).then(|| SceneAnimationTarget::View {
        node_id: rest.to_string(),
        role,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationPropertyTrack {
    pub node_id: String,
    pub property: SceneAnimationProperty,
    pub value_type: SceneAnimationValueType,
    pub mix_behavior: SceneAnimationMixBehavior,
    /// For a track of a scripted drawable's number input (the `Script`
    /// role), the input it keys: each input is its own Rive object
    /// (`ScriptInputNumber`), keyed on `propertyValue`. For a track of a
    /// recording layer (the `CustomProperty` role), the custom property it
    /// keys, named alike.
    pub script_input: Option<String>,
    pub key_frames: Vec<SceneAnimationKeyFrame>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneAnimationProperty {
    InsetLeft,
    InsetRight,
    InsetTop,
    InsetBottom,
    LayoutWidth,
    LayoutHeight,
    Width,
    Height,
    CornerRadiusTopLeft,
    CornerRadiusTopRight,
    CornerRadiusBottomRight,
    CornerRadiusBottomLeft,
    Color,
    StrokeThickness,
    TranslateX,
    TranslateY,
    Rotation,
    ScaleX,
    ScaleY,
    Opacity,
    Video(VideoBindingTarget),
    LiveFlight(LiveFlightProperty),
    TextModifier(TextModifierProperty),
    /// A bone's own number. Its turn and scale are `Rotation`, `ScaleX` and
    /// `ScaleY`, as on any transform.
    Bone(BoneProperty),
    /// `LayoutCssStyle.fadeOutside`: whether an element draws outside its
    /// Screen's fading picture during a step (nux-runtime `docs/live-moves.md`).
    FadeOutside,
    /// `LayoutCssStyle.aboveRank`: the order of elements marked to draw
    /// above every row of the step (mark 3).
    AboveRank,
    Compatibility { property_key: u16 },
}

/// A bone's own keyable number (defs/upstream-runtime/bones/bone.json and
/// root_bone.json).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoneProperty {
    Length,
    /// A root bone's position.
    X,
    Y,
}

impl BoneProperty {
    pub const fn property_key(self) -> u16 {
        match self {
            Self::Length => 89,
            Self::X => 90,
            Self::Y => 91,
        }
    }

    pub fn from_property_key(property_key: u16) -> Option<Self> {
        [Self::Length, Self::X, Self::Y]
            .into_iter()
            .find(|property| property.property_key() == property_key)
    }
}

/// A keyable number of a `TextModifierGroup` or a `TextModifierRange`
/// (defs/upstream-runtime/text/text_modifier_group.json and
/// text_modifier_range.json).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextModifierProperty {
    Opacity,
    X,
    Y,
    Rotation,
    ScaleX,
    ScaleY,
    OriginX,
    OriginY,
    ModifyFrom,
    ModifyTo,
    Strength,
    FalloffFrom,
    FalloffTo,
    Offset,
}

impl TextModifierProperty {
    pub const ALL: [Self; 14] = [
        Self::Opacity,
        Self::X,
        Self::Y,
        Self::Rotation,
        Self::ScaleX,
        Self::ScaleY,
        Self::OriginX,
        Self::OriginY,
        Self::ModifyFrom,
        Self::ModifyTo,
        Self::Strength,
        Self::FalloffFrom,
        Self::FalloffTo,
        Self::Offset,
    ];

    pub const fn property_key(self) -> u16 {
        match self {
            Self::Opacity => 324,
            Self::X => 322,
            Self::Y => 323,
            Self::Rotation => 332,
            Self::ScaleX => 330,
            Self::ScaleY => 331,
            Self::OriginX => 328,
            Self::OriginY => 329,
            Self::ModifyFrom => 327,
            Self::ModifyTo => 336,
            Self::Strength => 334,
            Self::FalloffFrom => 317,
            Self::FalloffTo => 318,
            Self::Offset => 319,
        }
    }

    pub fn from_property_key(property_key: u16) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|property| property.property_key() == property_key)
    }

    /// Whether the number is a range's, not its group's.
    pub const fn on_range(self) -> bool {
        matches!(
            self,
            Self::ModifyFrom
                | Self::ModifyTo
                | Self::Strength
                | Self::FalloffFrom
                | Self::FalloffTo
                | Self::Offset
        )
    }

    /// The name a text's `textModifiers` row gives the number, on the
    /// modifier or, for a range's number, on the range.
    pub const fn row_name(self) -> &'static str {
        match self {
            Self::Opacity => "opacity",
            Self::X => "x",
            Self::Y => "y",
            Self::Rotation => "rotation",
            Self::ScaleX => "scaleX",
            Self::ScaleY => "scaleY",
            Self::OriginX => "originX",
            Self::OriginY => "originY",
            Self::ModifyFrom => "modifyFrom",
            Self::ModifyTo => "modifyTo",
            Self::Strength => "strength",
            Self::FalloffFrom => "falloffFrom",
            Self::FalloffTo => "falloffTo",
            Self::Offset => "offset",
        }
    }

    pub fn from_row_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|property| property.row_name() == name)
    }
}

/// A keyable number of a flight, by the key its compiled track names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveFlightProperty {
    Progress,
    PathX,
    PathY,
    Fade,
    CornerTopLeft,
    CornerTopRight,
    CornerBottomRight,
    CornerBottomLeft,
    ShadowAlpha,
    ShadowRed,
    ShadowGreen,
    ShadowBlue,
    ShadowBlur,
    ShadowOffsetX,
    ShadowOffsetY,
}

impl LiveFlightProperty {
    pub const fn property_key(self) -> u16 {
        use crate::page_composition::live_move_records::{
            CORNER_BOTTOM_LEFT, CORNER_BOTTOM_RIGHT, CORNER_TOP_LEFT, CORNER_TOP_RIGHT, FADE,
            PATH_X, PATH_Y, PROGRESS, SHADOW_ALPHA, SHADOW_BLUE, SHADOW_BLUR, SHADOW_GREEN,
            SHADOW_OFFSET_X, SHADOW_OFFSET_Y, SHADOW_RED,
        };
        match self {
            Self::Progress => PROGRESS,
            Self::PathX => PATH_X,
            Self::PathY => PATH_Y,
            Self::Fade => FADE,
            Self::CornerTopLeft => CORNER_TOP_LEFT,
            Self::CornerTopRight => CORNER_TOP_RIGHT,
            Self::CornerBottomRight => CORNER_BOTTOM_RIGHT,
            Self::CornerBottomLeft => CORNER_BOTTOM_LEFT,
            Self::ShadowAlpha => SHADOW_ALPHA,
            Self::ShadowRed => SHADOW_RED,
            Self::ShadowGreen => SHADOW_GREEN,
            Self::ShadowBlue => SHADOW_BLUE,
            Self::ShadowBlur => SHADOW_BLUR,
            Self::ShadowOffsetX => SHADOW_OFFSET_X,
            Self::ShadowOffsetY => SHADOW_OFFSET_Y,
        }
    }

    pub const fn from_property_key(property_key: u16) -> Option<Self> {
        use crate::page_composition::live_move_records::{
            CORNER_BOTTOM_LEFT, CORNER_BOTTOM_RIGHT, CORNER_TOP_LEFT, CORNER_TOP_RIGHT, FADE,
            PATH_X, PATH_Y, PROGRESS, SHADOW_ALPHA, SHADOW_BLUE, SHADOW_BLUR, SHADOW_GREEN,
            SHADOW_OFFSET_X, SHADOW_OFFSET_Y, SHADOW_RED,
        };
        match property_key {
            PROGRESS => Some(Self::Progress),
            PATH_X => Some(Self::PathX),
            PATH_Y => Some(Self::PathY),
            FADE => Some(Self::Fade),
            CORNER_TOP_LEFT => Some(Self::CornerTopLeft),
            CORNER_TOP_RIGHT => Some(Self::CornerTopRight),
            CORNER_BOTTOM_RIGHT => Some(Self::CornerBottomRight),
            CORNER_BOTTOM_LEFT => Some(Self::CornerBottomLeft),
            SHADOW_ALPHA => Some(Self::ShadowAlpha),
            SHADOW_RED => Some(Self::ShadowRed),
            SHADOW_GREEN => Some(Self::ShadowGreen),
            SHADOW_BLUE => Some(Self::ShadowBlue),
            SHADOW_BLUR => Some(Self::ShadowBlur),
            SHADOW_OFFSET_X => Some(Self::ShadowOffsetX),
            SHADOW_OFFSET_Y => Some(Self::ShadowOffsetY),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneAnimationValueType {
    Number,
    Color,
    Boolean,
    Uint,
    Id,
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneAnimationMixBehavior {
    Interpolate,
    Discrete,
    ForceFullMix,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneAnimationKeyFrame {
    pub node_id: String,
    pub frame: f32,
    pub value_type: SceneAnimationValueType,
    pub value: Value,
    pub interpolation: Option<Value>,
    /// The color token a color key names. `value` is the token's light
    /// color, which a reader that does not follow the theme sees.
    pub theme: Option<SceneAnimationKeyTheme>,
}

/// What a color key that names a token follows.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneAnimationKeyTheme {
    /// The token as written (`--brand`): its Screen holds it as one color,
    /// so the key follows nothing yet. It still reads the theme, and is
    /// mounted again when the Screen gives the token a dark color.
    Token(String),
    /// The `Theme` color its Screen holds the token as.
    Color(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneAnimationLoweringDiagnostic {
    pub code: String,
    pub severity: String,
    pub node_id: String,
    pub path: String,
    pub message: String,
}

impl SceneAnimationValueType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Color => "color",
            Self::Boolean => "boolean",
            Self::Uint => "uint",
            Self::Id => "id",
            Self::String => "string",
        }
    }
}

impl SceneAnimationMixBehavior {
    fn as_str(self) -> &'static str {
        match self {
            Self::Interpolate => "interpolate",
            Self::Discrete => "discrete",
            Self::ForceFullMix => "forceFullMix",
        }
    }
}

/// Decode the bridge's semantic listener key. Subtree transport uses the same
/// ownership identity as animation lowering without reconstructing target keys.
pub fn view_listener_target(key: &str) -> Option<SceneAnimationTarget> {
    let (node_id, role) = if let Some(run) = key.strip_prefix("view_text_run/") {
        let (index, node) = run.split_once('/')?;
        if node.is_empty() {
            return None;
        }
        (node, SceneAnimationTargetRole::TextRun(index.parse().ok()?))
    } else {
        (
            key.strip_prefix("view_input/")
                .or_else(|| key.strip_prefix("view_shape/"))
                .or_else(|| key.strip_prefix("view/"))
                .unwrap_or(key),
            if key.starts_with("view_input/") {
                SceneAnimationTargetRole::TextInput
            } else {
                SceneAnimationTargetRole::Shape
            },
        )
    };
    Some(SceneAnimationTarget::View {
        node_id: node_id.to_owned(),
        role,
    })
}

impl SceneAnimationTarget {
    pub fn animation_graph_object_key(&self, artboard_id: Option<&str>) -> String {
        match self {
            Self::View { node_id, role } => match role {
                SceneAnimationTargetRole::ScreenOpacity => format!("screen_opacity/{node_id}"),
                SceneAnimationTargetRole::Gradient => format!("view_gradient/{node_id}"),
                SceneAnimationTargetRole::GradientStop(index) => {
                    format!("view_gradient_stop/{index}/{node_id}")
                }
                SceneAnimationTargetRole::BoxGradient => format!("view_box_gradient/{node_id}"),
                SceneAnimationTargetRole::TextInput => format!("view_input/{node_id}"),
                SceneAnimationTargetRole::Text => format!("{}/text", crate::rive_scene_view_prefix(artboard_id.unwrap_or_default(), node_id)),
                SceneAnimationTargetRole::TextStyle(index) => {
                    let prefix = format!("{}/text-style", crate::rive_scene_view_prefix(artboard_id.unwrap_or_default(), node_id));
                    if *index == 0 { prefix } else { format!("{prefix}/{index}") }
                }
                SceneAnimationTargetRole::TextRun(index) => format!("view_text_run/{index}/{node_id}"),
                SceneAnimationTargetRole::LayoutStyle => crate::document_lowering::SceneAuthoredLayoutId {
                    node_id: node_id.clone(), role: crate::document_lowering::SceneAuthoredLayoutRole::Item,
                }.style_object_key(),
                SceneAnimationTargetRole::Layout => format!("view_layout/{node_id}/item"),
                SceneAnimationTargetRole::Shape => format!("view_shape/{node_id}"),
                SceneAnimationTargetRole::Rectangle => format!("view_rectangle/{node_id}"),
                SceneAnimationTargetRole::FillColor => format!("view_color/{node_id}"),
                SceneAnimationTargetRole::TextFillColor => format!(
                    "artboard/{}/{}/text-fill-color",
                    artboard_id.unwrap_or_default(),
                    crate::rive_scene_object_key_node_id(node_id),
                ),
                SceneAnimationTargetRole::Stroke => format!("view_stroke/{node_id}"),
                SceneAnimationTargetRole::Video => format!("view_video/{node_id}"),
                SceneAnimationTargetRole::StrokeColor => {
                    format!("view_stroke_color/{node_id}")
                }
                SceneAnimationTargetRole::Script => format!("script/{node_id}"),
                SceneAnimationTargetRole::CustomProperty => format!("custom_property/{node_id}"),
                SceneAnimationTargetRole::LiveFlight(key) => format!("live_flight/{key}/{node_id}"),
                SceneAnimationTargetRole::TextModifier(group) => {
                    format!("{TEXT_MODIFIER_OBJECT_KEY_PREFIX}{group}/{node_id}")
                }
                SceneAnimationTargetRole::TextModifierRange(group, range) => {
                    format!("{TEXT_MODIFIER_RANGE_OBJECT_KEY_PREFIX}{group}:{range}/{node_id}")
                }
                SceneAnimationTargetRole::Bone(bone) => {
                    format!("{BONE_OBJECT_KEY_PREFIX}{bone}/{node_id}")
                }
                SceneAnimationTargetRole::RigTarget => format!("view_rig_target/{node_id}"),
                SceneAnimationTargetRole::RigPath => format!("view_rig_path/{node_id}"),
            },
            Self::Compatibility { object_key } => object_key.clone(),
        }
    }
}

impl SceneAnimationProperty {
    pub fn animation_graph_property_key(self) -> u16 {
        match self {
            Self::InsetLeft => 516,
            Self::InsetRight => 517,
            Self::InsetTop => 518,
            Self::InsetBottom => 519,
            Self::LayoutWidth => RIVE_LAYOUT_WIDTH_PROPERTY_KEY,
            Self::LayoutHeight => RIVE_LAYOUT_HEIGHT_PROPERTY_KEY,
            Self::Width => RIVE_PATH_WIDTH_PROPERTY_KEY,
            Self::Height => RIVE_PATH_HEIGHT_PROPERTY_KEY,
            Self::CornerRadiusTopLeft => RIVE_RECTANGLE_CORNER_RADIUS_TOP_LEFT_PROPERTY_KEY,
            Self::CornerRadiusTopRight => RIVE_RECTANGLE_CORNER_RADIUS_TOP_RIGHT_PROPERTY_KEY,
            Self::CornerRadiusBottomRight => RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_RIGHT_PROPERTY_KEY,
            Self::CornerRadiusBottomLeft => RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_LEFT_PROPERTY_KEY,
            Self::Color => RIVE_COLOR_VALUE_PROPERTY_KEY,
            Self::StrokeThickness => RIVE_STROKE_THICKNESS_PROPERTY_KEY,
            Self::TranslateX => RIVE_TRANSLATE_X_PROPERTY_KEY,
            Self::TranslateY => RIVE_TRANSLATE_Y_PROPERTY_KEY,
            Self::Rotation => RIVE_ROTATION_PROPERTY_KEY,
            Self::ScaleX => RIVE_SCALE_X_PROPERTY_KEY,
            Self::ScaleY => RIVE_SCALE_Y_PROPERTY_KEY,
            Self::Opacity => RIVE_WORLD_OPACITY_PROPERTY_KEY,
            Self::Video(property) => property.property_key(),
            Self::LiveFlight(property) => property.property_key(),
            Self::TextModifier(property) => property.property_key(),
            Self::Bone(property) => property.property_key(),
            Self::FadeOutside => FADE_OUTSIDE_PROPERTY_KEY,
            Self::AboveRank => ABOVE_RANK_PROPERTY_KEY,
            Self::Compatibility { property_key } => property_key,
        }
    }
}

/// The key of `LayoutCssStyle.fadeOutside` (`defs/nuxie/layout_css_style.json`).
pub const FADE_OUTSIDE_PROPERTY_KEY: u16 = 61106;

/// The key of `LayoutCssStyle.aboveRank` (`defs/nuxie/layout_css_style.json`).
pub const ABOVE_RANK_PROPERTY_KEY: u16 = 61107;

fn scene_animation_property(property_key: u16) -> SceneAnimationProperty {
    if let Some(property) = TextModifierProperty::from_property_key(property_key) {
        return SceneAnimationProperty::TextModifier(property);
    }
    if let Some(property) = BoneProperty::from_property_key(property_key) {
        return SceneAnimationProperty::Bone(property);
    }
    match property_key {
        516 => SceneAnimationProperty::InsetLeft,
        517 => SceneAnimationProperty::InsetRight,
        518 => SceneAnimationProperty::InsetTop,
        519 => SceneAnimationProperty::InsetBottom,        RIVE_LAYOUT_WIDTH_PROPERTY_KEY => SceneAnimationProperty::LayoutWidth,
        RIVE_LAYOUT_HEIGHT_PROPERTY_KEY => SceneAnimationProperty::LayoutHeight,
        RIVE_PATH_WIDTH_PROPERTY_KEY => SceneAnimationProperty::Width,
        RIVE_PATH_HEIGHT_PROPERTY_KEY => SceneAnimationProperty::Height,
        RIVE_RECTANGLE_CORNER_RADIUS_TOP_LEFT_PROPERTY_KEY => {
            SceneAnimationProperty::CornerRadiusTopLeft
        }
        RIVE_RECTANGLE_CORNER_RADIUS_TOP_RIGHT_PROPERTY_KEY => {
            SceneAnimationProperty::CornerRadiusTopRight
        }
        RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_RIGHT_PROPERTY_KEY => {
            SceneAnimationProperty::CornerRadiusBottomRight
        }
        RIVE_RECTANGLE_CORNER_RADIUS_BOTTOM_LEFT_PROPERTY_KEY => {
            SceneAnimationProperty::CornerRadiusBottomLeft
        }
        RIVE_COLOR_VALUE_PROPERTY_KEY => SceneAnimationProperty::Color,
        RIVE_STROKE_THICKNESS_PROPERTY_KEY => SceneAnimationProperty::StrokeThickness,
        RIVE_TRANSLATE_X_PROPERTY_KEY => SceneAnimationProperty::TranslateX,
        RIVE_TRANSLATE_Y_PROPERTY_KEY => SceneAnimationProperty::TranslateY,
        RIVE_ROTATION_PROPERTY_KEY => SceneAnimationProperty::Rotation,
        RIVE_SCALE_X_PROPERTY_KEY => SceneAnimationProperty::ScaleX,
        RIVE_SCALE_Y_PROPERTY_KEY => SceneAnimationProperty::ScaleY,
        RIVE_WORLD_OPACITY_PROPERTY_KEY => SceneAnimationProperty::Opacity,
        FADE_OUTSIDE_PROPERTY_KEY => SceneAnimationProperty::FadeOutside,
        ABOVE_RANK_PROPERTY_KEY => SceneAnimationProperty::AboveRank,
        property_key => match LiveFlightProperty::from_property_key(property_key) {
            Some(property) => SceneAnimationProperty::LiveFlight(property),
            None => match VideoBindingTarget::from_property_key(property_key) { Some(property) => SceneAnimationProperty::Video(property), None => SceneAnimationProperty::Compatibility { property_key } },
        },
    }
}

/// Convert the typed document-shaped animation lowering to the canonical
/// animation-graph values consumed by the animation graph builder.
///
/// Raw ProjectDO `objectKey`/`propertyKey` compatibility stays private to
/// this module: callers either use the typed target/property or consume the
/// already-lowered graph value.
pub fn animation_graph_linear_animation_values(trees: &[SceneAnimationTree]) -> Vec<Value> {
    trees
        .iter()
        .flat_map(|tree| {
            tree.linear_animations.iter().map(|animation| {
                let keyed_objects = animation
                    .tracks
                    .iter()
                    .map(|track| {
                        let keyed_properties = track
                            .properties
                            .iter()
                            .map(|property| {
                                let key_frames = property
                                    .key_frames
                                    .iter()
                                    .map(|frame| {
                                        let mut value = Map::new();
                                        value.insert(
                                            "id".to_string(),
                                            Value::String(frame.node_id.clone()),
                                        );
                                        value.insert("frame".to_string(), Value::from(frame.frame));
                                        value.insert(
                                            "valueType".to_string(),
                                            Value::String(frame.value_type.as_str().to_string()),
                                        );
                                        value.insert("value".to_string(), frame.value.clone());
                                        if let Some(interpolation) = &frame.interpolation {
                                            value.insert(
                                                "interpolation".to_string(),
                                                interpolation.clone(),
                                            );
                                        }
                                        Value::Object(value)
                                    })
                                    .collect::<Vec<_>>();
                                let mut value = Map::new();
                                value.insert(
                                    "id".to_string(),
                                    Value::String(property.node_id.clone()),
                                );
                                value.insert(
                                    "propertyKey".to_string(),
                                    Value::from(property.property.animation_graph_property_key()),
                                );
                                value.insert(
                                    "valueType".to_string(),
                                    Value::String(property.value_type.as_str().to_string()),
                                );
                                value.insert(
                                    "mixBehavior".to_string(),
                                    Value::String(property.mix_behavior.as_str().to_string()),
                                );
                                value.insert("keyFrames".to_string(), Value::Array(key_frames));
                                Value::Object(value)
                            })
                            .collect::<Vec<_>>();
                        let mut value = Map::new();
                        value.insert("id".to_string(), Value::String(track.node_id.clone()));
                        value.insert(
                            "objectKey".to_string(),
                            Value::String(
                                track
                                    .target
                                    .animation_graph_object_key(tree.artboard_id.as_deref()),
                            ),
                        );
                        value.insert(
                            "keyedProperties".to_string(),
                            Value::Array(keyed_properties),
                        );
                        Value::Object(value)
                    })
                    .collect::<Vec<_>>();
                let mut value = Map::new();
                value.insert("id".to_string(), Value::String(animation.node_id.clone()));
                if let Some(name) = &animation.name {
                    value.insert("name".to_string(), Value::String(name.clone()));
                }
                if let Some(artboard_id) = &tree.artboard_id {
                    value.insert("artboardId".to_string(), Value::String(artboard_id.clone()));
                }
                value.insert("fps".to_string(), Value::from(animation.fps));
                value.insert("duration".to_string(), Value::from(animation.duration));
                value.insert("speed".to_string(), Value::from(animation.speed));
                value.insert("loopValue".to_string(), Value::from(animation.loop_value));
                if let Some(enable_work_area) = animation.enable_work_area {
                    value.insert("enableWorkArea".to_string(), Value::Bool(enable_work_area));
                }
                if let Some(work_start) = animation.work_start {
                    value.insert("workStart".to_string(), Value::from(work_start));
                }
                if let Some(work_end) = animation.work_end {
                    value.insert("workEnd".to_string(), Value::from(work_end));
                }
                if let Some(quantize) = animation.quantize {
                    value.insert("quantize".to_string(), Value::Bool(quantize));
                }
                value.insert("keyedObjects".to_string(), Value::Array(keyed_objects));
                Value::Object(value)
            })
        })
        .collect()
}

/// Convert semantic event declarations to the compiler graph's private data
/// form. Compiler object keys are introduced only here, below the shared
/// document-shaped lowering boundary.
pub fn animation_graph_event_values(trees: &[SceneAnimationTree]) -> Vec<Value> {
    trees
        .iter()
        .flat_map(|tree| {
            tree.events.iter().map(|event| {
                let mut value = Map::new();
                value.insert("id".to_string(), Value::String(event.event_id.clone()));
                if let Some(open_url) = &event.open_url {
                    value.insert("openUrl".to_string(), serde_json::json!({
                        "url": open_url.url, "target": open_url.target,
                    }));
                }
                if let Some(name) = &event.name {
                    value.insert("name".to_string(), Value::String(name.clone()));
                }
                if let Some(artboard_id) = &tree.artboard_id {
                    value.insert("artboardId".to_string(), Value::String(artboard_id.clone()));
                }
                value.insert(
                    "properties".to_string(),
                    Value::Array(
                        event
                            .string_properties
                            .iter()
                            .map(|property| {
                                serde_json::json!({
                                    "id": property.property_id,
                                    "name": property.name,
                                    "type": "string",
                                    "value": property.value,
                                })
                            })
                            .collect(),
                    ),
                );
                Value::Object(value)
            })
        })
        .collect()
}

fn animation_graph_fire_action_value(action: &SceneStateFireAction) -> Value {
    match action {
        SceneStateFireAction::BooleanOnEntry {
            action_id,
            source,
            value,
        } => serde_json::json!({
            "id": action_id,
            "type": "viewModelChange",
            "ref": {"viewModelPathIds": source.view_model_path_ids, "propertyId": source.property_id, "kind": "boolean"},
            "value": value,
            "occurs": "atStart",
        }),
        SceneStateFireAction::FireEvent {
            action_id,
            event_id,
            occurs,
        } => serde_json::json!({
            "id": action_id,
            "type": "fireEvent",
            "eventObjectKey": format!("event/{event_id}"),
            "occurs": match occurs {
                SceneStateFireOccurs::AtStart => "atStart",
                SceneStateFireOccurs::AtEnd => "atEnd",
            },
        }),
    }
}

fn animation_graph_state_value(state: &SceneLayerState) -> Value {
    let (base, state_type) = match state {
        SceneLayerState::Entry(base) => (base, "entry"),
        SceneLayerState::Any(base) => (base, "any"),
        SceneLayerState::Exit(base) => (base, "exit"),
        SceneLayerState::Compatibility(base) => (base, "exit"),
        SceneLayerState::EmptyAnimation { base, .. } => (base, "animation"),
        SceneLayerState::Animation { base, .. } => (base, "animation"),
        SceneLayerState::Blend1D { base, .. } => (base, "blend1D"),
        SceneLayerState::BlendDirect { base, .. } => (base, "blendDirect"),
    };
    let mut value = Map::from_iter([
        ("id".to_string(), Value::String(base.node_id.clone())),
        ("type".to_string(), Value::String(state_type.to_string())),
    ]);
    if base.random {
        value.insert("random".to_string(), Value::Bool(true));
    }
    if base.reset {
        value.insert("reset".to_string(), Value::Bool(true));
    }
    if !base.fire_actions.is_empty() {
        value.insert(
            "fireActions".to_string(),
            Value::Array(
                base.fire_actions
                    .iter()
                    .map(animation_graph_fire_action_value)
                    .collect(),
            ),
        );
    }
    match state {
        SceneLayerState::EmptyAnimation { speed, .. } => {
            value.insert("speed".to_string(), Value::from(*speed));
        }
        SceneLayerState::Animation {
            animation_id,
            speed,
            ..
        } => {
            value.insert(
                "animationId".to_string(),
                Value::String(animation_id.clone()),
            );
            value.insert("speed".to_string(), Value::from(*speed));
        }
        _ => {}
    }
    match state {
        SceneLayerState::Blend1D {
            value: source,
            animations,
            ..
        } => {
            value.insert("value".to_string(), animation_graph_blend_value(source));
            value.insert(
                "animations".to_string(),
                Value::Array(
                    animations
                        .iter()
                        .map(|animation| {
                            serde_json::json!({
                                "id": animation.node_id,
                                "animationId": animation.animation_id,
                                "value": animation.value,
                            })
                        })
                        .collect(),
                ),
            );
        }
        SceneLayerState::BlendDirect { animations, .. } => {
            value.insert(
                "animations".to_string(),
                Value::Array(
                    animations
                        .iter()
                        .map(|animation| {
                            serde_json::json!({
                                "id": animation.node_id,
                                "animationId": animation.animation_id,
                                "mix": animation_graph_blend_value(&animation.mix),
                            })
                        })
                        .collect(),
                ),
            );
        }
        _ => {}
    }
    Value::Object(value)
}

fn animation_graph_blend_value(source: &SceneBlendValueSource) -> Value {
    match source {
        SceneBlendValueSource::Unset => serde_json::json!({ "kind": "unset" }),
        SceneBlendValueSource::Literal(value) => {
            serde_json::json!({ "kind": "literal", "value": value })
        }
        SceneBlendValueSource::StateMachineInput { input_id } => {
            serde_json::json!({ "kind": "stateMachineInput", "inputId": input_id })
        }
        SceneBlendValueSource::ViewModelNumber(source) => serde_json::json!({
            "kind": "bindableProperty",
            "ref": {
                "viewModelPathIds": source.view_model_path_ids,
                "propertyId": source.property_id,
            }
        }),
    }
}

fn animation_graph_transition_condition_value(condition: &SceneStateTransitionCondition) -> Value {
    match condition {
        SceneStateTransitionCondition::Trigger { input_id } => serde_json::json!({
            "kind": "input", "inputId": input_id, "comparator": "fired"
        }),
        SceneStateTransitionCondition::BooleanEquals { input_id, value } => serde_json::json!({
            "kind": "input", "inputId": input_id, "comparator": "eq", "value": value
        }),
        SceneStateTransitionCondition::Number {
            input_id,
            comparator,
            value,
        } => serde_json::json!({
            "kind": "input", "inputId": input_id, "comparator": comparator.as_str(), "value": value
        }),
        SceneStateTransitionCondition::ViewModelBooleanEquals {
            view_model_path_ids,
            property_id,
            value,
        } => serde_json::json!({
            "kind": "viewModel", "viewModelPathIds": view_model_path_ids,
            "propertyId": property_id, "comparator": "eq", "value": value
        }),
        SceneStateTransitionCondition::ViewModelStringComparison {
            view_model_path_ids,
            property_id,
            comparator,
            value,
        } => serde_json::json!({
            "kind": "viewModel", "viewModelPathIds": view_model_path_ids,
            "propertyId": property_id, "comparator": comparator.as_str(), "value": value
        }),
        SceneStateTransitionCondition::ViewModelEnumEquals {
            view_model_path_ids,
            property_id,
            value,
        } => serde_json::json!({
            "kind": "viewModel", "viewModelPathIds": view_model_path_ids,
            "propertyId": property_id, "comparator": "eq", "value": value
        }),
        SceneStateTransitionCondition::ViewModelNumberComparison {
            view_model_path_ids,
            property_id,
            comparator,
            value,
        } => serde_json::json!({
            "kind": "viewModel", "viewModelPathIds": view_model_path_ids,
            "propertyId": property_id, "comparator": comparator.as_str(), "value": value
        }),
        SceneStateTransitionCondition::ViewModelPropertyComparison {
            left,
            right,
            comparator,
        } => serde_json::json!({
            "kind": "bindableProperty",
            "ref": { "viewModelPathIds": left.view_model_path_ids, "propertyId": left.property_id },
            "comparator": comparator.as_str(),
            "valueFrom": { "ref": { "viewModelPathIds": right.view_model_path_ids, "propertyId": right.property_id } },
        }),
        SceneStateTransitionCondition::ViewModelTrigger {
            view_model_path_ids,
            property_id,
        } => serde_json::json!({
            "kind": "viewModel", "viewModelPathIds": view_model_path_ids,
            "propertyId": property_id, "comparator": "fired"
        }),
    }
}

fn animation_graph_transition_value(transition: &SceneStateTransition) -> Value {
    let mut value = Map::from_iter([
        ("id".to_string(), Value::String(transition.node_id.clone())),
        (
            "fromStateId".to_string(),
            Value::String(transition.from_state_id.clone()),
        ),
        (
            "toStateId".to_string(),
            Value::String(transition.to_state_id.clone()),
        ),
        (
            "conditions".to_string(),
            Value::Array(
                transition
                    .conditions
                    .iter()
                    .map(animation_graph_transition_condition_value)
                    .collect(),
            ),
        ),
        ("mix".to_string(), Value::from(transition.mix)),
        (
            "mixTimeMode".to_string(),
            Value::String(
                match transition.mix_time_mode {
                    SceneTransitionTimeMode::Milliseconds => "milliseconds",
                    SceneTransitionTimeMode::Normalized => "normalized",
                }
                .to_string(),
            ),
        ),
    ]);
    if let Some(exit_time) = transition.exit_time {
        value.insert(
            "exitTime".to_string(),
            Value::from(match transition.exit_time_mode {
                // ProjectDO retains exact millisecond values while the
                // compiler graph's non-normalized exit-time vocabulary is
                // seconds. The compiler converts seconds back to the Rive
                // runtime's millisecond integer.
                SceneTransitionTimeMode::Milliseconds => exit_time / 1000.0,
                SceneTransitionTimeMode::Normalized => exit_time,
            }),
        );
    }
    value.insert(
        "exitTimeMode".to_string(),
        Value::String(
            match transition.exit_time_mode {
                SceneTransitionTimeMode::Milliseconds => "seconds",
                SceneTransitionTimeMode::Normalized => "normalized",
            }
            .to_string(),
        ),
    );
    value.insert(
        "randomWeight".to_string(),
        Value::from(transition.random_weight),
    );
    value.insert(
        "enableExitTime".to_string(),
        Value::Bool(transition.enable_exit_time),
    );
    value.insert(
        "pauseOnExit".to_string(),
        Value::Bool(transition.pause_on_exit),
    );
    if transition.enable_early_exit {
        value.insert("enableEarlyExit".to_string(), Value::Bool(true));
    }
    if transition.hold {
        value.insert("hold".to_string(), Value::Bool(true));
    }
    if !transition.fire_actions.is_empty() {
        value.insert(
            "fireActions".to_string(),
            Value::Array(
                transition
                    .fire_actions
                    .iter()
                    .map(animation_graph_fire_action_value)
                    .collect(),
            ),
        );
    }
    Value::Object(value)
}

fn animation_graph_input_value(input: &SceneStateMachineInput) -> Value {
    match input {
        SceneStateMachineInput::Trigger { input_id, name } => serde_json::json!({
            "id": input_id, "name": name, "type": "trigger"
        }),
        SceneStateMachineInput::Boolean {
            input_id,
            name,
            default_value,
        } => serde_json::json!({
            "id": input_id, "name": name, "type": "boolean", "defaultValue": default_value
        }),
        SceneStateMachineInput::Number {
            input_id,
            name,
            default_value,
        } => serde_json::json!({
            "id": input_id, "name": name, "type": "number", "defaultValue": default_value
        }),
    }
}

fn animation_graph_listener_action_value(action: &SceneMachineListenerAction) -> Value {
    match action {
        SceneMachineListenerAction::FocusTarget { action_id } => serde_json::json!({ "id": action_id, "type": "focusTarget" }),
        SceneMachineListenerAction::Scripted {
            action_id,
            script_asset_id,
            script_name,
        } => serde_json::json!({
            "id": action_id,
            "type": "scriptedAction",
            "scriptAssetId": script_asset_id,
            "scriptName": script_name,
        }),
        SceneMachineListenerAction::Trigger {
            action_id,
            input_id,
        } => serde_json::json!({
            "id": action_id, "type": "triggerChange", "inputId": input_id
        }),
        SceneMachineListenerAction::Boolean {
            action_id,
            input_id,
            value,
        } => serde_json::json!({
            "id": action_id,
            "type": "boolChange",
            "inputId": input_id,
            "value": match value {
                SceneListenerBooleanValue::Set(value) => Value::Bool(*value),
                SceneListenerBooleanValue::Toggle => Value::String("toggle".into()),
            }
        }),
        SceneMachineListenerAction::Number {
            action_id,
            input_id,
            value,
        } => serde_json::json!({
            "id": action_id, "type": "numberChange", "inputId": input_id, "value": value
        }),
        SceneMachineListenerAction::FireEvent {
            action_id,
            event_id,
        } => serde_json::json!({
            "id": action_id, "type": "fireEvent", "eventObjectKey": format!("event/{event_id}")
        }),
        SceneMachineListenerAction::ViewModelChangeInput {
            action_id,
            source,
            input,
            converter_id,
        } => {
            let mut bound = serde_json::json!({ "input": input.name() });
            if let Some(id) = converter_id {
                bound["converterId"] = Value::String(id.clone());
            }
            serde_json::json!({
                "id": action_id,
                "type": "viewModelChange",
                "ref": {
                    "viewModelPathIds": source.view_model_path_ids,
                    "propertyId": source.property_id,
                },
                "valueFrom": bound,
            })
        }
        SceneMachineListenerAction::ViewModelChangeFrom {
            action_id,
            source,
            from,
            converter_id,
        } => {
            let mut bound = serde_json::json!({
                "ref": {
                    "viewModelPathIds": from.view_model_path_ids,
                    "propertyId": from.property_id,
                },
            });
            if let Some(id) = converter_id {
                bound["converterId"] = Value::String(id.clone());
            }
            serde_json::json!({
                "id": action_id,
                "type": "viewModelChange",
                "ref": {
                    "viewModelPathIds": source.view_model_path_ids,
                    "propertyId": source.property_id,
                },
                "valueFrom": bound,
            })
        }
        SceneMachineListenerAction::ViewModelChange {
            action_id,
            source,
            value,
            guard,
        } => {
            let mut object = Map::from_iter([
                ("id".to_string(), Value::String(action_id.clone())),
                ("type".to_string(), Value::String("viewModelChange".into())),
                (
                    "ref".to_string(),
                    serde_json::json!({
                        "viewModelPathIds": source.view_model_path_ids,
                        "propertyId": source.property_id,
                    }),
                ),
            ]);
            if let Some(guard) = guard {
                object.insert(
                    "guardRef".to_string(),
                    serde_json::json!({
                        "viewModelPathIds": guard.disabled_source.view_model_path_ids,
                        "propertyId": guard.disabled_source.property_id,
                    }),
                );
                object.insert(
                    "guardConverterId".to_string(),
                    Value::String(guard.boolean_not_converter_id.clone()),
                );
            }
            let value = match value {
                SceneViewModelChangeValue::Number(value) => serde_json::json!(value),
                SceneViewModelChangeValue::Boolean(value) => serde_json::json!(value),
                SceneViewModelChangeValue::String(value) => serde_json::json!(value),
                SceneViewModelChangeValue::Color(value) => serde_json::json!(value),
                SceneViewModelChangeValue::ImageAsset(value) => serde_json::json!(value),
                SceneViewModelChangeValue::Enum(value) => serde_json::json!(value),
                SceneViewModelChangeValue::Trigger => return Value::Object(object),
                SceneViewModelChangeValue::ListIndex(value) => serde_json::json!(value),
            };
            object.insert("value".to_string(), value);
            Value::Object(object)
        }
    }
}

fn animation_graph_listener_value(listener: &SceneStateMachineListener) -> Value {
    let mut value = Map::from_iter([
        (
            "id".to_string(),
            Value::String(listener.listener_id.clone()),
        ),
        (
            "targetObjectKey".to_string(),
            Value::String(listener.target.animation_graph_object_key(None)),
        ),
        (
            "listenerType".to_string(),
            Value::String(listener.listener_type.as_str().to_string()),
        ),
        (
            "actions".to_string(),
            Value::Array(
                listener
                    .actions
                    .iter()
                    .map(animation_graph_listener_action_value)
                    .collect(),
            ),
        ),
    ]);
    if let Some(name) = &listener.name {
        value.insert("name".to_string(), Value::String(name.clone()));
    }
    match &listener.listener_type {
        SceneMachineListenerType::Event { event_id } => {
            value.insert(
                "eventObjectKey".to_string(),
                Value::String(format!("event/{event_id}")),
            );
        }
        SceneMachineListenerType::NestedEvent {
            artboard_id,
            event_id,
            ..
        } => {
            value.insert(
                "eventObjectKey".to_string(),
                Value::String(format!("event/{event_id}")),
            );
            value.insert(
                "sourceArtboardId".to_string(),
                Value::String(artboard_id.clone()),
            );
        }
        SceneMachineListenerType::ViewModel { source } => {
            value.insert(
                "source".to_string(),
                serde_json::json!({
                    "viewModelPathIds": source.view_model_path_ids,
                    "propertyId": source.property_id,
                }),
            );
        }
        SceneMachineListenerType::Semantic { action } => {
            value.insert(
                "semanticAction".into(),
                Value::String(action.as_str().into()),
            );
        }
        _ => {}
    }
    Value::Object(value)
}

/// Convert the supported typed machine slice to the canonical graph values
/// consumed by the animation graph builder.
pub fn animation_graph_state_machine_values(trees: &[SceneAnimationTree]) -> Vec<Value> {
    trees
        .iter()
        .flat_map(|tree| {
            tree.state_machines.iter().map(|machine| {
                let layers = machine
                    .layers
                    .iter()
                    .map(|layer| {
                        let mut value = Map::from_iter([
                            ("id".to_string(), Value::String(layer.node_id.clone())),
                            (
                                "states".to_string(),
                                Value::Array(
                                    layer
                                        .states
                                        .iter()
                                        .map(animation_graph_state_value)
                                        .collect(),
                                ),
                            ),
                            (
                                "transitions".to_string(),
                                Value::Array(
                                    layer
                                        .transitions
                                        .iter()
                                        .map(animation_graph_transition_value)
                                        .collect(),
                                ),
                            ),
                        ]);
                        if let Some(name) = &layer.name {
                            value.insert("name".to_string(), Value::String(name.clone()));
                        }
                        Value::Object(value)
                    })
                    .collect();
                let mut value = Map::from_iter([
                    ("id".to_string(), Value::String(machine.node_id.clone())),
                    (
                        "inputs".to_string(),
                        Value::Array(
                            machine
                                .inputs
                                .iter()
                                .map(animation_graph_input_value)
                                .collect(),
                        ),
                    ),
                    (
                        "listeners".to_string(),
                        Value::Array(
                            machine
                                .listeners
                                .iter()
                                .map(animation_graph_listener_value)
                                .collect(),
                        ),
                    ),
                    ("layers".to_string(), Value::Array(layers)),
                ]);
                if let Some(name) = &machine.name {
                    value.insert("name".to_string(), Value::String(name.clone()));
                }
                if let Some(artboard_id) = &tree.artboard_id {
                    value.insert("artboardId".to_string(), Value::String(artboard_id.clone()));
                }
                Value::Object(value)
            })
        })
        .collect()
}

/// Serialize transient compiler-owned converters needed by generated state
/// machines. Durable authored converter payloads continue to flow through
/// their existing ProjectDO bridge unchanged.
pub fn animation_graph_generated_converter_values(
    converters: &[SceneDataConverter],
) -> Map<String, Value> {
    converters
        .iter()
        .filter(|converter| {
            converter
                .node_id
                .starts_with("generated.nuxieComponentPress.")
        })
        .filter_map(|converter| match converter.kind {
            SceneDataConverterKind::BooleanNot => Some((
                converter.node_id.clone(),
                serde_json::json!({ "stages": [{ "kind": "booleanNegate" }] }),
            )),
            _ => None,
        })
        .collect()
}

/// Convert durable root ViewModels to the graph vocabulary consumed
/// by the animation graph builder. Durable node ids remain the model identities;
/// ProjectDO's redundant payload ids never enter this seam.
pub fn animation_graph_view_model_values(view_models: &[SceneViewModel]) -> Vec<Value> {
    view_models
        .iter()
        .map(|view_model| {
            let mut properties = view_model
                .number_properties
                .iter()
                .map(|property| {
                    (
                        property.name.clone(),
                        Value::Object(Map::from_iter([
                            ("type".to_string(), Value::String("number".to_string())),
                            ("propertyId".to_string(), Value::from(property.property_id)),
                        ])),
                    )
                })
                .collect::<Map<_, _>>();
            properties.extend(view_model.boolean_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("boolean".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::from(property.default_value),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.string_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("string".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::String(property.default_value.clone()),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.color_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("color".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::from(property.default_value),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.image_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("image".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::String(property.default_asset_id.clone().unwrap_or_default()),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.enum_properties.iter().map(|property| {
                let default_value = usize::try_from(property.default_value)
                    .ok()
                    .and_then(|index| property.values.get(index))
                    .cloned()
                    .unwrap_or_default();
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("enum".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "enumValues".to_string(),
                            Value::Array(
                                property.values.iter().cloned().map(Value::String).collect(),
                            ),
                        ),
                        ("defaultValue".to_string(), Value::String(default_value)),
                    ])),
                )
            }));
            properties.extend(view_model.trigger_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("trigger".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::from(property.default_value),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.list_index_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("list_index".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "defaultValue".to_string(),
                            Value::from(property.default_value),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.child_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("viewModel".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "viewModelId".to_string(),
                            Value::String(property.child_view_model_node_id.clone()),
                        ),
                    ])),
                )
            }));
            properties.extend(view_model.list_properties.iter().map(|property| {
                (
                    property.name.clone(),
                    Value::Object(Map::from_iter([
                        ("type".to_string(), Value::String("list".to_string())),
                        ("propertyId".to_string(), Value::from(property.property_id)),
                        (
                            "itemType".to_string(),
                            Value::Object(Map::from_iter([
                                ("type".to_string(), Value::String("viewModel".to_string())),
                                (
                                    "viewModelId".to_string(),
                                    Value::String(property.item_view_model_node_id.clone()),
                                ),
                            ])),
                        ),
                    ])),
                )
            }));
            Value::Object(Map::from_iter([
                ("id".to_string(), Value::String(view_model.node_id.clone())),
                ("name".to_string(), Value::String(view_model.name.clone())),
                (
                    "viewModelPathId".to_string(),
                    Value::from(view_model.view_model_path_id),
                ),
                ("properties".to_string(), Value::Object(properties)),
            ]))
        })
        .collect()
}

/// Convert durable child instances to the compiler graph vocabulary while
/// retaining the instance row id as authored identity. This bridge also
/// validates the model property tables used to name instance values so no
/// `Map` insertion can silently overwrite authored state.
pub fn animation_graph_view_model_instance_values(
    view_models: &[SceneViewModel],
) -> Result<Vec<Value>, AnimationGraphViewModelInstanceValuesError> {
    let mut bridged = Vec::new();
    let mut view_model_index_by_id = HashMap::new();
    let mut instance_owner_by_id = HashMap::new();
    for (view_model_index, view_model) in view_models.iter().enumerate() {
        if let Some(previous_index) =
            view_model_index_by_id.insert(view_model.node_id.as_str(), view_model_index)
        {
            return Err(AnimationGraphViewModelInstanceValuesError {
                code: "animation.schema.duplicate_id".to_string(),
                path: format!("$.viewModels[{view_model_index}].nodeId"),
                message: format!(
                    "ViewModel node id '{}' is duplicated at indexes {previous_index} and {view_model_index}.",
                    view_model.node_id
                ),
            });
        }
        for (instance_index, instance) in view_model.instances.iter().enumerate() {
            if let Some(previous_owner) =
                instance_owner_by_id.insert(instance.node_id.as_str(), view_model.node_id.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].instances[{instance_index}].nodeId"
                    ),
                    message: format!(
                        "ViewModel instance node id '{}' is duplicated on '{}' and '{}'.",
                        instance.node_id, previous_owner, view_model.node_id
                    ),
                });
            }
        }
    }
    for (view_model_index, view_model) in view_models.iter().enumerate() {
        let mut property_name_by_id = HashMap::new();
        let mut boolean_property_by_id = HashMap::new();
        let mut string_property_by_id = HashMap::new();
        let mut color_property_by_id = HashMap::new();
        let mut image_property_by_id = HashMap::new();
        let mut enum_property_by_id = HashMap::new();
        let mut trigger_property_by_id = HashMap::new();
        let mut list_index_property_by_id = HashMap::new();
        let mut child_property_by_id = HashMap::new();
        let mut list_property_by_id = HashMap::new();
        let mut property_names = HashSet::new();
        for (property_index, property) in view_model.number_properties.iter().enumerate() {
            if let Some(previous_name) =
                property_name_by_id.insert(property.property_id, property.name.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].numberProperties[{property_index}].propertyId"
                    ),
                    message: format!(
                        "ViewModel '{}' numeric property id {} is duplicated by '{}' and '{}'.",
                        view_model.node_id, property.property_id, previous_name, property.name
                    ),
                });
            }
            if !property_names.insert(property.name.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].numberProperties[{property_index}].name"
                    ),
                    message: format!(
                        "ViewModel '{}' numeric property name '{}' is duplicated.",
                        view_model.node_id, property.name
                    ),
                });
            }
        }
        for (property_index, property) in view_model.boolean_properties.iter().enumerate() {
            if let Some(previous_name) =
                property_name_by_id.insert(property.property_id, property.name.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].booleanProperties[{property_index}].propertyId"
                    ),
                    message: format!(
                        "ViewModel '{}' property id {} is duplicated by '{}' and '{}'.",
                        view_model.node_id, property.property_id, previous_name, property.name
                    ),
                });
            }
            if !property_names.insert(property.name.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].booleanProperties[{property_index}].name"
                    ),
                    message: format!(
                        "ViewModel '{}' property name '{}' is duplicated.",
                        view_model.node_id, property.name
                    ),
                });
            }
            boolean_property_by_id.insert(property.property_id, property);
        }
        for (property_index, property) in view_model.string_properties.iter().enumerate() {
            if let Some(previous_name) =
                property_name_by_id.insert(property.property_id, property.name.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].stringProperties[{property_index}].propertyId"
                    ),
                    message: format!(
                        "ViewModel '{}' property id {} is duplicated by '{}' and '{}'.",
                        view_model.node_id, property.property_id, previous_name, property.name
                    ),
                });
            }
            if !property_names.insert(property.name.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].stringProperties[{property_index}].name"
                    ),
                    message: format!(
                        "ViewModel '{}' property name '{}' is duplicated.",
                        view_model.node_id, property.name
                    ),
                });
            }
            string_property_by_id.insert(property.property_id, property);
        }
        for (family, properties) in [
            (
                "color",
                view_model
                    .color_properties
                    .iter()
                    .map(|property| (property.property_id, property.name.as_str()))
                    .collect::<Vec<_>>(),
            ),
            (
                "image",
                view_model
                    .image_properties
                    .iter()
                    .map(|property| (property.property_id, property.name.as_str()))
                    .collect::<Vec<_>>(),
            ),
            (
                "enum",
                view_model
                    .enum_properties
                    .iter()
                    .map(|property| (property.property_id, property.name.as_str()))
                    .collect::<Vec<_>>(),
            ),
            (
                "trigger",
                view_model
                    .trigger_properties
                    .iter()
                    .map(|property| (property.property_id, property.name.as_str()))
                    .collect::<Vec<_>>(),
            ),
            (
                "listIndex",
                view_model
                    .list_index_properties
                    .iter()
                    .map(|property| (property.property_id, property.name.as_str()))
                    .collect::<Vec<_>>(),
            ),
        ] {
            for (property_index, (property_id, property_name)) in properties.into_iter().enumerate()
            {
                if let Some(previous_name) = property_name_by_id.insert(property_id, property_name)
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].{family}Properties[{property_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel '{}' property id {} is duplicated by '{}' and '{}'.",
                            view_model.node_id, property_id, previous_name, property_name
                        ),
                    });
                }
                if !property_names.insert(property_name) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].{family}Properties[{property_index}].name"
                        ),
                        message: format!(
                            "ViewModel '{}' property name '{}' is duplicated.",
                            view_model.node_id, property_name
                        ),
                    });
                }
            }
        }
        color_property_by_id.extend(
            view_model
                .color_properties
                .iter()
                .map(|property| (property.property_id, property)),
        );
        image_property_by_id.extend(
            view_model
                .image_properties
                .iter()
                .map(|property| (property.property_id, property)),
        );
        enum_property_by_id.extend(
            view_model
                .enum_properties
                .iter()
                .map(|property| (property.property_id, property)),
        );
        trigger_property_by_id.extend(
            view_model
                .trigger_properties
                .iter()
                .map(|property| (property.property_id, property)),
        );
        list_index_property_by_id.extend(
            view_model
                .list_index_properties
                .iter()
                .map(|property| (property.property_id, property)),
        );
        for (property_index, property) in view_model.child_properties.iter().enumerate() {
            if let Some(previous_name) =
                property_name_by_id.insert(property.property_id, property.name.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].childProperties[{property_index}].propertyId"
                    ),
                    message: format!(
                        "ViewModel '{}' property id {} is duplicated by '{}' and '{}'.",
                        view_model.node_id, property.property_id, previous_name, property.name
                    ),
                });
            }
            if !property_names.insert(property.name.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].childProperties[{property_index}].name"
                    ),
                    message: format!(
                        "ViewModel '{}' property name '{}' is duplicated.",
                        view_model.node_id, property.name
                    ),
                });
            }
            if !view_model_index_by_id.contains_key(property.child_view_model_node_id.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.invalid_reference".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].childProperties[{property_index}].childViewModelNodeId"
                    ),
                    message: format!(
                        "ViewModel '{}' child property '{}' references unknown ViewModel node '{}'.",
                        view_model.node_id, property.name, property.child_view_model_node_id
                    ),
                });
            }
            child_property_by_id.insert(property.property_id, property);
        }
        for (property_index, property) in view_model.list_properties.iter().enumerate() {
            if let Some(previous_name) =
                property_name_by_id.insert(property.property_id, property.name.as_str())
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].listProperties[{property_index}].propertyId"
                    ),
                    message: format!(
                        "ViewModel '{}' property id {} is duplicated by '{}' and '{}'.",
                        view_model.node_id, property.property_id, previous_name, property.name
                    ),
                });
            }
            if !property_names.insert(property.name.as_str()) {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.schema.duplicate_id".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].listProperties[{property_index}].name"
                    ),
                    message: format!(
                        "ViewModel '{}' property name '{}' is duplicated.",
                        view_model.node_id, property.name
                    ),
                });
            }
            list_property_by_id.insert(property.property_id, property);
        }
        for (instance_index, instance) in view_model.instances.iter().enumerate() {
            let mut values = Map::new();
            let mut value_property_ids = HashSet::new();
            for (value_index, value) in instance.number_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].numberValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats numeric property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                if !value.value.is_finite() {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].numberValues[{value_index}].value"
                        ),
                        message: format!(
                            "ViewModel instance '{}' numeric property id {} must be a finite f32 number.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(name) = property_name_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].numberValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown numeric property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                if values
                    .insert((*name).to_string(), Value::from(value.value))
                    .is_some()
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].numberValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats numeric property '{}'.",
                            instance.node_id, name
                        ),
                    });
                }
            }
            for (value_index, value) in instance.boolean_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].booleanValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(property) = boolean_property_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].booleanValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown boolean property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                if values
                    .insert(property.name.clone(), Value::from(value.value))
                    .is_some()
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].booleanValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats boolean property '{}'.",
                            instance.node_id, property.name
                        ),
                    });
                }
            }
            for (value_index, value) in instance.string_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].stringValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(property) = string_property_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].stringValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown string property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                if values
                    .insert(property.name.clone(), Value::String(value.value.clone()))
                    .is_some()
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].stringValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats string property '{}'.",
                            instance.node_id, property.name
                        ),
                    });
                }
            }
            for (value_index, value) in instance.image_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].imageValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(property) = image_property_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].imageValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown image property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                if values
                    .insert(
                        property.name.clone(),
                        Value::String(value.asset_id.clone().unwrap_or_default()),
                    )
                    .is_some()
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].imageValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats image property '{}'.",
                            instance.node_id, property.name
                        ),
                    });
                }
            }
            macro_rules! bridge_u32_values {
                ($instance_values:expr, $properties:expr, $field:literal, $family:literal) => {
                    for (value_index, value) in $instance_values.iter().enumerate() {
                        if !value_property_ids.insert(value.property_id) {
                            return Err(AnimationGraphViewModelInstanceValuesError {
                                code: "animation.schema.duplicate_id".to_string(),
                                path: format!(
                                    "$.viewModels[{view_model_index}].instances[{instance_index}].{}[{value_index}].propertyId",
                                    $field
                                ),
                                message: format!(
                                    "ViewModel instance '{}' repeats property id {}.",
                                    instance.node_id, value.property_id
                                ),
                            });
                        }
                        let Some(property) = $properties.get(&value.property_id) else {
                            return Err(AnimationGraphViewModelInstanceValuesError {
                                code: "animation.viewmodel.invalid_instance_value".to_string(),
                                path: format!(
                                    "$.viewModels[{view_model_index}].instances[{instance_index}].{}[{value_index}].propertyId",
                                    $field
                                ),
                                message: format!(
                                    "ViewModel instance '{}' value references unknown {} property id {} on '{}'.",
                                    instance.node_id, $family, value.property_id, view_model.node_id
                                ),
                            });
                        };
                        if values
                            .insert(property.name.clone(), Value::from(value.value))
                            .is_some()
                        {
                            return Err(AnimationGraphViewModelInstanceValuesError {
                                code: "animation.schema.duplicate_id".to_string(),
                                path: format!(
                                    "$.viewModels[{view_model_index}].instances[{instance_index}].{}[{value_index}].propertyId",
                                    $field
                                ),
                                message: format!(
                                    "ViewModel instance '{}' repeats {} property '{}'.",
                                    instance.node_id, $family, property.name
                                ),
                            });
                        }
                    }
                };
            }
            bridge_u32_values!(
                instance.color_values,
                color_property_by_id,
                "colorValues",
                "color"
            );
            bridge_u32_values!(
                instance.enum_values,
                enum_property_by_id,
                "enumValues",
                "enum"
            );
            bridge_u32_values!(
                instance.trigger_values,
                trigger_property_by_id,
                "triggerValues",
                "trigger"
            );
            bridge_u32_values!(
                instance.list_index_values,
                list_index_property_by_id,
                "listIndexValues",
                "list-index"
            );
            for (value_index, value) in instance.child_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].childValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(property) = child_property_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].childValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown child property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                let Some(owner) = instance_owner_by_id.get(value.instance_node_id.as_str()) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].childValues[{value_index}].instanceNodeId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' child value references unknown instance '{}'.",
                            instance.node_id, value.instance_node_id
                        ),
                    });
                };
                if *owner != property.child_view_model_node_id {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].childValues[{value_index}].instanceNodeId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' child instance '{}' belongs to '{}', not '{}'.",
                            instance.node_id,
                            value.instance_node_id,
                            owner,
                            property.child_view_model_node_id
                        ),
                    });
                }
                if values
                    .insert(
                        property.name.clone(),
                        Value::Object(Map::from_iter([(
                            "vmInstanceId".to_string(),
                            Value::String(value.instance_node_id.clone()),
                        )])),
                    )
                    .is_some()
                {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].childValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats child property '{}'.",
                            instance.node_id, property.name
                        ),
                    });
                }
            }
            if let Some(property) = view_model
                .child_properties
                .iter()
                .find(|property| !value_property_ids.contains(&property.property_id))
            {
                return Err(AnimationGraphViewModelInstanceValuesError {
                    code: "animation.viewmodel.invalid_instance_value".to_string(),
                    path: format!(
                        "$.viewModels[{view_model_index}].instances[{instance_index}].childValues"
                    ),
                    message: format!(
                        "ViewModel instance '{}' requires an explicit value for child property '{}'.",
                        instance.node_id, property.name
                    ),
                });
            }
            for (value_index, value) in instance.list_values.iter().enumerate() {
                if !value_property_ids.insert(value.property_id) {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.schema.duplicate_id".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].listValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' repeats property id {}.",
                            instance.node_id, value.property_id
                        ),
                    });
                }
                let Some(property) = list_property_by_id.get(&value.property_id) else {
                    return Err(AnimationGraphViewModelInstanceValuesError {
                        code: "animation.viewmodel.invalid_instance_value".to_string(),
                        path: format!(
                            "$.viewModels[{view_model_index}].instances[{instance_index}].listValues[{value_index}].propertyId"
                        ),
                        message: format!(
                            "ViewModel instance '{}' value references unknown list property id {} on '{}'.",
                            instance.node_id, value.property_id, view_model.node_id
                        ),
                    });
                };
                let mut items = Vec::with_capacity(value.item_instance_node_ids.len());
                for (item_index, item_instance_node_id) in
                    value.item_instance_node_ids.iter().enumerate()
                {
                    let Some(owner) = instance_owner_by_id.get(item_instance_node_id.as_str())
                    else {
                        return Err(AnimationGraphViewModelInstanceValuesError {
                            code: "animation.viewmodel.invalid_instance_value".to_string(),
                            path: format!(
                                "$.viewModels[{view_model_index}].instances[{instance_index}].listValues[{value_index}].itemInstanceNodeIds[{item_index}]"
                            ),
                            message: format!(
                                "ViewModel instance '{}' list value references unknown instance '{}'.",
                                instance.node_id, item_instance_node_id
                            ),
                        });
                    };
                    if *owner != property.item_view_model_node_id {
                        return Err(AnimationGraphViewModelInstanceValuesError {
                            code: "animation.viewmodel.invalid_instance_value".to_string(),
                            path: format!(
                                "$.viewModels[{view_model_index}].instances[{instance_index}].listValues[{value_index}].itemInstanceNodeIds[{item_index}]"
                            ),
                            message: format!(
                                "ViewModel instance '{}' list item '{}' belongs to '{}', not '{}'.",
                                instance.node_id,
                                item_instance_node_id,
                                owner,
                                property.item_view_model_node_id
                            ),
                        });
                    }
                    items.push(Value::Object(Map::from_iter([(
                        "vmInstanceId".to_string(),
                        Value::String(item_instance_node_id.clone()),
                    )])));
                }
                let Some(name) = property_name_by_id.get(&value.property_id) else {
                    unreachable!("validated list property id must have a name")
                };
                values.insert((*name).to_string(), Value::Array(items));
            }
            let mut object = Map::from_iter([
                (
                    "viewModelId".to_string(),
                    Value::String(view_model.node_id.clone()),
                ),
                (
                    "instanceId".to_string(),
                    Value::String(instance.node_id.clone()),
                ),
                ("values".to_string(), Value::Object(values)),
            ]);
            if let Some(name) = &instance.name {
                object.insert("name".to_string(), Value::String(name.clone()));
            }
            bridged.push(Value::Object(object));
        }
    }
    Ok(bridged)
}

/// Convert retained transition-duration bindings to graph values. File-order
/// adjacency remains the graph-to-record compiler's responsibility.
pub fn animation_graph_data_bind_values(trees: &[SceneAnimationTree]) -> Vec<Value> {
    trees
        .iter()
        .flat_map(|tree| {
            tree.data_binds.iter().map(|data_bind| {
                let target = match &data_bind.target {
                    SceneDataBindTarget::TransitionDuration { transition_node_id } => {
                        Value::Object(Map::from_iter([
                            (
                                "kind".to_string(),
                                Value::String("transitionDuration".to_string()),
                            ),
                            (
                                "transitionId".to_string(),
                                Value::String(transition_node_id.clone()),
                            ),
                        ]))
                    }
                    SceneDataBindTarget::KeyedProperty {
                        object_key,
                        property_key,
                    } => Value::Object(Map::from_iter([
                        (
                            "kind".to_string(),
                            Value::String("keyedProperty".to_string()),
                        ),
                        ("objectKey".to_string(), Value::String(object_key.clone())),
                        ("propertyKey".to_string(), Value::from(*property_key)),
                    ])),
                };
                Value::Object(Map::from_iter([
                    ("id".to_string(), Value::String(data_bind.node_id.clone())),
                    (
                        "source".to_string(),
                        Value::Object(Map::from_iter([
                            (
                                "viewModelPathIds".to_string(),
                                Value::Array(
                                    data_bind
                                        .source
                                        .view_model_path_ids
                                        .iter()
                                        .copied()
                                        .map(Value::from)
                                        .collect(),
                                ),
                            ),
                            (
                                "propertyId".to_string(),
                                Value::from(data_bind.source.property_id),
                            ),
                        ])),
                    ),
                    ("target".to_string(), target),
                    (
                        "direction".to_string(),
                        Value::String(match data_bind.direction {
                            SceneDataBindDirection::ToTarget => "toTarget".to_string(),
                            SceneDataBindDirection::ToSource => "toSource".to_string(),
                        }),
                    ),
                ]))
            })
        })
        .collect()
}

/// Canonical authored row order, shared by extraction before IDs are rehomed.
pub fn compare_source_order(
    left_order: Option<&str>,
    left_id: &str,
    right_order: Option<&str>,
    right_id: &str,
) -> std::cmp::Ordering {
    left_order
        .unwrap_or("")
        .cmp(right_order.unwrap_or(""))
        .then_with(|| left_id.cmp(right_id))
}
fn compare_rows(left: &DocumentRow<'_>, right: &DocumentRow<'_>) -> std::cmp::Ordering {
    compare_source_order(left.order_key, left.id, right.order_key, right.id)
}

/// Whether a blend timeline's row names a timeline: one the files write
/// with no `timeline` names none.
fn names_a_timeline(data: Option<&Map<String, Value>>) -> bool {
    data.and_then(|data| data.get("animationId"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
}

fn rows_of_kind<'a>(
    rows: impl IntoIterator<Item = DocumentRow<'a>>,
    kind: &str,
) -> Vec<DocumentRow<'a>> {
    let mut rows = rows
        .into_iter()
        .filter(|row| document_node_kind(row.kind, row.node_type) == kind)
        .collect::<Vec<_>>();
    rows.sort_by(compare_rows);
    rows
}

fn row_data<'a>(row: &DocumentRow<'a>) -> Option<&'a Map<String, Value>> {
    row.data.as_object()
}

fn finite_f32(value: Option<&Value>) -> Option<f32> {
    let value = value?.as_f64()?;
    if !value.is_finite() {
        return None;
    }
    let value = value as f32;
    value.is_finite().then_some(value)
}

fn required_finite_f32(
    data: Option<&Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    code: &str,
    fallback: f32,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> f32 {
    if let Some(value) = finite_f32(data.and_then(|data| data.get(key))) {
        return value;
    }
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: code.to_string(),
        severity: "error".to_string(),
        node_id: node_id.to_string(),
        path,
        message: format!("Animation {key} must be a finite f32 number."),
    });
    fallback
}

fn finite_f32_or_default(
    data: Option<&Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    code: &str,
    fallback: f32,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> f32 {
    let Some(value) = data.and_then(|data| data.get(key)) else {
        return fallback;
    };
    if let Some(value) = finite_f32(Some(value)) {
        return value;
    }
    push_error(
        diagnostics,
        code,
        node_id,
        path,
        format!("Animation {key} must be a finite f32 number."),
    );
    fallback
}

fn optional_finite_f32(
    data: Option<&Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    code: &str,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<f32> {
    let value = data.and_then(|data| data.get(key))?;
    if let Some(value) = finite_f32(Some(value)) {
        return Some(value);
    }
    push_error(
        diagnostics,
        code,
        node_id,
        path,
        format!("Animation {key} must be a finite f32 number when present."),
    );
    None
}

fn optional_bool(
    data: Option<&Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    code: &str,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<bool> {
    let value = data.and_then(|data| data.get(key))?;
    if let Some(value) = value.as_bool() {
        return Some(value);
    }
    push_error(
        diagnostics,
        code,
        node_id,
        path,
        format!("Animation {key} must be a boolean when present."),
    );
    None
}

fn u8_or_default(
    data: Option<&Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    code: &str,
    fallback: u8,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> u8 {
    let Some(value) = data.and_then(|data| data.get(key)) else {
        return fallback;
    };
    if let Some(value) = value.as_u64().and_then(|value| u8::try_from(value).ok()) {
        return value;
    }
    push_error(
        diagnostics,
        code,
        node_id,
        path,
        format!("Animation {key} must be an unsigned 8-bit integer."),
    );
    fallback
}

fn data_string(data: Option<&Map<String, Value>>, key: &str) -> Option<String> {
    data.and_then(|data| data.get(key))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
}

fn optional_name(data: Option<&Map<String, Value>>, row_name: Option<&str>) -> Option<String> {
    data_string(data, "name").or_else(|| {
        row_name
            .filter(|name| !name.trim().is_empty())
            .map(str::to_string)
    })
}

/// A machine names an event that was never declared.
const UNDECLARED_EVENT_CODE: &str = "animation.event.undeclared";

fn push_error(
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
    code: &str,
    node_id: &str,
    path: String,
    message: impl Into<String>,
) {
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: code.to_string(),
        severity: "error".to_string(),
        node_id: node_id.to_string(),
        path,
        message: message.into(),
    });
}

fn push_warning(
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
    code: &str,
    node_id: &str,
    path: String,
    message: impl Into<String>,
) {
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: code.to_string(),
        severity: "warning".to_string(),
        node_id: node_id.to_string(),
        path,
        message: message.into(),
    });
}

fn has_executable_project_data(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Array(values)) => !values.is_empty(),
        Some(Value::Object(values)) => !values.is_empty(),
        Some(_) => true,
    }
}

fn validate_legacy_project_view_model_data(
    source: &DocumentSource<'_>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let Some(project_data) = source.project_data.and_then(Value::as_object) else {
        return;
    };
    let legacy_fields = [
        (
            "viewModels",
            "animation.viewmodel.legacy_project_data",
            "Executable ViewModels must be stored as durable view_model rows; project.data.viewModels is unsupported.",
        ),
        (
            "viewModelInstances",
            "animation.viewmodel.legacy_project_data",
            "Executable ViewModel instances must be stored as durable view_model_instance rows; project.data.viewModelInstances is unsupported.",
        ),
        (
            "defaultViewModelsByArtboardId",
            "animation.viewmodel.legacy_project_data",
            "Artboard ViewModel defaults must be stored on durable artboard rows; project.data.defaultViewModelsByArtboardId is unsupported.",
        ),
        (
            "converters",
            "projection.durable_converter.legacy_project_data",
            "Executable converters must be stored as durable converter rows; project.data.converters is unsupported.",
        ),
    ];
    if !legacy_fields
        .iter()
        .any(|(key, _, _)| has_executable_project_data(project_data.get(*key)))
    {
        return;
    }
    let root_node_id = source
        .rows
        .iter()
        .find(|row| document_node_kind(row.kind, row.node_type) == "root")
        .map(|row| row.id)
        .unwrap_or("$project");
    for (key, code, message) in legacy_fields {
        if has_executable_project_data(project_data.get(key)) {
            push_error(
                diagnostics,
                code,
                root_node_id,
                format!("$.project.data.{key}"),
                message,
            );
        }
    }
}

/// A durable list definition owns the generated native item artboard. Its
/// animation tree is a sibling of its authored body, never a screen clock.
fn is_list_animation_owner(row: &DocumentRow<'_>) -> bool {
    document_node_kind(row.kind, row.node_type) == "view"
        && row.data.pointer("/view/type").and_then(Value::as_str) == Some("Projection")
        && row.data.pointer("/view/kind").and_then(Value::as_str) == Some("List")
}

/// The accepted durable animation row families and their structural owners.
/// Publication fixtures use this same catalog to exercise every family.
pub const ANIMATION_ROW_PARENT_KINDS: &[(&str, &[&str])] = &[
    ("animation_tree", &["artboard", "root", "view"]),
    ("linear_animation", &["animation_tree"]),
    ("state_machine", &["animation_tree"]),
    ("keyed_object", &["linear_animation"]),
    ("keyed_property", &["keyed_object"]),
    ("key_frame", &["keyed_property"]),
    ("state_machine_layer", &["state_machine"]),
    ("layer_state", &["state_machine_layer"]),
    ("state_transition", &["state_machine_layer"]),
    ("blend_animation", &["layer_state"]),
    ("data_bind", &["animation_tree"]),
];
fn animation_parent_kinds(kind: &str) -> Option<&'static [&'static str]> {
    ANIMATION_ROW_PARENT_KINDS
        .iter()
        .find_map(|(name, parents)| (*name == kind).then_some(*parents))
}

fn is_deferred_animation_family_root(
    row: &DocumentRow<'_>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> bool {
    let kind = document_node_kind(row.kind, row.node_type);
    let parent_kind = row
        .parent_id
        .and_then(|parent_id| rows_by_id.get(parent_id))
        .map(|parent| document_node_kind(parent.kind, parent.node_type));
    match kind {
        "animation_tree" => parent_kind == Some("root"),
        "state_machine" => row.data.as_object().is_some_and(|data| {
            data.get("layers")
                .and_then(Value::as_array)
                .is_some_and(|values| !values.is_empty())
        }),
        "data_bind" => false,
        _ => false,
    }
}

fn animation_ancestry_cycle<'a>(
    row: &DocumentRow<'a>,
    rows_by_id: &HashMap<&'a str, DocumentRow<'a>>,
) -> Option<&'a str> {
    let mut current = row.parent_id;
    let mut visited = HashSet::from([row.id]);
    while let Some(node_id) = current {
        if !visited.insert(node_id) {
            return Some(node_id);
        }
        current = rows_by_id.get(node_id).and_then(|parent| parent.parent_id);
    }
    None
}

/// Inventory every durable animation primitive before typed lowering selects
/// the supported linear-animation slice. This keeps malformed rows, and valid
/// rows from deferred families, from disappearing merely because no supported
/// ancestor walked them.
fn validate_animation_inventory(
    source: &DocumentSource<'_>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let mut rows = source.rows.clone();
    rows.sort_by(compare_rows);
    let mut animation_tree_by_artboard = HashMap::new();

    for row in rows {
        let kind = document_node_kind(row.kind, row.node_type);
        let parent_kinds = animation_parent_kinds(kind);
        let deferred_family_root = is_deferred_animation_family_root(&row, rows_by_id);
        if parent_kinds.is_none() && !deferred_family_root {
            continue;
        }

        if let Some(parent_kinds) = parent_kinds {
            let parent_path = format!("$.document.nodes[{}].parentId", row.id);
            match row
                .parent_id
                .and_then(|parent_id| rows_by_id.get(parent_id))
            {
                Some(parent)
                    if parent_kinds
                        .contains(&document_node_kind(parent.kind, parent.node_type)) => {}
                Some(parent) => push_error(
                    diagnostics,
                    "animation.node.invalid_parent",
                    row.id,
                    parent_path,
                    format!(
                        "Animation row kind '{kind}' must be parented by {}; found '{}'.",
                        parent_kinds.join(" or "),
                        document_node_kind(parent.kind, parent.node_type),
                    ),
                ),
                None => push_error(
                    diagnostics,
                    "animation.node.invalid_parent",
                    row.id,
                    parent_path,
                    format!(
                        "Animation row kind '{kind}' must be parented by {}; its parent is missing.",
                        parent_kinds.join(" or "),
                    ),
                ),
            }
        }

        if kind != "animation_tree" {
            if let Some(cycle_node_id) = animation_ancestry_cycle(&row, rows_by_id) {
                push_error(
                    diagnostics,
                    "animation.node.ancestry_cycle",
                    row.id,
                    format!("$.document.nodes[{}].parentId", row.id),
                    format!(
                        "Animation ancestry contains a parent cycle through node '{cycle_node_id}'."
                    ),
                );
            }
        }

        if deferred_family_root {
            push_warning(
                diagnostics,
                "animation.family.deferred",
                row.id,
                format!("$.document.nodes[{}]", row.id),
                format!(
                    "Animation row kind '{kind}' is preserved for compatible publish lowering but is not yet supported by retained editor mounting."
                ),
            );
        }
        if kind == "animation_tree" {
            if let Some(parent) = row.parent_id.and_then(|id| rows_by_id.get(id)) {
                if document_node_kind(parent.kind, parent.node_type) == "view"
                    && !is_list_animation_owner(parent)
                {
                    push_error(diagnostics, "animation.tree.invalid_owner", row.id,
                        format!("$.document.nodes[{}].parentId", row.id),
                        "A view-owned animation tree requires a repeated-list definition.");
                }
            }
            if let Some(parent_id) = row.parent_id.filter(|parent_id| {
                rows_by_id.get(parent_id).is_some_and(|parent| {
                    document_node_kind(parent.kind, parent.node_type) == "artboard"
                        || is_list_animation_owner(parent)
                })
            }) {
                if let Some(first_tree) = animation_tree_by_artboard.insert(parent_id, row.id) {
                    push_error(
                        diagnostics,
                        "animation.tree.duplicate",
                        row.id,
                        format!("$.document.nodes[{}].parentId", row.id),
                        format!(
                            "Animation owner '{parent_id}' has multiple animation trees ('{first_tree}' and '{}').",
                            row.id,
                        ),
                    );
                }
            }
        }
    }
}

fn value_type(
    data: Option<&Map<String, Value>>,
    fallback: SceneAnimationValueType,
    node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneAnimationValueType {
    let Some(value) = data.and_then(|data| data.get("valueType")) else {
        return fallback;
    };
    match value.as_str() {
        Some("number") => SceneAnimationValueType::Number,
        Some("color") => SceneAnimationValueType::Color,
        Some("boolean") => SceneAnimationValueType::Boolean,
        Some("uint") => SceneAnimationValueType::Uint,
        Some("id") => SceneAnimationValueType::Id,
        Some("string") => SceneAnimationValueType::String,
        _ => {
            push_error(
                diagnostics,
                "animation.property.invalid_value_type",
                node_id,
                path,
                "Animation valueType must be one of number, color, boolean, uint, id, or string.",
            );
            fallback
        }
    }
}

fn mix_behavior(
    data: Option<&Map<String, Value>>,
    node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneAnimationMixBehavior {
    let Some(value) = data.and_then(|data| data.get("mixBehavior")) else {
        return SceneAnimationMixBehavior::Interpolate;
    };
    match value.as_str() {
        Some("interpolate") => SceneAnimationMixBehavior::Interpolate,
        Some("discrete") => SceneAnimationMixBehavior::Discrete,
        Some("forceFullMix") => SceneAnimationMixBehavior::ForceFullMix,
        _ => {
            push_error(
                diagnostics,
                "animation.property.invalid_mix_behavior",
                node_id,
                path,
                "Animation mixBehavior must be interpolate, discrete, or forceFullMix.",
            );
            SceneAnimationMixBehavior::Interpolate
        }
    }
}

fn embedded_array<'a>(
    data: Option<&'a Map<String, Value>>,
    key: &str,
    node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<&'a Vec<Value>> {
    let value = data.and_then(|data| data.get(key))?;
    if let Some(values) = value.as_array() {
        return Some(values);
    }
    push_error(
        diagnostics,
        "animation.container.invalid",
        node_id,
        path,
        format!("Animation {key} must be an array."),
    );
    None
}

fn key_frame_interpolation(
    data: Option<&Map<String, Value>>,
    node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<Value> {
    let value = data.and_then(|data| data.get("interpolation"))?;
    if value.is_object() {
        return Some(value.clone());
    }
    push_error(
        diagnostics,
        "animation.key_frame.invalid_interpolation",
        node_id,
        path,
        "Animation key-frame interpolation must be an object.",
    );
    None
}

/// A color key is written with the token it follows. Its `Theme` color
/// is the one its Screen holds that token as, which is where a paint
/// that uses the token is bound; a token the Screen gives no other color
/// in dark mode is followed by nothing, and the key holds its light color.
fn name_theme_colors(source: &DocumentSource<'_>, trees: &mut [SceneAnimationTree]) {
    for tree in trees {
        let mut names = None;
        let artboard = tree.artboard_id.as_deref();
        let keys = tree
            .linear_animations
            .iter_mut()
            .flat_map(|animation| &mut animation.tracks)
            .flat_map(|track| &mut track.properties)
            .flat_map(|property| &mut property.key_frames);
        for key in keys {
            let Some(SceneAnimationKeyTheme::Token(token)) = key.theme.take() else {
                continue;
            };
            let names = names.get_or_insert_with(|| {
                artboard
                    .map(|artboard| {
                        crate::document_lowering::theme_names_for_artboard(source, artboard)
                    })
                    .unwrap_or_default()
            });
            key.theme = Some(match names.get(&token) {
                Some(name) => SceneAnimationKeyTheme::Color(name.clone()),
                None => SceneAnimationKeyTheme::Token(token),
            });
        }
    }
}

/// What a key row holds for the color token its key names: the token, and
/// the light color the key held when it was named.
pub fn key_frame_theme_data(token: &str, value: &Value) -> Value {
    serde_json::json!({ "token": token, "value": value })
}

/// The color token a key row's key names. The row holds the token beside
/// the color it stood for, so a row whose value has since been given
/// another color, by any edit, names no token: nothing that writes a value
/// has to know a token was there.
pub fn key_frame_theme_token(data: &Map<String, Value>) -> Option<&str> {
    let theme = data.get("theme")?;
    let held = theme.get("value")?.as_u64()?;
    (data.get("value")?.as_u64()? == held)
        .then(|| theme.get("token")?.as_str())
        .flatten()
}

/// The theme color a color key is written to follow.
fn key_frame_theme(
    data: Option<&Map<String, Value>>,
    value_type: SceneAnimationValueType,
) -> Option<SceneAnimationKeyTheme> {
    (value_type == SceneAnimationValueType::Color)
        .then(|| {
            key_frame_theme_token(data?)
                .map(|token| SceneAnimationKeyTheme::Token(token.to_owned()))
        })
        .flatten()
}

fn key_frame_value(
    data: Option<&Map<String, Value>>,
    value_type: SceneAnimationValueType,
    node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Value {
    let value = data.and_then(|data| data.get("value"));
    let lowered = match value_type {
        SceneAnimationValueType::Number => finite_f32(value).and_then(|_| value.cloned()),
        SceneAnimationValueType::Color
        | SceneAnimationValueType::Uint
        | SceneAnimationValueType::Id => value
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .map(Value::from),
        SceneAnimationValueType::Boolean => value.and_then(Value::as_bool).map(Value::Bool),
        SceneAnimationValueType::String => value
            .and_then(Value::as_str)
            .map(|value| Value::String(value.to_string())),
    };
    if let Some(lowered) = lowered {
        return lowered;
    }
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: "animation.key_frame.invalid_value".to_string(),
        severity: "error".to_string(),
        node_id: node_id.to_string(),
        path,
        message: format!(
            "Animation key-frame value must match valueType '{}'.",
            value_type.as_str()
        ),
    });
    match value_type {
        SceneAnimationValueType::Boolean => Value::Bool(false),
        SceneAnimationValueType::String => Value::String(String::new()),
        _ => Value::from(0),
    }
}

fn embedded_id(
    object: &Map<String, Value>,
    durable_node_id: &str,
    path: &str,
    fallback: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> String {
    if let Some(id) = data_string(Some(object), "id") {
        return id;
    }
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: "animation.node.invalid_id".to_string(),
        severity: "error".to_string(),
        node_id: durable_node_id.to_string(),
        path: format!("{path}.id"),
        message: "Embedded animation record must declare a nonempty id.".to_string(),
    });
    fallback
}

fn register_animation_graph_id(
    semantic_ids: &mut HashSet<String>,
    id: &str,
    durable_node_id: &str,
    path: String,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    if !semantic_ids.insert(id.to_string()) {
        push_error(
            diagnostics,
            "animation.schema.duplicate_id",
            durable_node_id,
            path,
            format!("Animation graph id '{id}' is duplicated."),
        );
    }
}

fn lower_embedded_key_frames(
    values: Option<&Vec<Value>>,
    durable_node_id: &str,
    path: &str,
    fallback_value_type: SceneAnimationValueType,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneAnimationKeyFrame> {
    values
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, value)| {
            let value_path = format!("{path}[{index}]");
            let Some(object) = value.as_object() else {
                diagnostics.push(SceneAnimationLoweringDiagnostic {
                    code: "animation.key_frame.invalid".to_string(),
                    severity: "error".to_string(),
                    node_id: durable_node_id.to_string(),
                    path: value_path,
                    message: "Embedded key frame must be an object.".to_string(),
                });
                return None;
            };
            let value_type = value_type(
                Some(object),
                fallback_value_type,
                durable_node_id,
                format!("{value_path}.valueType"),
                diagnostics,
            );
            let interpolation = key_frame_interpolation(
                Some(object),
                durable_node_id,
                format!("{value_path}.interpolation"),
                diagnostics,
            );
            let node_id = embedded_id(
                object,
                durable_node_id,
                &value_path,
                format!("{durable_node_id}::key_frame_{index}"),
                diagnostics,
            );
            register_animation_graph_id(
                semantic_ids,
                &node_id,
                durable_node_id,
                format!("{value_path}.id"),
                diagnostics,
            );
            Some(SceneAnimationKeyFrame {
                node_id,
                frame: required_finite_f32(
                    Some(object),
                    "frame",
                    durable_node_id,
                    format!("{value_path}.frame"),
                    "animation.key_frame.invalid_frame",
                    0.0,
                    diagnostics,
                ),
                value_type,
                value: key_frame_value(
                    Some(object),
                    value_type,
                    durable_node_id,
                    format!("{value_path}.value"),
                    diagnostics,
                ),
                interpolation,
                theme: key_frame_theme(Some(object), value_type),
            })
        })
        .collect()
}

fn lower_embedded_properties(
    values: Option<&Vec<Value>>,
    durable_node_id: &str,
    path: &str,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneAnimationPropertyTrack> {
    values
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, value)| {
            let value_path = format!("{path}[{index}]");
            let Some(object) = value.as_object() else {
                diagnostics.push(SceneAnimationLoweringDiagnostic {
                    code: "animation.property.invalid".to_string(),
                    severity: "error".to_string(),
                    node_id: durable_node_id.to_string(),
                    path: value_path,
                    message: "Embedded keyed property must be an object.".to_string(),
                });
                return None;
            };
            let node_id = embedded_id(
                object,
                durable_node_id,
                &value_path,
                format!("{durable_node_id}::keyed_property_{index}"),
                diagnostics,
            );
            register_animation_graph_id(
                semantic_ids,
                &node_id,
                durable_node_id,
                format!("{value_path}.id"),
                diagnostics,
            );
            let property_key = object
                .get("propertyKey")
                .and_then(Value::as_u64)
                .and_then(|value| u16::try_from(value).ok());
            if property_key.is_none() {
                diagnostics.push(SceneAnimationLoweringDiagnostic {
                    code: "animation.property.invalid".to_string(),
                    severity: "error".to_string(),
                    node_id: durable_node_id.to_string(),
                    path: format!("{value_path}.propertyKey"),
                    message: "Animation propertyKey must be an unsigned 16-bit integer."
                        .to_string(),
                });
            }
            let property_key = property_key.unwrap_or(u16::MAX);
            let property_value_type = value_type(
                Some(object),
                SceneAnimationValueType::Number,
                durable_node_id,
                format!("{value_path}.valueType"),
                diagnostics,
            );
            let property_mix_behavior = mix_behavior(
                Some(object),
                durable_node_id,
                format!("{value_path}.mixBehavior"),
                diagnostics,
            );
            let embedded_key_frames = embedded_array(
                Some(object),
                "keyFrames",
                durable_node_id,
                format!("{value_path}.keyFrames"),
                diagnostics,
            );
            let key_frames = lower_embedded_key_frames(
                embedded_key_frames,
                durable_node_id,
                &format!("{value_path}.keyFrames"),
                property_value_type,
                semantic_ids,
                diagnostics,
            );
            Some(SceneAnimationPropertyTrack {
                node_id,
                property: scene_animation_property(property_key),
                value_type: property_value_type,
                mix_behavior: property_mix_behavior,
                script_input: None,
                key_frames,
            })
        })
        .collect()
}

fn lower_embedded_tracks(
    values: Option<&Vec<Value>>,
    durable_node_id: &str,
    path: &str,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneAnimationTrack> {
    values
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, value)| {
            let value_path = format!("{path}[{index}]");
            let Some(object) = value.as_object() else {
                diagnostics.push(SceneAnimationLoweringDiagnostic {
                    code: "animation.target.invalid".to_string(),
                    severity: "error".to_string(),
                    node_id: durable_node_id.to_string(),
                    path: value_path,
                    message: "Embedded keyed object must be an object.".to_string(),
                });
                return None;
            };
            let node_id = embedded_id(
                object,
                durable_node_id,
                &value_path,
                format!("{durable_node_id}::keyed_object_{index}"),
                diagnostics,
            );
            register_animation_graph_id(
                semantic_ids,
                &node_id,
                durable_node_id,
                format!("{value_path}.id"),
                diagnostics,
            );
            let target = lower_target(Some(object));
            if target.is_none() {
                diagnostics.push(SceneAnimationLoweringDiagnostic {
                    code: "animation.target.invalid".to_string(),
                    severity: "error".to_string(),
                    node_id: durable_node_id.to_string(),
                    path: invalid_target_path(Some(object), &value_path),
                    message:
                        "Animation target must be a semantic View role or compatibility objectKey."
                            .to_string(),
                });
            }
            let embedded_properties = embedded_array(
                Some(object),
                "keyedProperties",
                durable_node_id,
                format!("{value_path}.keyedProperties"),
                diagnostics,
            );
            let properties = lower_embedded_properties(
                embedded_properties,
                durable_node_id,
                &format!("{value_path}.keyedProperties"),
                semantic_ids,
                diagnostics,
            );
            Some(SceneAnimationTrack {
                node_id,
                generated: object.get("generated").and_then(Value::as_bool) == Some(true),
                target: target.unwrap_or(SceneAnimationTarget::Compatibility {
                    object_key: String::new(),
                }),
                properties,
            })
        })
        .collect()
}

fn lower_key_frame(
    row: DocumentRow<'_>,
    fallback: SceneAnimationValueType,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneAnimationKeyFrame {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let value_type = value_type(
        data,
        fallback,
        row.id,
        format!("$.document.nodes[{}].data.valueType", row.id),
        diagnostics,
    );
    let interpolation = key_frame_interpolation(
        data,
        row.id,
        format!("$.document.nodes[{}].data.interpolation", row.id),
        diagnostics,
    );
    SceneAnimationKeyFrame {
        node_id: row.id.to_string(),
        frame: required_finite_f32(
            data,
            "frame",
            row.id,
            format!("$.document.nodes[{}].data.frame", row.id),
            "animation.key_frame.invalid_frame",
            0.0,
            diagnostics,
        ),
        value_type,
        value: key_frame_value(
            data,
            value_type,
            row.id,
            format!("$.document.nodes[{}].data.value", row.id),
            diagnostics,
        ),
        interpolation,
        theme: key_frame_theme(data, value_type),
    }
}

fn lower_property(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneAnimationPropertyTrack {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let property_key = data
        .and_then(|data| data.get("propertyKey"))
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok());
    if property_key.is_none() {
        diagnostics.push(SceneAnimationLoweringDiagnostic {
            code: "animation.property.invalid".to_string(),
            severity: "error".to_string(),
            node_id: row.id.to_string(),
            path: format!("$.document.nodes[{}].data.propertyKey", row.id),
            message: "Animation propertyKey must be an unsigned 16-bit integer.".to_string(),
        });
    }
    let property_key = property_key.unwrap_or(u16::MAX);
    let value_type = value_type(
        data,
        SceneAnimationValueType::Number,
        row.id,
        format!("$.document.nodes[{}].data.valueType", row.id),
        diagnostics,
    );
    let mix_behavior = mix_behavior(
        data,
        row.id,
        format!("$.document.nodes[{}].data.mixBehavior", row.id),
        diagnostics,
    );
    let embedded_key_frames = embedded_array(
        data,
        "keyFrames",
        row.id,
        format!("$.document.nodes[{}].data.keyFrames", row.id),
        diagnostics,
    );
    let child_frames = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "key_frame",
    );
    let key_frames = if child_frames.is_empty() {
        lower_embedded_key_frames(
            embedded_key_frames,
            row.id,
            &format!("$.document.nodes[{}].data.keyFrames", row.id),
            value_type,
            semantic_ids,
            diagnostics,
        )
    } else {
        child_frames
            .into_iter()
            .map(|frame| lower_key_frame(frame, value_type, semantic_ids, diagnostics))
            .collect()
    };
    SceneAnimationPropertyTrack {
        node_id: row.id.to_string(),
        property: scene_animation_property(property_key),
        value_type,
        mix_behavior,
        script_input: data
            .and_then(|data| data.get("scriptInput").or_else(|| data.get("customProperty")))
            .and_then(Value::as_str)
            .map(str::to_string),
        key_frames,
    }
}

/// Resolve authored track targets for both lowering and subtree ownership.
/// Inert tracks use this same resolver even though they have no runtime track.
pub fn lower_target(data: Option<&Map<String, Value>>) -> Option<SceneAnimationTarget> {
    let target_node_id = data_string(data, "targetNodeId");
    let target_role = data_string(data, "targetRole");
    match (target_node_id, target_role) {
        (Some(node_id), Some(role)) => Some(SceneAnimationTarget::View {
            node_id,
            role: SceneAnimationTargetRole::from_str(&role)?,
        }),
        (None, None) => {
            let object_key = data_string(data, "objectKey")?;
            // A duplicated timeline's text modifier and bone rows hold the
            // key alone.
            if let Some(target) = positional_target_from_object_key(&object_key) {
                return Some(target);
            }
            if let Some(node_id) = object_key.strip_prefix("view_layout/")
                .and_then(|key| key.strip_suffix("/item/style")).filter(|id| !id.is_empty()) {
                return Some(SceneAnimationTarget::View {
                    node_id: node_id.to_string(), role: SceneAnimationTargetRole::LayoutStyle,
                });
            }
            if let Some(node_id) = object_key.strip_prefix("view_layout/")
                .and_then(|key| key.strip_suffix("/item")).filter(|id| !id.is_empty()) {
                return Some(SceneAnimationTarget::View {
                    node_id: node_id.to_string(), role: SceneAnimationTargetRole::Layout,
                });
            }
            // The editor's key writer spells a keyed fill by its object key.
            if let Some(node_id) = object_key.strip_prefix("view_color/").filter(|id| !id.is_empty()) {
                return Some(SceneAnimationTarget::View {
                    node_id: node_id.to_string(), role: SceneAnimationTargetRole::FillColor,
                });
            }
            Some(
                object_key
                    .strip_prefix("view_shape/")
                    .filter(|node_id| !node_id.is_empty())
                    .map(|node_id| SceneAnimationTarget::View {
                        node_id: node_id.to_string(),
                        role: SceneAnimationTargetRole::Shape,
                    })
                    .unwrap_or(SceneAnimationTarget::Compatibility { object_key }),
            )
        }
        _ => None,
    }
}

fn invalid_target_path(data: Option<&Map<String, Value>>, base_path: &str) -> String {
    let Some(data) = data else {
        return base_path.to_string();
    };
    if data.contains_key("targetNodeId") || data.contains_key("targetRole") {
        let field = if data_string(Some(data), "targetNodeId").is_none() {
            "targetNodeId"
        } else {
            "targetRole"
        };
        return format!("{base_path}.{field}");
    }
    if data.contains_key("objectKey") {
        return format!("{base_path}.objectKey");
    }
    base_path.to_string()
}

fn lower_track(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneAnimationTrack {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let target = lower_target(data);
    if target.is_none() {
        let base_path = format!("$.document.nodes[{}].data", row.id);
        diagnostics.push(SceneAnimationLoweringDiagnostic {
            code: "animation.target.invalid".to_string(),
            severity: "error".to_string(),
            node_id: row.id.to_string(),
            path: invalid_target_path(data, &base_path),
            message: "Animation target must be a semantic View role or compatibility objectKey."
                .to_string(),
        });
    }
    let embedded_properties = embedded_array(
        data,
        "keyedProperties",
        row.id,
        format!("$.document.nodes[{}].data.keyedProperties", row.id),
        diagnostics,
    );
    let child_properties = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "keyed_property",
    );
    let properties = if child_properties.is_empty() {
        lower_embedded_properties(
            embedded_properties,
            row.id,
            &format!("$.document.nodes[{}].data.keyedProperties", row.id),
            semantic_ids,
            diagnostics,
        )
    } else {
        child_properties
            .into_iter()
            .map(|property| {
                lower_property(property, children_by_parent_id, semantic_ids, diagnostics)
            })
            .collect()
    };
    SceneAnimationTrack {
        node_id: row.id.to_string(),
        generated: data.and_then(|data| data.get("generated")).and_then(Value::as_bool) == Some(true),
        target: target.unwrap_or(SceneAnimationTarget::Compatibility {
            object_key: String::new(),
        }),
        properties,
    }
}

fn lower_linear_animation(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneLinearAnimation {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let fps = required_finite_f32(
        data,
        "fps",
        row.id,
        format!("$.document.nodes[{}].data.fps", row.id),
        "animation.timeline.invalid_fps",
        60.0,
        diagnostics,
    );
    let duration = required_finite_f32(
        data,
        "duration",
        row.id,
        format!("$.document.nodes[{}].data.duration", row.id),
        "animation.timeline.invalid_duration",
        0.0,
        diagnostics,
    );
    let embedded_tracks = embedded_array(
        data,
        "keyedObjects",
        row.id,
        format!("$.document.nodes[{}].data.keyedObjects", row.id),
        diagnostics,
    );
    let child_tracks = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "keyed_object",
    );
    let mut tracks = if child_tracks.is_empty() {
        lower_embedded_tracks(
            embedded_tracks,
            row.id,
            &format!("$.document.nodes[{}].data.keyedObjects", row.id),
            semantic_ids,
            diagnostics,
        )
    } else {
        child_tracks
            .into_iter()
            .map(|track| lower_track(track, children_by_parent_id, semantic_ids, diagnostics))
            .collect()
    };
    // Empty authored channels are inert, including after deleting their last
    // key. Validate their row shape above, but omit them from runtime tracks so
    // they cannot disable the timeline's remaining animation.
    for track in &mut tracks {
        track.properties.retain(|property| !property.key_frames.is_empty());
    }
    tracks.retain(|track| !track.properties.is_empty());
    SceneLinearAnimation {
        node_id: row.id.to_string(),
        name: optional_name(data, row.name),
        fps,
        duration,
        speed: finite_f32_or_default(
            data,
            "speed",
            row.id,
            format!("$.document.nodes[{}].data.speed", row.id),
            "animation.timeline.invalid_speed",
            1.0,
            diagnostics,
        ),
        loop_value: u8_or_default(
            data,
            "loopValue",
            row.id,
            format!("$.document.nodes[{}].data.loopValue", row.id),
            "animation.timeline.invalid_loop_value",
            0,
            diagnostics,
        ),
        enable_work_area: optional_bool(
            data,
            "enableWorkArea",
            row.id,
            format!("$.document.nodes[{}].data.enableWorkArea", row.id),
            "animation.timeline.invalid_enable_work_area",
            diagnostics,
        ),
        work_start: optional_finite_f32(
            data,
            "workStart",
            row.id,
            format!("$.document.nodes[{}].data.workStart", row.id),
            "animation.timeline.invalid_work_start",
            diagnostics,
        ),
        work_end: optional_finite_f32(
            data,
            "workEnd",
            row.id,
            format!("$.document.nodes[{}].data.workEnd", row.id),
            "animation.timeline.invalid_work_end",
            diagnostics,
        ),
        quantize: optional_bool(
            data,
            "quantize",
            row.id,
            format!("$.document.nodes[{}].data.quantize", row.id),
            "animation.timeline.invalid_quantize",
            diagnostics,
        ),
        tracks,
    }
}

struct LoweredStateMachine {
    events: Vec<SceneAnimationEvent>,
    joysticks: Vec<SceneJoystick>,
    machine: SceneStateMachine,
}

/// The joysticks a machine row carries. Each axis names a timeline of the
/// same tree and a numeric view-model property, either optional.
fn lower_machine_joysticks(
    row: &DocumentRow<'_>,
    animation_ids: &HashSet<String>,
    view_models: &[SceneViewModel],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneJoystick> {
    let values = machine_values(row_data(row), "joysticks", row, diagnostics);
    let mut joysticks = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let path = format!("$.document.nodes[{}].data.joysticks[{index}]", row.id);
        let Some(object) = value.as_object() else {
            push_error(diagnostics, "animation.container.invalid", row.id, path, "A joystick must be an object.");
            continue;
        };
        let name = object.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let mut axis = |key: &str| {
            let path = format!("{path}.{key}");
            let Some(axis) = object.get(key) else {
                return SceneJoystickAxis::default();
            };
            let Some(axis) = axis.as_object() else {
                push_error(diagnostics, "animation.container.invalid", row.id, path, "A joystick axis must be an object.");
                return SceneJoystickAxis::default();
            };
            // A timeline that moved to another tree, such as a matched
            // element's, leaves this axis holding nothing here.
            let mut animation_id = axis.get("animationId").and_then(Value::as_str).map(str::to_string);
            if let Some(missing) = animation_id.take_if(|id| !animation_ids.contains(id)) {
                push_warning(
                    diagnostics,
                    "animation.joystick.missing_timeline",
                    row.id,
                    format!("{path}.animationId"),
                    format!("A joystick axis names no timeline of this tree ('{missing}'), so it holds nothing."),
                );
            }
            let value = axis.get("value").map(|value| {
                let source = semantic_view_model_property_ref_at(
                    value.get("ref"),
                    row.id,
                    &format!("{path}.value.ref"),
                    view_models,
                    diagnostics,
                );
                if source.kind != SceneViewModelPropertyKind::Number {
                    push_error(diagnostics, "animation.schema.invalid_reference", row.id, format!("{path}.value"), "A joystick axis must read a numeric ViewModel property.");
                }
                SceneViewModelNumberRef {
                    view_model_node_id: source.view_model_node_id,
                    view_model_path_ids: source.view_model_path_ids,
                    property_id: source.property_id,
                }
            });
            SceneJoystickAxis {
                animation_id,
                value,
                invert: axis.get("invert").and_then(Value::as_bool).unwrap_or(false),
            }
        };
        let x = axis("x");
        let y = axis("y");
        joysticks.push(SceneJoystick { name, x, y });
    }
    joysticks
}

fn machine_values<'a>(
    data: Option<&'a Map<String, Value>>,
    key: &str,
    row: &DocumentRow<'_>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> &'a [Value] {
    match data.and_then(|data| data.get(key)) {
        None => &[],
        Some(Value::Array(values)) => values,
        Some(_) => {
            push_error(
                diagnostics,
                "animation.container.invalid",
                row.id,
                format!("$.document.nodes[{}].data.{key}", row.id),
                format!("State-machine {key} must be an array."),
            );
            &[]
        }
    }
}

fn machine_string(
    object: &Map<String, Value>,
    key: &str,
    owner: &DocumentRow<'_>,
    path: &str,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> String {
    if let Some(value) = object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return value.to_string();
    }
    push_error(
        diagnostics,
        "animation.schema.invalid_reference",
        owner.id,
        format!("{path}.{key}"),
        format!("State-machine {key} must be a nonempty string."),
    );
    String::new()
}

pub(crate) fn lower_machine_events(
    row: &DocumentRow<'_>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneAnimationEvent> {
    machine_values(row_data(row), "events", row, diagnostics)
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            let path = format!("$.document.nodes[{}].data.events[{index}]", row.id);
            let Some(object) = value.as_object() else {
                push_error(
                    diagnostics,
                    "animation.event.invalid",
                    row.id,
                    path,
                    "State-machine event definitions must be objects.",
                );
                return None;
            };
            let event_id = machine_string(object, "id", row, &path, diagnostics);
            register_animation_graph_id(
                semantic_ids,
                &event_id,
                row.id,
                format!("{path}.id"),
                diagnostics,
            );
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string);
            let property_values = match object.get("properties") {
                None => &[][..],
                Some(Value::Array(properties)) => properties.as_slice(),
                Some(_) => {
                    push_error(
                        diagnostics,
                        "animation.event.invalid_properties",
                        row.id,
                        format!("{path}.properties"),
                        "Event properties must be an array.",
                    );
                    &[]
                }
            };
            let open_url = object.get("openUrl").map(|value| {
                let url = value.get("url").and_then(Value::as_str).unwrap_or("");
                let target = value.get("target").and_then(Value::as_str).unwrap_or("");
                let value_from = value.get("valueFrom").map(|value| {
                    let source = semantic_view_model_property_ref(Some(value), row,
                        &format!("{path}.openUrl.valueFrom"), &[], diagnostics);
                    if source.kind != SceneViewModelPropertyKind::String {
                        push_error(diagnostics, "animation.event.invalid_property", row.id,
                            format!("{path}.openUrl.valueFrom"), "An open-URL address takes a string value.");
                    }
                    source
                });
                if url.trim().is_empty() && value_from.is_none() {
                    push_error(
                        diagnostics, "animation.event.invalid_property", row.id,
                        format!("{path}.openUrl.url"),
                        format!("'{url}' is not a link; write a full URL such as 'https://nuxie.ai'"),
                    );
                }
                if !matches!(target, "_blank" | "_self" | "_parent" | "_top") {
                    push_error(
                        diagnostics, "animation.event.invalid_property", row.id,
                        format!("{path}.openUrl.target"),
                        "\"target\" is \"_blank\", \"_self\", \"_parent\" or \"_top\"",
                    );
                }
                SceneAnimationOpenUrl {
                    url: url.to_string(),
                    target: target.to_string(),
                    value_from,
                }
            });
            let mut property_names = HashSet::new();
            let mut value_properties = Vec::new();
            let string_properties = property_values
                .iter()
                .enumerate()
                .filter_map(|(property_index, value)| {
                    let property_path = format!("{path}.properties[{property_index}]");
                    let Some(property) = value.as_object() else {
                        push_error(
                            diagnostics,
                            "animation.event.invalid_property",
                            row.id,
                            property_path,
                            "Event properties must be objects.",
                        );
                        return None;
                    };
                    let kind = property.get("type").and_then(Value::as_str);
                    if !matches!(kind, Some("string" | "number" | "boolean")) {
                        push_error(
                            diagnostics,
                            "animation.event.invalid_property",
                            row.id,
                            format!("{property_path}.type"),
                            "Event properties are string, number or boolean.",
                        );
                        return None;
                    }
                    let property_id =
                        machine_string(property, "id", row, &property_path, diagnostics);
                    let property_name =
                        machine_string(property, "name", row, &property_path, diagnostics);
                    register_animation_graph_id(
                        semantic_ids,
                        &property_id,
                        row.id,
                        format!("{property_path}.id"),
                        diagnostics,
                    );
                    if !property_names.insert(property_name.clone()) {
                        push_error(
                            diagnostics,
                            "animation.event.duplicate_property_name",
                            row.id,
                            format!("{property_path}.name"),
                            format!(
                                "Event property name '{property_name}' is duplicated within '{event_id}'."
                            ),
                        );
                        return None;
                    }
                    let value = match (kind, property.get("value")) {
                        (Some("string"), None) => String::new(),
                        (Some("string"), Some(Value::String(value))) => value.clone(),
                        (Some("number"), Some(Value::Number(value))) if value.as_f64().is_some_and(f64::is_finite) => {
                            value_properties.push(SceneAnimationEventValueProperty {
                                property_id,
                                name: property_name,
                                value: SceneAnimationEventValue::Number(
                                    value.as_f64().unwrap_or_default() as f32,
                                ),
                            });
                            return None;
                        }
                        (Some("boolean"), Some(Value::Bool(value))) => {
                            value_properties.push(SceneAnimationEventValueProperty {
                                property_id,
                                name: property_name,
                                value: SceneAnimationEventValue::Boolean(*value),
                            });
                            return None;
                        }
                        _ => {
                            push_error(
                                diagnostics,
                                "animation.event.invalid_property",
                                row.id,
                                format!("{property_path}.value"),
                                "An event property's value must be of its type.",
                            );
                            return None;
                        }
                    };
                    Some(SceneAnimationEventStringProperty {
                        property_id,
                        name: property_name,
                        value,
                    })
                })
                .collect();
            Some(SceneAnimationEvent {
                open_url,
                event_id,
                name,
                string_properties,
                value_properties,
            })
        })
        .collect()
}

fn lower_machine_inputs(
    row: &DocumentRow<'_>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneStateMachineInput> {
    machine_values(row_data(row), "inputs", row, diagnostics)
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            let path = format!("$.document.nodes[{}].data.inputs[{index}]", row.id);
            let Some(object) = value.as_object() else {
                push_error(
                    diagnostics,
                    "animation.state_machine.invalid_input",
                    row.id,
                    path,
                    "State-machine inputs must be objects.",
                );
                return None;
            };
            let input_id = machine_string(object, "id", row, &path, diagnostics);
            let name = machine_string(object, "name", row, &path, diagnostics);
            register_animation_graph_id(
                semantic_ids,
                &input_id,
                row.id,
                format!("{path}.id"),
                diagnostics,
            );
            match object.get("type").and_then(Value::as_str) {
                Some("trigger") => Some(SceneStateMachineInput::Trigger { input_id, name }),
                Some("boolean") => {
                    let default_value = match object.get("defaultValue") {
                        None => false,
                        Some(Value::Bool(value)) => *value,
                        Some(_) => {
                            push_error(
                                diagnostics,
                                "animation.state_machine.invalid_input",
                                row.id,
                                format!("{path}.defaultValue"),
                                "Boolean input defaultValue must be boolean.",
                            );
                            false
                        }
                    };
                    Some(SceneStateMachineInput::Boolean {
                        input_id,
                        name,
                        default_value,
                    })
                }
                Some("number") => {
                    let default_value = object
                        .get("defaultValue")
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite())
                        .unwrap_or_else(|| {
                            if object.contains_key("defaultValue") {
                                push_error(
                                    diagnostics,
                                    "animation.state_machine.invalid_input",
                                    row.id,
                                    format!("{path}.defaultValue"),
                                    "Number input defaultValue must be a finite f32.",
                                );
                            }
                            0.0
                        });
                    Some(SceneStateMachineInput::Number {
                        input_id,
                        name,
                        default_value,
                    })
                }
                _ => {
                    push_error(
                        diagnostics,
                        "animation.state_machine.invalid_input",
                        row.id,
                        format!("{path}.type"),
                        "State-machine input type must be trigger, boolean, or number.",
                    );
                    None
                }
            }
        })
        .collect()
}

fn semantic_view_model_property_ref(value: Option<&Value>, row: &DocumentRow<'_>, path: &str, view_models: &[SceneViewModel], diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>) -> SceneViewModelPropertyRef {
    semantic_view_model_property_ref_at(value, row.id, path, view_models, diagnostics)
}

fn semantic_view_model_property_ref_at(
    value: Option<&Value>,
    durable_node_id: &str,
    path: &str,
    view_models: &[SceneViewModel],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneViewModelPropertyRef {
    let object = value.and_then(Value::as_object);
    let path_ids = object
        .and_then(|object| object.get("viewModelPathIds"))
        .and_then(Value::as_array);
    let path_ids = path_ids
        .filter(|ids| !ids.is_empty())
        .and_then(|ids| {
            ids.iter()
                .map(|value| exact_u32(Some(value)))
                .collect::<Option<Vec<_>>>()
        })
        .unwrap_or_else(|| {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                durable_node_id,
                format!("{path}.viewModelPathIds"),
                "ViewModel references require a root path id followed by zero or more child property ids.",
            );
            vec![u32::MAX]
        });
    let root_view_model_path_id = path_ids[0];
    let property_id = object
        .and_then(|object| exact_u32(object.get("propertyId")))
        .unwrap_or_else(|| {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                durable_node_id,
                format!("{path}.propertyId"),
                "ViewModel listener references require an unsigned property id.",
            );
            u32::MAX
        });
    let mut model = view_models
        .iter()
        .find(|model| model.view_model_path_id == root_view_model_path_id);
    for child_property_id in path_ids.iter().skip(1).copied() {
        let child_model_node_id = model.and_then(|model| {
            model
                .child_properties
                .iter()
                .find(|property| property.property_id == child_property_id)
                .map(|property| property.child_view_model_node_id.as_str())
        });
        model = child_model_node_id
            .and_then(|node_id| view_models.iter().find(|model| model.node_id == node_id));
    }
    let kind = model.and_then(|model| {
        model
            .number_properties
            .iter()
            .any(|property| property.property_id == property_id)
            .then_some(SceneViewModelPropertyKind::Number)
            .or_else(|| {
                model
                    .boolean_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::Boolean)
            })
            .or_else(|| {
                model
                    .string_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::String)
            })
            .or_else(|| {
                model
                    .color_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::Color)
            })
            .or_else(|| {
                model
                    .image_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::Image)
            })
            .or_else(|| {
                model
                    .enum_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::Enum)
            })
            .or_else(|| {
                model
                    .trigger_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::Trigger)
            })
            .or_else(|| {
                model
                    .list_index_properties
                    .iter()
                    .any(|property| property.property_id == property_id)
                    .then_some(SceneViewModelPropertyKind::ListIndex)
            })
    });
    // A screen's own data (its state, data and capability branches) is
    // added to the models after listeners lower, so a reference rooted there
    // cannot resolve here. It names its kind instead, and the mount resolves
    // it against the full model, refusing it if the kind is wrong.
    let durable_root = view_models
        .iter()
        .any(|model| model.view_model_path_id == root_view_model_path_id);
    let kind = kind.or_else(|| {
        (!durable_root)
            .then(|| {
                object
                    .and_then(|object| object.get("kind"))
                    .and_then(Value::as_str)
            })
            .flatten()
            .and_then(|kind| {
                Some(match kind {
                    "number" => SceneViewModelPropertyKind::Number,
                    "boolean" => SceneViewModelPropertyKind::Boolean,
                    "string" => SceneViewModelPropertyKind::String,
                    "color" => SceneViewModelPropertyKind::Color,
                    "image" => SceneViewModelPropertyKind::Image,
                    "enum" => SceneViewModelPropertyKind::Enum,
                    "trigger" => SceneViewModelPropertyKind::Trigger,
                    _ => return None,
                })
            })
    });
    if kind.is_none() {
        push_error(
            diagnostics,
            "animation.schema.invalid_reference",
            durable_node_id,
            path.to_string(),
            format!(
                "ViewModel reference {path_ids:?}:{property_id} does not resolve to a scalar property."
            ),
        );
    }
    SceneViewModelPropertyRef {
        view_model_node_id: model.map(|model| model.node_id.clone()).unwrap_or_default(),
        view_model_path_ids: path_ids,
        property_id,
        kind: kind.unwrap_or(SceneViewModelPropertyKind::Number),
    }
}

pub(crate) fn lower_machine_listeners(
    row: &DocumentRow<'_>,
    input_kinds: &HashMap<String, &'static str>,
    declared_event_ids: &HashSet<String>,
    view_models: &[SceneViewModel],
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneStateMachineListener> {
    machine_values(row_data(row), "listeners", row, diagnostics)
        .iter()
        .enumerate()
        .filter_map(|(listener_index, value)| {
            let path = format!(
                "$.document.nodes[{}].data.listeners[{listener_index}]",
                row.id
            );
            let Some(object) = value.as_object() else {
                push_error(
                    diagnostics,
                    "animation.state_machine.invalid_listener",
                    row.id,
                    path,
                    "State-machine listeners must be objects.",
                );
                return None;
            };
            let listener_id = machine_string(object, "id", row, &path, diagnostics);
            register_animation_graph_id(
                semantic_ids,
                &listener_id,
                row.id,
                format!("{path}.id"),
                diagnostics,
            );
            let target_object_key =
                machine_string(object, "targetObjectKey", row, &path, diagnostics);
            let Some(target) = view_listener_target(&target_object_key) else {
                push_error(diagnostics, "animation.state_machine.invalid_listener", row.id,
                    format!("{path}.targetObjectKey"), "Text-run listener targets need a run position and a View id.");
                return None;
            };
            let listener_type = match object.get("listenerType").and_then(Value::as_str) {
                Some("enter") => SceneMachineListenerType::Enter,
                Some("exit") => SceneMachineListenerType::Exit,
                Some("down") => SceneMachineListenerType::Down,
                Some("up") => SceneMachineListenerType::Up,
                Some("move") => SceneMachineListenerType::Move,
                Some("textInput") => SceneMachineListenerType::TextInput,
                Some("keyboard") => SceneMachineListenerType::Keyboard,
                Some("keydown") => SceneMachineListenerType::KeyDown,
                Some("keyup") => SceneMachineListenerType::KeyUp,
                Some("focus") => SceneMachineListenerType::Focus,
                Some("blur") => SceneMachineListenerType::Blur,
                Some("click") => SceneMachineListenerType::Click,
                Some("dragStart") => SceneMachineListenerType::DragStart,
                Some("dragEnd") => SceneMachineListenerType::DragEnd,
                Some("drag") => SceneMachineListenerType::Drag,
                Some("semantic") => {
                    let action = match object.get("semanticAction").and_then(Value::as_str) {
                        Some("tap") => SceneSemanticAction::Tap,
                        Some("increase") => SceneSemanticAction::Increase,
                        Some("decrease") => SceneSemanticAction::Decrease,
                        _ => {
                            push_error(diagnostics, "animation.state_machine.invalid_listener", row.id,
                                format!("{path}.semanticAction"),
                                "Semantic listeners require tap, increase, or decrease.");
                            return None;
                        }
                    };
                    SceneMachineListenerType::Semantic { action }
                }
                Some("event") => {
                    let event_id = semantic_event_reference(
                        object,
                        row,
                        &path,
                        diagnostics,
                    );
                    // An event from a component: checked against the
                    // component's machines once every tree is lowered.
                    let nested = object
                        .get("sourceArtboardId")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string);
                    if let Some(artboard_id) = nested {
                        SceneMachineListenerType::NestedEvent {
                            artboard_id,
                            event_id,
                            event_name: String::new(),
                        }
                    } else {
                    if !declared_event_ids.contains(&event_id) {
                        push_error(
                            diagnostics,
                            UNDECLARED_EVENT_CODE,
                            row.id,
                            format!("{path}.eventId"),
                            format!("The playback event '{event_id}' does not exist."),
                        );
                    }
                    SceneMachineListenerType::Event { event_id }
                    }
                }
                Some("viewModel") => SceneMachineListenerType::ViewModel {
                    source: semantic_view_model_property_ref(
                        object.get("source"),
                        row,
                        &format!("{path}.source"),
                        view_models,
                        diagnostics,
                    ),
                },
                Some(_) | None => {
                    push_error(
                        diagnostics,
                        "animation.state_machine.invalid_listener",
                        row.id,
                        format!("{path}.listenerType"),
                        "Listener type must be enter, exit, down, up, move, click, dragStart, dragEnd, drag, event, viewModel, or semantic.",
                    );
                    return None;
                }
            };
            let action_values = match object.get("actions") {
                Some(Value::Array(values)) => values.as_slice(),
                None => &[],
                Some(_) => {
                    push_error(
                        diagnostics,
                        "animation.state_machine.invalid_listener_action",
                        row.id,
                        format!("{path}.actions"),
                        "Listener actions must be an array.",
                    );
                    &[]
                }
            };
            let actions = action_values
                .iter()
                .enumerate()
                .filter_map(|(action_index, value)| {
                    let action_path = format!("{path}.actions[{action_index}]");
                    let Some(action) = value.as_object() else {
                        push_error(
                            diagnostics,
                            "animation.state_machine.invalid_listener_action",
                            row.id,
                            action_path,
                            "Listener actions must be objects.",
                        );
                        return None;
                    };
                    let action_id =
                        machine_string(action, "id", row, &action_path, diagnostics);
                    register_animation_graph_id(
                        semantic_ids,
                        &action_id,
                        row.id,
                        format!("{action_path}.id"),
                        diagnostics,
                    );
                    let input_reference = |expected_kind: &'static str,
                                           diagnostics: &mut Vec<
                        SceneAnimationLoweringDiagnostic,
                    >| {
                        let input_id =
                            machine_string(action, "inputId", row, &action_path, diagnostics);
                        if input_kinds.get(&input_id).copied() != Some(expected_kind) {
                            push_error(
                                diagnostics,
                                "animation.schema.invalid_reference",
                                row.id,
                                format!("{action_path}.inputId"),
                                format!(
                                    "Listener action must reference a {expected_kind} input in the same machine; found '{input_id}'."
                                ),
                            );
                        }
                        input_id
                    };
                    match action.get("type").and_then(Value::as_str) {
                        Some("focusTarget") => Some(SceneMachineListenerAction::FocusTarget { action_id }),
                        Some("scriptedAction") => Some(SceneMachineListenerAction::Scripted {
                            action_id,
                            script_asset_id: machine_string(
                                action,
                                "scriptAssetId",
                                row,
                                &action_path,
                                diagnostics,
                            ),
                            script_name: machine_string(
                                action,
                                "scriptName",
                                row,
                                &action_path,
                                diagnostics,
                            ),
                        }),
                        Some("triggerChange") => Some(SceneMachineListenerAction::Trigger {
                            action_id,
                            input_id: input_reference("trigger", diagnostics),
                        }),
                        Some("boolChange") => {
                            let value = match action.get("value") {
                                None => SceneListenerBooleanValue::Toggle,
                                Some(Value::String(value)) if value == "toggle" => {
                                    SceneListenerBooleanValue::Toggle
                                }
                                Some(Value::Bool(value)) => {
                                    SceneListenerBooleanValue::Set(*value)
                                }
                                _ => {
                                    push_error(
                                        diagnostics,
                                        "animation.state_machine.invalid_listener_action",
                                        row.id,
                                        format!("{action_path}.value"),
                                        "Boolean listener values must be true, false, or toggle.",
                                    );
                                    SceneListenerBooleanValue::Toggle
                                }
                            };
                            Some(SceneMachineListenerAction::Boolean {
                                action_id,
                                input_id: input_reference("boolean", diagnostics),
                                value,
                            })
                        }
                        Some("numberChange") => {
                            let value = action
                                .get("value")
                                .and_then(Value::as_f64)
                                .filter(|value| value.is_finite())
                                .map(|value| value as f32)
                                .filter(|value| value.is_finite())
                                .unwrap_or_else(|| {
                                    push_error(
                                        diagnostics,
                                        "animation.state_machine.invalid_listener_action",
                                        row.id,
                                        format!("{action_path}.value"),
                                        "Number listener values must be finite f32 numbers.",
                                    );
                                    0.0
                                });
                            Some(SceneMachineListenerAction::Number {
                                action_id,
                                input_id: input_reference("number", diagnostics),
                                value,
                            })
                        }
                        Some("fireEvent") => {
                            let event_id = semantic_event_reference(
                                action,
                                row,
                                &action_path,
                                diagnostics,
                            );
                            if !declared_event_ids.contains(&event_id) {
                                push_error(
                                    diagnostics,
                                    UNDECLARED_EVENT_CODE,
                                    row.id,
                                    format!("{action_path}.eventObjectKey"),
                                    format!(
                                        "The playback event '{event_id}' does not exist."
                                    ),
                                );
                            }
                            Some(SceneMachineListenerAction::FireEvent {
                                action_id,
                                event_id,
                            })
                        }
                        Some("viewModelChange") => {
                            let source = semantic_view_model_property_ref(
                                action.get("ref"),
                                row,
                                &format!("{action_path}.ref"),
                                view_models,
                                diagnostics,
                            );
                            if let Some(bound) = action
                                .get("valueFrom")
                                .filter(|bound| bound.get("input").is_some())
                            {
                                let input = bound
                                    .get("input")
                                    .and_then(Value::as_str)
                                    .and_then(SceneListenerInputValue::parse);
                                let converter_id = match bound.get("converterId") {
                                    None => None,
                                    Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
                                    Some(_) => {
                                        push_error(
                                            diagnostics,
                                            "animation.state_machine.invalid_listener_action",
                                            row.id,
                                            format!("{action_path}.valueFrom.converterId"),
                                            "A listener input value's converterId must be a converter id.",
                                        );
                                        None
                                    }
                                };
                                let problem = if input.is_none() {
                                    Some("A listener input value is pointerX, pointerY, pointerDeltaX or pointerDeltaY.")
                                } else if action.get("value").is_some() {
                                    Some("A listener action that reads its input takes no literal value.")
                                } else if !matches!(source.kind, SceneViewModelPropertyKind::Number)
                                    && converter_id.is_none()
                                {
                                    Some("A pointer input value is a number; write it to a number or map it with a converter.")
                                } else {
                                    None
                                };
                                if let Some(problem) = problem {
                                    push_error(
                                        diagnostics,
                                        "animation.state_machine.invalid_listener_action",
                                        row.id,
                                        format!("{action_path}.valueFrom"),
                                        problem,
                                    );
                                }
                                return Some(SceneMachineListenerAction::ViewModelChangeInput {
                                    action_id,
                                    source,
                                    input: input.unwrap_or(SceneListenerInputValue::PointerX),
                                    converter_id,
                                });
                            }
                            if let Some(bound) = action.get("valueFrom") {
                                let from = semantic_view_model_property_ref(
                                    bound.get("ref"),
                                    row,
                                    &format!("{action_path}.valueFrom.ref"),
                                    view_models,
                                    diagnostics,
                                );
                                let converter_id = match bound.get("converterId") {
                                    None => None,
                                    Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
                                    Some(_) => {
                                        push_error(
                                            diagnostics,
                                            "animation.state_machine.invalid_listener_action",
                                            row.id,
                                            format!("{action_path}.valueFrom.converterId"),
                                            "A bound listener value's converterId must be a converter id.",
                                        );
                                        None
                                    }
                                };
                                let problem = if action.get("value").is_some() {
                                    Some("A bound listener action takes no literal value.")
                                } else if matches!(
                                    source.kind,
                                    SceneViewModelPropertyKind::Trigger
                                ) {
                                    Some("A trigger listener action takes no bound value.")
                                } else if converter_id.is_none() && from.kind != source.kind {
                                    Some("A bound listener value must be of the action's kind unless a converter maps it.")
                                } else {
                                    None
                                };
                                if let Some(problem) = problem {
                                    push_error(
                                        diagnostics,
                                        "animation.state_machine.invalid_listener_action",
                                        row.id,
                                        format!("{action_path}.valueFrom"),
                                        problem,
                                    );
                                }
                                return Some(SceneMachineListenerAction::ViewModelChangeFrom {
                                    action_id,
                                    source,
                                    from,
                                    converter_id,
                                });
                            }
                            let invalid_value = |diagnostics: &mut Vec<
                                SceneAnimationLoweringDiagnostic,
                            >,
                                                 expected: &'static str| {
                                push_error(
                                    diagnostics,
                                    "animation.state_machine.invalid_listener_action",
                                    row.id,
                                    format!("{action_path}.value"),
                                    format!("ViewModel listener action requires {expected}."),
                                );
                            };
                            let value = match source.kind {
                                SceneViewModelPropertyKind::Number => action
                                    .get("value")
                                    .and_then(Value::as_f64)
                                    .filter(|value| value.is_finite())
                                    .map(|value| value as f32)
                                    .filter(|value| value.is_finite())
                                    .map(SceneViewModelChangeValue::Number)
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "a finite number value");
                                        SceneViewModelChangeValue::Number(0.0)
                                    }),
                                SceneViewModelPropertyKind::Boolean => action
                                    .get("value")
                                    .and_then(Value::as_bool)
                                    .map(SceneViewModelChangeValue::Boolean)
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "a boolean value");
                                        SceneViewModelChangeValue::Boolean(false)
                                    }),
                                SceneViewModelPropertyKind::String => action
                                    .get("value")
                                    .and_then(Value::as_str)
                                    .map(|value| {
                                        SceneViewModelChangeValue::String(value.to_string())
                                    })
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "a string value");
                                        SceneViewModelChangeValue::String(String::new())
                                    }),
                                SceneViewModelPropertyKind::Color => action
                                    .get("value")
                                    .and_then(|value| exact_u32(Some(value)))
                                    .map(SceneViewModelChangeValue::Color)
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "an unsigned color value");
                                        SceneViewModelChangeValue::Color(0)
                                    }),
                                SceneViewModelPropertyKind::Image => action
                                    .get("value")
                                    .and_then(Value::as_str)
                                    .filter(|value| !value.is_empty())
                                    .map(|value| {
                                        SceneViewModelChangeValue::ImageAsset(value.to_string())
                                    })
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "a durable image asset id");
                                        SceneViewModelChangeValue::ImageAsset(String::new())
                                    }),
                                SceneViewModelPropertyKind::Enum => {
                                    let enum_property = view_models
                                        .iter()
                                        .find(|model| model.node_id == source.view_model_node_id)
                                        .and_then(|model| {
                                            model.enum_properties.iter().find(|property| {
                                                property.property_id == source.property_id
                                            })
                                        });
                                    let value = action
                                        .get("value")
                                        .and_then(|value| {
                                            exact_u32(Some(value)).or_else(|| {
                                                value.as_str().and_then(|value| {
                                                    enum_property
                                                        .and_then(|property| {
                                                            property.values.iter().position(
                                                                |candidate| candidate == value,
                                                            )
                                                        })
                                                        .and_then(|index| u32::try_from(index).ok())
                                                })
                                            })
                                        })
                                        .filter(|value| {
                                            // A screen's own enum is not
                                            // lowered yet, so its ordinal
                                            // is taken as written; the
                                            // runtime does not range-check
                                            // it either.
                                            enum_property.is_none_or(|property| {
                                                usize::try_from(*value)
                                                    .ok()
                                                    .is_some_and(|value| {
                                                        value < property.values.len()
                                                    })
                                            }) && (enum_property.is_some()
                                                || source.view_model_node_id.is_empty())
                                        });
                                    value
                                        .map(SceneViewModelChangeValue::Enum)
                                        .unwrap_or_else(|| {
                                            invalid_value(
                                                diagnostics,
                                                "a declared enum value or ordinal",
                                            );
                                            SceneViewModelChangeValue::Enum(0)
                                        })
                                }
                                SceneViewModelPropertyKind::Trigger => {
                                    if action.get("value").is_some() {
                                        invalid_value(diagnostics, "no value for a trigger");
                                    }
                                    SceneViewModelChangeValue::Trigger
                                }
                                SceneViewModelPropertyKind::ListIndex => action
                                    .get("value")
                                    .and_then(|value| exact_u32(Some(value)))
                                    .map(SceneViewModelChangeValue::ListIndex)
                                    .unwrap_or_else(|| {
                                        invalid_value(diagnostics, "an unsigned list index");
                                        SceneViewModelChangeValue::ListIndex(0)
                                    }),
                            };
                            Some(SceneMachineListenerAction::ViewModelChange {
                                action_id,
                                source,
                                value,
                                guard: None,
                            })
                        }
                        _ => {
                            push_error(
                                diagnostics,
                                "animation.state_machine.invalid_listener_action",
                                row.id,
                                format!("{action_path}.type"),
                                "Listener action type must be triggerChange, boolChange, numberChange, fireEvent, or viewModelChange.",
                            );
                            None
                        }
                    }
                })
                .collect();
            Some(SceneStateMachineListener {
                listener_id,
                name: object
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .map(str::to_string),
                target,
                listener_type,
                actions,
            })
        })
        .collect()
}

fn semantic_event_reference(
    object: &Map<String, Value>,
    owner: &DocumentRow<'_>,
    path: &str,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> String {
    if let Some(event_id) = object
        .get("eventId")
        .and_then(Value::as_str)
        .filter(|event_id| !event_id.is_empty())
    {
        return event_id.to_string();
    }
    if let Some(object_key) = object
        .get("eventObjectKey")
        .and_then(Value::as_str)
        .filter(|object_key| !object_key.is_empty())
    {
        return object_key
            .strip_prefix("event/")
            .unwrap_or(object_key)
            .to_string();
    }
    push_error(
        diagnostics,
        "animation.schema.invalid_reference",
        owner.id,
        format!("{path}.eventId"),
        "Fire-event actions require a semantic eventId.",
    );
    String::new()
}

fn lower_fire_actions(
    row: &DocumentRow<'_>,
    data: Option<&Map<String, Value>>,
    declared_event_ids: &HashSet<String>,
    view_models: &[SceneViewModel],
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneStateFireAction> {
    machine_values(data, "fireActions", row, diagnostics)
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            let path = format!("$.document.nodes[{}].data.fireActions[{index}]", row.id);
            let Some(object) = value.as_object() else {
                push_error(
                    diagnostics,
                    "animation.state_machine.invalid_fire_action",
                    row.id,
                    path,
                    "State fire actions must be objects.",
                );
                return None;
            };
            if object.get("type").and_then(Value::as_str) == Some("viewModelChange") {
                let source = semantic_view_model_property_ref(
                    object.get("ref"), row, &format!("{path}.ref"), view_models, diagnostics,
                );
                let value = object.get("value").and_then(Value::as_bool);
                if document_node_kind(row.kind, row.node_type) != "layer_state"
                    || source.kind != SceneViewModelPropertyKind::Boolean
                    || value.is_none()
                    || !matches!(
                        object.get("occurs").and_then(Value::as_str),
                        None | Some("atStart")
                    )
                {
                    push_error(
                        diagnostics, "animation.state_machine.invalid_fire_action", row.id, path,
                        "A state value action requires a boolean target and literal, and occurs on state entry.",
                    );
                    return None;
                }
                let action_id = machine_string(object, "id", row, &path, diagnostics);
                register_animation_graph_id(
                    semantic_ids, &action_id, row.id, format!("{path}.id"), diagnostics,
                );
                return Some(SceneStateFireAction::BooleanOnEntry {
                    action_id, source, value: value.expect("checked boolean literal"),
                });
            }
            if object.get("type").and_then(Value::as_str) != Some("fireEvent") {
                push_warning(
                    diagnostics,
                    "animation.family.deferred",
                    row.id,
                    format!("{path}.type"),
                    "State actions must be fireEvent or a boolean viewModelChange on entry.",
                );
                return None;
            }
            let action_id = machine_string(object, "id", row, &path, diagnostics);
            register_animation_graph_id(
                semantic_ids,
                &action_id,
                row.id,
                format!("{path}.id"),
                diagnostics,
            );
            let event_id = semantic_event_reference(object, row, &path, diagnostics);
            let legacy_object_key = object
                .get("eventId")
                .and_then(Value::as_str)
                .filter(|event_id| !event_id.is_empty())
                .is_none()
                && object
                    .get("eventObjectKey")
                    .and_then(Value::as_str)
                    .filter(|object_key| !object_key.is_empty())
                    .is_some();
            if legacy_object_key {
                push_warning(
                    diagnostics,
                    "animation.family.deferred",
                    row.id,
                    format!("{path}.eventObjectKey"),
                    "Legacy eventObjectKey actions are compiled through the compatibility lowering path.",
                );
            } else if !declared_event_ids.contains(&event_id) {
                push_error(
                    diagnostics,
                    UNDECLARED_EVENT_CODE,
                    row.id,
                    format!("{path}.eventId"),
                    format!("The playback event '{event_id}' does not exist."),
                );
            }
            let occurs = match object.get("occurs").and_then(Value::as_str) {
                None | Some("atStart") => SceneStateFireOccurs::AtStart,
                Some("atEnd") => SceneStateFireOccurs::AtEnd,
                Some(_) => {
                    push_error(
                        diagnostics,
                        "animation.state_machine.invalid_fire_action",
                        row.id,
                        format!("{path}.occurs"),
                        "Fire-event occurs must be atStart or atEnd.",
                    );
                    SceneStateFireOccurs::AtStart
                }
            };
            Some(SceneStateFireAction::FireEvent {
                action_id,
                event_id,
                occurs,
            })
        })
        .collect()
}

fn lower_blend_value_source(
    value: Option<&Value>,
    durable_node_id: &str,
    path: &str,
    input_kinds: &HashMap<String, &'static str>,
    view_models: &[SceneViewModel],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneBlendValueSource {
    let Some(object) = value.and_then(Value::as_object) else {
        push_error(
            diagnostics,
            "animation.state_machine.invalid_blend_value",
            durable_node_id,
            path.to_string(),
            "Blend values must be typed source objects.",
        );
        return SceneBlendValueSource::Literal(0.0);
    };
    match object.get("kind").and_then(Value::as_str) {
        Some("literal") => {
            let value = finite_f32(object.get("value")).unwrap_or_else(|| {
                push_error(
                    diagnostics,
                    "animation.state_machine.invalid_blend_value",
                    durable_node_id,
                    format!("{path}.value"),
                    "Literal blend values must be finite f32 numbers.",
                );
                0.0
            });
            SceneBlendValueSource::Literal(value)
        }
        Some("stateMachineInput") => {
            let input_id = object
                .get("inputId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or_default()
                .to_string();
            if input_kinds.get(&input_id).copied() != Some("number") {
                push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    durable_node_id,
                    format!("{path}.inputId"),
                    format!(
                        "Blend value source must reference a numeric input in the same machine; found '{input_id}'."
                    ),
                );
            }
            SceneBlendValueSource::StateMachineInput { input_id }
        }
        Some("bindableProperty") => {
            let source = semantic_view_model_property_ref_at(object.get("ref"), durable_node_id, &format!("{path}.ref"), view_models, diagnostics);
            if source.kind != SceneViewModelPropertyKind::Number {
                push_error(diagnostics, "animation.schema.invalid_reference", durable_node_id, path.to_string(), "Bindable blend source must reference a numeric ViewModel property.");
            }
            SceneBlendValueSource::ViewModelNumber(SceneViewModelNumberRef {
                view_model_node_id: source.view_model_node_id,
                view_model_path_ids: source.view_model_path_ids,
                property_id: source.property_id,
            })
        }
        _ => {
            push_error(
                diagnostics,
                "animation.state_machine.invalid_blend_value",
                durable_node_id,
                format!("{path}.kind"),
                "Blend value kind must be literal, stateMachineInput, or bindableProperty.",
            );
            SceneBlendValueSource::Literal(0.0)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_blend_animation_1d(
    node_id: String,
    data: Option<&Map<String, Value>>,
    durable_node_id: &str,
    path: &str,
    animation_ids: &HashSet<String>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneBlendAnimation1D {
    register_animation_graph_id(
        semantic_ids,
        &node_id,
        durable_node_id,
        format!("{path}.id"),
        diagnostics,
    );
    let animation_id = data_string(data, "animationId").unwrap_or_else(|| {
        push_error(
            diagnostics,
            "animation.schema.invalid_reference",
            durable_node_id,
            format!("{path}.animationId"),
            "Blend animations require a nonempty animationId.",
        );
        String::new()
    });
    if !animation_ids.contains(&animation_id) {
        push_error(
            diagnostics,
            "animation.schema.invalid_reference",
            durable_node_id,
            format!("{path}.animationId"),
            format!("Blend animation references timeline '{animation_id}' outside its tree."),
        );
    }
    let value = required_finite_f32(
        data,
        "value",
        durable_node_id,
        format!("{path}.value"),
        "animation.state_machine.invalid_blend_value",
        0.0,
        diagnostics,
    );
    SceneBlendAnimation1D {
        node_id,
        animation_id,
        value,
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_blend_animation_direct(
    node_id: String,
    data: Option<&Map<String, Value>>,
    durable_node_id: &str,
    path: &str,
    animation_ids: &HashSet<String>,
    input_kinds: &HashMap<String, &'static str>,
    view_models: &[SceneViewModel],
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneBlendAnimationDirect {
    register_animation_graph_id(
        semantic_ids,
        &node_id,
        durable_node_id,
        format!("{path}.id"),
        diagnostics,
    );
    let animation_id = data_string(data, "animationId").unwrap_or_else(|| {
        push_error(
            diagnostics,
            "animation.schema.invalid_reference",
            durable_node_id,
            format!("{path}.animationId"),
            "Direct blend animations require a nonempty animationId.",
        );
        String::new()
    });
    if !animation_ids.contains(&animation_id) {
        push_error(
            diagnostics,
            "animation.schema.invalid_reference",
            durable_node_id,
            format!("{path}.animationId"),
            format!(
                "Direct blend animation references timeline '{animation_id}' outside its tree."
            ),
        );
    }
    let mix = lower_blend_value_source(
        data.and_then(|data| data.get("mix")),
        durable_node_id,
        &format!("{path}.mix"),
        input_kinds,
        view_models,
        diagnostics,
    );
    SceneBlendAnimationDirect {
        node_id,
        animation_id,
        mix,
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_layer_state(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    animation_ids: &HashSet<String>,
    input_kinds: &HashMap<String, &'static str>,
    view_models: &[SceneViewModel],
    declared_event_ids: &HashSet<String>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneLayerState {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let random = optional_bool(
        data,
        "random",
        row.id,
        format!("$.document.nodes[{}].data.random", row.id),
        "animation.state_machine.invalid_state_flag",
        diagnostics,
    )
    .unwrap_or(false);
    let reset = optional_bool(
        data,
        "reset",
        row.id,
        format!("$.document.nodes[{}].data.reset", row.id),
        "animation.state_machine.invalid_state_flag",
        diagnostics,
    )
    .unwrap_or(false);
    let base = SceneLayerStateBase {
        node_id: row.id.to_string(),
        random,
        reset,
        fire_actions: lower_fire_actions(
            &row,
            data,
            declared_event_ids,
            view_models,
            semantic_ids,
            diagnostics,
        ),
    };
    match data
        .and_then(|data| data.get("type"))
        .and_then(Value::as_str)
    {
        Some("entry") => SceneLayerState::Entry(base),
        Some("any") => SceneLayerState::Any(base),
        Some("exit") => SceneLayerState::Exit(base),
        Some("animation") => {
            let speed = finite_f32_or_default(
                data,
                "speed",
                row.id,
                format!("$.document.nodes[{}].data.speed", row.id),
                "animation.state_machine.invalid_speed",
                1.0,
                diagnostics,
            );
            if let Some(animation_id) = data_string(data, "animationId") {
                if !animation_ids.contains(&animation_id) {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        row.id,
                        format!("$.document.nodes[{}].data.animationId", row.id),
                        format!(
                            "Animation state references timeline '{animation_id}' outside its animation tree."
                        ),
                    );
                }
                SceneLayerState::Animation {
                    base,
                    animation_id,
                    speed,
                }
            } else {
                SceneLayerState::EmptyAnimation { base, speed }
            }
        }
        Some("blend1D") => {
            // A blend the files write with no `by` has no number to follow.
            let value = match data.and_then(|data| data.get("value")) {
                None | Some(Value::Null) => SceneBlendValueSource::Unset,
                Some(value) => lower_blend_value_source(
                    Some(value),
                    row.id,
                    &format!("$.document.nodes[{}].data.value", row.id),
                    input_kinds,
                    view_models,
                    diagnostics,
                ),
            };
            let children = rows_of_kind(
                children_by_parent_id
                    .get(row.id)
                    .into_iter()
                    .flatten()
                    .copied(),
                "blend_animation",
            );
            let mut animations = if children.is_empty() {
                machine_values(data, "animations", &row, diagnostics)
                    .iter()
                    .enumerate()
                    .filter_map(|(index, value)| {
                        let path = format!("$.document.nodes[{}].data.animations[{index}]", row.id);
                        let Some(object) = value.as_object() else {
                            push_error(
                                diagnostics,
                                "animation.state_machine.invalid_blend_animation",
                                row.id,
                                path,
                                "Blend animations must be objects.",
                            );
                            return None;
                        };
                        let node_id = embedded_id(
                            object,
                            row.id,
                            &format!("$.document.nodes[{}].data.animations[{index}]", row.id),
                            format!("{}::blend::{index}", row.id),
                            diagnostics,
                        );
                        Some(lower_blend_animation_1d(
                            node_id,
                            Some(object),
                            row.id,
                            &format!("$.document.nodes[{}].data.animations[{index}]", row.id),
                            animation_ids,
                            semantic_ids,
                            diagnostics,
                        ))
                    })
                    .collect::<Vec<_>>()
            } else {
                children
                    .into_iter()
                    // A blend timeline whose timeline was deleted plays
                    // nothing: it is left out of what mounts and publishes.
                    .filter(|animation| names_a_timeline(row_data(animation)))
                    .map(|animation| {
                        lower_blend_animation_1d(
                            animation.id.to_string(),
                            row_data(&animation),
                            animation.id,
                            &format!("$.document.nodes[{}].data", animation.id),
                            animation_ids,
                            semantic_ids,
                            diagnostics,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            animations.sort_by(|left, right| {
                left.value
                    .total_cmp(&right.value)
                    .then_with(|| left.node_id.cmp(&right.node_id))
            });
            SceneLayerState::Blend1D {
                base,
                value,
                animations,
            }
        }
        Some("blendDirect") => {
            let children = rows_of_kind(
                children_by_parent_id
                    .get(row.id)
                    .into_iter()
                    .flatten()
                    .copied(),
                "blend_animation",
            );
            let animations = if children.is_empty() {
                machine_values(data, "animations", &row, diagnostics)
                    .iter()
                    .enumerate()
                    .filter_map(|(index, value)| {
                        let path = format!("$.document.nodes[{}].data.animations[{index}]", row.id);
                        let Some(object) = value.as_object() else {
                            push_error(
                                diagnostics,
                                "animation.state_machine.invalid_blend_animation",
                                row.id,
                                path,
                                "Direct blend animations must be objects.",
                            );
                            return None;
                        };
                        let node_id = embedded_id(
                            object,
                            row.id,
                            &format!("$.document.nodes[{}].data.animations[{index}]", row.id),
                            format!("{}::blend::{index}", row.id),
                            diagnostics,
                        );
                        Some(lower_blend_animation_direct(
                            node_id,
                            Some(object),
                            row.id,
                            &format!("$.document.nodes[{}].data.animations[{index}]", row.id),
                            animation_ids,
                            input_kinds,
                            view_models,
                            semantic_ids,
                            diagnostics,
                        ))
                    })
                    .collect()
            } else {
                children
                    .into_iter()
                    // A blend timeline whose timeline was deleted plays
                    // nothing: it is left out of what mounts and publishes.
                    .filter(|animation| names_a_timeline(row_data(animation)))
                    .map(|animation| {
                        lower_blend_animation_direct(
                            animation.id.to_string(),
                            row_data(&animation),
                            animation.id,
                            &format!("$.document.nodes[{}].data", animation.id),
                            animation_ids,
                            input_kinds,
                            view_models,
                            semantic_ids,
                            diagnostics,
                        )
                    })
                    .collect()
            };
            SceneLayerState::BlendDirect { base, animations }
        }
        _ => {
            push_warning(
                diagnostics,
                "animation.family.deferred",
                row.id,
                format!("$.document.nodes[{}].data.type", row.id),
                "State type is outside retained editor mounting.",
            );
            SceneLayerState::Compatibility(base)
        }
    }
}

pub(crate) fn input_kind(input: &SceneStateMachineInput) -> &'static str {
    match input {
        SceneStateMachineInput::Number { .. } => "number",
        SceneStateMachineInput::Boolean { .. } => "boolean",
        SceneStateMachineInput::Trigger { .. } => "trigger",
    }
}

fn lower_transition_conditions(
    row: &DocumentRow<'_>,
    input_kinds: &HashMap<String, &'static str>,
    view_models: &[SceneViewModel],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneStateTransitionCondition> {
    machine_values(row_data(row), "conditions", row, diagnostics)
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            let path = format!("$.document.nodes[{}].data.conditions[{index}]", row.id);
            let Some(object) = value.as_object() else {
                push_error(
                    diagnostics,
                    "animation.transition.invalid_condition",
                    row.id,
                    path,
                    "State-transition conditions must be objects.",
                );
                return None;
            };
            if object.get("kind").and_then(Value::as_str) == Some("bindableProperty") {
                let source = semantic_view_model_property_ref(
                    object.get("ref"),
                    row,
                    &format!("{path}.ref"),
                    view_models,
                    diagnostics,
                );
                let view_model_path_ids = object
                    .get("ref")
                    .and_then(Value::as_object)
                    .and_then(|reference| reference.get("viewModelPathIds"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|value| exact_u32(Some(value)))
                    .collect::<Vec<_>>();
                let comparator = object.get("comparator").and_then(Value::as_str);
                if let Some(bound) = object.get("valueFrom") {
                    if object.contains_key("value") {
                        push_error(diagnostics, "animation.transition.invalid_condition", row.id,
                            format!("{path}.valueFrom"), "A transition comparison takes either value or valueFrom, not both.");
                        return None;
                    }
                    let right = semantic_view_model_property_ref(
                        bound.get("ref"), row, &format!("{path}.valueFrom.ref"), view_models, diagnostics,
                    );
                    let comparator = match comparator {
                        Some("eq") => SceneNumberComparator::Eq,
                        Some("neq") => SceneNumberComparator::Neq,
                        Some("lt") => SceneNumberComparator::Lt,
                        Some("lte") => SceneNumberComparator::Lte,
                        Some("gt") => SceneNumberComparator::Gt,
                        Some("gte") => SceneNumberComparator::Gte,
                        _ => {
                            push_error(diagnostics, "animation.transition.invalid_condition", row.id,
                                format!("{path}.comparator"), "Bound property comparisons use eq, neq, lt, lte, gt, or gte.");
                            return None;
                        }
                    };
                    use SceneViewModelPropertyKind as K;
                    let compatible = match (source.kind, right.kind) {
                        (K::Number, K::Number) => true,
                        (K::Boolean, K::Boolean) | (K::String | K::Enum, K::String | K::Enum) =>
                            matches!(comparator, SceneNumberComparator::Eq | SceneNumberComparator::Neq),
                        _ => false,
                    };
                    if !compatible {
                        push_error(diagnostics, "animation.transition.invalid_condition", row.id,
                            format!("{path}.valueFrom"), "Compare matching numbers, booleans, or text and choice names; only numbers have ordered comparisons.");
                        return None;
                    }
                    return Some(SceneStateTransitionCondition::ViewModelPropertyComparison { left: source, right, comparator });
                }
                if source.kind == SceneViewModelPropertyKind::Trigger {
                    if comparator != Some("fired") {
                        push_error(
                            diagnostics,
                            "animation.transition.invalid_condition",
                            row.id,
                            format!("{path}.comparator"),
                            "Bindable trigger conditions use the fired comparator.",
                        );
                        return None;
                    }
                    return Some(SceneStateTransitionCondition::ViewModelTrigger {
                        view_model_path_ids,
                        property_id: source.property_id,
                    });
                }
                if source.kind == SceneViewModelPropertyKind::Number {
                    let comparator = match comparator {
                        Some("eq") => SceneNumberComparator::Eq,
                        Some("neq") => SceneNumberComparator::Neq,
                        Some("lte") => SceneNumberComparator::Lte,
                        Some("gte") => SceneNumberComparator::Gte,
                        Some("lt") => SceneNumberComparator::Lt,
                        Some("gt") => SceneNumberComparator::Gt,
                        _ => {
                            push_error(
                                diagnostics,
                                "animation.transition.invalid_condition",
                                row.id,
                                format!("{path}.comparator"),
                                "Bindable number conditions require eq, neq, lte, gte, lt, or gt.",
                            );
                            return None;
                        }
                    };
                    let Some(value) = object
                        .get("value")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite())
                    else {
                        push_error(
                            diagnostics,
                            "animation.transition.invalid_condition",
                            row.id,
                            format!("{path}.value"),
                            "Bindable number conditions require a finite number value.",
                        );
                        return None;
                    };
                    return Some(SceneStateTransitionCondition::ViewModelNumberComparison {
                        view_model_path_ids,
                        property_id: source.property_id,
                        comparator,
                        value,
                    });
                }
                let string_inequality = source.kind == SceneViewModelPropertyKind::String
                    && comparator == Some("neq");
                if comparator != Some("eq") && !string_inequality {
                    push_warning(
                        diagnostics,
                        "animation.family.deferred",
                        row.id,
                        format!("{path}.kind"),
                        "Retained editor mounting supports bindable string equality/inequality, boolean/enum equality, number comparison, and trigger transition conditions.",
                    );
                    return None;
                }
                match source.kind {
                    SceneViewModelPropertyKind::Boolean => {
                        let Some(value) = object.get("value").and_then(Value::as_bool) else {
                            push_error(
                                diagnostics,
                                "animation.transition.invalid_condition",
                                row.id,
                                format!("{path}.value"),
                                "Bindable boolean equality conditions require a boolean value.",
                            );
                            return None;
                        };
                        return Some(SceneStateTransitionCondition::ViewModelBooleanEquals {
                            view_model_path_ids,
                            property_id: source.property_id,
                            value,
                        });
                    }
                    SceneViewModelPropertyKind::String => {
                        let Some(value) = object.get("value").and_then(Value::as_str) else {
                            push_error(
                                diagnostics,
                                "animation.transition.invalid_condition",
                                row.id,
                                format!("{path}.value"),
                                "Bindable string comparison conditions require a string value.",
                            );
                            return None;
                        };
                        return Some(SceneStateTransitionCondition::ViewModelStringComparison {
                            view_model_path_ids,
                            property_id: source.property_id,
                            comparator: if string_inequality {
                                SceneEqualityComparator::Neq
                            } else {
                                SceneEqualityComparator::Eq
                            },
                            value: value.to_string(),
                        });
                    }
                    SceneViewModelPropertyKind::Enum => {
                        let property = view_models
                            .iter()
                            .find(|model| model.node_id == source.view_model_node_id)
                            .and_then(|model| {
                                model
                                    .enum_properties
                                    .iter()
                                    .find(|property| property.property_id == source.property_id)
                            });
                        let value = object.get("value").and_then(|value| {
                            exact_u32(Some(value)).or_else(|| {
                                value.as_str().and_then(|name| {
                                    property
                                        .and_then(|property| {
                                            property.values.iter().position(|value| value == name)
                                        })
                                        .and_then(|index| u32::try_from(index).ok())
                                })
                            })
                        });
                        let value_is_valid = value.is_some_and(|value| {
                            property.is_some_and(|property| {
                                usize::try_from(value)
                                    .ok()
                                    .is_some_and(|index| index < property.values.len())
                            })
                        });
                        if !value_is_valid {
                            push_error(
                                diagnostics,
                                "animation.transition.invalid_condition",
                                row.id,
                                format!("{path}.value"),
                                "Bindable enum equality conditions require a declared enum name or ordinal.",
                            );
                            return None;
                        }
                        return Some(SceneStateTransitionCondition::ViewModelEnumEquals {
                            view_model_path_ids,
                            property_id: source.property_id,
                            value: value.expect("validated enum condition value"),
                        });
                    }
                    _ => {
                        push_warning(
                            diagnostics,
                            "animation.family.deferred",
                            row.id,
                            format!("{path}.kind"),
                            "Retained editor mounting supports bindable string equality/inequality, boolean/enum equality, number comparison, and trigger transition conditions.",
                        );
                        return None;
                    }
                }
            }
            if object.get("kind").and_then(Value::as_str) != Some("input") {
                push_warning(
                    diagnostics,
                    "animation.family.deferred",
                    row.id,
                    format!("{path}.kind"),
                    "Retained editor mounting supports direct state-machine input conditions and bindable string, boolean, enum, number, and trigger conditions.",
                );
                return None;
            }
            let input_id = machine_string(object, "inputId", row, &path, diagnostics);
            let Some(kind) = input_kinds.get(&input_id).copied() else {
                push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    row.id,
                    format!("{path}.inputId"),
                    format!("Transition references unknown input '{input_id}'."),
                );
                return None;
            };
            match kind {
                "trigger" if object.get("comparator").and_then(Value::as_str) == Some("fired") => {
                    Some(SceneStateTransitionCondition::Trigger { input_id })
                }
                "boolean" if object.get("comparator").and_then(Value::as_str) == Some("eq") => {
                    let Some(value) = object.get("value").and_then(Value::as_bool) else {
                        push_error(
                            diagnostics,
                            "animation.transition.invalid_condition",
                            row.id,
                            format!("{path}.value"),
                            "Boolean equality conditions require a boolean value.",
                        );
                        return None;
                    };
                    Some(SceneStateTransitionCondition::BooleanEquals { input_id, value })
                }
                "number" => {
                    let comparator = match object.get("comparator").and_then(Value::as_str) {
                        Some("eq") => SceneNumberComparator::Eq,
                        Some("neq") => SceneNumberComparator::Neq,
                        Some("lte") => SceneNumberComparator::Lte,
                        Some("gte") => SceneNumberComparator::Gte,
                        Some("lt") => SceneNumberComparator::Lt,
                        Some("gt") => SceneNumberComparator::Gt,
                        _ => {
                            push_error(
                                diagnostics,
                                "animation.transition.invalid_condition",
                                row.id,
                                format!("{path}.comparator"),
                                "Number conditions require eq, neq, lte, gte, lt, or gt.",
                            );
                            return None;
                        }
                    };
                    let Some(value) = object
                        .get("value")
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite())
                    else {
                        push_error(
                            diagnostics,
                            "animation.transition.invalid_condition",
                            row.id,
                            format!("{path}.value"),
                            "Number conditions require a finite f32 value.",
                        );
                        return None;
                    };
                    Some(SceneStateTransitionCondition::Number {
                        input_id,
                        comparator,
                        value,
                    })
                }
                _ => {
                    push_warning(
                        diagnostics,
                        "animation.family.deferred",
                        row.id,
                        format!("{path}.comparator"),
                        "This state-transition comparator is deferred from retained editor mounting.",
                    );
                    None
                }
            }
        })
        .collect()
}

fn transition_time_mode(
    data: Option<&Map<String, Value>>,
    key: &'static str,
    row: &DocumentRow<'_>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneTransitionTimeMode {
    match data.and_then(|data| data.get(key)).and_then(Value::as_str) {
        None | Some("milliseconds") => SceneTransitionTimeMode::Milliseconds,
        Some("normalized") => SceneTransitionTimeMode::Normalized,
        Some(_) => {
            push_error(
                diagnostics,
                "animation.transition.invalid_time_mode",
                row.id,
                format!("$.document.nodes[{}].data.{key}", row.id),
                "Transition time mode must be milliseconds or normalized.",
            );
            SceneTransitionTimeMode::Milliseconds
        }
    }
}

fn optional_transition_number(
    data: Option<&Map<String, Value>>,
    key: &'static str,
    row: &DocumentRow<'_>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<f32> {
    let value = data?.get(key)?;
    let Some(value) = value
        .as_f64()
        .filter(|value| value.is_finite())
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
    else {
        push_error(
            diagnostics,
            "animation.transition.invalid_number",
            row.id,
            format!("$.document.nodes[{}].data.{key}", row.id),
            "Transition timing values must be finite f32 numbers.",
        );
        return None;
    };
    Some(value)
}

fn lower_state_transition(
    row: DocumentRow<'_>,
    state_ids: &HashSet<String>,
    input_kinds: &HashMap<String, &'static str>,
    view_models: &[SceneViewModel],
    declared_event_ids: &HashSet<String>,
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneStateTransition {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let data = row_data(&row);
    let transition_ref = |key: &str, diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>| {
        let id = data_string(data, key).unwrap_or_default();
        if id.is_empty() || !state_ids.contains(&id) {
            push_error(
                diagnostics,
                "animation.schema.invalid_reference",
                row.id,
                format!("$.document.nodes[{}].data.{key}", row.id),
                format!("Transition {key} must reference a state in the same layer."),
            );
        }
        id
    };
    let from_state_id = transition_ref("fromStateId", diagnostics);
    let to_state_id = transition_ref("toStateId", diagnostics);
    let conditions = lower_transition_conditions(&row, input_kinds, view_models, diagnostics);
    let fire_actions = lower_fire_actions(
        &row,
        data,
        declared_event_ids,
        view_models,
        semantic_ids,
        diagnostics,
    );
    let mix = finite_f32_or_default(
        data,
        "mix",
        row.id,
        format!("$.document.nodes[{}].data.mix", row.id),
        "animation.transition.invalid_mix",
        0.0,
        diagnostics,
    );
    let mix_time_mode = transition_time_mode(data, "mixTimeMode", &row, diagnostics);
    let exit_time = optional_transition_number(data, "exitTime", &row, diagnostics);
    let exit_time_mode = transition_time_mode(data, "exitTimeMode", &row, diagnostics);
    let random_weight = finite_f32_or_default(
        data,
        "randomWeight",
        row.id,
        format!("$.document.nodes[{}].data.randomWeight", row.id),
        "animation.transition.invalid_number",
        1.0,
        diagnostics,
    );
    let enable_exit_time = optional_bool(
        data,
        "enableExitTime",
        row.id,
        format!("$.document.nodes[{}].data.enableExitTime", row.id),
        "animation.transition.invalid_flag",
        diagnostics,
    )
    .unwrap_or(exit_time.is_some());
    let pause_on_exit = optional_bool(
        data,
        "pauseOnExit",
        row.id,
        format!("$.document.nodes[{}].data.pauseOnExit", row.id),
        "animation.transition.invalid_flag",
        diagnostics,
    )
    .unwrap_or(false);
    let enable_early_exit = optional_bool(
        data,
        "enableEarlyExit",
        row.id,
        format!("$.document.nodes[{}].data.enableEarlyExit", row.id),
        "animation.transition.invalid_flag",
        diagnostics,
    )
    .unwrap_or(false);
    let hold = optional_bool(
        data,
        "hold",
        row.id,
        format!("$.document.nodes[{}].data.hold", row.id),
        "animation.transition.invalid_flag",
        diagnostics,
    )
    .unwrap_or(false);
    SceneStateTransition {
        node_id: row.id.to_string(),
        from_state_id,
        to_state_id,
        conditions,
        fire_actions,
        mix,
        mix_time_mode,
        exit_time,
        exit_time_mode,
        random_weight,
        enable_exit_time,
        pause_on_exit,
        enable_early_exit,
        hold,
    }
}

fn lower_state_machine_layer(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    animation_ids: &HashSet<String>,
    view_models: &[SceneViewModel],
    declared_event_ids: &HashSet<String>,
    inputs: &[SceneStateMachineInput],
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> SceneStateMachineLayer {
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let input_kinds = inputs
        .iter()
        .map(|input| (input.input_id().to_string(), input_kind(input)))
        .collect::<HashMap<_, _>>();
    let states = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "layer_state",
    )
    .into_iter()
    .map(|state| {
        lower_layer_state(
            state,
            children_by_parent_id,
            animation_ids,
            &input_kinds,
            view_models,
            declared_event_ids,
            semantic_ids,
            diagnostics,
        )
    })
    .collect::<Vec<_>>();
    for (label, count) in [
        (
            "entry",
            states
                .iter()
                .filter(|state| matches!(state, SceneLayerState::Entry(_)))
                .count(),
        ),
        (
            "any",
            states
                .iter()
                .filter(|state| matches!(state, SceneLayerState::Any(_)))
                .count(),
        ),
        (
            "exit",
            states
                .iter()
                .filter(|state| matches!(state, SceneLayerState::Exit(_)))
                .count(),
        ),
    ] {
        if count != 1 {
            push_error(
                diagnostics,
                "animation.layer.invalid_required_state",
                row.id,
                format!("$.document.nodes[{}]", row.id),
                format!("State-machine layers require exactly one {label} state; found {count}."),
            );
        }
    }
    let state_ids = states
        .iter()
        .map(|state| state.node_id().to_string())
        .collect::<HashSet<_>>();
    let transitions = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "state_transition",
    )
    .into_iter()
    .map(|transition| {
        lower_state_transition(
            transition,
            &state_ids,
            &input_kinds,
            view_models,
            declared_event_ids,
            semantic_ids,
            diagnostics,
        )
    })
    .collect::<Vec<_>>();
    for transition in transitions.iter().filter(|transition| transition.hold) {
        let from_kind = states
            .iter()
            .find(|state| state.node_id() == transition.from_state_id)
            .map_or(StateKind::Other, SceneLayerState::kind);
        if let Some(rule) = hold_problem(
            &transition.from_state_id,
            &transition.to_state_id,
            from_kind,
            transition.enable_exit_time,
            transition.conditions.len(),
        ) {
            push_error(
                diagnostics,
                "animation.transition.invalid_hold",
                &transition.node_id,
                format!("$.document.nodes[{}].data.hold", transition.node_id),
                format!(
                    "Transition {} is a hold the runtime refuses: {rule}.",
                    transition.node_id
                ),
            );
        }
    }
    SceneStateMachineLayer {
        node_id: row.id.to_string(),
        name: optional_name(row_data(&row), row.name),
        states,
        transitions,
    }
}

fn lower_state_machine(
    row: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    animation_ids: &HashSet<String>,
    view_models: &[SceneViewModel],
    semantic_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> LoweredStateMachine {
    // Authored opt-in lets component pointer listeners ride the
    // nested-occurrence machine lifecycle.
    let instantiate_on_nested_occurrence = row_data(&row)
        .and_then(|data| data.get("instantiateOnNestedOccurrence"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    register_animation_graph_id(
        semantic_ids,
        row.id,
        row.id,
        format!("$.document.nodes[{}].id", row.id),
        diagnostics,
    );
    let events = lower_machine_events(&row, semantic_ids, diagnostics);
    let joysticks = lower_machine_joysticks(&row, animation_ids, view_models, diagnostics);
    if !machine_values(row_data(&row), "layers", &row, diagnostics).is_empty() {
        return LoweredStateMachine {
            events,
            joysticks,
            machine: SceneStateMachine {
                node_id: row.id.to_string(),
                name: optional_name(row_data(&row), row.name),
                instantiate_on_nested_occurrence,
                inputs: Vec::new(),
                listeners: Vec::new(),
                layers: Vec::new(),
            },
        };
    }
    let declared_event_ids = events
        .iter()
        .map(|event| event.event_id.clone())
        .collect::<HashSet<_>>();
    let inputs = lower_machine_inputs(&row, semantic_ids, diagnostics);
    let input_kinds = inputs
        .iter()
        .map(|input| (input.input_id().to_string(), input_kind(input)))
        .collect::<HashMap<_, _>>();
    let listeners = lower_machine_listeners(
        &row,
        &input_kinds,
        &declared_event_ids,
        view_models,
        semantic_ids,
        diagnostics,
    );
    let layers = rows_of_kind(
        children_by_parent_id
            .get(row.id)
            .into_iter()
            .flatten()
            .copied(),
        "state_machine_layer",
    )
    .into_iter()
    .map(|layer| {
        lower_state_machine_layer(
            layer,
            children_by_parent_id,
            animation_ids,
            view_models,
            &declared_event_ids,
            &inputs,
            semantic_ids,
            diagnostics,
        )
    })
    .collect::<Vec<_>>();
    if layers.is_empty() {
        push_error(
            diagnostics,
            "animation.state_machine.missing_layer",
            row.id,
            format!("$.document.nodes[{}]", row.id),
            "State machines require at least one state_machine_layer child.",
        );
    }
    LoweredStateMachine {
        events,
        joysticks,
        machine: SceneStateMachine {
            node_id: row.id.to_string(),
            name: optional_name(row_data(&row), row.name),
            instantiate_on_nested_occurrence,
            inputs,
            listeners,
            layers,
        },
    }
}

fn containing_artboard_id(
    row: DocumentRow<'_>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<String> {
    let mut current = row.parent_id;
    let mut visited = HashSet::from([row.id]);
    while let Some(node_id) = current {
        if !visited.insert(node_id) {
            push_error(
                diagnostics,
                "animation.tree.ancestry_cycle",
                row.id,
                format!("$.document.nodes[{}].parentId", row.id),
                format!(
                    "Animation-tree ancestry contains a parent cycle through node '{node_id}'."
                ),
            );
            return None;
        }
        let parent = rows_by_id.get(node_id)?;
        if document_node_kind(parent.kind, parent.node_type) == "artboard" {
            return Some(parent.id.to_string());
        }
        current = parent.parent_id;
    }
    None
}

fn exact_u32(value: Option<&Value>) -> Option<u32> {
    value
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

#[derive(Clone, Debug)]
struct OwnedDocumentRow {
    id: String,
    parent_id: Option<String>,
    order_key: Option<String>,
    kind: Option<String>,
    node_type: Option<String>,
    name: Option<String>,
    data: Value,
}

impl OwnedDocumentRow {
    fn borrowed(&self) -> DocumentRow<'_> {
        DocumentRow {
            id: &self.id,
            parent_id: self.parent_id.as_deref(),
            order_key: self.order_key.as_deref(),
            kind: self.kind.as_deref(),
            node_type: self.node_type.as_deref(),
            name: self.name.as_deref(),
            data: &self.data,
        }
    }
}

impl From<DocumentRow<'_>> for OwnedDocumentRow {
    fn from(row: DocumentRow<'_>) -> Self {
        Self {
            id: row.id.to_string(),
            parent_id: row.parent_id.map(str::to_string),
            order_key: row.order_key.map(str::to_string),
            kind: row.kind.map(str::to_string),
            node_type: row.node_type.map(str::to_string),
            name: row.name.map(str::to_string),
            data: row.data.clone(),
        }
    }
}

fn inline_object_view_model_node_id(parent_node_id: &str, property_name: &str) -> String {
    format!("{parent_node_id}::{property_name}")
}

fn inline_object_path_id(node_id: &str, used_path_ids: &mut HashSet<u32>) -> u32 {
    // Stable FNV-1a identity with the synthetic half of the u32 space preferred.
    // Linear probing is deterministic and only activates for a real collision.
    let mut hash = 2_166_136_261u32;
    for byte in node_id.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    let mut candidate = hash | 0x8000_0000;
    while !used_path_ids.insert(candidate) {
        candidate = candidate.wrapping_add(1);
    }
    candidate
}

fn inline_object_order_key(
    parent_order_key: Option<&str>,
    property_id: u32,
    property_name: &str,
) -> String {
    format!(
        "{}::inline::{property_id:010}::{property_name}",
        parent_order_key.unwrap_or_default()
    )
}

#[allow(clippy::too_many_arguments)]
fn expand_inline_object_model(
    model_index: usize,
    instance_indices: &[usize],
    root_parent_id: Option<&str>,
    rows: &mut Vec<OwnedDocumentRow>,
    used_node_ids: &mut HashSet<String>,
    used_path_ids: &mut HashSet<u32>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let model_id = rows[model_index].id.clone();
    let model_name = rows[model_index]
        .name
        .clone()
        .or_else(|| {
            rows[model_index]
                .data
                .as_object()
                .and_then(|data| data.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| model_id.clone());
    let model_order_key = rows[model_index].order_key.clone();
    let Some(mut properties) = rows[model_index]
        .data
        .as_object()
        .and_then(|data| data.get("properties"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let mut property_entries = properties
        .iter()
        .map(|(name, property)| (name.clone(), property.clone()))
        .collect::<Vec<_>>();
    property_entries.sort_by(|(left_name, left), (right_name, right)| {
        exact_u32(
            left.as_object()
                .and_then(|property| property.get("propertyId")),
        )
        .unwrap_or(u32::MAX)
        .cmp(
            &exact_u32(
                right
                    .as_object()
                    .and_then(|property| property.get("propertyId")),
            )
            .unwrap_or(u32::MAX),
        )
        .then_with(|| left_name.cmp(right_name))
    });

    for (property_name, property_value) in property_entries {
        let Some(property) = property_value.as_object() else {
            continue;
        };
        if property.get("type").and_then(Value::as_str) != Some("object") {
            continue;
        }
        let Some(property_id) = exact_u32(property.get("propertyId")) else {
            continue;
        };
        let Some(schema) = property.get("schema").and_then(Value::as_object).cloned() else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_schema",
                &model_id,
                format!("$.document.nodes[{model_id}].data.properties.{property_name}.schema"),
                format!(
                    "ViewModel inline object property '{property_name}' requires an object schema."
                ),
            );
            continue;
        };

        let child_model_id = inline_object_view_model_node_id(&model_id, &property_name);
        if !used_node_ids.insert(child_model_id.clone()) {
            push_error(
                diagnostics,
                "animation.schema.duplicate_id",
                &model_id,
                format!("$.document.nodes[{model_id}].data.properties.{property_name}.schema"),
                format!(
                    "Inline object property '{property_name}' synthesizes duplicate ViewModel node id '{child_model_id}'."
                ),
            );
            continue;
        }

        let child_model_order_key =
            inline_object_order_key(model_order_key.as_deref(), property_id, &property_name);
        let child_model_index = rows.len();
        rows.push(OwnedDocumentRow {
            id: child_model_id.clone(),
            parent_id: root_parent_id.map(str::to_string),
            order_key: Some(child_model_order_key.clone()),
            kind: Some("view_model".to_string()),
            node_type: Some("view_model".to_string()),
            name: Some(format!("{model_name}.{property_name}")),
            data: Value::Object(Map::from_iter([
                ("kind".to_string(), Value::String("view_model".to_string())),
                (
                    "viewModelPathId".to_string(),
                    Value::from(inline_object_path_id(&child_model_id, used_path_ids)),
                ),
                ("properties".to_string(), Value::Object(schema)),
            ])),
        });

        let mut child_instance_indices = Vec::new();
        for &instance_index in instance_indices {
            let instance_id = rows[instance_index].id.clone();
            let instance_order_key = rows[instance_index].order_key.clone();
            let default_object = property.get("defaultValue").and_then(Value::as_object);
            let child_values = rows[instance_index]
                .data
                .as_object()
                .and_then(|data| data.get("values"))
                .and_then(Value::as_object)
                .and_then(|values| values.get(&property_name))
                .map(|value| value.as_object().cloned())
                .unwrap_or_else(|| Some(default_object.cloned().unwrap_or_default()));
            let Some(child_values) = child_values else {
                // The explicit child parser will diagnose this authored non-object value.
                continue;
            };
            let child_instance_id = inline_object_view_model_node_id(&instance_id, &property_name);
            if !used_node_ids.insert(child_instance_id.clone()) {
                push_error(
                    diagnostics,
                    "animation.schema.duplicate_id",
                    &instance_id,
                    format!("$.document.nodes[{instance_id}].data.values.{property_name}"),
                    format!(
                        "Inline object value '{property_name}' synthesizes duplicate ViewModel instance node id '{child_instance_id}'."
                    ),
                );
                continue;
            }

            if let Some(values) = rows[instance_index]
                .data
                .as_object_mut()
                .and_then(|data| data.get_mut("values"))
                .and_then(Value::as_object_mut)
            {
                values.insert(
                    property_name.clone(),
                    serde_json::json!({ "vmInstanceId": child_instance_id }),
                );
            }
            let child_instance_index = rows.len();
            rows.push(OwnedDocumentRow {
                id: child_instance_id,
                parent_id: Some(child_model_id.clone()),
                order_key: Some(inline_object_order_key(
                    instance_order_key.as_deref(),
                    property_id,
                    &property_name,
                )),
                kind: Some("view_model_instance".to_string()),
                node_type: Some("view_model_instance".to_string()),
                name: None,
                data: Value::Object(Map::from_iter([
                    (
                        "kind".to_string(),
                        Value::String("view_model_instance".to_string()),
                    ),
                    ("values".to_string(), Value::Object(child_values)),
                ])),
            });
            child_instance_indices.push(child_instance_index);
        }

        let mut child_reference = property.clone();
        child_reference.insert("type".to_string(), Value::String("viewModel".to_string()));
        child_reference.insert(
            "viewModelId".to_string(),
            Value::String(child_model_id.clone()),
        );
        child_reference.remove("schema");
        child_reference.remove("defaultValue");
        properties.insert(property_name, Value::Object(child_reference));

        expand_inline_object_model(
            child_model_index,
            &child_instance_indices,
            root_parent_id,
            rows,
            used_node_ids,
            used_path_ids,
            diagnostics,
        );
    }

    if let Some(data) = rows[model_index].data.as_object_mut() {
        data.insert("properties".to_string(), Value::Object(properties));
    }
}

fn lower_view_models(
    source: &DocumentSource<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> (Vec<SceneViewModel>, Vec<SceneArtboardViewModelAssignment>) {
    let has_inline_objects = rows_of_kind(source.rows.iter().copied(), "view_model")
        .into_iter()
        .any(|row| {
            row_data(&row)
                .and_then(|data| data.get("properties"))
                .and_then(Value::as_object)
                .is_some_and(|properties| {
                    properties.values().any(|property| {
                        property
                            .as_object()
                            .and_then(|property| property.get("type"))
                            .and_then(Value::as_str)
                            == Some("object")
                    })
                })
        });
    if !has_inline_objects {
        return lower_explicit_view_models(source, children_by_parent_id, rows_by_id, diagnostics);
    }

    let mut owned_rows = source
        .rows
        .iter()
        .copied()
        .map(OwnedDocumentRow::from)
        .collect::<Vec<_>>();
    let original_len = owned_rows.len();
    let mut used_node_ids = owned_rows
        .iter()
        .map(|row| row.id.clone())
        .collect::<HashSet<_>>();
    let mut used_path_ids = owned_rows
        .iter()
        .filter(|row| {
            document_node_kind(row.kind.as_deref(), row.node_type.as_deref()) == "view_model"
        })
        .filter_map(|row| {
            row.data
                .as_object()
                .and_then(|data| exact_u32(data.get("viewModelPathId")))
        })
        .collect::<HashSet<_>>();
    let top_level_model_indices = (0..original_len)
        .filter(|&index| {
            document_node_kind(
                owned_rows[index].kind.as_deref(),
                owned_rows[index].node_type.as_deref(),
            ) == "view_model"
        })
        .collect::<Vec<_>>();
    for model_index in top_level_model_indices {
        let model_id = owned_rows[model_index].id.clone();
        let root_parent_id = owned_rows[model_index].parent_id.clone();
        let instance_indices = (0..original_len)
            .filter(|&index| {
                owned_rows[index].parent_id.as_deref() == Some(model_id.as_str())
                    && document_node_kind(
                        owned_rows[index].kind.as_deref(),
                        owned_rows[index].node_type.as_deref(),
                    ) == "view_model_instance"
            })
            .collect::<Vec<_>>();
        expand_inline_object_model(
            model_index,
            &instance_indices,
            root_parent_id.as_deref(),
            &mut owned_rows,
            &mut used_node_ids,
            &mut used_path_ids,
            diagnostics,
        );
    }

    let expanded_rows = owned_rows
        .iter()
        .map(OwnedDocumentRow::borrowed)
        .collect::<Vec<_>>();
    let expanded_source = DocumentSource {
        project_data: source.project_data,
        design_system: source.design_system,
        rows: expanded_rows,
    };
    let expanded_rows_by_id = expanded_source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut expanded_children_by_parent_id = HashMap::<&str, Vec<DocumentRow<'_>>>::new();
    for row in expanded_source.rows.iter().copied() {
        if let Some(parent_id) = row.parent_id {
            expanded_children_by_parent_id
                .entry(parent_id)
                .or_default()
                .push(row);
        }
    }
    lower_explicit_view_models(
        &expanded_source,
        &expanded_children_by_parent_id,
        &expanded_rows_by_id,
        diagnostics,
    )
}

fn lower_explicit_view_models(
    source: &DocumentSource<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> (Vec<SceneViewModel>, Vec<SceneArtboardViewModelAssignment>) {
    let mut view_models = Vec::new();
    let mut model_node_id_by_path_id = HashMap::<u32, String>::new();
    for row in rows_of_kind(source.rows.iter().copied(), "view_model") {
        let valid_parent = row.parent_id.is_some_and(|parent_id| {
            rows_by_id
                .get(parent_id)
                .is_some_and(|parent| document_node_kind(parent.kind, parent.node_type) == "root")
        });
        if !valid_parent {
            push_error(
                diagnostics,
                "animation.node.invalid_parent",
                row.id,
                format!("$.document.nodes[{}].parentId", row.id),
                "ViewModel rows must be direct children of the durable project root.",
            );
            continue;
        }
        let Some(data) = row_data(&row) else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_schema",
                row.id,
                format!("$.document.nodes[{}].data", row.id),
                "ViewModel data must be an object.",
            );
            continue;
        };
        let Some(view_model_path_id) = exact_u32(data.get("viewModelPathId")) else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                row.id,
                format!("$.document.nodes[{}].data.viewModelPathId", row.id),
                "ViewModel viewModelPathId must be an unsigned 32-bit integer.",
            );
            continue;
        };
        if let Some(first_node_id) = model_node_id_by_path_id.get(&view_model_path_id) {
            push_error(
                diagnostics,
                "animation.schema.duplicate_id",
                row.id,
                format!("$.document.nodes[{}].data.viewModelPathId", row.id),
                format!(
                    "ViewModel path id {view_model_path_id} is duplicated by '{first_node_id}' and '{}'.",
                    row.id
                ),
            );
            continue;
        }
        model_node_id_by_path_id.insert(view_model_path_id, row.id.to_string());

        let Some(properties) = data.get("properties").and_then(Value::as_object) else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_schema",
                row.id,
                format!("$.document.nodes[{}].data.properties", row.id),
                "ViewModel properties must be an object.",
            );
            continue;
        };
        let mut property_entries = properties.iter().collect::<Vec<_>>();
        property_entries.sort_by(|(left_name, left), (right_name, right)| {
            exact_u32(
                left.as_object()
                    .and_then(|property| property.get("propertyId")),
            )
            .unwrap_or(u32::MAX)
            .cmp(
                &exact_u32(
                    right
                        .as_object()
                        .and_then(|property| property.get("propertyId")),
                )
                .unwrap_or(u32::MAX),
            )
            .then_with(|| left_name.cmp(right_name))
        });
        let mut number_properties = Vec::new();
        let mut boolean_properties = Vec::new();
        let mut string_properties = Vec::new();
        let mut color_properties = Vec::new();
        let mut image_properties = Vec::new();
        let mut enum_properties = Vec::new();
        let mut trigger_properties = Vec::new();
        let mut list_index_properties = Vec::new();
        let mut child_properties = Vec::new();
        let mut list_properties = Vec::new();
        let mut property_name_by_id = HashMap::<u32, String>::new();
        for (name, property) in property_entries {
            let Some(property) = property.as_object() else {
                push_error(
                    diagnostics,
                    "animation.viewmodel.invalid_schema",
                    row.id,
                    format!("$.document.nodes[{}].data.properties.{name}", row.id),
                    format!("ViewModel property '{name}' must be an object."),
                );
                continue;
            };
            let property_kind = match property.get("type").and_then(Value::as_str) {
                Some("number") => "numeric property",
                Some("boolean") => "boolean property",
                Some("string") => "string property",
                Some("color") => "color property",
                Some("image") => "image property",
                Some("enum") => "enum property",
                Some("trigger") => "trigger property",
                Some("list_index") => "list-index property",
                Some("viewModel") => "child ViewModel property",
                Some("list") => "list property",
                _ => "property",
            };
            let Some(property_id) = exact_u32(property.get("propertyId")) else {
                push_error(
                    diagnostics,
                    "animation.viewmodel.invalid_path_id",
                    row.id,
                    format!(
                        "$.document.nodes[{}].data.properties.{name}.propertyId",
                        row.id
                    ),
                    format!(
                        "ViewModel {property_kind} '{name}' propertyId must be an unsigned 32-bit integer."
                    ),
                );
                continue;
            };
            if let Some(first_name) = property_name_by_id.get(&property_id) {
                push_error(
                    diagnostics,
                    "animation.schema.duplicate_id",
                    row.id,
                    format!(
                        "$.document.nodes[{}].data.properties.{name}.propertyId",
                        row.id
                    ),
                    format!(
                        "ViewModel '{}' property id {property_id} is duplicated by '{first_name}' and '{name}'.",
                        row.id
                    ),
                );
                continue;
            }
            property_name_by_id.insert(property_id, name.clone());
            match property.get("type").and_then(Value::as_str) {
                Some("number") => number_properties.push(SceneViewModelNumberProperty {
                    name: name.clone(),
                    property_id,
                }),
                Some("boolean") => {
                    let default_value = match property.get("defaultValue") {
                        None => false,
                        Some(Value::Bool(value)) => *value,
                        Some(_) => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_default_value",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                    row.id
                                ),
                                format!(
                                    "ViewModel boolean property '{name}' defaultValue must be a boolean."
                                ),
                            );
                            false
                        }
                    };
                    boolean_properties.push(SceneViewModelBooleanProperty {
                        name: name.clone(),
                        property_id,
                        default_value,
                    });
                }
                Some("string") => {
                    let default_value = match property.get("defaultValue") {
                        None => String::new(),
                        Some(Value::String(value)) => value.clone(),
                        Some(_) => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_default_value",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                    row.id
                                ),
                                format!(
                                    "ViewModel string property '{name}' defaultValue must be a string."
                                ),
                            );
                            String::new()
                        }
                    };
                    string_properties.push(SceneViewModelStringProperty {
                        name: name.clone(),
                        property_id,
                        default_value,
                    });
                }
                Some("color") => {
                    let default_value = match property.get("defaultValue") {
                        None => 0,
                        Some(value) => match exact_u32(Some(value)) {
                            Some(value) => value,
                            None => {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_default_value",
                                    row.id,
                                    format!(
                                        "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                        row.id
                                    ),
                                    format!(
                                        "ViewModel color property '{name}' defaultValue must be a packed unsigned 32-bit color."
                                    ),
                                );
                                0
                            }
                        },
                    };
                    color_properties.push(SceneViewModelColorProperty {
                        name: name.clone(),
                        property_id,
                        default_value,
                    });
                }
                Some("image") => {
                    let default_asset_id = match property.get("defaultValue") {
                        None => None,
                        Some(Value::String(value)) if value.is_empty() => None,
                        Some(Value::String(value)) if value.trim() == value => Some(value.clone()),
                        Some(_) => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_default_value",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                    row.id
                                ),
                                format!(
                                    "ViewModel image property '{name}' defaultValue must be an empty or nonempty trimmed asset id."
                                ),
                            );
                            None
                        }
                    };
                    image_properties.push(SceneViewModelImageProperty {
                        name: name.clone(),
                        property_id,
                        default_asset_id,
                    });
                }
                Some("enum") => {
                    let Some(enum_values) = property.get("enumValues").and_then(Value::as_array)
                    else {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_enum_values",
                            row.id,
                            format!(
                                "$.document.nodes[{}].data.properties.{name}.enumValues",
                                row.id
                            ),
                            format!(
                                "ViewModel enum property '{name}' requires a nonempty array of unique semantic keys."
                            ),
                        );
                        continue;
                    };
                    let mut values = Vec::with_capacity(enum_values.len());
                    let mut unique = HashSet::new();
                    let mut valid = !enum_values.is_empty();
                    for (index, value) in enum_values.iter().enumerate() {
                        let semantic_key = value
                            .as_str()
                            .filter(|value| !value.is_empty() && value.trim() == *value);
                        let Some(semantic_key) = semantic_key else {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_enum_values",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.enumValues[{index}]",
                                    row.id
                                ),
                                format!(
                                    "ViewModel enum property '{name}' keys must be nonempty trimmed strings."
                                ),
                            );
                            valid = false;
                            continue;
                        };
                        if !unique.insert(semantic_key) {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_enum_values",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.enumValues[{index}]",
                                    row.id
                                ),
                                format!(
                                    "ViewModel enum property '{name}' repeats semantic key '{semantic_key}'."
                                ),
                            );
                            valid = false;
                            continue;
                        }
                        values.push(semantic_key.to_string());
                    }
                    if !valid {
                        if enum_values.is_empty() {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_enum_values",
                                row.id,
                                format!(
                                    "$.document.nodes[{}].data.properties.{name}.enumValues",
                                    row.id
                                ),
                                format!(
                                    "ViewModel enum property '{name}' requires at least one semantic key."
                                ),
                            );
                        }
                        continue;
                    }
                    let default_value = match property.get("defaultValue") {
                        None => 0,
                        Some(Value::String(value)) => values
                            .iter()
                            .position(|candidate| candidate == value)
                            .and_then(|index| u32::try_from(index).ok())
                            .unwrap_or_else(|| {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_default_value",
                                    row.id,
                                    format!(
                                        "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                        row.id
                                    ),
                                    format!(
                                        "ViewModel enum property '{name}' defaultValue must name one of its semantic keys."
                                    ),
                                );
                                0
                            }),
                        Some(value) => exact_u32(Some(value))
                            .filter(|value| {
                                usize::try_from(*value)
                                    .ok()
                                    .is_some_and(|index| index < values.len())
                            })
                            .unwrap_or_else(|| {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_default_value",
                                    row.id,
                                    format!(
                                        "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                        row.id
                                    ),
                                    format!(
                                        "ViewModel enum property '{name}' defaultValue must be a semantic key or in-range ordinal."
                                    ),
                                );
                                0
                            }),
                    };
                    enum_properties.push(SceneViewModelEnumProperty {
                        name: name.clone(),
                        property_id,
                        values,
                        default_value,
                    });
                }
                Some("trigger") => {
                    let default_value = match property.get("defaultValue") {
                        None => 0,
                        Some(value) => match exact_u32(Some(value)) {
                            Some(value) => value,
                            None => {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_default_value",
                                    row.id,
                                    format!(
                                        "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                        row.id
                                    ),
                                    format!(
                                        "ViewModel trigger property '{name}' defaultValue must be an unsigned 32-bit counter."
                                    ),
                                );
                                0
                            }
                        },
                    };
                    trigger_properties.push(SceneViewModelTriggerProperty {
                        name: name.clone(),
                        property_id,
                        default_value,
                    });
                }
                Some("list_index") => {
                    let default_value = match property.get("defaultValue") {
                        None => 0,
                        Some(value) => match exact_u32(Some(value)) {
                            Some(value) => value,
                            None => {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_default_value",
                                    row.id,
                                    format!(
                                        "$.document.nodes[{}].data.properties.{name}.defaultValue",
                                        row.id
                                    ),
                                    format!(
                                        "ViewModel list-index property '{name}' defaultValue must be an unsigned 32-bit integer."
                                    ),
                                );
                                0
                            }
                        },
                    };
                    list_index_properties.push(SceneViewModelListIndexProperty {
                        name: name.clone(),
                        property_id,
                        default_value,
                    });
                }
                Some("viewModel") => {
                    let child_view_model_node_id = property
                        .get("viewModelId")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty() && value.trim() == *value);
                    let Some(child_view_model_node_id) = child_view_model_node_id else {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_child_type",
                            row.id,
                            format!(
                                "$.document.nodes[{}].data.properties.{name}.viewModelId",
                                row.id
                            ),
                            format!(
                                "ViewModel child property '{name}' requires a nonempty durable ViewModel node id."
                            ),
                        );
                        continue;
                    };
                    child_properties.push(SceneViewModelChildProperty {
                        name: name.clone(),
                        property_id,
                        child_view_model_node_id: child_view_model_node_id.to_string(),
                    });
                }
                Some("list") => {
                    let item_view_model_node_id = property
                        .get("itemType")
                        .and_then(Value::as_object)
                        .filter(|item| {
                            item.get("type").and_then(Value::as_str) == Some("viewModel")
                        })
                        .and_then(|item| item.get("viewModelId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty());
                    let Some(item_view_model_node_id) = item_view_model_node_id else {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_list_item_type",
                            row.id,
                            format!(
                                "$.document.nodes[{}].data.properties.{name}.itemType",
                                row.id
                            ),
                            format!(
                                "ViewModel list property '{name}' requires a durable ViewModel item type."
                            ),
                        );
                        continue;
                    };
                    list_properties.push(SceneViewModelListProperty {
                        name: name.clone(),
                        property_id,
                        item_view_model_node_id: item_view_model_node_id.to_string(),
                    });
                }
                property_type => {
                    push_error(
                        diagnostics,
                        "animation.viewmodel.unsupported_property_type",
                        row.id,
                        format!("$.document.nodes[{}].data.properties.{name}.type", row.id),
                        format!(
                            "ViewModel property '{name}' type '{}' is outside the retained scalar/child/list authoring slice.",
                            property_type.unwrap_or("<missing>")
                        ),
                    );
                }
            }
        }
        number_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        boolean_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        string_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        color_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        image_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        enum_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        trigger_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        list_index_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        child_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        list_properties.sort_by(|left, right| {
            left.property_id
                .cmp(&right.property_id)
                .then_with(|| left.name.cmp(&right.name))
        });
        let known_property_names = number_properties
            .iter()
            .map(|property| property.name.as_str())
            .chain(
                boolean_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                string_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                color_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                image_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                enum_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                trigger_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                list_index_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                child_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .chain(
                list_properties
                    .iter()
                    .map(|property| property.name.as_str()),
            )
            .collect::<HashSet<_>>();
        let mut instances = Vec::new();
        for instance in rows_of_kind(
            children_by_parent_id
                .get(row.id)
                .into_iter()
                .flatten()
                .copied(),
            "view_model_instance",
        ) {
            let instance_data = row_data(&instance);
            if instance_data.is_none() {
                push_error(
                    diagnostics,
                    "animation.viewmodel.invalid_instance_value",
                    instance.id,
                    format!("$.document.nodes[{}].data", instance.id),
                    "ViewModel instance data must be an object.",
                );
            }
            let values = match instance_data.and_then(|data| data.get("values")) {
                None => None,
                Some(value) => match value.as_object() {
                    Some(values) => Some(values),
                    None => {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_instance_value",
                            instance.id,
                            format!("$.document.nodes[{}].data.values", instance.id),
                            "ViewModel instance values must be an object when present.",
                        );
                        None
                    }
                },
            };
            let mut number_values = Vec::with_capacity(number_properties.len());
            for property in &number_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => 0.0,
                    Some(value) => match finite_f32(Some(value)) {
                        Some(value) => value,
                        None => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance numeric value '{}' must be a finite f32 number.",
                                    property.name
                                ),
                            );
                            0.0
                        }
                    },
                };
                number_values.push(SceneViewModelNumberValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut boolean_values = Vec::with_capacity(boolean_properties.len());
            for property in &boolean_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_instance_value",
                            instance.id,
                            format!(
                                "$.document.nodes[{}].data.values.{}",
                                instance.id, property.name
                            ),
                            format!(
                                "ViewModel instance boolean value '{}' must be a boolean.",
                                property.name
                            ),
                        );
                        property.default_value
                    }
                };
                boolean_values.push(SceneViewModelBooleanValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut string_values = Vec::with_capacity(string_properties.len());
            for property in &string_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value.clone(),
                    Some(Value::String(value)) => value.clone(),
                    Some(_) => {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_instance_value",
                            instance.id,
                            format!(
                                "$.document.nodes[{}].data.values.{}",
                                instance.id, property.name
                            ),
                            format!(
                                "ViewModel instance string value '{}' must be a string.",
                                property.name
                            ),
                        );
                        property.default_value.clone()
                    }
                };
                string_values.push(SceneViewModelStringValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut color_values = Vec::with_capacity(color_properties.len());
            for property in &color_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value,
                    Some(value) => match exact_u32(Some(value)) {
                        Some(value) => value,
                        None => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance color value '{}' must be a packed unsigned 32-bit color.",
                                    property.name
                                ),
                            );
                            property.default_value
                        }
                    },
                };
                color_values.push(SceneViewModelColorValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut image_values = Vec::with_capacity(image_properties.len());
            for property in &image_properties {
                let asset_id = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_asset_id.clone(),
                    Some(Value::String(value)) if value.is_empty() => None,
                    Some(Value::String(value)) if value.trim() == value => Some(value.clone()),
                    Some(_) => {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_instance_value",
                            instance.id,
                            format!(
                                "$.document.nodes[{}].data.values.{}",
                                instance.id, property.name
                            ),
                            format!(
                                "ViewModel instance image value '{}' must be an empty or nonempty trimmed asset id.",
                                property.name
                            ),
                        );
                        property.default_asset_id.clone()
                    }
                };
                image_values.push(SceneViewModelImageValue {
                    property_id: property.property_id,
                    asset_id,
                });
            }
            let mut enum_values = Vec::with_capacity(enum_properties.len());
            for property in &enum_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value,
                    Some(Value::String(value)) => property
                        .values
                        .iter()
                        .position(|candidate| candidate == value)
                        .and_then(|index| u32::try_from(index).ok())
                        .unwrap_or_else(|| {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance enum value '{}' must name one of its semantic keys.",
                                    property.name
                                ),
                            );
                            property.default_value
                        }),
                    Some(value) => exact_u32(Some(value))
                        .filter(|value| {
                            usize::try_from(*value)
                                .ok()
                                .is_some_and(|index| index < property.values.len())
                        })
                        .unwrap_or_else(|| {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance enum value '{}' must be a semantic key or in-range ordinal.",
                                    property.name
                                ),
                            );
                            property.default_value
                        }),
                };
                enum_values.push(SceneViewModelEnumValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut trigger_values = Vec::with_capacity(trigger_properties.len());
            for property in &trigger_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value,
                    Some(value) => match exact_u32(Some(value)) {
                        Some(value) => value,
                        None => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance trigger value '{}' must be an unsigned 32-bit counter.",
                                    property.name
                                ),
                            );
                            property.default_value
                        }
                    },
                };
                trigger_values.push(SceneViewModelTriggerValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut list_index_values = Vec::with_capacity(list_index_properties.len());
            for property in &list_index_properties {
                let value = match values.and_then(|values| values.get(&property.name)) {
                    None => property.default_value,
                    Some(value) => match exact_u32(Some(value)) {
                        Some(value) => value,
                        None => {
                            push_error(
                                diagnostics,
                                "animation.viewmodel.invalid_instance_value",
                                instance.id,
                                format!(
                                    "$.document.nodes[{}].data.values.{}",
                                    instance.id, property.name
                                ),
                                format!(
                                    "ViewModel instance list-index value '{}' must be an unsigned 32-bit integer.",
                                    property.name
                                ),
                            );
                            property.default_value
                        }
                    },
                };
                list_index_values.push(SceneViewModelListIndexValue {
                    property_id: property.property_id,
                    value,
                });
            }
            let mut child_values = Vec::with_capacity(child_properties.len());
            for property in &child_properties {
                let Some(value) = values.and_then(|values| values.get(&property.name)) else {
                    push_error(
                        diagnostics,
                        "animation.viewmodel.invalid_instance_value",
                        instance.id,
                        format!(
                            "$.document.nodes[{}].data.values.{}",
                            instance.id, property.name
                        ),
                        format!(
                            "ViewModel instance child value '{}' requires an explicit vmInstanceId.",
                            property.name
                        ),
                    );
                    continue;
                };
                let instance_node_id = value.as_object().and_then(|reference| {
                    (reference.len() == 1)
                        .then(|| reference.get("vmInstanceId"))
                        .flatten()
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty() && value.trim() == *value)
                });
                let Some(instance_node_id) = instance_node_id else {
                    push_error(
                        diagnostics,
                        "animation.viewmodel.invalid_instance_value",
                        instance.id,
                        format!(
                            "$.document.nodes[{}].data.values.{}",
                            instance.id, property.name
                        ),
                        format!(
                            "ViewModel instance child value '{}' must be an object containing only a nonempty vmInstanceId.",
                            property.name
                        ),
                    );
                    continue;
                };
                child_values.push(SceneViewModelChildValue {
                    property_id: property.property_id,
                    instance_node_id: instance_node_id.to_string(),
                });
            }
            let mut list_values = Vec::with_capacity(list_properties.len());
            for property in &list_properties {
                let item_instance_node_ids = match values
                    .and_then(|values| values.get(&property.name))
                {
                    None => Vec::new(),
                    Some(Value::Array(items)) => items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, item)| {
                            let item_instance_node_id = item
                                .as_object()
                                .and_then(|item| item.get("vmInstanceId"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|value| !value.is_empty());
                            if item_instance_node_id.is_none() {
                                push_error(
                                    diagnostics,
                                    "animation.viewmodel.invalid_instance_value",
                                    instance.id,
                                    format!(
                                        "$.document.nodes[{}].data.values.{}[{index}]",
                                        instance.id, property.name
                                    ),
                                    format!(
                                        "ViewModel instance list value '{}' items require a nonempty vmInstanceId.",
                                        property.name
                                    ),
                                );
                            }
                            item_instance_node_id.map(ToString::to_string)
                        })
                        .collect(),
                    Some(_) => {
                        push_error(
                            diagnostics,
                            "animation.viewmodel.invalid_instance_value",
                            instance.id,
                            format!(
                                "$.document.nodes[{}].data.values.{}",
                                instance.id, property.name
                            ),
                            format!(
                                "ViewModel instance list value '{}' must be an array.",
                                property.name
                            ),
                        );
                        Vec::new()
                    }
                };
                list_values.push(SceneViewModelListValue {
                    property_id: property.property_id,
                    item_instance_node_ids,
                });
            }
            let mut unknown_names = values
                .into_iter()
                .flat_map(|values| values.keys())
                .filter(|name| !known_property_names.contains(name.as_str()))
                .collect::<Vec<_>>();
            unknown_names.sort();
            let supported_property = match (
                !number_properties.is_empty(),
                !boolean_properties.is_empty(),
                !string_properties.is_empty(),
                !child_properties.is_empty(),
                !list_properties.is_empty(),
            ) {
                (true, false, false, false, false) => "a numeric property",
                (false, true, false, false, false) => "a boolean property",
                (false, false, true, false, false) => "a string property",
                (false, false, false, true, false) => "a child ViewModel property",
                (false, false, false, false, true) => "a list property",
                _ => "a supported property",
            };
            for name in unknown_names {
                push_error(
                    diagnostics,
                    "animation.viewmodel.invalid_instance_value",
                    instance.id,
                    format!("$.document.nodes[{}].data.values.{name}", instance.id),
                    format!(
                        "ViewModel instance value '{name}' does not reference {supported_property} on '{}'.",
                        row.id,
                    ),
                );
            }
            instances.push(SceneViewModelInstance {
                node_id: instance.id.to_string(),
                name: optional_name(instance_data, instance.name),
                number_values,
                boolean_values,
                string_values,
                color_values,
                image_values,
                enum_values,
                trigger_values,
                list_index_values,
                child_values,
                list_values,
            });
        }
        view_models.push(SceneViewModel {
            is_global: data.get("scope").and_then(Value::as_str) == Some("global"),
            node_id: row.id.to_string(),
            name: optional_name(Some(data), row.name).unwrap_or_else(|| row.id.to_string()),
            view_model_path_id,
            number_properties,
            boolean_properties,
            string_properties,
            color_properties,
            image_properties,
            enum_properties,
            trigger_properties,
            list_index_properties,
            child_properties,
            list_properties,
            instances,
        });
    }

    let lowered_model_ids = view_models
        .iter()
        .map(|model| model.node_id.as_str())
        .collect::<HashSet<_>>();
    for instance in rows_of_kind(source.rows.iter().copied(), "view_model_instance") {
        let valid_parent = instance.parent_id.is_some_and(|parent_id| {
            rows_by_id.get(parent_id).is_some_and(|parent| {
                document_node_kind(parent.kind, parent.node_type) == "view_model"
            })
        });
        if !valid_parent {
            push_error(
                diagnostics,
                "animation.node.invalid_parent",
                instance.id,
                format!("$.document.nodes[{}].parentId", instance.id),
                "ViewModel instance rows must be direct children of a durable ViewModel row.",
            );
        } else if let Some(parent_id) = instance.parent_id {
            if !lowered_model_ids.contains(parent_id) {
                push_error(
                    diagnostics,
                    "animation.viewmodel.invalid_instance_model",
                    instance.id,
                    format!("$.document.nodes[{}].parentId", instance.id),
                    format!(
                        "ViewModel instance parent '{parent_id}' did not lower to an executable ViewModel."
                    ),
                );
            }
        }
    }

    let models_by_id = view_models
        .iter()
        .map(|model| (model.node_id.as_str(), model))
        .collect::<HashMap<_, _>>();
    let instance_owner_by_id = view_models
        .iter()
        .flat_map(|model| {
            model
                .instances
                .iter()
                .map(move |instance| (instance.node_id.as_str(), model.node_id.as_str()))
        })
        .collect::<HashMap<_, _>>();
    for model in &view_models {
        for property in &model.child_properties {
            if !models_by_id.contains_key(property.child_view_model_node_id.as_str()) {
                push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    &model.node_id,
                    format!(
                        "$.document.nodes[{}].data.properties.{}.viewModelId",
                        model.node_id, property.name
                    ),
                    format!(
                        "ViewModel child property '{}' references unknown ViewModel node '{}'.",
                        property.name, property.child_view_model_node_id
                    ),
                );
            }
        }
        for property in &model.list_properties {
            if !models_by_id.contains_key(property.item_view_model_node_id.as_str()) {
                push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    &model.node_id,
                    format!(
                        "$.document.nodes[{}].data.properties.{}.itemType.viewModelId",
                        model.node_id, property.name
                    ),
                    format!(
                        "ViewModel list property '{}' references unknown item ViewModel node '{}'.",
                        property.name, property.item_view_model_node_id
                    ),
                );
            }
        }
        for instance in &model.instances {
            for value in &instance.child_values {
                let Some(property) = model
                    .child_properties
                    .iter()
                    .find(|property| property.property_id == value.property_id)
                else {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        &instance.node_id,
                        format!("$.document.nodes[{}].data.values", instance.node_id),
                        format!(
                            "ViewModel instance '{}' child value references unknown property id {} on '{}'.",
                            instance.node_id, value.property_id, model.node_id
                        ),
                    );
                    continue;
                };
                let Some(owner) = instance_owner_by_id
                    .get(value.instance_node_id.as_str())
                    .copied()
                else {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        &instance.node_id,
                        format!(
                            "$.document.nodes[{}].data.values.{}.vmInstanceId",
                            instance.node_id, property.name
                        ),
                        format!(
                            "ViewModel child value references unknown instance node '{}'.",
                            value.instance_node_id
                        ),
                    );
                    continue;
                };
                if owner != property.child_view_model_node_id {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        &instance.node_id,
                        format!(
                            "$.document.nodes[{}].data.values.{}.vmInstanceId",
                            instance.node_id, property.name
                        ),
                        format!(
                            "ViewModel child instance '{}' belongs to '{owner}', not '{}'.",
                            value.instance_node_id, property.child_view_model_node_id
                        ),
                    );
                }
            }
            for value in &instance.list_values {
                let Some(property) = model
                    .list_properties
                    .iter()
                    .find(|property| property.property_id == value.property_id)
                else {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        &instance.node_id,
                        format!("$.document.nodes[{}].data.values", instance.node_id),
                        format!(
                            "ViewModel instance '{}' list value references unknown property id {} on '{}'.",
                            instance.node_id, value.property_id, model.node_id
                        ),
                    );
                    continue;
                };
                for (index, item_instance_node_id) in
                    value.item_instance_node_ids.iter().enumerate()
                {
                    let Some(owner) = instance_owner_by_id
                        .get(item_instance_node_id.as_str())
                        .copied()
                    else {
                        push_error(
                            diagnostics,
                            "animation.schema.invalid_reference",
                            &instance.node_id,
                            format!(
                                "$.document.nodes[{}].data.values.{}[{index}].vmInstanceId",
                                instance.node_id, property.name
                            ),
                            format!(
                                "ViewModel list item references unknown instance node '{item_instance_node_id}'."
                            ),
                        );
                        continue;
                    };
                    if owner != property.item_view_model_node_id {
                        push_error(
                            diagnostics,
                            "animation.schema.invalid_reference",
                            &instance.node_id,
                            format!(
                                "$.document.nodes[{}].data.values.{}[{index}].vmInstanceId",
                                instance.node_id, property.name
                            ),
                            format!(
                                "ViewModel list item instance '{item_instance_node_id}' belongs to '{owner}', not '{}'.",
                                property.item_view_model_node_id
                            ),
                        );
                    }
                }
            }
        }
    }
    let mut artboard_view_model_defaults = Vec::new();
    for artboard in rows_of_kind(source.rows.iter().copied(), "artboard") {
        let Some(defaults_value) =
            row_data(&artboard).and_then(|data| data.get("viewModelDefaults"))
        else {
            continue;
        };
        let Some(defaults) = defaults_value.as_object() else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!("$.document.nodes[{}].data.viewModelDefaults", artboard.id),
                "Artboard viewModelDefaults must be an object when present.",
            );
            continue;
        };
        let view_model_node_id = defaults
            .get("viewModelId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let instance_node_id = defaults
            .get("instanceId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        if view_model_node_id.is_none() {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!(
                    "$.document.nodes[{}].data.viewModelDefaults.viewModelId",
                    artboard.id
                ),
                "Artboard default viewModelId must be a nonempty durable node id.",
            );
        }
        if instance_node_id.is_none() {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!(
                    "$.document.nodes[{}].data.viewModelDefaults.instanceId",
                    artboard.id
                ),
                "Artboard default instanceId must be a nonempty durable node id.",
            );
        }
        let (Some(view_model_node_id), Some(instance_node_id)) =
            (view_model_node_id, instance_node_id)
        else {
            continue;
        };
        if !models_by_id.contains_key(view_model_node_id) {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!(
                    "$.document.nodes[{}].data.viewModelDefaults.viewModelId",
                    artboard.id
                ),
                format!(
                    "Artboard default references unknown ViewModel node '{view_model_node_id}'."
                ),
            );
            continue;
        }
        let Some(instance_owner) = instance_owner_by_id.get(instance_node_id).copied() else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!(
                    "$.document.nodes[{}].data.viewModelDefaults.instanceId",
                    artboard.id
                ),
                format!(
                    "Artboard default references unknown ViewModel instance node '{instance_node_id}'."
                ),
            );
            continue;
        };
        if instance_owner != view_model_node_id {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_default",
                artboard.id,
                format!(
                    "$.document.nodes[{}].data.viewModelDefaults.instanceId",
                    artboard.id
                ),
                format!(
                    "Artboard default instance '{instance_node_id}' belongs to ViewModel '{instance_owner}', not '{view_model_node_id}'."
                ),
            );
            continue;
        }
        artboard_view_model_defaults.push(SceneArtboardViewModelAssignment {
            artboard_id: artboard.id.to_string(),
            defaults: SceneArtboardViewModelDefaults {
                view_model_node_id: view_model_node_id.to_string(),
                instance_node_id: instance_node_id.to_string(),
            },
        });
    }
    (view_models, artboard_view_model_defaults)
}

fn lower_transition_duration_binds(
    tree: DocumentRow<'_>,
    children_by_parent_id: &HashMap<&str, Vec<DocumentRow<'_>>>,
    view_models: &[SceneViewModel],
    transition_ids: &HashSet<String>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneDataBind> {
    let models_by_path_id = view_models
        .iter()
        .map(|model| (model.view_model_path_id, model))
        .collect::<HashMap<_, _>>();
    let mut data_binds = Vec::new();
    let mut bind_node_id_by_transition_id = HashMap::<String, String>::new();
    for row in rows_of_kind(
        children_by_parent_id
            .get(tree.id)
            .into_iter()
            .flatten()
            .copied(),
        "data_bind",
    ) {
        let Some(data) = row_data(&row) else {
            push_error(
                diagnostics,
                "animation.schema.unknown_primitive",
                row.id,
                format!("$.document.nodes[{}].data", row.id),
                "DataBind data must be an object.",
            );
            continue;
        };
        let Some(source) = data.get("source").and_then(Value::as_object) else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                row.id,
                format!("$.document.nodes[{}].data.source", row.id),
                "DataBind source must be a bindable property address object.",
            );
            continue;
        };
        let Some(view_model_path_ids) = source
            .get("viewModelPathIds")
            .and_then(Value::as_array)
            .filter(|path_ids| !path_ids.is_empty())
            .and_then(|path_ids| {
                path_ids
                    .iter()
                    .map(|path_id| exact_u32(Some(path_id)))
                    .collect::<Option<Vec<_>>>()
            })
        else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                row.id,
                format!("$.document.nodes[{}].data.source.viewModelPathIds", row.id),
                "DataBind source must contain unsigned 32-bit ViewModel path ids.",
            );
            continue;
        };
        let view_model_path_id = view_model_path_ids[0];
        let Some(model) = models_by_path_id.get(&view_model_path_id).copied() else {
            push_error(
                diagnostics,
                "animation.schema.invalid_reference",
                row.id,
                format!("$.document.nodes[{}].data.source.viewModelPathIds", row.id),
                format!(
                    "DataBind source references unknown ViewModel path id {view_model_path_id}."
                ),
            );
            continue;
        };
        let Some(property_id) = exact_u32(source.get("propertyId")) else {
            push_error(
                diagnostics,
                "animation.viewmodel.invalid_path_id",
                row.id,
                format!("$.document.nodes[{}].data.source.propertyId", row.id),
                "DataBind source propertyId must be an unsigned 32-bit integer.",
            );
            continue;
        };
        if view_model_path_ids.len() == 1
            && !model
                .number_properties
                .iter()
                .any(|property| property.property_id == property_id)
        {
            push_error(
                diagnostics,
                "animation.schema.invalid_reference",
                row.id,
                format!("$.document.nodes[{}].data.source.propertyId", row.id),
                format!(
                    "DataBind source references unknown numeric property id {property_id} on '{}'.",
                    model.node_id
                ),
            );
            continue;
        }

        let Some(target) = data.get("target").and_then(Value::as_object) else {
            push_error(
                diagnostics,
                "animation.databind.unsupported_target",
                row.id,
                format!("$.document.nodes[{}].data.target", row.id),
                "DataBind target must be a supported target object.",
            );
            continue;
        };
        let lowered_target = match target.get("kind").and_then(Value::as_str) {
            Some("transitionDuration") => {
                let Some(transition_node_id) = target
                    .get("transitionId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                else {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        row.id,
                        format!("$.document.nodes[{}].data.target.transitionId", row.id),
                        "Transition-duration DataBind target must name a durable transition node.",
                    );
                    continue;
                };
                if !transition_ids.contains(transition_node_id) {
                    push_error(
                        diagnostics,
                        "animation.schema.invalid_reference",
                        row.id,
                        format!("$.document.nodes[{}].data.target.transitionId", row.id),
                        format!(
                            "Transition-duration DataBind references unknown transition '{transition_node_id}' in animation tree '{}'.",
                            tree.id
                        ),
                    );
                    continue;
                }
                SceneDataBindTarget::TransitionDuration {
                    transition_node_id: transition_node_id.to_string(),
                }
            }
            Some("keyedProperty") => {
                let Some(object_key) = target
                    .get("objectKey")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                else {
                    push_error(
                        diagnostics,
                        "animation.databind.unsupported_target",
                        row.id,
                        format!("$.document.nodes[{}].data.target.objectKey", row.id),
                        "Keyed-property DataBind target must name an object key.",
                    );
                    continue;
                };
                let Some(property_key) = exact_u32(target.get("propertyKey")) else {
                    push_error(
                        diagnostics,
                        "animation.databind.unsupported_target",
                        row.id,
                        format!("$.document.nodes[{}].data.target.propertyKey", row.id),
                        "Keyed-property DataBind target must name an unsigned property key.",
                    );
                    continue;
                };
                SceneDataBindTarget::KeyedProperty {
                    object_key: object_key.to_string(),
                    property_key,
                }
            }
            _ => {
                push_error(
                    diagnostics,
                    "animation.databind.unsupported_target",
                    row.id,
                    format!("$.document.nodes[{}].data.target.kind", row.id),
                    "DataBind target kind is unsupported.",
                );
                continue;
            }
        };
        let direction = match data.get("direction").and_then(Value::as_str) {
            Some("toTarget") => SceneDataBindDirection::ToTarget,
            Some("toSource") => SceneDataBindDirection::ToSource,
            _ => {
                push_error(
                    diagnostics,
                    "animation.databind.unsupported_direction",
                    row.id,
                    format!("$.document.nodes[{}].data.direction", row.id),
                    "DataBind direction must be toTarget or toSource.",
                );
                continue;
            }
        };
        if matches!(
            lowered_target,
            SceneDataBindTarget::TransitionDuration { .. }
        ) && direction != SceneDataBindDirection::ToTarget
        {
            push_error(
                diagnostics,
                "animation.databind.unsupported_direction",
                row.id,
                format!("$.document.nodes[{}].data.direction", row.id),
                "Transition-duration DataBinds must use toTarget.",
            );
            continue;
        }
        if data
            .get("converterId")
            .is_some_and(|value| !value.is_null())
        {
            push_error(
                diagnostics,
                "animation.converter.unsupported",
                row.id,
                format!("$.document.nodes[{}].data.converterId", row.id),
                "DataBind converters are outside this authoring slice.",
            );
            continue;
        }
        if data.get("flags").is_some_and(|flags| {
            !flags.is_null() && flags.as_object().is_none_or(|flags| !flags.is_empty())
        }) {
            push_error(
                diagnostics,
                "animation.databind.unsupported_flags",
                row.id,
                format!("$.document.nodes[{}].data.flags", row.id),
                "DataBind flags must be absent or an empty object.",
            );
            continue;
        }
        if let SceneDataBindTarget::TransitionDuration { transition_node_id } = &lowered_target {
            if let Some(first_bind_node_id) = bind_node_id_by_transition_id.get(transition_node_id)
            {
                push_error(
                    diagnostics,
                    "animation.schema.duplicate_id",
                    row.id,
                    format!("$.document.nodes[{}].data.target.transitionId", row.id),
                    format!(
                        "Transition '{transition_node_id}' duration is already bound by '{first_bind_node_id}'; duplicate bind '{}'.",
                        row.id
                    ),
                );
                continue;
            }
            bind_node_id_by_transition_id.insert(transition_node_id.clone(), row.id.to_string());
        }
        data_binds.push(SceneDataBind {
            node_id: row.id.to_string(),
            source: SceneViewModelNumberRef {
                view_model_node_id: model.node_id.clone(),
                view_model_path_ids,
                property_id,
            },
            target: lowered_target,
            direction,
        });
    }
    data_binds
}

type SceneConverterParseResult<T> = Result<T, (String, String)>;

fn converter_parse_error(path: impl Into<String>, message: impl Into<String>) -> (String, String) {
    (path.into(), message.into())
}

fn converter_required_string(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            converter_parse_error(
                format!("{path}.{key}"),
                format!("Converter {key} must be a string."),
            )
        })
}

fn converter_optional_string(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<Option<String>> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    value
        .as_str()
        .map(|value| Some(value.to_string()))
        .ok_or_else(|| {
            converter_parse_error(
                format!("{path}.{key}"),
                format!("Converter {key} must be a string when present."),
            )
        })
}

fn converter_required_number(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<f64> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            converter_parse_error(
                format!("{path}.{key}"),
                format!("Converter {key} must be a finite number."),
            )
        })
}

fn converter_optional_number(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<Option<f64>> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .map(Some)
        .ok_or_else(|| {
            converter_parse_error(
                format!("{path}.{key}"),
                format!("Converter {key} must be a finite number when present."),
            )
        })
}

fn converter_optional_bool(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<Option<bool>> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    value.as_bool().map(Some).ok_or_else(|| {
        converter_parse_error(
            format!("{path}.{key}"),
            format!("Converter {key} must be a boolean when present."),
        )
    })
}

fn converter_optional_object(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> SceneConverterParseResult<Option<Map<String, Value>>> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    value.as_object().cloned().map(Some).ok_or_else(|| {
        converter_parse_error(
            format!("{path}.{key}"),
            format!("Converter {key} must be an object when present."),
        )
    })
}

fn converter_output_type(
    object: &Map<String, Value>,
    path: &str,
) -> SceneConverterParseResult<Option<SceneConverterOutputType>> {
    let Some(value) = object.get("outputType") else {
        return Ok(None);
    };
    let output = match value.as_str() {
        Some("string") => SceneConverterOutputType::String,
        Some("number") => SceneConverterOutputType::Number,
        Some("boolean") => SceneConverterOutputType::Boolean,
        Some("color") => SceneConverterOutputType::Color,
        Some("enum") => SceneConverterOutputType::Enum,
        Some("list") => SceneConverterOutputType::List,
        Some("list_index") => SceneConverterOutputType::ListIndex,
        Some("object") => SceneConverterOutputType::Object,
        Some("image") => SceneConverterOutputType::Image,
        Some("trigger") => SceneConverterOutputType::Trigger,
        Some("viewModel") => SceneConverterOutputType::ViewModel,
        _ => {
            return Err(converter_parse_error(
                format!("{path}.outputType"),
                "Converter outputType is not a supported ViewModel property type.",
            ));
        }
    };
    Ok(Some(output))
}

pub(crate) fn converter_value_path(
    value: &Value,
    path: &str,
) -> SceneConverterParseResult<SceneConverterValuePath> {
    let object = value
        .as_object()
        .ok_or_else(|| converter_parse_error(path, "Converter valuePath must be an object."))?;
    match object.get("kind").and_then(Value::as_str) {
        Some("ids") => {
            let values = object
                .get("pathIds")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    converter_parse_error(
                        format!("{path}.pathIds"),
                        "Converter valuePath.pathIds must be an array of finite numbers.",
                    )
                })?;
            let mut path_ids = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let Some(value) = value.as_f64().filter(|value| value.is_finite()) else {
                    return Err(converter_parse_error(
                        format!("{path}.pathIds[{index}]"),
                        "Converter valuePath.pathIds entries must be finite numbers.",
                    ));
                };
                path_ids.push(value);
            }
            Ok(SceneConverterValuePath::Ids {
                path_ids,
                is_relative: converter_optional_bool(object, "isRelative", path)?,
                name_based: converter_optional_bool(object, "nameBased", path)?,
            })
        }
        Some("path") => Ok(SceneConverterValuePath::Path {
            path: converter_required_string(object, "path", path)?,
            view_model_name: converter_optional_string(object, "viewModelName", path)?,
            is_relative: converter_optional_bool(object, "isRelative", path)?,
        }),
        _ => Err(converter_parse_error(
            format!("{path}.kind"),
            "Converter valuePath.kind must be ids or path.",
        )),
    }
}

fn converter_easing(
    object: &serde_json::Map<String, Value>,
    base_path: &str,
    range: bool,
) -> SceneConverterParseResult<Option<SceneConverterEasing>> {
    Ok(match object.get("easing") {
        None => None,
        Some(Value::Object(curve))
            if curve.get("type").and_then(Value::as_str) == Some("cubic") =>
        {
            let path = format!("{base_path}.easing");
            let x1 = converter_required_number(curve, "x1", &path)?;
            let y1 = converter_required_number(curve, "y1", &path)?;
            let x2 = converter_required_number(curve, "x2", &path)?;
            let y2 = converter_required_number(curve, "y2", &path)?;
            for (name, value) in [("x1", x1), ("x2", x2)] {
                if !(0.0..=1.0).contains(&value) {
                    return Err(converter_parse_error(
                        format!("{path}.{name}"),
                        "Cubic easing x must be between zero and one.",
                    ));
                }
            }
            Some(SceneConverterEasing::Cubic { x1, y1, x2, y2 })
        }
        Some(value) => Some(match value.as_str() {
            Some("hold") if range => SceneConverterEasing::Hold,
            Some("linear") => SceneConverterEasing::Linear,
            Some("ease_in") => SceneConverterEasing::EaseIn,
            Some("ease_out") => SceneConverterEasing::EaseOut,
            Some("ease_in_out") if !range => SceneConverterEasing::EaseInOut,
            _ => {
                return Err(converter_parse_error(
                    format!("{base_path}.easing"),
                    if range {
                        "Range easing must be hold, linear, ease_in, ease_out, or a cubic control-point object."
                    } else {
                        "Interpolator easing must be linear, ease_in, ease_out, ease_in_out, or a cubic control-point object."
                    },
                ));
            }
        }),
    })
}

fn parse_durable_converter(row: &DocumentRow<'_>) -> SceneConverterParseResult<SceneDataConverter> {
    let base_path = format!("$.document.nodes[{}].data.converter", row.id);
    let object = row
        .data
        .as_object()
        .and_then(|data| data.get("converter"))
        .and_then(Value::as_object)
        .ok_or_else(|| {
            converter_parse_error(
                &base_path,
                "Durable converter rows require a converter object.",
            )
        })?;
    let converter_type = object.get("type").and_then(Value::as_str).ok_or_else(|| {
        converter_parse_error(
            format!("{base_path}.type"),
            "Durable converter type must be a string.",
        )
    })?;
    let output_type = converter_output_type(object, &base_path)?;
    let kind = match converter_type {
        "template" => SceneDataConverterKind::Template {
            template: converter_required_string(object, "template", &base_path)?,
        },
        "validate" => {
            let rule = match object.get("rule").and_then(Value::as_str) {
                Some("non_empty") => SceneConverterValidationRule::NonEmpty,
                Some("min") => SceneConverterValidationRule::Min,
                Some("max") => SceneConverterValidationRule::Max,
                Some("range") => SceneConverterValidationRule::Range,
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.rule"),
                        "Validate converter rule must be non_empty, min, max, or range.",
                    ));
                }
            };
            SceneDataConverterKind::Validate {
                rule,
                args: converter_optional_object(object, "args", &base_path)?.unwrap_or_default(),
                invert: converter_optional_bool(object, "invert", &base_path)?.unwrap_or(false),
            }
        }
        "list_count" => SceneDataConverterKind::ListCount,
        "format" => {
            let format = match object.get("format").and_then(Value::as_str) {
                Some("currency") => SceneConverterFormat::Currency,
                Some("date") => SceneConverterFormat::Date,
                Some("number") => SceneConverterFormat::Number,
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.format"),
                        "Format converter format must be currency, date, or number.",
                    ));
                }
            };
            SceneDataConverterKind::Format {
                format,
                locale: converter_optional_string(object, "locale", &base_path)?,
                time_zone: converter_optional_string(object, "timeZone", &base_path)?,
                options: converter_optional_object(object, "options", &base_path)?
                    .unwrap_or_default(),
                trim_zeros: converter_optional_bool(object, "trimZeros", &base_path)?,
                commas: converter_optional_bool(object, "commas", &base_path)?,
                decimals: converter_optional_number(object, "decimals", &base_path)?,
            }
        }
        "map" => {
            let cases = object
                .get("cases")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    converter_parse_error(
                        format!("{base_path}.cases"),
                        "Map converter cases must be an object.",
                    )
                })?
                .clone();
            if let Some((key, _)) = cases.iter().find(|(_, value)| {
                !matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
            }) {
                return Err(converter_parse_error(
                    format!("{base_path}.cases.{key}"),
                    "Map converter cases must contain only string, number, or boolean values.",
                ));
            }
            let reverse_map = converter_optional_object(object, "reverseMap", &base_path)?;
            if let Some((key, _)) = reverse_map
                .as_ref()
                .and_then(|values| values.iter().find(|(_, value)| !value.is_string()))
            {
                return Err(converter_parse_error(
                    format!("{base_path}.reverseMap.{key}"),
                    "Map converter reverseMap values must be strings.",
                ));
            }
            SceneDataConverterKind::Map { cases, reverse_map }
        }
        "math" | "system_degs_to_rads" | "system_normalizer" => {
            let op = match object.get("op").and_then(Value::as_str) {
                Some("add") => SceneConverterMathOperation::Add,
                Some("subtract") => SceneConverterMathOperation::Subtract,
                Some("multiply") => SceneConverterMathOperation::Multiply,
                Some("divide") => SceneConverterMathOperation::Divide,
                Some("modulo") => SceneConverterMathOperation::Modulo,
                Some("round") => SceneConverterMathOperation::Round,
                Some("floor") => SceneConverterMathOperation::Floor,
                Some("ceil") => SceneConverterMathOperation::Ceil,
                Some("sqrt") => SceneConverterMathOperation::Sqrt,
                Some("power") => SceneConverterMathOperation::Power,
                Some("exp") => SceneConverterMathOperation::Exp,
                Some("log") => SceneConverterMathOperation::Log,
                Some("cos") => SceneConverterMathOperation::Cos,
                Some("sin") => SceneConverterMathOperation::Sin,
                Some("tan") => SceneConverterMathOperation::Tan,
                Some("acos") => SceneConverterMathOperation::Acos,
                Some("asin") => SceneConverterMathOperation::Asin,
                Some("atan") => SceneConverterMathOperation::Atan,
                Some("atan2") => SceneConverterMathOperation::Atan2,
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.op"),
                        "Math converter op is not supported by the ProjectDO schema.",
                    ));
                }
            };
            if converter_type != "math" {
                let value = converter_required_number(object, "value", &base_path)?;
                if object.contains_key("valuePath") {
                    return Err(converter_parse_error(format!("{base_path}.valuePath"),
                        "System unit converters use parameterBindings.value for a dynamic operation value."));
                }
                let parameter_bindings = converter_parameter_bindings(object, &["operationType", "value"], &base_path)?;
                if converter_type == "system_degs_to_rads" {
                    SceneDataConverterKind::SystemDegsToRads { op, value, parameter_bindings }
                } else { SceneDataConverterKind::SystemNormalizer { op, value, parameter_bindings } }
            } else { SceneDataConverterKind::Math {
                parameter_bindings: converter_parameter_bindings(object, &["operationType"], &base_path)?,
                op,
                value: converter_optional_number(object, "value", &base_path)?,
                value_path: object
                    .get("valuePath")
                    .map(|value| converter_value_path(value, &format!("{base_path}.valuePath")))
                    .transpose()?,
            } }
        }
        "range_map" => {
            let clamp = match object.get("clamp") {
                None => None,
                Some(value) => Some(match value.as_str() {
                    Some("none") => SceneConverterRangeClamp::None,
                    Some("lower") => SceneConverterRangeClamp::Lower,
                    Some("upper") => SceneConverterRangeClamp::Upper,
                    Some("both") => SceneConverterRangeClamp::Both,
                    _ => {
                        return Err(converter_parse_error(
                            format!("{base_path}.clamp"),
                            "Range-map clamp must be none, lower, upper, or both.",
                        ));
                    }
                }),
            };
            SceneDataConverterKind::RangeMap {
                parameter_bindings: converter_parameter_bindings(object, &["minInput", "maxInput", "minOutput", "maxOutput", "flags"], &base_path)?,
                easing: converter_easing(object, &base_path, true)?,
                min_input: converter_required_number(object, "minInput", &base_path)?,
                max_input: converter_required_number(object, "maxInput", &base_path)?,
                min_output: converter_required_number(object, "minOutput", &base_path)?,
                max_output: converter_required_number(object, "maxOutput", &base_path)?,
                clamp,
                reverse: converter_optional_bool(object, "reverse", &base_path)?.unwrap_or(false),
                modulo: converter_optional_bool(object, "modulo", &base_path)?.unwrap_or(false),
            }
        }
        "to_number" => SceneDataConverterKind::ToNumber,
        "trigger" => SceneDataConverterKind::Trigger,
        "rounder" => {
            let decimals = converter_required_number(object, "decimals", &base_path)?;
            if decimals < 0.0 || decimals.fract() != 0.0 || decimals > f64::from(u32::MAX) {
                return Err(converter_parse_error(
                    format!("{base_path}.decimals"),
                    "Rounder decimals must be an exact non-negative u32.",
                ));
            }
            SceneDataConverterKind::Rounder {
                decimals,
                parameter_bindings: converter_parameter_bindings(object, &["decimals"], &base_path)?,
            }
        }
        "string_remove_zeros" => SceneDataConverterKind::StringRemoveZeros,
        "to_string" => SceneDataConverterKind::ToString {
            parameter_bindings: converter_parameter_bindings(object, &["decimals", "flags", "colorFormat"], &base_path)?,
            color_format: converter_optional_string(object, "colorFormat", &base_path)?,
            locale: converter_optional_string(object, "locale", &base_path)?,
            decimals: converter_optional_number(object, "decimals", &base_path)?,
            trim_zeros: converter_optional_bool(object, "trimZeros", &base_path)?,
            commas: converter_optional_bool(object, "commas", &base_path)?,
        },
        "string_trim" => {
            let mode = match object.get("mode").and_then(Value::as_str) {
                Some("start") => SceneConverterStringTrimMode::Start,
                Some("end") => SceneConverterStringTrimMode::End,
                Some("all") => SceneConverterStringTrimMode::All,
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.mode"),
                        "String-trim mode must be start, end, or all.",
                    ));
                }
            };
            SceneDataConverterKind::StringTrim {
                mode,
                parameter_bindings: converter_parameter_bindings(object, &["trimType"], &base_path)?,
            }
        }
        "boolean_not" => SceneDataConverterKind::BooleanNot,
        "group" => {
            let values = object
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    converter_parse_error(
                        format!("{base_path}.items"),
                        "Group converter items must be an array of converter ids.",
                    )
                })?;
            let mut items = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let Some(value) = value.as_str() else {
                    return Err(converter_parse_error(
                        format!("{base_path}.items[{index}]"),
                        "Group converter item ids must be strings.",
                    ));
                };
                items.push(value.to_string());
            }
            SceneDataConverterKind::Group { items }
        }
        "formula" => SceneDataConverterKind::Formula {
            parameter_bindings: converter_parameter_bindings(object, &["randomMode"], &base_path)?,
            expression: converter_required_string(object, "expr", &base_path)?,
            random_mode: match object.get("randomMode") {
                None => SceneConverterFormulaRandomMode::Cached,
                Some(Value::String(mode)) if mode == "cached" => SceneConverterFormulaRandomMode::Cached,
                Some(Value::String(mode)) if mode == "always" => SceneConverterFormulaRandomMode::Always,
                Some(Value::String(mode)) if mode == "source_change" => {
                    SceneConverterFormulaRandomMode::SourceChange
                }
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.randomMode"),
                        "Formula randomMode must be cached, always, or source_change.",
                    ));
                }
            },
        },
        "interpolate" => {
            let easing = converter_easing(object, &base_path, false)?;
            let duration_ms = converter_required_number(object, "durationMs", &base_path)?;
            if duration_ms < 0.0 {
                return Err(converter_parse_error(
                    format!("{base_path}.durationMs"),
                    "Interpolator duration must be non-negative.",
                ));
            }
            SceneDataConverterKind::Interpolate {
                parameter_bindings: converter_parameter_bindings(object, &["durationSeconds"], &base_path)?,
                duration_ms,
                easing,
            }
        }
        "string_pad" => {
            let side = match object.get("side").and_then(Value::as_str) {
                Some("start") => SceneConverterStringPadSide::Start,
                Some("end") => SceneConverterStringPadSide::End,
                _ => {
                    return Err(converter_parse_error(
                        format!("{base_path}.side"),
                        "String-pad side must be start or end.",
                    ));
                }
            };
            SceneDataConverterKind::StringPad {
                parameter_bindings: converter_parameter_bindings(object, &["length", "text", "padType"], &base_path)?,
                length: converter_required_number(object, "length", &base_path)?,
                text: converter_required_string(object, "text", &base_path)?,
                side,
            }
        }
        "number_to_list" => SceneDataConverterKind::NumberToList {
            view_model_id: converter_required_string(object, "viewModelId", &base_path)?,
        },
        "scripted" => {
            let script_asset_id =
                converter_required_string(object, "scriptAssetId", &base_path)?;
            if script_asset_id.trim().is_empty() {
                return Err(converter_parse_error(
                    format!("{base_path}.scriptAssetId"),
                    "Script asset identity must be nonempty.",
                ));
            }
            let script_inputs = script_inputs_from_payload(object).map_err(|reason| {
                converter_parse_error(
                    format!("{base_path}.scriptInputs"),
                    reason.replacen("data.scriptInputs", &format!("{base_path}.scriptInputs"), 1),
                )
            })?;
            SceneDataConverterKind::Scripted {
                script_asset_id,
                script_inputs,
                input_bindings_once: converter_optional_bool(object, "inputBindingsOnce", &base_path)?
                    .unwrap_or(false),
                input_bindings: match object.get("inputBindings") {
                    None => Vec::new(),
                    Some(value) => value.as_object().ok_or_else(|| converter_parse_error(
                        format!("{base_path}.inputBindings"), "Input bindings must be an object.",
                    ))?.iter().map(|(name, value)| {
                        if name.is_empty() {
                            return Err(converter_parse_error(
                                format!("{base_path}.inputBindings"),
                                "Input binding names must be nonempty.",
                            ));
                        }
                        converter_value_path(value, &format!("{base_path}.inputBindings.{name}"))
                            .map(|path| (name.clone(), path))
                    }).collect::<Result<Vec<_>, _>>()?,
                },
            }
        }
        _ => {
            return Err(converter_parse_error(
                format!("{base_path}.type"),
                format!("Unknown durable converter type '{converter_type}'."),
            ));
        }
    };
    Ok(SceneDataConverter {
        node_id: row.id.to_string(),
        output_type,
        kind,
    })
}

fn converter_parameter_bindings(
    object: &Map<String, Value>,
    supported: &[&str],
    base_path: &str,
) -> Result<Vec<(String, SceneConverterValuePath)>, (String, String)> {
    let Some(value) = object.get("parameterBindings") else { return Ok(Vec::new()); };
    value.as_object().ok_or_else(|| converter_parse_error(
        format!("{base_path}.parameterBindings"), "Parameter bindings must be an object.",
    ))?.iter().map(|(name, value)| {
        let path = format!("{base_path}.parameterBindings.{name}");
        if !supported.contains(&name.as_str()) {
            return Err(converter_parse_error(path, "Unknown converter parameter."));
        }
        converter_value_path(value, &path).map(|source| (name.clone(), source))
    }).collect()
}

fn converter_group_cycle_from(
    node_id: &str,
    groups: &HashMap<&str, &[String]>,
    catalog_ids: &HashSet<&str>,
    stack: &mut Vec<String>,
) -> Option<Vec<String>> {
    if let Some(start) = stack.iter().position(|candidate| candidate == node_id) {
        return Some(stack[start..].to_vec());
    }
    let Some(items) = groups.get(node_id) else {
        return None;
    };
    stack.push(node_id.to_string());
    for item in *items {
        if !catalog_ids.contains(item.as_str()) {
            continue;
        }
        if let Some(cycle) = converter_group_cycle_from(item, groups, catalog_ids, stack) {
            stack.pop();
            return Some(cycle);
        }
    }
    stack.pop();
    None
}

pub(crate) fn lower_durable_converters(
    source: &DocumentSource<'_>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Vec<SceneDataConverter> {
    let mut converters = Vec::new();
    for row in rows_of_kind(source.rows.iter().copied(), "converter") {
        match parse_durable_converter(&row) {
            Ok(converter) => converters.push(converter),
            Err((path, message)) => push_error(
                diagnostics,
                "projection.durable_converter.invalid",
                row.id,
                path,
                message,
            ),
        }
    }

    let catalog_ids = converters
        .iter()
        .map(|converter| converter.node_id.as_str())
        .collect::<HashSet<_>>();
    let groups = converters
        .iter()
        .filter_map(|converter| match &converter.kind {
            SceneDataConverterKind::Group { items } => {
                Some((converter.node_id.as_str(), items.as_slice()))
            }
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    for converter in &converters {
        let SceneDataConverterKind::Group { items } = &converter.kind else {
            continue;
        };
        for (index, item) in items.iter().enumerate() {
            if !catalog_ids.contains(item.as_str()) {
                push_error(
                    diagnostics,
                    "projection.durable_converter.invalid_reference",
                    &converter.node_id,
                    format!(
                        "$.document.nodes[{}].data.converter.items[{index}]",
                        converter.node_id
                    ),
                    format!("Group converter references unknown converter '{item}'."),
                );
            }
        }
    }

    let catalog_index = converters
        .iter()
        .enumerate()
        .map(|(index, converter)| (converter.node_id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut reported_cycle_nodes = HashSet::<String>::new();
    for converter in &converters {
        let mut stack = Vec::new();
        let Some(cycle) =
            converter_group_cycle_from(&converter.node_id, &groups, &catalog_ids, &mut stack)
        else {
            continue;
        };
        if cycle
            .iter()
            .any(|node_id| reported_cycle_nodes.contains(node_id))
        {
            continue;
        }
        reported_cycle_nodes.extend(cycle.iter().cloned());
        let canonical = cycle
            .iter()
            .min_by_key(|node_id| {
                catalog_index
                    .get(node_id.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            })
            .expect("a converter cycle has at least one node");
        push_error(
            diagnostics,
            "projection.durable_converter.cycle",
            canonical,
            format!("$.document.nodes[{canonical}].data.converter.items"),
            format!(
                "Converter groups contain a cycle through {}.",
                cycle.join(" -> ")
            ),
        );
    }
    converters
}

pub fn lower_document_animations(source: &DocumentSource<'_>) -> SceneAnimationLowering {
    lower_document_animation_graph(source, lower_document_animation_catalog(source))
}

pub(crate) fn lower_document_animation_catalog(
    source: &DocumentSource<'_>,
) -> SceneAnimationLowering {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut children_by_parent_id = HashMap::<&str, Vec<DocumentRow<'_>>>::new();
    for row in source.rows.iter().copied() {
        if let Some(parent_id) = row.parent_id {
            children_by_parent_id
                .entry(parent_id)
                .or_default()
                .push(row);
        }
    }
    let mut diagnostics = Vec::new();
    validate_legacy_project_view_model_data(source, &mut diagnostics);
    validate_animation_inventory(source, &rows_by_id, &mut diagnostics);
    let converters = lower_durable_converters(source, &mut diagnostics);
    let (view_models, artboard_view_model_defaults) = lower_view_models(
        source,
        &children_by_parent_id,
        &rows_by_id,
        &mut diagnostics,
    );
    SceneAnimationLowering {
        converters,
        view_models,
        artboard_view_model_defaults,
        diagnostics,
        ..SceneAnimationLowering::default()
    }
}

/// The rows that carry a copy of a drawing's bones besides the `<svg>`'s
/// own, each with the bones its copy holds and the `<svg>` row whose rig
/// they are: the ones its part follows and the ones a constraint on them
/// needs, and the ones a shape bends with. Shown bones are the `<svg>`'s
/// own, which carry every constraint already.
fn rig_copies<'r>(
    rows: &[DocumentRow<'r>],
    rows_by_id: &HashMap<&str, DocumentRow<'r>>,
) -> Vec<(&'r str, Vec<usize>, Option<String>)> {
    fn props<'v>(row: &DocumentRow<'v>) -> Option<&'v Value> {
        row.data.get("view").and_then(|view| view.get("props"))
    }
    // The drawing a part belongs to: its nearest row with a rig.
    let drawing_of = |row: &DocumentRow<'_>| -> Option<String> {
        let mut at = row.parent_id;
        while let Some(id) = at {
            let parent = rows_by_id.get(id)?;
            if props(parent).is_some_and(|props| props.get("rig").is_some()) {
                return Some(parent.id.to_string());
            }
            at = parent.parent_id;
        }
        None
    };
    rows.iter()
        .filter_map(|row| {
            let props = props(row)?;
            let hold: Option<crate::SceneRigHold> = props
                .get("rigHold")
                .and_then(|hold| serde_json::from_value(hold.clone()).ok());
            let skin: Option<crate::SceneRigSkin> = props
                .get("rigSkin")
                .and_then(|skin| serde_json::from_value(skin.clone()).ok());
            if hold.is_none() && skin.is_none() {
                return None;
            }
            let mut bones: Vec<usize> = Vec::new();
            if let Some(hold) = &hold {
                bones.extend(hold.chain.iter().map(|link| link.index));
                bones.extend(hold.reach.iter().map(|link| link.index));
            }
            if let Some(skin) = &skin {
                bones.extend(skin.bones.iter().map(|link| link.index));
            }
            bones.sort_unstable();
            bones.dedup();
            Some((row.id, bones, drawing_of(row)))
        })
        .collect()
}

/// Each constraint of the rigs drawn in `artboard_id` (file format
/// decision 139), with every row whose copy of its bone carries it and the
/// row its target is: the element whose `rigTarget` the constraint names.
/// A constraint whose target is not drawn in the artboard is left out, as
/// the compiler warns of it.
fn rig_constraint_mounts(
    artboard_id: &str,
    rows: &[DocumentRow<'_>],
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> Vec<SceneRigConstraintMount> {
    fn props<'v>(row: &DocumentRow<'v>) -> Option<&'v Value> {
        row.data.get("view").and_then(|view| view.get("props"))
    }
    let in_artboard = |row: &&DocumentRow<'_>| {
        containing_artboard_id(**row, rows_by_id, &mut Vec::new()).as_deref() == Some(artboard_id)
    };
    let rigs: Vec<(&str, crate::SceneRig)> = rows
        .iter()
        .filter(in_artboard)
        .filter_map(|row| {
            let rig = serde_json::from_value(props(row)?.get("rig")?.clone()).ok()?;
            Some((row.id, rig))
        })
        .collect();
    if rigs.iter().all(|(_, rig)| rig.constraints.is_empty()) {
        return Vec::new();
    }
    let targets: HashMap<&str, &str> = rows
        .iter()
        .filter(in_artboard)
        .filter_map(|row| Some((props(row)?.get("rigTarget")?.as_str()?, row.id)))
        .collect();
    let copies = rig_copies(rows, rows_by_id);
    let mut out = Vec::new();
    for (svg, rig) in rigs {
        for (n, constraint) in rig.constraints.into_iter().enumerate() {
            let target = match &constraint.target {
                Some(name) => match targets.get(name.as_str()) {
                    Some(row) => Some((*row).to_string()),
                    None => continue,
                },
                None => None,
            };
            let mut on = vec![svg.to_string()];
            on.extend(
                copies
                    .iter()
                    .filter(|(_, bones, drawing)| {
                        bones.contains(&constraint.bone) && drawing.as_deref() == Some(svg)
                    })
                    .map(|(row, _, _)| (*row).to_string()),
            );
            out.push(SceneRigConstraintMount {
                node_id: format!("{svg}::constraint/{n}"),
                bone: constraint.bone,
                copies: on,
                target,
                constraint,
            });
        }
    }
    out
}

/// A bone track keys an `<svg>`'s bone as the files write it: its turn and
/// a root bone's position measured from rest. Rive keys the bone's own
/// numbers, so lowering adds the rest pose the rig holds. Each part that
/// follows the rig carries its own copy of the bones (see
/// [`crate::SceneRigHold`]), and every copy is keyed alike.
fn rig_tracks(
    animation: &mut SceneLinearAnimation,
    rows: &[DocumentRow<'_>],
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) {
    fn props<'v>(row: &DocumentRow<'v>) -> Option<&'v Value> {
        row.data.get("view").and_then(|view| view.get("props"))
    }
    let rig_of = |id: &str| -> Option<crate::SceneRig> {
        serde_json::from_value(props(rows_by_id.get(id)?)?.get("rig")?.clone()).ok()
    };
    let holds = rig_copies(rows, rows_by_id);
    let mut copies = Vec::new();
    for track in &mut animation.tracks {
        let SceneAnimationTarget::View {
            node_id,
            role: SceneAnimationTargetRole::Bone(bone),
        } = &track.target
        else {
            continue;
        };
        let Some((scale, rest)) = rig_of(node_id)
            .and_then(|rig| Some((f64::from(rig.scale), rig.bones.get(*bone)?.clone())))
        else {
            continue;
        };
        for property in &mut track.properties {
            // The files write lengths in the viewBox's numbers, and a turn
            // and a root bone's position from rest.
            let (scale, offset) = match property.property {
                SceneAnimationProperty::Rotation => (1.0, f64::from(rest.rotation)),
                SceneAnimationProperty::Bone(BoneProperty::X) => (scale, f64::from(rest.x)),
                SceneAnimationProperty::Bone(BoneProperty::Y) => (scale, f64::from(rest.y)),
                SceneAnimationProperty::Bone(BoneProperty::Length) => (scale, 0.0),
                _ => continue,
            };
            let add = |value: &mut Value| {
                if let Some(number) = value.as_f64() {
                    *value = Value::from(number * scale + offset);
                }
            };
            for key in &mut property.key_frames {
                add(&mut key.value);
                let Some(interpolation) = key.interpolation.as_mut().and_then(Value::as_object_mut)
                else {
                    continue;
                };
                if interpolation.get("type").and_then(Value::as_str) == Some("cubicValue") {
                    for control in ["y1", "y2"] {
                        if let Some(value) = interpolation.get_mut(control) {
                            add(value);
                        }
                    }
                }
            }
        }
        for (part, chain, drawing) in &holds {
            if !chain.contains(bone) || drawing.as_deref() != Some(node_id.as_str()) {
                continue;
            }
            let mut copy = track.clone();
            copy.target = SceneAnimationTarget::View {
                node_id: (*part).to_string(),
                role: SceneAnimationTargetRole::Bone(*bone),
            };
            copy.node_id = format!("{}#{part}", track.node_id);
            for property in &mut copy.properties {
                property.node_id = format!("{}#{part}", property.node_id);
                for key in &mut property.key_frames {
                    key.node_id = format!("{}#{part}", key.node_id);
                }
            }
            copies.push(copy);
        }
    }
    animation.tracks.extend(copies);
}

/// Resolve the animation graph only after the host has composed its catalog.
/// Durable roots can hold projected branches, such as the shared Experience.
pub(crate) fn lower_document_animation_graph(
    source: &DocumentSource<'_>,
    mut catalog: SceneAnimationLowering,
) -> SceneAnimationLowering {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut children_by_parent_id = HashMap::<&str, Vec<DocumentRow<'_>>>::new();
    for row in source.rows.iter().copied() {
        if let Some(parent_id) = row.parent_id {
            children_by_parent_id
                .entry(parent_id)
                .or_default()
                .push(row);
        }
    }
    let mut diagnostics = std::mem::take(&mut catalog.diagnostics);
    let mut semantic_ids = HashSet::new();
    let view_models = &catalog.view_models;
    let has_durable_view_model_rows = !view_models.is_empty();
    let animation_trees = rows_of_kind(source.rows.iter().copied(), "animation_tree")
        .into_iter()
        .map(|tree| {
            let item_owner = tree.parent_id.and_then(|id| rows_by_id.get(id))
                .filter(|parent| is_list_animation_owner(parent));
            let containing_artboard = containing_artboard_id(tree, &rows_by_id, &mut diagnostics);
            let artboard_id = if let Some(owner) = item_owner {
                if containing_artboard.is_some() {
                    Some(crate::document_lowering::generated_list_item_artboard_id(owner.id))
                } else {
                    push_error(&mut diagnostics, "animation.tree.invalid_owner", tree.id,
                        format!("$.document.nodes[{}].parentId", tree.id),
                        "A repeated-list animation owner must belong to an artboard.");
                    None
                }
            } else {
                containing_artboard
            };
            let default_state_machine_id = item_owner.or_else(|| artboard_id
                .as_deref()
                .and_then(|artboard_id| rows_by_id.get(artboard_id)))
                .and_then(|artboard| artboard.data.get("defaultStateMachineId"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let linear_animations = rows_of_kind(
                children_by_parent_id
                    .get(tree.id)
                    .into_iter()
                    .flatten()
                    .copied(),
                "linear_animation",
            )
            .into_iter()
            .map(|animation| {
                let mut lowered = lower_linear_animation(
                    animation,
                    &children_by_parent_id,
                    &mut semantic_ids,
                    &mut diagnostics,
                );
                rig_tracks(&mut lowered, &source.rows, &rows_by_id);
                lowered
            })
            .collect::<Vec<_>>();
            let animation_ids = linear_animations
                .iter()
                .map(|animation| animation.node_id.clone())
                .collect::<HashSet<_>>();
            let lowered_machines = rows_of_kind(
                children_by_parent_id
                    .get(tree.id)
                    .into_iter()
                    .flatten()
                    .copied(),
                "state_machine",
            )
            .into_iter()
            .map(|machine| {
                lower_state_machine(
                    machine,
                    &children_by_parent_id,
                    &animation_ids,
                    &view_models,
                    &mut semantic_ids,
                    &mut diagnostics,
                )
            })
            .collect::<Vec<_>>();
            let transition_ids = lowered_machines
                .iter()
                .flat_map(|lowered| lowered.machine.layers.iter())
                .flat_map(|layer| layer.transitions.iter())
                .map(|transition| transition.node_id.clone())
                .collect::<HashSet<_>>();
            let data_binds = if has_durable_view_model_rows {
                lower_transition_duration_binds(
                    tree,
                    &children_by_parent_id,
                    &view_models,
                    &transition_ids,
                    &mut diagnostics,
                )
            } else {
                for bind in rows_of_kind(
                    children_by_parent_id
                        .get(tree.id)
                        .into_iter()
                        .flatten()
                        .copied(),
                    "data_bind",
                ) {
                    push_warning(
                        &mut diagnostics,
                        "animation.family.deferred",
                        bind.id,
                        format!("$.document.nodes[{}]", bind.id),
                        "Animation-tree DataBind is preserved for compatible project-data publish lowering because the document has no durable ViewModel rows.",
                    );
                }
                Vec::new()
            };
            let rig_constraints = match (&artboard_id, item_owner) {
                (Some(artboard_id), None) => {
                    rig_constraint_mounts(artboard_id, &source.rows, &rows_by_id)
                }
                _ => Vec::new(),
            };
            SceneAnimationTree {
                node_id: tree.id.to_string(),
                artboard_id,
                // The selector is authored by the durable definition. The
                // animation tree merely carries it to the runtime mount where
                // stable machine ids become runtime ordinals.
                default_state_machine_id,
                linear_animations,
                events: lowered_machines
                    .iter()
                    .flat_map(|lowered| lowered.events.iter().cloned())
                    .collect(),
                joysticks: lowered_machines
                    .iter()
                    .flat_map(|lowered| lowered.joysticks.iter().cloned())
                    .collect(),
                state_machines: lowered_machines
                    .into_iter()
                    .map(|lowered| lowered.machine)
                    .collect(),
                data_binds,
                rig_constraints,
            }
        })
        .collect::<Vec<_>>();
    let mut animation_trees = animation_trees;
    resolve_nested_event_listeners(&mut animation_trees, &mut diagnostics);
    name_theme_colors(source, &mut animation_trees);
    catalog.animation_trees = animation_trees;
    catalog.diagnostics = diagnostics;
    catalog
}

/// A listener for an event fired inside a component names a named event one
/// of that component's machines declares; its name is what the runtime
/// matches.
fn resolve_nested_event_listeners(
    trees: &mut [SceneAnimationTree],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let names = NestedEventNames::of(trees);
    for machine in trees
        .iter_mut()
        .flat_map(|tree| tree.state_machines.iter_mut())
    {
        names.resolve(machine, diagnostics);
    }
}

/// The named events each artboard's machines declare, for nested event
/// listeners to find by name. Machines generated after the authored ones
/// (a list item's handlers) resolve theirs against the same names.
pub(crate) struct NestedEventNames {
    names: HashMap<(String, String), Option<String>>,
    named: HashMap<(String, String), usize>,
}

impl NestedEventNames {
    pub(crate) fn of(trees: &[SceneAnimationTree]) -> Self {
        let names: HashMap<(String, String), Option<String>> = trees
            .iter()
            .flat_map(|tree| {
                let artboard = tree.artboard_id.clone().unwrap_or_default();
                tree.events.iter().map(move |event| {
                    (
                        (artboard.clone(), event.event_id.clone()),
                        event.name.clone(),
                    )
                })
            })
            .collect();
        // The runtime file names a nested event by its local id, which the
        // export finds by name: a name two events share names neither.
        let mut named: HashMap<(String, String), usize> = HashMap::new();
        for ((artboard, _), name) in &names {
            if let Some(name) = name {
                *named.entry((artboard.clone(), name.clone())).or_default() += 1;
            }
        }
        Self { names, named }
    }

    /// Names each nested event listener of `machine`, or reports why not.
    pub(crate) fn resolve(
        &self,
        machine: &mut SceneStateMachine,
        diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
    ) {
        let machine_id = machine.node_id.clone();
        for (index, listener) in machine.listeners.iter_mut().enumerate() {
            let SceneMachineListenerType::NestedEvent {
                artboard_id,
                event_id,
                event_name,
            } = &mut listener.listener_type
            else {
                continue;
            };
            match self.names.get(&(artboard_id.clone(), event_id.clone())) {
                Some(Some(name))
                    if !name.is_empty()
                        && self.named.get(&(artboard_id.clone(), name.clone())) == Some(&1) =>
                {
                    *event_name = name.clone()
                }
                Some(Some(name)) if !name.is_empty() => push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    &machine_id,
                    format!("$.document.nodes[{machine_id}].data.listeners[{index}].eventId"),
                    format!(
                        "Event listener references event '{event_id}' of artboard '{artboard_id}', whose name '{name}' another of its events shares."
                    ),
                ),
                found => push_error(
                    diagnostics,
                    "animation.schema.invalid_reference",
                    &machine_id,
                    format!("$.document.nodes[{machine_id}].data.listeners[{index}].eventId"),
                    if found.is_some() {
                        format!(
                            "Event listener references event '{event_id}' of artboard '{artboard_id}', which has no name."
                        )
                    } else {
                        format!(
                            "Event listener references event '{event_id}', which no machine of artboard '{artboard_id}' declares."
                        )
                    },
                ),
            }
        }
    }
}

/// Resolve durable transition conditions against the final application
/// ViewModel catalog.
///
/// Document lowering intentionally knows only durable ProjectDO rows. Hosts
/// may add transient, typed ViewModels (for example `Runtime.screen`) before
/// mounting the retained Rive scene. Re-run only the condition projection at
/// that boundary so those semantic references are validated against the same
/// catalog that will be materialized, without rebuilding or reinterpreting the
/// rest of the animation graph.
pub fn rebind_animation_transition_conditions(
    source: &DocumentSource<'_>,
    view_models: &[SceneViewModel],
    animation_trees: &mut [SceneAnimationTree],
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();

    for machine in animation_trees
        .iter_mut()
        .flat_map(|tree| tree.state_machines.iter_mut())
    {
        let input_kinds = machine
            .inputs
            .iter()
            .map(|input| (input.input_id().to_string(), input_kind(input)))
            .collect::<HashMap<_, _>>();
        for transition in machine
            .layers
            .iter_mut()
            .flat_map(|layer| layer.transitions.iter_mut())
        {
            let Some(row) = rows_by_id
                .get(transition.node_id.as_str())
                .copied()
                .filter(|row| document_node_kind(row.kind, row.node_type) == "state_transition")
            else {
                // Compiler-generated transitions have already been projected
                // from typed semantic sources and own no durable condition row.
                continue;
            };
            let condition_path =
                format!("$.document.nodes[{}].data.conditions", transition.node_id);
            diagnostics.retain(|diagnostic| {
                diagnostic.node_id != transition.node_id
                    || !diagnostic.path.starts_with(&condition_path)
            });
            transition.conditions =
                lower_transition_conditions(&row, &input_kinds, view_models, diagnostics);
        }
    }
}

#[cfg(test)]
mod tests {
    /// A text modifier, a range of it and a bone each name one object key,
    /// and a row that holds that key alone, as a duplicated timeline's
    /// does, reads back as the same target.
    #[test]
    fn positional_roles_name_one_object_key_and_read_back_from_it() {
        use super::*;
        for (role, key) in [
            ("text_modifier:0", "view_text_modifier/0/text-1"),
            ("text_modifier:3", "view_text_modifier/3/text-1"),
            ("text_modifier_range:0:0", "view_text_modifier_range/0:0/text-1"),
            ("text_modifier_range:1:2", "view_text_modifier_range/1:2/text-1"),
            ("bone:0", "view_bone/0/text-1"),
            ("bone:12", "view_bone/12/text-1"),
        ] {
            let by_role = serde_json::json!({ "targetNodeId": "text-1", "targetRole": role });
            let by_role = lower_target(by_role.as_object()).unwrap_or_else(|| panic!("{role}"));
            assert_eq!(by_role.animation_graph_object_key(Some("artboard-1")), key);
            let by_key = serde_json::json!({ "objectKey": key });
            assert_eq!(lower_target(by_key.as_object()), Some(by_role), "{key}");
        }
        for role in ["text_modifier:", "text_modifier:x", "text_modifier_range:1", "text_modifier_range:1:", "bone:", "bone:-1"] {
            let row = serde_json::json!({ "targetNodeId": "text-1", "targetRole": role });
            assert_eq!(lower_target(row.as_object()), None, "{role}");
        }
    }

    /// Each keyable number of a text modifier group and range is its own
    /// property, keyed by Rive's record key
    /// (defs/upstream-runtime/text/text_modifier_group.json and
    /// text_modifier_range.json).
    #[test]
    fn text_modifier_numbers_map_to_their_record_keys() {
        use super::*;
        for key in [324, 322, 323, 332, 330, 331, 328, 329, 327, 336, 334, 317, 318, 319] {
            let property = scene_animation_property(key);
            assert!(
                !matches!(property, SceneAnimationProperty::Compatibility { .. }),
                "{key}: {property:?}"
            );
            assert_eq!(property.animation_graph_property_key(), key);
        }
    }

    /// Every keyable number of a flight has its track key, each way.
    #[test]
    fn live_flight_properties_map_to_their_track_keys_both_ways() {
        use super::*;
        for (property, key) in [
            (LiveFlightProperty::Progress, 62003),
            (LiveFlightProperty::PathX, 62004),
            (LiveFlightProperty::PathY, 62005),
            (LiveFlightProperty::Fade, 62014),
            (LiveFlightProperty::CornerTopLeft, 62015),
            (LiveFlightProperty::CornerTopRight, 62016),
            (LiveFlightProperty::CornerBottomRight, 62017),
            (LiveFlightProperty::CornerBottomLeft, 62018),
            (LiveFlightProperty::ShadowAlpha, 62019),
            (LiveFlightProperty::ShadowRed, 62020),
            (LiveFlightProperty::ShadowGreen, 62021),
            (LiveFlightProperty::ShadowBlue, 62022),
            (LiveFlightProperty::ShadowBlur, 62023),
            (LiveFlightProperty::ShadowOffsetX, 62024),
            (LiveFlightProperty::ShadowOffsetY, 62025),
        ] {
            assert_eq!(property.property_key(), key, "{property:?}");
            assert_eq!(LiveFlightProperty::from_property_key(key), Some(property), "{key}");
            assert_eq!(scene_animation_property(key), SceneAnimationProperty::LiveFlight(property), "{key}");
        }
        assert_eq!(LiveFlightProperty::from_property_key(62026), None);
    }

    #[test]
    fn unit_action_ownership_matches_the_durable_action_vocabulary() {
        use super::*;
        let source = SceneViewModelPropertyRef {
            view_model_node_id: "screen".into(), view_model_path_ids: vec![1],
            property_id: 2, kind: SceneViewModelPropertyKind::Number,
        };
        let cases = [
            (SceneMachineListenerAction::FocusTarget { action_id: "focus".into() }, true),
            (SceneMachineListenerAction::Trigger { action_id: "trigger".into(), input_id: "go".into() }, true),
            (SceneMachineListenerAction::Boolean { action_id: "bool".into(), input_id: "enabled".into(), value: SceneListenerBooleanValue::Toggle }, true),
            (SceneMachineListenerAction::Number { action_id: "number".into(), input_id: "progress".into(), value: 0.5 }, true),
            (SceneMachineListenerAction::Scripted { action_id: "script".into(), script_asset_id: "asset".into(), script_name: "run".into() }, false),
            (SceneMachineListenerAction::FireEvent { action_id: "emit".into(), event_id: "next".into() }, false),
            (SceneMachineListenerAction::ViewModelChange { action_id: "write".into(), source: source.clone(), value: SceneViewModelChangeValue::Number(1.0), guard: None }, false),
            (SceneMachineListenerAction::ViewModelChangeFrom { action_id: "copy".into(), source: source.clone(), from: source.clone(), converter_id: None }, false),
            (SceneMachineListenerAction::ViewModelChangeInput { action_id: "pointer".into(), source, input: SceneListenerInputValue::PointerX, converter_id: None }, false),
        ];
        for (action, local) in cases {
            let row = animation_graph_listener_action_value(&action);
            assert_eq!(action.is_local_motion(), local, "{action:?}");
            assert_eq!(listener_action_is_local_motion(row["type"].as_str().unwrap()), local, "{row}");
        }
        assert!(!listener_action_is_local_motion("futureAction"), "unknown actions cannot execute in a unit");
    }

    #[test]
    fn inset_graph_target_resolves_to_the_authored_layout_style() {
        use super::*;
        let target = SceneAnimationTarget::View {
            node_id: "card".into(), role: SceneAnimationTargetRole::LayoutStyle,
        };
        assert_eq!(target.animation_graph_object_key(Some("screen")), "view_layout/card/item/style");
        let legacy = serde_json::json!({"objectKey": "view_layout/card/item/style"});
        assert_eq!(lower_target(legacy.as_object()), Some(target));
    }

    #[test]
    fn a_keyed_fill_resolves_to_its_view() {
        use super::*;
        let target = SceneAnimationTarget::View {
            node_id: "card".into(), role: SceneAnimationTargetRole::FillColor,
        };
        let key = target.animation_graph_object_key(Some("screen"));
        let row = serde_json::json!({ "objectKey": key });
        assert_eq!(lower_target(row.as_object()), Some(target));
    }

    #[test]
    fn nested_listener_source_preserves_its_occurrence_path_through_graph_serialization() {
        use super::*;
        let data = serde_json::json!({});
        let row = DocumentRow { id: "listener", parent_id: None, kind: None, node_type: None,
            order_key: None, name: None, data: &data };
        let models = vec![
            SceneViewModel { node_id: "root".into(), view_model_path_id: 100,
                child_properties: vec![SceneViewModelChildProperty { name: "input".into(),
                    property_id: 7, child_view_model_node_id: "input".into() }], ..Default::default() },
            SceneViewModel { node_id: "input".into(), view_model_path_id: 200,
                trigger_properties: vec![SceneViewModelTriggerProperty { name: "commit".into(),
                    property_id: 9, default_value: 0 }], ..Default::default() },
        ];
        let authored = serde_json::json!({ "viewModelPathIds": [100, 7], "propertyId": 9 });
        let mut diagnostics = Vec::new();
        let source = semantic_view_model_property_ref(Some(&authored), &row, "source", &models, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(source.view_model_node_id, "input");
        assert_eq!(source.view_model_path_ids, vec![100, 7]);
        let listener = SceneStateMachineListener { listener_id: "listener".into(), name: None,
            target: SceneAnimationTarget::View { node_id: "field".into(), role: SceneAnimationTargetRole::Shape },
            listener_type: SceneMachineListenerType::ViewModel { source }, actions: vec![] };
        assert_eq!(animation_graph_listener_value(&listener)["source"], authored);
    }

    use serde_json::json;

    use super::*;
    use crate::document_lowering::{
        DesignSystemSource, DocumentEnvironment, DocumentRow, lower_document,
    };

    fn row<'a>(value: &'a Value) -> DocumentRow<'a> {
        DocumentRow {
            id: value["id"].as_str().expect("row id"),
            parent_id: value.get("parentId").and_then(Value::as_str),
            order_key: value.get("orderKey").and_then(Value::as_str),
            kind: value.get("kind").and_then(Value::as_str),
            node_type: value.get("type").and_then(Value::as_str),
            name: value.get("name").and_then(Value::as_str),
            data: &value["data"],
        }
    }

    fn transition_duration_bind_nodes(binds: Vec<(&str, &str, Value)>) -> Vec<Value> {
        let mut nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.motion", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": { "duration": { "type": "number", "propertyId": 7 } }
                }
            }),
            json!({
                "id": "vmi.motion", "parentId": "vm.motion", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": { "duration": 0 } }
            }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "3", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "4", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "5", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine" } }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "6", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({
                "id": "transition", "parentId": "layer", "orderKey": "a",
                "kind": "state_transition", "type": "state_transition",
                "data": { "kind": "state_transition", "fromStateId": "entry", "toStateId": "exit", "mix": 0 }
            }),
        ];
        nodes.extend(binds.into_iter().map(|(id, order_key, data)| {
            json!({
                "id": id, "parentId": "tree", "orderKey": order_key,
                "kind": "data_bind", "type": "data_bind", "data": data
            })
        }));
        nodes
    }

    #[test]
    fn list_definition_owns_its_animation_tree_without_a_screen_clock() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        )).unwrap();
        let nodes = fixture["document"]["nodes"].as_array_mut().unwrap();
        nodes.extend([
            json!({"id":"products::animation_tree","parentId":"products","kind":"animation_tree","data":{}}),
            json!({"id":"item-motion","parentId":"products::animation_tree","kind":"linear_animation","name":"Item motion",
                "data":{"fps":60,"duration":60,"speed":1,"loopValue":0}}),
            json!({"id":"item-target","parentId":"item-motion","kind":"keyed_object","data":{"objectKey":"view_shape/product-card"}}),
            json!({"id":"item-opacity","parentId":"item-target","kind":"keyed_property","data":{"propertyKey":18,"valueType":"number"}}),
            json!({"id":"item-opacity-0","parentId":"item-opacity","kind":"key_frame","data":{"frame":0,"value":0}}),
            json!({"id":"item-opacity-60","parentId":"item-opacity","kind":"key_frame","data":{"frame":60,"value":1}}),
        ]);
        let lower = |nodes: &[Value]| lower_document(&DocumentSource {
            project_data:None, design_system:DesignSystemSource::default(), rows:nodes.iter().map(row).collect(),
        }, &DocumentEnvironment::default());
        let lowered = lower(nodes);
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}",lowered.animation_diagnostics);
        let tree = lowered.animation_trees.iter().find(|tree| tree.node_id == "products::animation_tree").unwrap();
        assert_eq!(tree.artboard_id.as_deref(),Some("nuxie_list_item_products"));
        assert_eq!(tree.linear_animations[0].node_id,"item-motion");
        assert!(tree.state_machines.is_empty(), "a timeline does not imply autoplay");
        assert!(lowered.animation_trees.iter().filter(|tree| tree.artboard_id.as_deref() == Some("projection-corpus-screen"))
            .all(|tree| tree.linear_animations.iter().all(|animation| animation.node_id != "item-motion")));

        let mut cyclic = nodes.clone();
        cyclic.iter_mut().find(|node|node["id"] == "products").unwrap()["parentId"] = json!("products::animation_tree");
        assert!(lower(&cyclic).animation_diagnostics.iter().any(|d| d.code == "animation.tree.ancestry_cycle"));
        nodes.push(json!({"id":"duplicate-item-tree","parentId":"products","kind":"animation_tree","data":{}}));
        assert!(lower(nodes).animation_diagnostics.iter().any(|d| d.code == "animation.tree.duplicate"));
        nodes.pop();
        nodes.iter_mut().find(|node|node["id"] == "products::animation_tree").unwrap()["parentId"] = json!("product-card");
        // An inline body node is not an authored owner row.
        assert!(lower(nodes).animation_diagnostics.iter().any(|d| d.code == "animation.node.invalid_parent"));
        nodes.iter_mut().find(|node|node["id"] == "products::animation_tree").unwrap()["parentId"] = json!("products");
        nodes.iter_mut().find(|node|node["id"] == "products").unwrap()["data"]["view"]["kind"] = json!("Conditional");
        assert!(lower(nodes).animation_diagnostics.iter().any(|d| d.code == "animation.tree.invalid_owner"));
    }

    #[test]
    fn lowers_projectdo_linear_opacity_timeline_to_typed_scene_animation() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::view_tree", "parentId": "screen", "orderKey": "2", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "card", "parentId": "screen::view_tree", "orderKey": "3", "kind": "view", "type": "view", "data": { "kind": "view", "view": { "id": "card", "type": "View", "systemId": "View" } } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "4", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.fade", "parentId": "screen::animation_tree", "orderKey": "5", "name": "Fade", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60, "speed": 1, "loopValue": 0 } }),
            json!({ "id": "track.card", "parentId": "animation.fade", "orderKey": "6", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": "view_shape/card" } }),
            json!({ "id": "property.card.opacity", "parentId": "track.card", "orderKey": "7", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": 18, "valueType": "number", "mixBehavior": "interpolate" } }),
            json!({ "id": "key.card.opacity.0", "parentId": "property.card.opacity", "orderKey": "8", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "frame": 0, "valueType": "number", "value": 0, "interpolation": { "type": "linear" } } }),
            json!({ "id": "key.card.opacity.60", "parentId": "property.card.opacity", "orderKey": "9", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "frame": 60, "valueType": "number", "value": 1, "interpolation": { "type": "linear" } } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.is_empty());
        assert_eq!(lowered.animation_trees.len(), 1);
        let tree = &lowered.animation_trees[0];
        assert_eq!(tree.node_id, "screen::animation_tree");
        assert_eq!(tree.artboard_id.as_deref(), Some("screen"));
        let animation = &tree.linear_animations[0];
        assert_eq!(animation.node_id, "animation.fade");
        assert_eq!(animation.name.as_deref(), Some("Fade"));
        let track = &animation.tracks[0];
        assert_eq!(track.node_id, "track.card");
        assert_eq!(
            track.target,
            SceneAnimationTarget::View {
                node_id: "card".to_string(),
                role: SceneAnimationTargetRole::Shape,
            }
        );
        let property = &track.properties[0];
        assert_eq!(property.node_id, "property.card.opacity");
        assert_eq!(property.property, SceneAnimationProperty::Opacity);
        assert_eq!(
            property
                .key_frames
                .iter()
                .map(|key| (key.node_id.as_str(), key.frame, key.value.clone()))
                .collect::<Vec<_>>(),
            vec![
                ("key.card.opacity.0", 0.0, json!(0)),
                ("key.card.opacity.60", 60.0, json!(1)),
            ]
        );
    }

    #[test]
    fn lowers_default_state_machine_from_owning_artboard() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "screen", "parentId": "root", "orderKey": "1",
                "kind": "artboard", "type": "artboard",
                "data": { "kind": "artboard", "defaultStateMachineId": "machine.default" }
            }),
            json!({
                "id": "tree", "parentId": "screen", "orderKey": "2",
                "kind": "animation_tree", "type": "animation_tree",
                "data": { "kind": "animation_tree", "defaultStateMachineId": "tree.must-not-own-selection" }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.animation_trees[0]
                .default_state_machine_id
                .as_deref(),
            Some("machine.default")
        );
    }

    #[test]
    fn lowers_projectdo_state_machine_and_semantic_event_without_compiler_keys() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.idle", "parentId": "screen::animation_tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 1 } }),
            json!({ "id": "animation.active", "parentId": "screen::animation_tree", "orderKey": "4", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 1 } }),
            json!({
                "id": "machine.card", "parentId": "screen::animation_tree", "orderKey": "5",
                "name": "Card machine", "kind": "state_machine", "type": "state_machine",
                "data": {
                    "kind": "state_machine",
                    "events": [{ "id": "event.done", "name": "Done" }],
                    "inputs": [{ "id": "input.activate", "name": "Activate", "type": "trigger" }],
                    "listeners": []
                }
            }),
            json!({ "id": "layer.card", "parentId": "machine.card", "orderKey": "6", "name": "Card", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "state.entry", "parentId": "layer.card", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "state.any", "parentId": "layer.card", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "state.exit", "parentId": "layer.card", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({ "id": "state.idle", "parentId": "layer.card", "orderKey": "10", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "animation" } }),
            json!({
                "id": "state.active", "parentId": "layer.card", "orderKey": "11",
                "kind": "layer_state", "type": "layer_state",
                "data": {
                    "kind": "layer_state", "type": "animation", "animationId": "animation.active",
                    "speed": 2, "reset": true,
                    "fireActions": [{ "id": "action.done", "type": "fireEvent", "eventId": "event.done", "occurs": "atStart" }]
                }
            }),
            json!({ "id": "transition.entry", "parentId": "layer.card", "orderKey": "12", "kind": "state_transition", "type": "state_transition", "data": { "kind": "state_transition", "fromStateId": "state.entry", "toStateId": "state.idle", "conditions": [], "mix": 0 } }),
            json!({
                "id": "transition.activate", "parentId": "layer.card", "orderKey": "13",
                "kind": "state_transition", "type": "state_transition",
                "data": {
                    "kind": "state_transition", "fromStateId": "state.any", "toStateId": "state.active", "mix": 0.5,
                    "mixTimeMode": "normalized", "exitTime": 0.25, "exitTimeMode": "normalized",
                    "randomWeight": 3, "enableExitTime": true, "pauseOnExit": true,
                    "enableEarlyExit": true,
                    "conditions": [{ "kind": "input", "inputId": "input.activate", "comparator": "fired" }]
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let tree = &lowered.animation_trees[0];
        assert_eq!(
            tree.events,
            vec![SceneAnimationEvent {
                open_url: None,
                event_id: "event.done".to_string(),
                name: Some("Done".to_string()),
                string_properties: Vec::new(),
                value_properties: Vec::new(),
            }]
        );
        let machine = &tree.state_machines[0];
        assert_eq!(machine.node_id, "machine.card");
        assert_eq!(machine.name.as_deref(), Some("Card machine"));
        // Existing authored machines keep the production-safe default and do
        // not auto-instantiate inside every nested occurrence.
        assert!(!machine.instantiate_on_nested_occurrence);
        assert_eq!(
            machine.inputs,
            vec![SceneStateMachineInput::Trigger {
                input_id: "input.activate".to_string(),
                name: "Activate".to_string(),
            }]
        );
        assert_eq!(machine.layers.len(), 1);
        assert_eq!(machine.layers[0].states.len(), 5);
        assert_eq!(machine.layers[0].transitions.len(), 2);
        assert_eq!(
            *machine.layers[0]
                .states
                .iter()
                .find(|state| state.node_id() == "state.idle")
                .expect("empty resting state lowers"),
            SceneLayerState::EmptyAnimation {
                base: SceneLayerStateBase {
                    node_id: "state.idle".to_string(),
                    random: false,
                    reset: false,
                    fire_actions: Vec::new(),
                },
                speed: 1.0,
            }
        );
        assert_eq!(
            *machine.layers[0]
                .states
                .iter()
                .find(|state| state.node_id() == "state.active")
                .expect("active state lowers"),
            SceneLayerState::Animation {
                base: SceneLayerStateBase {
                    node_id: "state.active".to_string(),
                    random: false,
                    reset: true,
                    fire_actions: vec![SceneStateFireAction::FireEvent {
                        action_id: "action.done".to_string(),
                        event_id: "event.done".to_string(),
                        occurs: SceneStateFireOccurs::AtStart,
                    }],
                },
                animation_id: "animation.active".to_string(),
                speed: 2.0,
            }
        );
        let activate = machine.layers[0]
            .transitions
            .iter()
            .find(|transition| transition.node_id == "transition.activate")
            .expect("activate transition lowers");
        assert_eq!(activate.mix, 0.5);
        assert_eq!(activate.mix_time_mode, SceneTransitionTimeMode::Normalized);
        assert_eq!(activate.exit_time, Some(0.25));
        assert_eq!(activate.exit_time_mode, SceneTransitionTimeMode::Normalized);
        assert_eq!(activate.random_weight, 3.0);
        assert!(activate.enable_exit_time);
        assert!(activate.pause_on_exit);
        assert!(activate.enable_early_exit);
        assert_eq!(
            activate.conditions,
            vec![SceneStateTransitionCondition::Trigger {
                input_id: "input.activate".to_string(),
            }]
        );

        let mut payload_nodes = nodes.clone();
        let machine = payload_nodes
            .iter_mut()
            .find(|node| node["id"] == "machine.card")
            .expect("machine fixture");
        machine["data"]["events"][0]["properties"] = json!([{
            "id": "property.message",
            "name": "message",
            "type": "string",
            "value": "completed"
        }]);
        let payload_source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: payload_nodes.iter().map(row).collect(),
        };
        let payload_lowering = lower_document_animations(&payload_source);
        assert!(
            payload_lowering.diagnostics.is_empty(),
            "{:?}",
            payload_lowering.diagnostics
        );
        assert_eq!(
            payload_lowering.animation_trees[0].events[0].string_properties,
            vec![SceneAnimationEventStringProperty {
                property_id: "property.message".into(),
                name: "message".into(),
                value: "completed".into(),
            }]
        );

        let mut legacy_nodes = nodes.clone();
        let machine = legacy_nodes
            .iter_mut()
            .find(|node| node["id"] == "machine.card")
            .expect("machine fixture");
        machine["data"]["events"] = json!([]);
        let active = legacy_nodes
            .iter_mut()
            .find(|node| node["id"] == "state.active")
            .expect("active state fixture");
        active["data"]["fireActions"][0]
            .as_object_mut()
            .expect("fire action fixture")
            .remove("eventId");
        active["data"]["fireActions"][0]["eventObjectKey"] = json!("event/event.done");
        let legacy_source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: legacy_nodes.iter().map(row).collect(),
        };
        let legacy_lowering = lower_document_animations(&legacy_source);
        assert_eq!(
            legacy_lowering
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.severity.as_str(),
                    diagnostic.node_id.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![("animation.family.deferred", "warning", "state.active")],
            "legacy eventObjectKey ownership belongs to compatibility lowering"
        );

        let mut blank_name_nodes = nodes;
        let machine = blank_name_nodes
            .iter_mut()
            .find(|node| node["id"] == "machine.card")
            .expect("machine fixture");
        machine["data"]["events"][0]["name"] = json!("   ");
        let blank_name_source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: blank_name_nodes.iter().map(row).collect(),
        };
        assert_eq!(
            lower_document_animations(&blank_name_source).animation_trees[0].events[0].name,
            None
        );
    }

    #[test]
    fn semantic_listener_actions_are_typed_and_unknown_actions_are_rejected() {
        for (name, expected) in [
            ("tap", SceneSemanticAction::Tap),
            ("increase", SceneSemanticAction::Increase),
            ("decrease", SceneSemanticAction::Decrease),
        ] {
            let value = json!({"id": "machine", "data": {"listeners": [{
                "id": "activate", "targetObjectKey": "view_shape/control",
                "listenerType": "semantic", "semanticAction": name, "actions": []
            }]}});
            let mut diagnostics = Vec::new();
            let listeners = lower_machine_listeners(
                &row(&value),
                &HashMap::new(),
                &HashSet::new(),
                &[],
                &mut HashSet::new(),
                &mut diagnostics,
            );
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert_eq!(listeners.len(), 1);
            assert_eq!(
                listeners[0].listener_type,
                SceneMachineListenerType::Semantic { action: expected }
            );
            let graph = animation_graph_listener_value(&listeners[0]);
            assert_eq!(graph["listenerType"], "semantic");
            assert_eq!(graph["semanticAction"], name);
        }
        for invalid in [Value::Null, json!("click"), json!(0)] {
            let value = json!({"id": "machine", "data": {"listeners": [{
                "id": "activate", "targetObjectKey": "view_shape/control",
                "listenerType": "semantic", "semanticAction": invalid, "actions": []
            }]}});
            let mut diagnostics = Vec::new();
            let listeners = lower_machine_listeners(
                &row(&value),
                &HashMap::new(),
                &HashSet::new(),
                &[],
                &mut HashSet::new(),
                &mut diagnostics,
            );
            assert!(listeners.is_empty());
            assert_eq!(diagnostics.len(), 1);
        }
    }

    #[test]
    fn open_url_addresses_lower_string_references_without_exporting_them() {
        for (url, reference, valid) in [
            ("", Some(json!({"viewModelPathIds": [0, 2], "propertyId": 4, "kind": "string"})), true),
            ("https://example.com/fallback", Some(json!({"viewModelPathIds": [0, 2], "propertyId": 4, "kind": "string"})), true),
            ("", None, false),
            ("https://example.com/fallback", Some(json!({"viewModelPathIds": [0], "propertyId": 4, "kind": "number"})), false),
            ("https://example.com/fallback", Some(json!({"viewModelPathIds": [0], "propertyId": 4, "kind": "boolean"})), false),
            ("", Some(json!({"viewModelPathIds": [], "propertyId": 4, "kind": "string"})), false),
        ] {
            let mut link = json!({"url": url, "target": "_self"});
            if let Some(reference) = &reference { link["valueFrom"] = reference.clone(); }
            let value = json!({"id": "machine", "data": {"events": [{"id": "terms", "openUrl": link}]}});
            let mut diagnostics = Vec::new();
            let events = lower_machine_events(&row(&value), &mut HashSet::new(), &mut diagnostics);
            assert_eq!(diagnostics.is_empty(), valid, "{link}: {diagnostics:?}");
            if !valid { continue; }
            let source = events[0].open_url.as_ref().unwrap().value_from.as_ref().unwrap();
            assert_eq!(source.view_model_path_ids, vec![0, 2]);
            assert_eq!(source.property_id, 4);
            assert_eq!(source.kind, SceneViewModelPropertyKind::String);
            let tree = SceneAnimationTree {
                joysticks: Vec::new(),
                node_id: "tree".into(), artboard_id: None, default_state_machine_id: None,
                linear_animations: Vec::new(), events, state_machines: Vec::new(), rig_constraints: Vec::new(), data_binds: Vec::new(),
            };
            assert_eq!(animation_graph_event_values(&[tree])[0]["openUrl"], json!({"url": url, "target": "_self"}));
        }
    }

    #[test]
    fn text_run_listener_keys_round_trip_and_refuse_malformed_positions() {
        for index in [0, 2] {
            let key = format!("view_text_run/{index}/line");
            let value = json!({"id": "machine", "data": {"listeners": [{
                "id": "terms", "targetObjectKey": key, "listenerType": "click", "actions": []
            }]}});
            let mut diagnostics = Vec::new();
            let listeners = lower_machine_listeners(&row(&value), &HashMap::new(), &HashSet::new(),
                &[], &mut HashSet::new(), &mut diagnostics);
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert_eq!(listeners[0].target, SceneAnimationTarget::View {
                node_id: "line".into(), role: SceneAnimationTargetRole::TextRun(index),
            });
            assert_eq!(animation_graph_listener_value(&listeners[0])["targetObjectKey"], key);
        }
        for key in ["view_text_run/no/line", "view_text_run/-1/line", "view_text_run/2/", "view_text_run/2"] {
            let value = json!({"id": "machine", "data": {"listeners": [{
                "id": "terms", "targetObjectKey": key, "listenerType": "click", "actions": []
            }]}});
            let mut diagnostics = Vec::new();
            let listeners = lower_machine_listeners(&row(&value), &HashMap::new(), &HashSet::new(),
                &[], &mut HashSet::new(), &mut diagnostics);
            assert!(listeners.is_empty(), "{key}");
            assert_eq!(diagnostics.len(), 1, "{key}: {diagnostics:?}");
        }
    }

    #[test]
    fn lowers_projectdo_pointer_listeners_to_semantic_targets_and_typed_actions() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "view-tree", "parentId": "screen", "orderKey": "2", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "card", "parentId": "view-tree", "orderKey": "3", "kind": "view", "type": "view", "data": { "kind": "view", "view": { "type": "View", "systemId": "View" } } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "4", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "machine", "parentId": "tree", "orderKey": "5",
                "kind": "state_machine", "type": "state_machine",
                "data": {
                    "kind": "state_machine",
                    "instantiateOnNestedOccurrence": true,
                    "events": [{ "id": "event.done", "name": "Done" }],
                    "inputs": [
                        { "id": "input.go", "name": "Go", "type": "trigger" },
                        { "id": "input.enabled", "name": "Enabled", "type": "boolean" },
                        { "id": "input.amount", "name": "Amount", "type": "number" }
                    ],
                    "listeners": [{
                        "id": "listener.card", "name": "Activate card",
                        "targetObjectKey": "card", "listenerType": "click",
                        "actions": [
                            { "id": "action.go", "type": "triggerChange", "inputId": "input.go" },
                            { "id": "action.enabled", "type": "boolChange", "inputId": "input.enabled", "value": "toggle" },
                            { "id": "action.amount", "type": "numberChange", "inputId": "input.amount", "value": 0.75 },
                            { "id": "action.done", "type": "fireEvent", "eventObjectKey": "event/event.done" }
                        ]
                    }]
                }
            }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "6", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        // An opted-in component uses the nested-occurrence lifecycle while
        // preserving the default above.
        assert!(lowered.animation_trees[0].state_machines[0].instantiate_on_nested_occurrence);
        assert_eq!(
            lowered.animation_trees[0].state_machines[0].listeners,
            vec![SceneStateMachineListener {
                listener_id: "listener.card".into(),
                name: Some("Activate card".into()),
                target: SceneAnimationTarget::View {
                    node_id: "card".into(),
                    role: SceneAnimationTargetRole::Shape,
                },
                listener_type: SceneMachineListenerType::Click,
                actions: vec![
                    SceneMachineListenerAction::Trigger {
                        action_id: "action.go".into(),
                        input_id: "input.go".into()
                    },
                    SceneMachineListenerAction::Boolean {
                        action_id: "action.enabled".into(),
                        input_id: "input.enabled".into(),
                        value: SceneListenerBooleanValue::Toggle
                    },
                    SceneMachineListenerAction::Number {
                        action_id: "action.amount".into(),
                        input_id: "input.amount".into(),
                        value: 0.75
                    },
                    SceneMachineListenerAction::FireEvent {
                        action_id: "action.done".into(),
                        event_id: "event.done".into()
                    },
                ],
            }]
        );
        assert_eq!(
            animation_graph_state_machine_values(&lowered.animation_trees)[0]["listeners"][0]["targetObjectKey"],
            json!("view_shape/card")
        );
    }

    /// A listener action's value bound from a path (`valueFrom`), with or
    /// without a converter, and a reference into a screen's own data that
    /// names its kind because the lowering cannot see that data yet.
    #[test]
    fn lowers_bound_listener_values_and_kind_named_references() {
        let lower = |actions: Value| {
            let nodes = vec![
                json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
                json!({
                    "id": "vm", "parentId": "root", "orderKey": "1", "kind": "view_model", "type": "view_model",
                    "data": { "kind": "view_model", "viewModelPathId": 101, "properties": {
                        "progress": { "type": "number", "propertyId": 7 },
                        "label": { "type": "string", "propertyId": 8 },
                        "enabled": { "type": "boolean", "propertyId": 9 }
                    } }
                }),
                json!({ "id": "screen", "parentId": "root", "orderKey": "3", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
                json!({ "id": "view-tree", "parentId": "screen", "orderKey": "4", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
                json!({ "id": "card", "parentId": "view-tree", "orderKey": "5", "kind": "view", "type": "view", "data": { "kind": "view", "view": { "type": "View", "systemId": "View" } } }),
                json!({ "id": "tree", "parentId": "screen", "orderKey": "6", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
                json!({
                    "id": "machine", "parentId": "tree", "orderKey": "7", "kind": "state_machine", "type": "state_machine",
                    "data": { "kind": "state_machine", "listeners": [
                        { "id": "listener.click", "targetObjectKey": "card", "listenerType": "click", "actions": actions }
                    ] }
                }),
                json!({ "id": "layer", "parentId": "machine", "orderKey": "8", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
                json!({ "id": "entry", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
                json!({ "id": "any", "parentId": "layer", "orderKey": "a", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
                json!({ "id": "exit", "parentId": "layer", "orderKey": "b", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            ];
            let source = DocumentSource {
                project_data: None,
                design_system: DesignSystemSource::default(),
                rows: nodes.iter().map(row).collect(),
            };
            lower_document_animations(&source)
        };
        let enabled = json!({ "viewModelPathIds": [101], "propertyId": 9 });
        let progress = json!({ "viewModelPathIds": [101], "propertyId": 7 });
        let label = json!({ "viewModelPathIds": [101], "propertyId": 8 });
        let lowered = lower(json!([
            { "id": "toggle", "type": "viewModelChange", "ref": enabled,
              "valueFrom": { "ref": enabled, "converterId": "not" } },
            { "id": "copy", "type": "viewModelChange", "ref": progress, "valueFrom": { "ref": progress } },
            { "id": "own", "type": "viewModelChange",
              "ref": { "viewModelPathIds": [55, 3], "propertyId": 4, "kind": "boolean" }, "value": true }
        ]));
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let actions = &lowered.animation_trees[0].state_machines[0].listeners[0].actions;
        assert!(matches!(
            &actions[0],
            SceneMachineListenerAction::ViewModelChangeFrom { converter_id: Some(c), from, .. }
                if c == "not" && from.property_id == 9
        ));
        assert!(matches!(
            &actions[1],
            SceneMachineListenerAction::ViewModelChangeFrom {
                converter_id: None,
                ..
            }
        ));
        assert!(matches!(
            &actions[2],
            SceneMachineListenerAction::ViewModelChange { source, .. }
                if source.kind == SceneViewModelPropertyKind::Boolean && source.view_model_node_id.is_empty()
        ));
        for actions in [
            // Another kind with no converter to map it.
            json!([{ "id": "a", "type": "viewModelChange", "ref": label, "valueFrom": { "ref": progress } }]),
            // A bound action with a literal too.
            json!([{ "id": "a", "type": "viewModelChange", "ref": enabled, "value": true, "valueFrom": { "ref": enabled } }]),
            // A named kind is taken only outside the authored models.
            json!([{ "id": "a", "type": "viewModelChange", "ref": { "viewModelPathIds": [101], "propertyId": 99, "kind": "boolean" }, "value": true }]),
            // Outside them, a reference must name its kind.
            json!([{ "id": "a", "type": "viewModelChange", "ref": { "viewModelPathIds": [55], "propertyId": 4 }, "value": true }]),
        ] {
            let lowered = lower(actions.clone());
            assert!(
                lowered.diagnostics.iter().any(|d| d.severity == "error"),
                "{actions}: {:?}",
                lowered.diagnostics
            );
        }
    }

    #[test]
    fn nested_event_listeners_resolve_by_the_components_event_names() {
        let lower = |events: Value, listener: Value| {
            let machine = |id: &str, tree: &str, data: Value| {
                let row = |suffix: &str, parent: String, order: &str, kind: &str, data: Value| json!({ "id": format!("{id}{suffix}"), "parentId": parent, "orderKey": order, "kind": kind, "type": kind, "data": data });
                let layer = format!("{id}.layer");
                vec![
                    json!({ "id": id, "parentId": tree, "orderKey": "5", "kind": "state_machine", "type": "state_machine", "data": data }),
                    row(
                        ".layer",
                        id.to_string(),
                        "6",
                        "state_machine_layer",
                        json!({ "kind": "state_machine_layer" }),
                    ),
                    row(
                        ".entry",
                        layer.clone(),
                        "7",
                        "layer_state",
                        json!({ "kind": "layer_state", "type": "entry" }),
                    ),
                    row(
                        ".any",
                        layer.clone(),
                        "8",
                        "layer_state",
                        json!({ "kind": "layer_state", "type": "any" }),
                    ),
                    row(
                        ".exit",
                        layer,
                        "9",
                        "layer_state",
                        json!({ "kind": "layer_state", "type": "exit" }),
                    ),
                ]
            };
            let mut nodes = vec![
                json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
                json!({ "id": "card", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
                json!({ "id": "card-tree", "parentId": "card", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
                json!({ "id": "screen", "parentId": "root", "orderKey": "3", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
                json!({ "id": "view-tree", "parentId": "screen", "orderKey": "4", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
                json!({ "id": "inst", "parentId": "view-tree", "orderKey": "5", "kind": "view", "type": "view", "data": { "kind": "view", "view": { "type": "View", "systemId": "View" } } }),
                json!({ "id": "tree", "parentId": "screen", "orderKey": "6", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            ];
            nodes.extend(machine(
                "card-machine",
                "card-tree",
                json!({ "kind": "state_machine", "events": events }),
            ));
            nodes.extend(machine(
                "machine",
                "tree",
                json!({ "kind": "state_machine", "listeners": [listener] }),
            ));
            let source = DocumentSource {
                project_data: None,
                design_system: DesignSystemSource::default(),
                rows: nodes.iter().map(row).collect(),
            };
            lower_document_animations(&source)
        };
        let listener = |event: &str, artboard: &str| {
            json!({ "id": "l", "targetObjectKey": "inst", "listenerType": "event",
                    "eventId": event, "sourceArtboardId": artboard, "actions": [] })
        };
        let select =
            json!([{ "id": "e.select", "name": "select" }, { "id": "e.close", "name": "close" }]);
        let lowered = lower(select.clone(), listener("e.select", "card"));
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let screen = lowered
            .animation_trees
            .iter()
            .find(|t| t.artboard_id.as_deref() == Some("screen"))
            .unwrap();
        assert!(matches!(
            &screen.state_machines[0].listeners[0].listener_type,
            SceneMachineListenerType::NestedEvent { artboard_id, event_name, .. }
                if artboard_id == "card" && event_name == "select"
        ));
        for (events, listener, why) in [
            (select.clone(), listener("e.gone", "card"), "declares"),
            (
                select.clone(),
                listener("e.select", "elsewhere"),
                "declares",
            ),
            (
                json!([{ "id": "e.select" }]),
                listener("e.select", "card"),
                "no name",
            ),
            (
                json!([{ "id": "e.select", "name": "select" }, { "id": "e.again", "name": "select" }]),
                listener("e.select", "card"),
                "shares",
            ),
        ] {
            let lowered = lower(events, listener.clone());
            assert!(
                lowered
                    .diagnostics
                    .iter()
                    .any(|d| d.severity == "error" && d.message.contains(why)),
                "{listener}: {:?}",
                lowered.diagnostics
            );
        }
    }

    #[test]
    fn lowers_event_and_view_model_listeners_and_writes_without_deferred_compiler_keys() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.interaction", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "progress": { "type": "number", "propertyId": 7 },
                        "label": { "type": "string", "propertyId": 8, "defaultValue": "idle" },
                        "enabled": { "type": "boolean", "propertyId": 9, "defaultValue": false },
                        "tint": { "type": "color", "propertyId": 10, "defaultValue": 0 },
                        "poster": { "type": "image", "propertyId": 11 },
                        "status": {
                            "type": "enum", "propertyId": 12,
                            "enumValues": ["idle", "ready"], "defaultValue": "idle"
                        },
                        "submit": { "type": "trigger", "propertyId": 13, "defaultValue": 0 },
                        "selected": { "type": "list_index", "propertyId": 14, "defaultValue": 0 }
                    }
                }
            }),
            json!({
                "id": "vmi.interaction", "parentId": "vm.interaction", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": { "progress": 0 } }
            }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "3", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "view-tree", "parentId": "screen", "orderKey": "4", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "card", "parentId": "view-tree", "orderKey": "5", "kind": "view", "type": "view", "data": { "kind": "view", "view": { "type": "View", "systemId": "View" } } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "6", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "machine", "parentId": "tree", "orderKey": "7",
                "kind": "state_machine", "type": "state_machine",
                "data": {
                    "kind": "state_machine",
                    "events": [{ "id": "event.done", "name": "Done" }],
                    "listeners": [
                        {
                            "id": "listener.event", "targetObjectKey": "card",
                            "listenerType": "event", "eventId": "event.done", "actions": []
                        },
                        {
                            "id": "listener.progress", "targetObjectKey": "card",
                            "listenerType": "viewModel",
                            "source": { "viewModelPathIds": [101], "propertyId": 7 },
                            "actions": []
                        },
                        {
                            "id": "listener.click", "targetObjectKey": "card",
                            "listenerType": "click",
                            "actions": [
                                {
                                    "id": "action.progress", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 7 },
                                    "value": 0.75
                                },
                                {
                                    "id": "action.label", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 8 },
                                    "value": "ready"
                                },
                                {
                                    "id": "action.enabled", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 9 },
                                    "value": true
                                },
                                {
                                    "id": "action.tint", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 10 },
                                    "value": 4279383126u32
                                },
                                {
                                    "id": "action.poster", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 11 },
                                    "value": "image.alternate"
                                },
                                {
                                    "id": "action.status", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 12 },
                                    "value": "ready"
                                },
                                {
                                    "id": "action.submit", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 13 }
                                },
                                {
                                    "id": "action.selected", "type": "viewModelChange",
                                    "ref": { "viewModelPathIds": [101], "propertyId": 14 },
                                    "value": 4
                                }
                            ]
                        }
                    ]
                }
            }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "8", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "a", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "b", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let listeners = &lowered.animation_trees[0].state_machines[0].listeners;
        assert_eq!(
            listeners[0].listener_type,
            SceneMachineListenerType::Event {
                event_id: "event.done".into()
            }
        );
        let expected_source = SceneViewModelPropertyRef {
            view_model_node_id: "vm.interaction".into(),
            view_model_path_ids: vec![101],
            property_id: 7,
            kind: SceneViewModelPropertyKind::Number,
        };
        assert_eq!(
            listeners[1].listener_type,
            SceneMachineListenerType::ViewModel {
                source: expected_source.clone()
            }
        );
        assert_eq!(
            listeners[2].actions,
            vec![
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.progress".into(),
                    source: expected_source,
                    value: SceneViewModelChangeValue::Number(0.75),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.label".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 8,
                        kind: SceneViewModelPropertyKind::String,
                    },
                    value: SceneViewModelChangeValue::String("ready".into()),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.enabled".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 9,
                        kind: SceneViewModelPropertyKind::Boolean,
                    },
                    value: SceneViewModelChangeValue::Boolean(true),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.tint".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 10,
                        kind: SceneViewModelPropertyKind::Color,
                    },
                    value: SceneViewModelChangeValue::Color(0xff12_3456),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.poster".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 11,
                        kind: SceneViewModelPropertyKind::Image,
                    },
                    value: SceneViewModelChangeValue::ImageAsset("image.alternate".into()),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.status".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 12,
                        kind: SceneViewModelPropertyKind::Enum,
                    },
                    value: SceneViewModelChangeValue::Enum(1),
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.submit".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 13,
                        kind: SceneViewModelPropertyKind::Trigger,
                    },
                    value: SceneViewModelChangeValue::Trigger,
                    guard: None,
                },
                SceneMachineListenerAction::ViewModelChange {
                    action_id: "action.selected".into(),
                    source: SceneViewModelPropertyRef {
                        view_model_node_id: "vm.interaction".into(),
                        view_model_path_ids: vec![101],
                        property_id: 14,
                        kind: SceneViewModelPropertyKind::ListIndex,
                    },
                    value: SceneViewModelChangeValue::ListIndex(4),
                    guard: None,
                },
            ]
        );

        let graph = animation_graph_state_machine_values(&lowered.animation_trees);
        assert_eq!(
            graph[0]["listeners"][0]["eventObjectKey"],
            json!("event/event.done")
        );
        assert_eq!(
            graph[0]["listeners"][1]["source"],
            json!({ "viewModelPathIds": [101], "propertyId": 7 })
        );
        assert_eq!(
            graph[0]["listeners"][2]["actions"][0]["ref"],
            json!({ "viewModelPathIds": [101], "propertyId": 7 })
        );
        assert_eq!(
            graph[0]["listeners"][2]["actions"]
                .as_array()
                .expect("compatibility actions")
                .iter()
                .map(|action| action["type"].as_str().expect("action type"))
                .collect::<Vec<_>>(),
            vec!["viewModelChange"; 8],
        );
    }

    /// L1 (UNIV-5820): a hold lowers only as the runtime reads one (LM:87):
    /// a transition from a state to itself, on no Any, Entry or Exit state,
    /// with no exit time and at least one condition. Each refused shape
    /// gives `animation.transition.invalid_hold` with its own rule's words;
    /// a valid hold lowers with `hold` set and writes `"hold": true` into
    /// the graph JSON, and a transition without one writes no `hold` key.
    #[test]
    fn a_hold_lowers_only_to_its_own_state_with_a_condition_and_no_exit_time() {
        let lower_with = |transition: Value| {
            let mut nodes = vec![
                json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
                json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
                json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
                json!({ "id": "animation.grow", "parentId": "screen::animation_tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60 } }),
                json!({
                    "id": "machine", "parentId": "screen::animation_tree", "orderKey": "4",
                    "kind": "state_machine", "type": "state_machine",
                    "data": {
                        "kind": "state_machine", "events": [], "listeners": [],
                        "inputs": [{ "id": "input.step", "name": "Step", "type": "number" }]
                    }
                }),
                json!({ "id": "layer", "parentId": "machine", "orderKey": "5", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
                json!({ "id": "state.entry", "parentId": "layer", "orderKey": "6", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
                json!({ "id": "state.any", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
                json!({ "id": "state.exit", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
                json!({ "id": "state.grow", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "animation", "animationId": "animation.grow" } }),
                json!({ "id": "state.rest", "parentId": "layer", "orderKey": "10", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "animation" } }),
                json!({ "id": "transition.entry", "parentId": "layer", "orderKey": "11", "kind": "state_transition", "type": "state_transition", "data": { "kind": "state_transition", "fromStateId": "state.entry", "toStateId": "state.grow", "conditions": [], "mix": 0 } }),
            ];
            let mut data = json!({ "kind": "state_transition", "mix": 0 });
            for (key, value) in transition.as_object().expect("the transition's fields") {
                data[key] = value.clone();
            }
            nodes.push(json!({ "id": "transition.under-test", "parentId": "layer", "orderKey": "12", "kind": "state_transition", "type": "state_transition", "data": data }));
            let source = DocumentSource {
                project_data: None,
                design_system: DesignSystemSource::default(),
                rows: nodes.iter().map(row).collect(),
            };
            lower_document_animations(&source)
        };
        let step = json!([{ "kind": "input", "inputId": "input.step", "comparator": "eq", "value": 1 }]);
        let transition_json = |lowered: &SceneAnimationLowering| {
            animation_graph_state_machine_values(&lowered.animation_trees)[0]["layers"][0]["transitions"]
                .as_array()
                .expect("the layer's transitions")
                .iter()
                .find(|transition| transition["id"] == "transition.under-test")
                .cloned()
                .expect("the transition under test reaches the graph JSON")
        };
        let lowered_transition = |lowered: &SceneAnimationLowering| {
            lowered.animation_trees[0].state_machines[0].layers[0]
                .transitions
                .iter()
                .find(|transition| transition.node_id == "transition.under-test")
                .cloned()
                .expect("the transition under test lowers")
        };

        // The positive control: a transition without a hold writes no
        // `hold` key, and a valid hold lowers with it.
        let plain = lower_with(json!({ "fromStateId": "state.grow", "toStateId": "state.rest", "conditions": step }));
        assert!(plain.diagnostics.is_empty(), "{:?}", plain.diagnostics);
        assert!(!lowered_transition(&plain).hold);
        assert_eq!(transition_json(&plain).get("hold"), None, "a transition without a hold writes no hold key");
        let held = lower_with(json!({ "fromStateId": "state.grow", "toStateId": "state.grow", "conditions": step, "hold": true }));
        assert!(held.diagnostics.is_empty(), "a valid hold lowers cleanly: {:?}", held.diagnostics);
        assert!(lowered_transition(&held).hold, "a valid hold lowers with hold set");
        assert_eq!(transition_json(&held)["hold"], json!(true), "a valid hold writes \"hold\": true");

        // Each refused shape, with its own rule's words (LM:87).
        let mut wrong = Vec::new();
        for (case, transition, rule) in [
            ("to another state", json!({ "fromStateId": "state.grow", "toStateId": "state.rest", "conditions": step, "hold": true }), "a hold goes from a state to itself"),
            ("from Entry", json!({ "fromStateId": "state.entry", "toStateId": "state.entry", "conditions": step, "hold": true }), "a hold sits on no Any, Entry or Exit state"),
            ("from Any", json!({ "fromStateId": "state.any", "toStateId": "state.any", "conditions": step, "hold": true }), "a hold sits on no Any, Entry or Exit state"),
            ("from Exit", json!({ "fromStateId": "state.exit", "toStateId": "state.exit", "conditions": step, "hold": true }), "a hold sits on no Any, Entry or Exit state"),
            ("with exit time", json!({ "fromStateId": "state.grow", "toStateId": "state.grow", "conditions": step, "hold": true, "exitTime": 0.5, "exitTimeMode": "normalized", "enableExitTime": true }), "a hold enables no exit time"),
            ("with no condition", json!({ "fromStateId": "state.grow", "toStateId": "state.grow", "conditions": [], "hold": true }), "a hold has at least one condition"),
        ] {
            let lowered = lower_with(transition);
            let refused: Vec<_> = lowered
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "animation.transition.invalid_hold")
                .collect();
            match refused[..] {
                [diagnostic] if diagnostic.severity == "error"
                    && diagnostic.node_id == "transition.under-test"
                    && diagnostic.message.contains(rule) => {}
                _ => wrong.push(format!("{case}: want one animation.transition.invalid_hold error saying \"{rule}\", got {:?}", lowered.diagnostics)),
            }
        }
        assert!(wrong.is_empty(), "a hold the runtime would refuse lowers: {wrong:#?}");
    }

    #[test]
    fn lowers_number_input_and_every_rive_number_comparator_without_deferred_diagnostics() {
        let machine = json!({
            "id": "machine", "kind": "state_machine", "type": "state_machine",
            "data": {
                "kind": "state_machine",
                "inputs": [{
                    "id": "input.amount", "name": "Amount", "type": "number",
                    "defaultValue": 0.25
                }]
            }
        });
        let transition = json!({
            "id": "transition", "kind": "state_transition", "type": "state_transition",
            "data": {
                "kind": "state_transition",
                "conditions": [
                    { "kind": "input", "inputId": "input.amount", "comparator": "eq", "value": 1 },
                    { "kind": "input", "inputId": "input.amount", "comparator": "neq", "value": 2 },
                    { "kind": "input", "inputId": "input.amount", "comparator": "lte", "value": 3 },
                    { "kind": "input", "inputId": "input.amount", "comparator": "gte", "value": 4 },
                    { "kind": "input", "inputId": "input.amount", "comparator": "lt", "value": 5 },
                    { "kind": "input", "inputId": "input.amount", "comparator": "gt", "value": 6 }
                ]
            }
        });
        let mut semantic_ids = HashSet::new();
        let mut diagnostics = Vec::new();
        let inputs = lower_machine_inputs(&row(&machine), &mut semantic_ids, &mut diagnostics);
        let kinds = HashMap::from([("input.amount".to_string(), "number")]);
        let conditions =
            lower_transition_conditions(&row(&transition), &kinds, &[], &mut diagnostics);

        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            inputs,
            vec![SceneStateMachineInput::Number {
                input_id: "input.amount".into(),
                name: "Amount".into(),
                default_value: 0.25,
            }]
        );
        assert_eq!(
            conditions,
            vec![
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Eq,
                    value: 1.0,
                },
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Neq,
                    value: 2.0,
                },
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Lte,
                    value: 3.0,
                },
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Gte,
                    value: 4.0,
                },
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Lt,
                    value: 5.0,
                },
                SceneStateTransitionCondition::Number {
                    input_id: "input.amount".into(),
                    comparator: SceneNumberComparator::Gt,
                    value: 6.0,
                },
            ]
        );
        assert_eq!(
            conditions
                .iter()
                .map(animation_graph_transition_condition_value)
                .map(|value| value["comparator"].as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            ["eq", "neq", "lte", "gte", "lt", "gt"],
        );
    }

    #[test]
    fn two_bound_properties_survive_transition_lowering() {
        let expected = json!({
            "kind": "bindableProperty",
            "ref": { "viewModelPathIds": [101], "propertyId": 7 },
            "comparator": "eq",
            "valueFrom": { "ref": { "viewModelPathIds": [101], "propertyId": 8 } }
        });
        let transition = json!({
            "id": "transition.select", "kind": "state_transition", "type": "state_transition",
            "data": { "kind": "state_transition", "conditions": [expected.clone()] }
        });
        let view_models = vec![SceneViewModel {
            node_id: "vm.runtime".into(),
            name: "Runtime".into(),
            view_model_path_id: 101,
            string_properties: vec![
                SceneViewModelStringProperty {
                    name: "chosen".into(),
                    property_id: 7,
                    default_value: "".into(),
                },
                SceneViewModelStringProperty {
                    name: "value".into(),
                    property_id: 8,
                    default_value: "".into(),
                },
            ],
            ..Default::default()
        }];
        let mut diagnostics = Vec::new();
        let conditions = lower_transition_conditions(
            &row(&transition),
            &HashMap::new(),
            &view_models,
            &mut diagnostics,
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(conditions.len(), 1);
        assert_eq!(
            animation_graph_transition_condition_value(&conditions[0]),
            expected
        );
    }

    #[test]
    fn lowers_bindable_string_inequality_for_changed_selection() {
        let transition = json!({
            "id": "transition.deselect", "kind": "state_transition", "type": "state_transition",
            "data": {
                "kind": "state_transition",
                "conditions": [{
                    "kind": "bindableProperty",
                    "ref": { "viewModelPathIds": [101], "propertyId": 7 },
                    "comparator": "neq",
                    "value": "Reading"
                }]
            }
        });
        let view_models = vec![SceneViewModel {
            node_id: "vm.runtime".into(),
            name: "Runtime".into(),
            view_model_path_id: 101,
            string_properties: vec![SceneViewModelStringProperty {
                name: "vars.Choice.selected".into(),
                property_id: 7,
                default_value: "".into(),
            }],
            ..Default::default()
        }];
        let mut diagnostics = Vec::new();
        let conditions = lower_transition_conditions(
            &row(&transition),
            &HashMap::new(),
            &view_models,
            &mut diagnostics,
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(conditions.len(), 1);
        assert_eq!(
            animation_graph_transition_condition_value(&conditions[0]),
            json!({
                "kind": "viewModel", "viewModelPathIds": [101], "propertyId": 7,
                "comparator": "neq", "value": "Reading"
            }),
        );
    }

    #[test]
    fn lowers_bindable_string_equality_for_screen_lifecycle_without_deferred_diagnostics() {
        let transition = json!({
            "id": "transition.lifecycle", "kind": "state_transition", "type": "state_transition",
            "data": {
                "kind": "state_transition",
                "conditions": [{
                    "kind": "bindableProperty",
                    "ref": { "viewModelPathIds": [101], "propertyId": 7 },
                    "comparator": "eq",
                    "value": "entering"
                }]
            }
        });
        let view_models = vec![SceneViewModel {
            node_id: "vm.runtime".into(),
            name: "Runtime".into(),
            view_model_path_id: 101,
            string_properties: vec![SceneViewModelStringProperty {
                name: "screen.phase".into(),
                property_id: 7,
                default_value: "hidden".into(),
            }],
            ..Default::default()
        }];
        let mut diagnostics = Vec::new();
        let conditions = lower_transition_conditions(
            &row(&transition),
            &HashMap::new(),
            &view_models,
            &mut diagnostics,
        );

        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            conditions,
            vec![SceneStateTransitionCondition::ViewModelStringComparison {
                view_model_path_ids: vec![101],
                property_id: 7,
                comparator: SceneEqualityComparator::Eq,
                value: "entering".into(),
            }]
        );
        assert_eq!(
            animation_graph_transition_condition_value(&conditions[0]),
            json!({
                "kind": "viewModel",
                "viewModelPathIds": [101],
                "propertyId": 7,
                "comparator": "eq",
                "value": "entering"
            })
        );
    }

    #[test]
    fn lowers_bindable_boolean_equality_for_reduced_motion_without_deferred_diagnostics() {
        let transition = json!({
            "id": "transition.lifecycle", "kind": "state_transition", "type": "state_transition",
            "data": {
                "kind": "state_transition",
                "conditions": [{
                    "kind": "bindableProperty",
                    "ref": { "viewModelPathIds": [101], "propertyId": 8 },
                    "comparator": "eq",
                    "value": false
                }]
            }
        });
        let view_models = vec![SceneViewModel {
            node_id: "vm.runtime".into(),
            name: "Runtime".into(),
            view_model_path_id: 101,
            boolean_properties: vec![SceneViewModelBooleanProperty {
                name: "env.reduceMotion".into(),
                property_id: 8,
                default_value: false,
            }],
            ..Default::default()
        }];
        let mut diagnostics = Vec::new();
        let conditions = lower_transition_conditions(
            &row(&transition),
            &HashMap::new(),
            &view_models,
            &mut diagnostics,
        );

        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            conditions,
            vec![SceneStateTransitionCondition::ViewModelBooleanEquals {
                view_model_path_ids: vec![101],
                property_id: 8,
                value: false,
            }]
        );
        assert_eq!(
            animation_graph_transition_condition_value(&conditions[0]),
            json!({
                "kind": "viewModel",
                "viewModelPathIds": [101],
                "propertyId": 8,
                "comparator": "eq",
                "value": false
            })
        );
    }

    #[test]
    fn lowers_nested_bindable_enum_equality_for_screen_lifecycle() {
        let transition = json!({
            "id": "transition.lifecycle", "kind": "state_transition", "type": "state_transition",
            "data": {
                "kind": "state_transition",
                "conditions": [{
                    "kind": "bindableProperty",
                    "ref": { "viewModelPathIds": [0, 20], "propertyId": 21 },
                    "comparator": "eq",
                    "value": "entering"
                }]
            }
        });
        let screen_model = SceneViewModel {
            node_id: "vm.runtime::screen".into(),
            name: "Runtime.screen".into(),
            view_model_path_id: 202,
            enum_properties: vec![SceneViewModelEnumProperty {
                name: "phase".into(),
                property_id: 21,
                values: vec![
                    "hidden".into(),
                    "entering".into(),
                    "active".into(),
                    "exiting".into(),
                ],
                default_value: 0,
            }],
            ..Default::default()
        };
        let root_model = SceneViewModel {
            node_id: "vm.runtime".into(),
            name: "Runtime".into(),
            view_model_path_id: 0,
            child_properties: vec![SceneViewModelChildProperty {
                name: "screen".into(),
                property_id: 20,
                child_view_model_node_id: screen_model.node_id.clone(),
            }],
            ..Default::default()
        };
        let mut diagnostics = Vec::new();
        let conditions = lower_transition_conditions(
            &row(&transition),
            &HashMap::new(),
            &[root_model, screen_model],
            &mut diagnostics,
        );

        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            conditions,
            vec![SceneStateTransitionCondition::ViewModelEnumEquals {
                property_id: 21,
                view_model_path_ids: vec![0, 20],
                value: 1,
            }]
        );
    }

    #[test]
    fn blend_state_kind_is_retained_without_masquerading_as_a_required_exit_state() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "3", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine" } }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "4", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "5", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "6", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({ "id": "blend", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "blendDirect" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert!(matches!(
            lowered.animation_trees[0].state_machines[0].layers[0].states[3],
            SceneLayerState::BlendDirect { .. }
        ));
    }

    #[test]
    fn lowers_blend_states_and_children_through_the_document_shaped_seam() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.idle", "parentId": "tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 1 } }),
            json!({ "id": "animation.active", "parentId": "tree", "orderKey": "4", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 1 } }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "5", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine", "inputs": [{ "id": "input.amount", "name": "Amount", "type": "number", "defaultValue": 0.5 }] } }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "6", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({ "id": "blend.1d", "parentId": "layer", "orderKey": "a", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "blend1D", "value": { "kind": "stateMachineInput", "inputId": "input.amount" } } }),
            json!({ "id": "blend.1d.active", "parentId": "blend.1d", "orderKey": "b", "kind": "blend_animation", "type": "blend_animation", "data": { "kind": "blend_animation", "animationId": "animation.active", "value": 1 } }),
            json!({ "id": "blend.1d.idle", "parentId": "blend.1d", "orderKey": "c", "kind": "blend_animation", "type": "blend_animation", "data": { "kind": "blend_animation", "animationId": "animation.idle", "value": 0 } }),
            json!({ "id": "blend.direct", "parentId": "layer", "orderKey": "d", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "blendDirect" } }),
            json!({ "id": "blend.direct.active", "parentId": "blend.direct", "orderKey": "e", "kind": "blend_animation", "type": "blend_animation", "data": { "kind": "blend_animation", "animationId": "animation.active", "mix": { "kind": "literal", "value": 25 } } }),
            json!({ "id": "transition.entry", "parentId": "layer", "orderKey": "f", "kind": "state_transition", "type": "state_transition", "data": { "kind": "state_transition", "fromStateId": "entry", "toStateId": "blend.1d", "mix": 150, "mixTimeMode": "milliseconds", "exitTime": 250, "exitTimeMode": "milliseconds", "enableExitTime": false } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let states = &lowered.animation_trees[0].state_machines[0].layers[0].states;
        let SceneLayerState::Blend1D {
            value, animations, ..
        } = &states[3]
        else {
            panic!("typed Blend1D state")
        };
        assert_eq!(
            value,
            &SceneBlendValueSource::StateMachineInput {
                input_id: "input.amount".into()
            }
        );
        assert_eq!(
            animations
                .iter()
                .map(|animation| (animation.node_id.as_str(), animation.value))
                .collect::<Vec<_>>(),
            vec![("blend.1d.idle", 0.0), ("blend.1d.active", 1.0)]
        );
        let SceneLayerState::BlendDirect { animations, .. } = &states[4] else {
            panic!("typed BlendDirect state")
        };
        assert_eq!(animations[0].mix, SceneBlendValueSource::Literal(25.0));

        let graph = animation_graph_state_machine_values(&lowered.animation_trees);
        assert_eq!(graph[0]["layers"][0]["states"][3]["type"], "blend1D");
        assert_eq!(
            graph[0]["layers"][0]["states"][3]["animations"][0]["id"],
            "blend.1d.idle"
        );
        assert_eq!(graph[0]["layers"][0]["states"][4]["type"], "blendDirect");
        assert_eq!(
            graph[0]["layers"][0]["transitions"][0]["mixTimeMode"],
            "milliseconds"
        );
        assert_eq!(graph[0]["layers"][0]["transitions"][0]["exitTime"], 0.25);
        assert_eq!(
            graph[0]["layers"][0]["transitions"][0]["exitTimeMode"], "seconds",
            "the compiler graph owns seconds while ProjectDO and retained mounting own milliseconds",
        );
    }

    #[test]
    fn diagnoses_malformed_projectdo_animation_addresses_at_durable_paths() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.bad", "parentId": "screen::animation_tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60 } }),
            json!({ "id": "track.bad", "parentId": "animation.bad", "orderKey": "4", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": 42 } }),
            json!({ "id": "property.bad", "parentId": "track.bad", "orderKey": "5", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": "18", "valueType": "number" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert_eq!(
            lowered
                .animation_diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.target.invalid",
                    "track.bad",
                    "$.document.nodes[track.bad].data.objectKey",
                ),
                (
                    "animation.property.invalid",
                    "property.bad",
                    "$.document.nodes[property.bad].data.propertyKey",
                ),
            ]
        );
        assert!(
            lowered
                .animation_diagnostics
                .iter()
                .all(|diagnostic| diagnostic.severity == "error")
        );
    }

    #[test]
    fn diagnoses_missing_malformed_and_non_f32_timeline_numbers_and_values() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.bad_numbers", "parentId": "screen::animation_tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": "sixty" } }),
            json!({ "id": "track.card", "parentId": "animation.bad_numbers", "orderKey": "4", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": "view_shape/card" } }),
            json!({ "id": "property.card.opacity", "parentId": "track.card", "orderKey": "5", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": 18, "valueType": "number" } }),
            json!({ "id": "key.card.opacity.huge", "parentId": "property.card.opacity", "orderKey": "6", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "frame": 1e100, "valueType": "number", "value": 1e100 } }),
            json!({ "id": "key.card.opacity.missing", "parentId": "property.card.opacity", "orderKey": "7", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "valueType": "number" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert_eq!(
            lowered
                .animation_diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.timeline.invalid_fps",
                    "animation.bad_numbers",
                    "$.document.nodes[animation.bad_numbers].data.fps",
                ),
                (
                    "animation.timeline.invalid_duration",
                    "animation.bad_numbers",
                    "$.document.nodes[animation.bad_numbers].data.duration",
                ),
                (
                    "animation.key_frame.invalid_frame",
                    "key.card.opacity.huge",
                    "$.document.nodes[key.card.opacity.huge].data.frame",
                ),
                (
                    "animation.key_frame.invalid_value",
                    "key.card.opacity.huge",
                    "$.document.nodes[key.card.opacity.huge].data.value",
                ),
                (
                    "animation.key_frame.invalid_frame",
                    "key.card.opacity.missing",
                    "$.document.nodes[key.card.opacity.missing].data.frame",
                ),
                (
                    "animation.key_frame.invalid_value",
                    "key.card.opacity.missing",
                    "$.document.nodes[key.card.opacity.missing].data.value",
                ),
            ]
        );
    }

    #[test]
    fn diagnoses_malformed_optional_timeline_metadata_instead_of_defaulting_it() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "animation.bad_metadata",
                "parentId": "screen::animation_tree",
                "orderKey": "3",
                "kind": "linear_animation",
                "type": "linear_animation",
                "data": {
                    "kind": "linear_animation",
                    "fps": 60,
                    "duration": 60,
                    "speed": "fast",
                    "loopValue": -1,
                    "enableWorkArea": 1,
                    "workStart": 1e100,
                    "workEnd": "sixty",
                    "quantize": "yes"
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert_eq!(
            lowered
                .animation_diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            vec![
                "animation.timeline.invalid_speed",
                "animation.timeline.invalid_loop_value",
                "animation.timeline.invalid_enable_work_area",
                "animation.timeline.invalid_work_start",
                "animation.timeline.invalid_work_end",
                "animation.timeline.invalid_quantize",
            ]
        );
    }

    #[test]
    fn diagnoses_invalid_discriminants_containers_and_interpolation_at_durable_paths() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.bad", "parentId": "screen::animation_tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60, "keyedObjects": {} } }),
            json!({ "id": "track.bad", "parentId": "animation.bad", "orderKey": "4", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": "view_shape/card", "keyedProperties": "not-an-array" } }),
            json!({ "id": "property.bad", "parentId": "track.bad", "orderKey": "5", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": 18, "valueType": "float", "mixBehavior": 7, "keyFrames": {} } }),
            json!({ "id": "frame.bad", "parentId": "property.bad", "orderKey": "6", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "frame": 0, "valueType": 42, "value": 0, "interpolation": "linear" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert_eq!(
            lowered
                .animation_diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.container.invalid",
                    "$.document.nodes[animation.bad].data.keyedObjects",
                ),
                (
                    "animation.container.invalid",
                    "$.document.nodes[track.bad].data.keyedProperties",
                ),
                (
                    "animation.property.invalid_value_type",
                    "$.document.nodes[property.bad].data.valueType",
                ),
                (
                    "animation.property.invalid_mix_behavior",
                    "$.document.nodes[property.bad].data.mixBehavior",
                ),
                (
                    "animation.container.invalid",
                    "$.document.nodes[property.bad].data.keyFrames",
                ),
                (
                    "animation.property.invalid_value_type",
                    "$.document.nodes[frame.bad].data.valueType",
                ),
                (
                    "animation.key_frame.invalid_interpolation",
                    "$.document.nodes[frame.bad].data.interpolation",
                ),
            ],
        );
    }

    #[test]
    fn compatibility_strings_and_embedded_ids_are_preserved_literally() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "animation.literal", "parentId": "screen::animation_tree", "orderKey": "3",
                "kind": "linear_animation", "type": "linear_animation",
                "data": {
                    "kind": "linear_animation", "fps": 60, "duration": 60,
                    "keyedObjects": [{
                        "id": " target ", "objectKey": " view_shape/card ",
                        "keyedProperties": [{
                            "id": " property ", "propertyKey": 18,
                            "valueType": "number", "mixBehavior": "interpolate",
                            "keyFrames": [{
                                "id": " frame ", "frame": 0, "valueType": "number",
                                "value": 1, "interpolation": { "type": "linear" }
                            }]
                        }]
                    }]
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.is_empty());
        let track = &lowered.animation_trees[0].linear_animations[0].tracks[0];
        assert_eq!(track.node_id, " target ");
        assert_eq!(
            track.target,
            SceneAnimationTarget::Compatibility {
                object_key: " view_shape/card ".to_string(),
            }
        );
        assert_eq!(track.properties[0].node_id, " property ");
        assert_eq!(track.properties[0].key_frames[0].node_id, " frame ");
    }

    #[test]
    fn diagnoses_animation_tree_parent_cycles_in_shared_lowering() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen::animation_tree", "parentId": "wrapper.a", "orderKey": "1", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "wrapper.a", "parentId": "wrapper.b", "orderKey": "2", "kind": "unknown", "type": "unknown", "data": {} }),
            json!({ "id": "wrapper.b", "parentId": "wrapper.a", "orderKey": "3", "kind": "unknown", "type": "unknown", "data": {} }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(lowered.animation_trees[0].artboard_id, None);
        assert_eq!(
            lowered.diagnostics,
            vec![
                SceneAnimationLoweringDiagnostic {
                    code: "animation.node.invalid_parent".to_string(),
                    severity: "error".to_string(),
                    node_id: "screen::animation_tree".to_string(),
                    path: "$.document.nodes[screen::animation_tree].parentId".to_string(),
                    message: "Animation row kind 'animation_tree' must be parented by artboard or root or view; found 'unknown'."
                        .to_string(),
                },
                SceneAnimationLoweringDiagnostic {
                    code: "animation.tree.ancestry_cycle".to_string(),
                    severity: "error".to_string(),
                    node_id: "screen::animation_tree".to_string(),
                    path: "$.document.nodes[screen::animation_tree].parentId".to_string(),
                    message:
                        "Animation-tree ancestry contains a parent cycle through node 'wrapper.a'."
                            .to_string(),
                },
            ]
        );
    }

    #[test]
    fn inventories_orphaned_and_misparented_animation_primitives() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.orphan", "parentId": "missing", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60 } }),
            json!({ "id": "track.misparented", "parentId": "screen::animation_tree", "orderKey": "4", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": "view_shape/card" } }),
            json!({ "id": "property.orphan", "orderKey": "5", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": 18 } }),
            json!({ "id": "frame.misparented", "parentId": "screen::animation_tree", "orderKey": "6", "kind": "key_frame", "type": "key_frame", "data": { "kind": "key_frame", "frame": 0, "value": 0 } }),
            json!({ "id": "layer.orphan", "parentId": "missing.machine", "orderKey": "8", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.animation_trees[0].linear_animations.is_empty());
        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.severity.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.node.invalid_parent",
                    "animation.orphan",
                    "$.document.nodes[animation.orphan].parentId",
                    "error",
                ),
                (
                    "animation.node.invalid_parent",
                    "track.misparented",
                    "$.document.nodes[track.misparented].parentId",
                    "error",
                ),
                (
                    "animation.node.invalid_parent",
                    "property.orphan",
                    "$.document.nodes[property.orphan].parentId",
                    "error",
                ),
                (
                    "animation.node.invalid_parent",
                    "frame.misparented",
                    "$.document.nodes[frame.misparented].parentId",
                    "error",
                ),
                (
                    "animation.node.invalid_parent",
                    "layer.orphan",
                    "$.document.nodes[layer.orphan].parentId",
                    "error",
                ),
            ]
        );
    }

    #[test]
    fn diagnoses_misnested_and_duplicate_animation_trees() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree.first", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "tree.second", "parentId": "screen", "orderKey": "3", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "screen::view_tree", "parentId": "screen", "orderKey": "4", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "tree.misnested", "parentId": "screen::view_tree", "orderKey": "5", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.severity.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                ("animation.tree.duplicate", "tree.second", "error"),
                ("animation.node.invalid_parent", "tree.misnested", "error"),
            ]
        );
    }

    #[test]
    fn inventories_deferred_animation_families_and_legacy_tree_binds() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation", "parentId": "tree", "orderKey": "3", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60 } }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "6", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine", "layers": [{}] } }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "7", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "state", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state" } }),
            json!({ "id": "transition", "parentId": "layer", "orderKey": "9", "kind": "state_transition", "type": "state_transition", "data": { "kind": "state_transition" } }),
            json!({ "id": "blend", "parentId": "state", "orderKey": "a", "kind": "blend_animation", "type": "blend_animation", "data": { "kind": "blend_animation" } }),
            json!({ "id": "bind", "parentId": "tree", "orderKey": "b", "kind": "data_bind", "type": "data_bind", "data": { "kind": "data_bind" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(lowered.animation_trees[0].linear_animations.len(), 1);
        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.severity.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                ("animation.family.deferred", "machine", "warning"),
                ("animation.family.deferred", "bind", "warning"),
            ]
        );
    }

    #[test]
    fn empty_child_and_embedded_property_tracks_are_inert() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "animation.embedded", "parentId": "tree", "orderKey": "3",
                "kind": "linear_animation", "type": "linear_animation",
                "data": {
                    "kind": "linear_animation", "fps": 60, "duration": 60,
                    "keyedObjects": [{
                        "id": "target.embedded", "objectKey": "view_shape/card",
                        "keyedProperties": [{
                            "id": "property.embedded", "propertyKey": 18,
                            "valueType": "number", "mixBehavior": "interpolate",
                            "keyFrames": []
                        }]
                    }]
                }
            }),
            json!({ "id": "animation.child", "parentId": "tree", "orderKey": "4", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60 } }),
            json!({ "id": "target.child", "parentId": "animation.child", "orderKey": "5", "kind": "keyed_object", "type": "keyed_object", "data": { "kind": "keyed_object", "objectKey": "view_shape/card" } }),
            json!({ "id": "property.child", "parentId": "target.child", "orderKey": "6", "kind": "keyed_property", "type": "keyed_property", "data": { "kind": "keyed_property", "propertyKey": 18, "valueType": "number", "mixBehavior": "interpolate" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let animations = lowered.animation_trees.iter()
            .flat_map(|tree| &tree.linear_animations).collect::<Vec<_>>();
        assert_eq!(animations.len(), 2);
        assert!(animations.iter().all(|animation| animation.tracks.is_empty()));
    }

    #[test]
    fn inventories_global_retained_misparented_and_orphaned_data_binds() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "view-tree", "parentId": "screen", "orderKey": "3", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "bind.global", "parentId": "root", "orderKey": "4", "kind": "data_bind", "type": "data_bind", "data": { "kind": "data_bind" } }),
            json!({ "id": "bind.deferred", "parentId": "tree", "orderKey": "5", "kind": "data_bind", "type": "data_bind", "data": { "kind": "data_bind" } }),
            json!({ "id": "bind.misparented", "parentId": "view-tree", "orderKey": "6", "kind": "data_bind", "type": "data_bind", "data": { "kind": "data_bind" } }),
            json!({ "id": "bind.orphaned", "parentId": "missing", "orderKey": "7", "kind": "data_bind", "type": "data_bind", "data": { "kind": "data_bind" } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.severity.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                ("animation.node.invalid_parent", "bind.global", "error",),
                ("animation.node.invalid_parent", "bind.misparented", "error",),
                ("animation.node.invalid_parent", "bind.orphaned", "error",),
                ("animation.family.deferred", "bind.deferred", "warning"),
            ]
        );
    }

    #[test]
    fn rejects_root_owned_data_binds_in_durable_view_model_documents() {
        let mut nodes = transition_duration_bind_nodes(vec![(
            "bind.root-owned",
            "b",
            json!({
                "kind": "data_bind",
                "source": { "viewModelPathIds": [101], "propertyId": 7 },
                "target": { "kind": "transitionDuration", "transitionId": "transition" },
                "direction": "toTarget"
            }),
        )]);
        nodes
            .iter_mut()
            .find(|node| node["id"] == "bind.root-owned")
            .expect("root-owned bind fixture")["parentId"] = json!("root");
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.diagnostics,
            vec![SceneAnimationLoweringDiagnostic {
                code: "animation.node.invalid_parent".to_string(),
                severity: "error".to_string(),
                node_id: "bind.root-owned".to_string(),
                path: "$.document.nodes[bind.root-owned].parentId".to_string(),
                message: "Animation row kind 'data_bind' must be parented by animation_tree; found 'root'.".to_string(),
            }]
        );
        assert!(lowered.animation_trees[0].data_binds.is_empty());
    }

    #[test]
    fn rejects_root_owned_data_binds_without_durable_view_models() {
        let nodes = [
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "bind.root-owned", "parentId": "root", "orderKey": "1",
                "kind": "data_bind", "type": "data_bind",
                "data": { "kind": "data_bind" }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.diagnostics,
            vec![SceneAnimationLoweringDiagnostic {
                code: "animation.node.invalid_parent".to_string(),
                severity: "error".to_string(),
                node_id: "bind.root-owned".to_string(),
                path: "$.document.nodes[bind.root-owned].parentId".to_string(),
                message: "Animation row kind 'data_bind' must be parented by animation_tree; found 'root'.".to_string(),
            }]
        );
    }

    #[test]
    fn rejects_legacy_project_data_view_models_without_durable_rows() {
        let project_data = json!({
            "viewModels": [{
                "id": "vm.legacy",
                "viewModelPathId": 101,
                "properties": {}
            }]
        });
        let nodes = [json!({
            "id": "root", "orderKey": "0", "kind": "root", "type": "root",
            "data": { "kind": "root" }
        })];
        let source = DocumentSource {
            project_data: Some(&project_data),
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.diagnostics,
            vec![SceneAnimationLoweringDiagnostic {
                code: "animation.viewmodel.legacy_project_data".to_string(),
                severity: "error".to_string(),
                node_id: "root".to_string(),
                path: "$.project.data.viewModels".to_string(),
                message: "Executable ViewModels must be stored as durable view_model rows; project.data.viewModels is unsupported.".to_string(),
            }]
        );
        assert!(lowered.view_models.is_empty());
    }

    #[test]
    fn rejects_legacy_project_data_converters_without_durable_rows() {
        let project_data = json!({
            "converters": {
                "trim": { "type": "string_trim", "mode": "all" }
            }
        });
        let nodes = [json!({
            "id": "root", "orderKey": "0", "kind": "root", "type": "root",
            "data": { "kind": "root" }
        })];
        let source = DocumentSource {
            project_data: Some(&project_data),
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.diagnostics,
            vec![SceneAnimationLoweringDiagnostic {
                code: "projection.durable_converter.legacy_project_data".to_string(),
                severity: "error".to_string(),
                node_id: "root".to_string(),
                path: "$.project.data.converters".to_string(),
                message: "Executable converters must be stored as durable converter rows; project.data.converters is unsupported.".to_string(),
            }]
        );
        assert!(lowered.converters.is_empty());
    }

    #[test]
    fn rejects_mixed_legacy_project_data_and_durable_view_model_rows() {
        let project_data = json!({
            "viewModels": [{ "id": "vm.legacy" }],
            "viewModelInstances": [{ "instanceId": "vmi.legacy" }],
            "defaultViewModelsByArtboardId": {
                "legacy.screen": { "viewModelId": "vm.legacy", "instanceId": "vmi.legacy" }
            }
        });
        let nodes = [
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.motion", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": { "duration": { "type": "number", "propertyId": 7 } }
                }
            }),
            json!({
                "id": "vmi.motion", "parentId": "vm.motion", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": { "duration": 0 } }
            }),
            json!({
                "id": "screen", "parentId": "root", "orderKey": "3",
                "kind": "artboard", "type": "artboard",
                "data": {
                    "kind": "artboard",
                    "viewModelDefaults": { "viewModelId": "vm.motion", "instanceId": "vmi.motion" }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: Some(&project_data),
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.viewmodel.legacy_project_data",
                    "root",
                    "$.project.data.viewModels",
                    "Executable ViewModels must be stored as durable view_model rows; project.data.viewModels is unsupported.",
                ),
                (
                    "animation.viewmodel.legacy_project_data",
                    "root",
                    "$.project.data.viewModelInstances",
                    "Executable ViewModel instances must be stored as durable view_model_instance rows; project.data.viewModelInstances is unsupported.",
                ),
                (
                    "animation.viewmodel.legacy_project_data",
                    "root",
                    "$.project.data.defaultViewModelsByArtboardId",
                    "Artboard ViewModel defaults must be stored on durable artboard rows; project.data.defaultViewModelsByArtboardId is unsupported.",
                ),
            ]
        );
        assert_eq!(lowered.view_models[0].node_id, "vm.motion");
        assert_eq!(
            lowered.artboard_view_model_defaults[0].defaults,
            SceneArtboardViewModelDefaults {
                view_model_node_id: "vm.motion".to_string(),
                instance_node_id: "vmi.motion".to_string(),
            }
        );
    }

    #[test]
    fn diagnoses_duplicate_semantic_ids_inside_embedded_animation_records() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "animation", "parentId": "tree", "orderKey": "3",
                "kind": "linear_animation", "type": "linear_animation",
                "data": {
                    "kind": "linear_animation", "fps": 60, "duration": 60,
                    "keyedObjects": [{
                        "id": "duplicate", "objectKey": "view_shape/card",
                        "keyedProperties": [{
                            "id": "duplicate", "propertyKey": 18,
                            "valueType": "number", "mixBehavior": "interpolate",
                            "keyFrames": [{
                                "id": "frame", "frame": 0, "valueType": "number",
                                "value": 1, "interpolation": { "type": "linear" }
                            }]
                        }]
                    }]
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered.diagnostics,
            vec![SceneAnimationLoweringDiagnostic {
                code: "animation.schema.duplicate_id".to_string(),
                severity: "error".to_string(),
                node_id: "animation".to_string(),
                path: "$.document.nodes[animation].data.keyedObjects[0].keyedProperties[0].id"
                    .to_string(),
                message: "Animation graph id 'duplicate' is duplicated.".to_string(),
            }]
        );
    }

    #[test]
    fn lowers_durable_root_number_view_model_and_transition_duration_bind() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.motion", "parentId": "root", "orderKey": "1",
                "name": "Motion", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "duration": { "type": "number", "propertyId": 7 }
                    }
                }
            }),
            json!({
                "id": "vmi.motion.default", "parentId": "vm.motion", "orderKey": "2",
                "name": "Default motion", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "viewModelId": "ignored-redundant-model-id",
                    "instanceId": "ignored-redundant-instance-id",
                    "values": { "duration": 0 }
                }
            }),
            json!({
                "id": "screen", "parentId": "root", "orderKey": "3",
                "kind": "artboard", "type": "artboard",
                "data": {
                    "kind": "artboard",
                    "viewModelDefaults": {
                        "viewModelId": "vm.motion",
                        "instanceId": "vmi.motion.default"
                    }
                }
            }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "4", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "5", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine" } }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "6", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "7", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({
                "id": "transition", "parentId": "layer", "orderKey": "a",
                "kind": "state_transition", "type": "state_transition",
                "data": {
                    "kind": "state_transition", "fromStateId": "entry",
                    "toStateId": "exit", "mix": 0
                }
            }),
            json!({
                "id": "bind.duration", "parentId": "tree", "orderKey": "b",
                "kind": "data_bind", "type": "data_bind",
                "data": {
                    "kind": "data_bind",
                    "source": { "viewModelPathIds": [101], "propertyId": 7 },
                    "target": { "kind": "transitionDuration", "transitionId": "transition" },
                    "direction": "toTarget"
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document(&source, &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.is_empty());
        assert_eq!(
            lowered.view_models,
            vec![SceneViewModel {
                node_id: "vm.motion".to_string(),
                name: "Motion".to_string(),
                view_model_path_id: 101,
                number_properties: vec![SceneViewModelNumberProperty {
                    name: "duration".to_string(),
                    property_id: 7,
                }],
                boolean_properties: Vec::new(),
                string_properties: Vec::new(),
                child_properties: Vec::new(),
                list_properties: Vec::new(),
                instances: vec![SceneViewModelInstance {
                    node_id: "vmi.motion.default".to_string(),
                    name: Some("Default motion".to_string()),
                    number_values: vec![SceneViewModelNumberValue {
                        property_id: 7,
                        value: 0.0,
                    }],
                    boolean_values: Vec::new(),
                    string_values: Vec::new(),
                    child_values: Vec::new(),
                    list_values: Vec::new(),
                    ..Default::default()
                }],
                ..Default::default()
            }]
        );
        assert_eq!(
            lowered.artboards[0].view_model_defaults,
            Some(SceneArtboardViewModelDefaults {
                view_model_node_id: "vm.motion".to_string(),
                instance_node_id: "vmi.motion.default".to_string(),
            })
        );
        assert_eq!(
            lowered.animation_trees[0].data_binds,
            vec![SceneDataBind {
                node_id: "bind.duration".to_string(),
                source: SceneViewModelNumberRef {
                    view_model_node_id: "vm.motion".to_string(),
                    view_model_path_ids: vec![101],
                    property_id: 7,
                },
                target: SceneDataBindTarget::TransitionDuration {
                    transition_node_id: "transition".to_string(),
                },
                direction: SceneDataBindDirection::ToTarget,
            }]
        );
        assert_eq!(
            animation_graph_view_model_values(&lowered.view_models),
            vec![json!({
                "id": "vm.motion",
                "name": "Motion",
                "viewModelPathId": 101,
                "properties": {
                    "duration": { "type": "number", "propertyId": 7 }
                }
            })]
        );
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("typed ViewModel instances bridge to compiler graph values"),
            vec![json!({
                "viewModelId": "vm.motion",
                "instanceId": "vmi.motion.default",
                "name": "Default motion",
                "values": { "duration": 0.0 }
            })]
        );
        assert_eq!(
            animation_graph_data_bind_values(&lowered.animation_trees),
            vec![json!({
                "id": "bind.duration",
                "source": { "viewModelPathIds": [101], "propertyId": 7 },
                "target": { "kind": "transitionDuration", "transitionId": "transition" },
                "direction": "toTarget"
            })]
        );
    }

    #[test]
    fn lowers_extended_view_model_scalars_without_coercing_semantic_values() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.runtime", "parentId": "root", "orderKey": "1",
                "name": "Runtime", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "tint": { "type": "color", "propertyId": 3, "defaultValue": 4279312947u32 },
                        "poster": { "type": "image", "propertyId": 8, "defaultValue": "poster-default" },
                        "status": {
                            "type": "enum", "propertyId": 4,
                            "enumValues": ["idle", "ready"], "defaultValue": "idle"
                        },
                        "submit": { "type": "trigger", "propertyId": 5, "defaultValue": 1 },
                        "selected": { "type": "list_index", "propertyId": 6, "defaultValue": 2 }
                    }
                }
            }),
            json!({
                "id": "vmi.runtime", "parentId": "vm.runtime", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "tint": 4279383126u32,
                        "poster": "poster-live",
                        "status": "ready",
                        "submit": 3,
                        "selected": 7
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let model = &lowered.view_models[0];
        assert_eq!(
            model.color_properties,
            vec![SceneViewModelColorProperty {
                name: "tint".to_string(),
                property_id: 3,
                default_value: 4279312947,
            }]
        );
        assert_eq!(
            model.enum_properties,
            vec![SceneViewModelEnumProperty {
                name: "status".to_string(),
                property_id: 4,
                values: vec!["idle".to_string(), "ready".to_string()],
                default_value: 0,
            }]
        );
        assert_eq!(model.instances[0].color_values[0].value, 4279383126);
        assert_eq!(
            model.image_properties[0].default_asset_id.as_deref(),
            Some("poster-default")
        );
        assert_eq!(
            model.instances[0].image_values[0].asset_id.as_deref(),
            Some("poster-live")
        );
        assert_eq!(model.instances[0].enum_values[0].value, 1);
        assert_eq!(model.instances[0].trigger_values[0].value, 3);
        assert_eq!(model.instances[0].list_index_values[0].value, 7);
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("extended typed values bridge as exact wire values"),
            vec![json!({
                "viewModelId": "vm.runtime",
                "instanceId": "vmi.runtime",
                "values": {
                    "poster": "poster-live",
                    "tint": 4279383126u32,
                    "status": 1,
                    "submit": 3,
                    "selected": 7
                }
            })]
        );
    }

    #[test]
    fn extended_view_model_scalar_validation_fails_closed_at_durable_paths() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.runtime", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "tint": { "type": "color", "propertyId": 3, "defaultValue": "red" },
                        "status": {
                            "type": "enum", "propertyId": 4,
                            "enumValues": ["idle", "idle"]
                        },
                        "submit": { "type": "trigger", "propertyId": 5, "defaultValue": -1 },
                        "selected": { "type": "list_index", "propertyId": 6, "defaultValue": 1.5 }
                    }
                }
            }),
            json!({
                "id": "vmi.runtime", "parentId": "vm.runtime", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "tint": "blue", "status": "idle", "submit": -2, "selected": 2.5
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);
        let diagnostics = lowered
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.path.as_str()))
            .collect::<Vec<_>>();
        for expected in [
            (
                "animation.viewmodel.invalid_default_value",
                "$.document.nodes[vm.runtime].data.properties.tint.defaultValue",
            ),
            (
                "animation.viewmodel.invalid_enum_values",
                "$.document.nodes[vm.runtime].data.properties.status.enumValues[1]",
            ),
            (
                "animation.viewmodel.invalid_default_value",
                "$.document.nodes[vm.runtime].data.properties.submit.defaultValue",
            ),
            (
                "animation.viewmodel.invalid_default_value",
                "$.document.nodes[vm.runtime].data.properties.selected.defaultValue",
            ),
            (
                "animation.viewmodel.invalid_instance_value",
                "$.document.nodes[vmi.runtime].data.values.tint",
            ),
            (
                "animation.viewmodel.invalid_instance_value",
                "$.document.nodes[vmi.runtime].data.values.submit",
            ),
            (
                "animation.viewmodel.invalid_instance_value",
                "$.document.nodes[vmi.runtime].data.values.selected",
            ),
        ] {
            assert!(
                diagnostics.contains(&expected),
                "missing {expected:?}: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn a_global_model_keeps_its_scope_without_making_its_child_global() {
        let nodes = vec![
            json!({ "id": "root", "kind": "root", "data": {"kind":"root"} }),
            json!({ "id": "device", "parentId": "root", "kind": "view_model", "name": "env",
                "data": { "scope":"global", "viewModelPathId": 901, "properties": {
                    "safeArea": { "type":"object", "propertyId":1, "schema": {
                        "top": { "type":"number", "propertyId":2 }
                    }}
                }}}),
            json!({ "id":"device-default", "parentId":"device", "kind":"view_model_instance",
                "data":{"values":{"safeArea":{"top":24}}} }),
            json!({ "id":"local", "parentId":"root", "kind":"view_model", "name":"Local",
                "data":{"viewModelPathId":902, "properties":{}} }),
        ];
        let source = DocumentSource { project_data:None, design_system:Default::default(),
            rows:nodes.iter().map(row).collect() };
        let lowered = lower_document_animations(&source);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let model = |id| lowered.view_models.iter().find(|model| model.node_id == id).unwrap();
        assert!(model("device").is_global);
        assert!(!model("device::safeArea").is_global);
        assert!(!model("local").is_global);
        assert_eq!(model("device::safeArea").instances[0].number_values[0].value, 24.0);
    }

    #[test]
    fn lowers_inline_object_properties_as_recursive_typed_child_models() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.runtime", "parentId": "root", "orderKey": "1",
                "name": "Runtime", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "safeArea": {
                            "type": "object", "propertyId": 10,
                            "schema": {
                                "top": { "type": "number", "propertyId": 11, "defaultValue": 7 },
                                "appearance": {
                                    "type": "object", "propertyId": 12,
                                    "schema": {
                                        "tint": {
                                            "type": "color", "propertyId": 13,
                                            "defaultValue": 4278190080u32
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }),
            json!({
                "id": "vmi.runtime", "parentId": "vm.runtime", "orderKey": "2",
                "name": "Runtime defaults", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "safeArea": {
                            "top": 47,
                            "appearance": { "tint": 4279383126u32 }
                        }
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let models = lowered
            .view_models
            .iter()
            .map(|model| (model.node_id.as_str(), model))
            .collect::<HashMap<_, _>>();
        let root = models["vm.runtime"];
        assert_eq!(
            root.child_properties,
            vec![SceneViewModelChildProperty {
                name: "safeArea".to_string(),
                property_id: 10,
                child_view_model_node_id: "vm.runtime::safeArea".to_string(),
            }]
        );
        assert_eq!(
            root.instances[0].child_values,
            vec![SceneViewModelChildValue {
                property_id: 10,
                instance_node_id: "vmi.runtime::safeArea".to_string(),
            }]
        );

        let safe_area = models["vm.runtime::safeArea"];
        assert_eq!(safe_area.number_properties[0].name, "top");
        assert_eq!(safe_area.instances[0].number_values[0].value, 47.0);
        assert_eq!(
            safe_area.instances[0].child_values[0].instance_node_id,
            "vmi.runtime::safeArea::appearance"
        );

        let appearance = models["vm.runtime::safeArea::appearance"];
        assert_eq!(appearance.color_properties[0].name, "tint");
        assert_eq!(appearance.instances[0].color_values[0].value, 4279383126);
        assert_ne!(root.view_model_path_id, safe_area.view_model_path_id);
        assert_ne!(safe_area.view_model_path_id, appearance.view_model_path_id);

        let bridged = animation_graph_view_model_instance_values(&lowered.view_models)
            .expect("recursive inline objects bridge as explicit child identities");
        assert!(bridged.contains(&json!({
            "viewModelId": "vm.runtime",
            "instanceId": "vmi.runtime",
            "name": "Runtime defaults",
            "values": {
                "safeArea": { "vmInstanceId": "vmi.runtime::safeArea" }
            }
        })));
    }

    #[test]
    fn lowers_durable_view_model_list_properties_and_ordered_instance_items() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.root", "parentId": "root", "orderKey": "1",
                "name": "Root", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 100,
                    "properties": {
                        "items": {
                            "type": "list", "propertyId": 11,
                            "itemType": { "type": "viewModel", "viewModelId": "vm.item" }
                        }
                    }
                }
            }),
            json!({
                "id": "vm.item", "parentId": "root", "orderKey": "2",
                "name": "Item", "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 200, "properties": {} }
            }),
            json!({
                "id": "vmi.item.a", "parentId": "vm.item", "orderKey": "3",
                "name": "A", "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vmi.item.b", "parentId": "vm.item", "orderKey": "4",
                "name": "B", "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vmi.root", "parentId": "vm.root", "orderKey": "5",
                "name": "Root defaults", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "items": [
                            { "vmInstanceId": "vmi.item.a" },
                            { "vmInstanceId": "vmi.item.b" }
                        ]
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let root = lowered
            .view_models
            .iter()
            .find(|model| model.node_id == "vm.root")
            .expect("root model lowers");
        assert_eq!(
            root.list_properties,
            vec![SceneViewModelListProperty {
                name: "items".to_string(),
                property_id: 11,
                item_view_model_node_id: "vm.item".to_string(),
            }]
        );
        assert_eq!(
            root.instances[0].list_values,
            vec![SceneViewModelListValue {
                property_id: 11,
                item_instance_node_ids: vec!["vmi.item.a".to_string(), "vmi.item.b".to_string(),],
            }]
        );
        assert_eq!(
            animation_graph_view_model_values(&lowered.view_models),
            vec![
                json!({
                    "id": "vm.root",
                    "name": "Root",
                    "viewModelPathId": 100,
                    "properties": {
                        "items": {
                            "type": "list",
                            "propertyId": 11,
                            "itemType": { "type": "viewModel", "viewModelId": "vm.item" }
                        }
                    }
                }),
                json!({
                    "id": "vm.item",
                    "name": "Item",
                    "viewModelPathId": 200,
                    "properties": {}
                }),
            ]
        );
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("typed list values bridge without losing ordered item identity"),
            vec![
                json!({
                    "viewModelId": "vm.root",
                    "instanceId": "vmi.root",
                    "name": "Root defaults",
                    "values": {
                        "items": [
                            { "vmInstanceId": "vmi.item.a" },
                            { "vmInstanceId": "vmi.item.b" }
                        ]
                    }
                }),
                json!({
                    "viewModelId": "vm.item",
                    "instanceId": "vmi.item.a",
                    "name": "A",
                    "values": {}
                }),
                json!({
                    "viewModelId": "vm.item",
                    "instanceId": "vmi.item.b",
                    "name": "B",
                    "values": {}
                }),
            ]
        );
    }

    #[test]
    fn lowers_canonical_runtime_child_view_models_and_instance_references() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.runtime", "parentId": "root", "orderKey": "1",
                "name": "Runtime", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 100,
                    "properties": {
                        "paywall": {
                            "type": "viewModel", "propertyId": 20,
                            "viewModelId": "vm.paywall"
                        },
                        "identity": {
                            "type": "viewModel", "propertyId": 10,
                            "viewModelId": "vm.identity"
                        }
                    }
                }
            }),
            json!({
                "id": "vm.identity", "parentId": "root", "orderKey": "2",
                "name": "Identity", "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 200, "properties": {} }
            }),
            json!({
                "id": "vm.paywall", "parentId": "root", "orderKey": "3",
                "name": "Paywall", "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 300, "properties": {} }
            }),
            json!({
                "id": "vmi.identity", "parentId": "vm.identity", "orderKey": "4",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vmi.paywall", "parentId": "vm.paywall", "orderKey": "5",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vmi.runtime", "parentId": "vm.runtime", "orderKey": "6",
                "name": "Runtime defaults", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "paywall": { "vmInstanceId": "vmi.paywall" },
                        "identity": { "vmInstanceId": "vmi.identity" }
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let runtime = lowered
            .view_models
            .iter()
            .find(|model| model.node_id == "vm.runtime")
            .expect("runtime model lowers");
        assert_eq!(
            runtime.child_properties,
            vec![
                SceneViewModelChildProperty {
                    name: "identity".to_string(),
                    property_id: 10,
                    child_view_model_node_id: "vm.identity".to_string(),
                },
                SceneViewModelChildProperty {
                    name: "paywall".to_string(),
                    property_id: 20,
                    child_view_model_node_id: "vm.paywall".to_string(),
                },
            ]
        );
        assert_eq!(
            runtime.instances[0].child_values,
            vec![
                SceneViewModelChildValue {
                    property_id: 10,
                    instance_node_id: "vmi.identity".to_string(),
                },
                SceneViewModelChildValue {
                    property_id: 20,
                    instance_node_id: "vmi.paywall".to_string(),
                },
            ]
        );
        assert_eq!(
            animation_graph_view_model_values(&lowered.view_models)[0],
            json!({
                "id": "vm.runtime",
                "name": "Runtime",
                "viewModelPathId": 100,
                "properties": {
                    "identity": {
                        "type": "viewModel", "propertyId": 10,
                        "viewModelId": "vm.identity"
                    },
                    "paywall": {
                        "type": "viewModel", "propertyId": 20,
                        "viewModelId": "vm.paywall"
                    }
                }
            })
        );
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("typed child references bridge without flattening")[0],
            json!({
                "viewModelId": "vm.runtime",
                "instanceId": "vmi.runtime",
                "name": "Runtime defaults",
                "values": {
                    "identity": { "vmInstanceId": "vmi.identity" },
                    "paywall": { "vmInstanceId": "vmi.paywall" }
                }
            })
        );
    }

    #[test]
    fn diagnoses_untyped_unknown_and_wrong_owner_child_view_model_references() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.runtime", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 100,
                    "properties": {
                        "embedded": {
                            "type": "object", "propertyId": 1,
                            "schema": { "name": { "type": "string", "propertyId": 2 } }
                        },
                        "missingModel": {
                            "type": "viewModel", "propertyId": 3,
                            "viewModelId": "vm.missing"
                        },
                        "zzDuplicate": {
                            "type": "viewModel", "propertyId": 3,
                            "viewModelId": "vm.paywall"
                        },
                        "paywall": {
                            "type": "viewModel", "propertyId": 4,
                            "viewModelId": "vm.paywall"
                        },
                        "malformed": {
                            "type": "viewModel", "propertyId": 5,
                            "viewModelId": "vm.paywall"
                        },
                        "unset": {
                            "type": "viewModel", "propertyId": 6,
                            "viewModelId": "vm.paywall"
                        }
                    }
                }
            }),
            json!({
                "id": "vm.paywall", "parentId": "root", "orderKey": "2",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 200, "properties": {} }
            }),
            json!({
                "id": "vm.other", "parentId": "root", "orderKey": "3",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 300, "properties": {} }
            }),
            json!({
                "id": "vmi.other", "parentId": "vm.other", "orderKey": "4",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vmi.runtime", "parentId": "vm.runtime", "orderKey": "5",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "missingModel": { "vmInstanceId": "vmi.missing" },
                        "paywall": { "vmInstanceId": "vmi.other" },
                        "malformed": { "vmInstanceId": "vmi.other", "schema": {} },
                        "embedded": { "name": "must not lower" }
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);
        let diagnostics = lowered
            .diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                )
            })
            .collect::<Vec<_>>();

        assert!(!diagnostics.iter().any(|diagnostic| {
            diagnostic.0 == "animation.viewmodel.unsupported_property_type"
                && diagnostic.1 == "$.document.nodes[vm.runtime].data.properties.embedded.type"
        }));
        assert!(diagnostics.contains(&(
            "animation.viewmodel.invalid_instance_value",
            "$.document.nodes[vmi.runtime].data.values.malformed",
            "ViewModel instance child value 'malformed' must be an object containing only a nonempty vmInstanceId.",
        )));
        assert!(diagnostics.contains(&(
            "animation.viewmodel.invalid_instance_value",
            "$.document.nodes[vmi.runtime].data.values.unset",
            "ViewModel instance child value 'unset' requires an explicit vmInstanceId.",
        )));
        assert!(diagnostics.contains(&(
            "animation.schema.duplicate_id",
            "$.document.nodes[vm.runtime].data.properties.zzDuplicate.propertyId",
            "ViewModel 'vm.runtime' property id 3 is duplicated by 'missingModel' and 'zzDuplicate'.",
        )));
        assert!(diagnostics.contains(&(
            "animation.schema.invalid_reference",
            "$.document.nodes[vm.runtime].data.properties.missingModel.viewModelId",
            "ViewModel child property 'missingModel' references unknown ViewModel node 'vm.missing'.",
        )));
        assert!(diagnostics.contains(&(
            "animation.schema.invalid_reference",
            "$.document.nodes[vmi.runtime].data.values.missingModel.vmInstanceId",
            "ViewModel child value references unknown instance node 'vmi.missing'.",
        )));
        assert!(diagnostics.contains(&(
            "animation.schema.invalid_reference",
            "$.document.nodes[vmi.runtime].data.values.paywall.vmInstanceId",
            "ViewModel child instance 'vmi.other' belongs to 'vm.other', not 'vm.paywall'.",
        )));
        let runtime = lowered
            .view_models
            .iter()
            .find(|model| model.node_id == "vm.runtime")
            .expect("runtime model still lowers typed properties");
        assert_eq!(
            runtime.instances[0].child_values,
            vec![
                SceneViewModelChildValue {
                    property_id: 1,
                    instance_node_id: "vmi.runtime::embedded".to_string(),
                },
                SceneViewModelChildValue {
                    property_id: 3,
                    instance_node_id: "vmi.missing".to_string(),
                },
                SceneViewModelChildValue {
                    property_id: 4,
                    instance_node_id: "vmi.other".to_string(),
                },
            ],
            "inline objects retain identity while invalid explicit references stay diagnosed"
        );
        let embedded = lowered
            .view_models
            .iter()
            .find(|model| model.node_id == "vm.runtime::embedded")
            .expect("inline object schema becomes one typed child model");
        assert_eq!(
            embedded.instances[0].string_values[0].value,
            "must not lower"
        );
    }

    #[test]
    fn lowers_durable_view_model_boolean_properties_and_instance_values() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.visibility", "parentId": "root", "orderKey": "1",
                "name": "Visibility", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "isVisible": {
                            "type": "boolean", "propertyId": 7, "defaultValue": false
                        }
                    }
                }
            }),
            json!({
                "id": "vmi.visibility", "parentId": "vm.visibility", "orderKey": "2",
                "name": "Visible", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": { "isVisible": true }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert_eq!(
            lowered.view_models,
            vec![SceneViewModel {
                node_id: "vm.visibility".to_string(),
                name: "Visibility".to_string(),
                view_model_path_id: 101,
                number_properties: Vec::new(),
                boolean_properties: vec![SceneViewModelBooleanProperty {
                    name: "isVisible".to_string(),
                    property_id: 7,
                    default_value: false,
                }],
                string_properties: Vec::new(),
                child_properties: Vec::new(),
                list_properties: Vec::new(),
                instances: vec![SceneViewModelInstance {
                    node_id: "vmi.visibility".to_string(),
                    name: Some("Visible".to_string()),
                    number_values: Vec::new(),
                    boolean_values: vec![SceneViewModelBooleanValue {
                        property_id: 7,
                        value: true,
                    }],
                    string_values: Vec::new(),
                    child_values: Vec::new(),
                    list_values: Vec::new(),
                    ..Default::default()
                }],
                ..Default::default()
            }]
        );
        assert_eq!(
            animation_graph_view_model_values(&lowered.view_models),
            vec![json!({
                "id": "vm.visibility",
                "name": "Visibility",
                "viewModelPathId": 101,
                "properties": {
                    "isVisible": {
                        "type": "boolean", "propertyId": 7, "defaultValue": false
                    }
                }
            })]
        );
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("typed boolean values bridge without numeric coercion"),
            vec![json!({
                "viewModelId": "vm.visibility",
                "instanceId": "vmi.visibility",
                "name": "Visible",
                "values": { "isVisible": true }
            })]
        );
    }

    #[test]
    fn lowers_durable_view_model_string_properties_without_changing_utf8_or_order() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.product", "parentId": "root", "orderKey": "1",
                "name": "Product", "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "periodLabel": {
                            "type": "string", "propertyId": 9,
                            "defaultValue": "  月間 🧪\n"
                        },
                        "name": {
                            "type": "string", "propertyId": 3,
                            "defaultValue": "Default 🧪"
                        }
                    }
                }
            }),
            json!({
                "id": "vmi.product.pro", "parentId": "vm.product", "orderKey": "2",
                "name": "Pro", "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": { "name": "  Pro 🧪 — 年間\n" }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert_eq!(
            lowered.view_models,
            vec![SceneViewModel {
                node_id: "vm.product".to_string(),
                name: "Product".to_string(),
                view_model_path_id: 101,
                number_properties: Vec::new(),
                boolean_properties: Vec::new(),
                string_properties: vec![
                    SceneViewModelStringProperty {
                        name: "name".to_string(),
                        property_id: 3,
                        default_value: "Default 🧪".to_string(),
                    },
                    SceneViewModelStringProperty {
                        name: "periodLabel".to_string(),
                        property_id: 9,
                        default_value: "  月間 🧪\n".to_string(),
                    },
                ],
                child_properties: Vec::new(),
                list_properties: Vec::new(),
                instances: vec![SceneViewModelInstance {
                    node_id: "vmi.product.pro".to_string(),
                    name: Some("Pro".to_string()),
                    number_values: Vec::new(),
                    boolean_values: Vec::new(),
                    string_values: vec![
                        SceneViewModelStringValue {
                            property_id: 3,
                            value: "  Pro 🧪 — 年間\n".to_string(),
                        },
                        SceneViewModelStringValue {
                            property_id: 9,
                            value: "  月間 🧪\n".to_string(),
                        },
                    ],
                    child_values: Vec::new(),
                    list_values: Vec::new(),
                    ..Default::default()
                }],
                ..Default::default()
            }]
        );
        assert_eq!(
            animation_graph_view_model_values(&lowered.view_models),
            vec![json!({
                "id": "vm.product",
                "name": "Product",
                "viewModelPathId": 101,
                "properties": {
                    "name": {
                        "type": "string", "propertyId": 3,
                        "defaultValue": "Default 🧪"
                    },
                    "periodLabel": {
                        "type": "string", "propertyId": 9,
                        "defaultValue": "  月間 🧪\n"
                    }
                }
            })]
        );
        assert_eq!(
            animation_graph_view_model_instance_values(&lowered.view_models)
                .expect("typed strings bridge without trimming or coercion"),
            vec![json!({
                "viewModelId": "vm.product",
                "instanceId": "vmi.product.pro",
                "name": "Pro",
                "values": {
                    "name": "  Pro 🧪 — 年間\n",
                    "periodLabel": "  月間 🧪\n"
                }
            })]
        );
    }

    #[test]
    fn diagnoses_non_string_defaults_values_and_unknown_names_without_coercion() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.product", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 101,
                    "properties": {
                        "name": { "type": "string", "propertyId": 3, "defaultValue": 7 },
                        "price": { "type": "string", "propertyId": 4, "defaultValue": "$0" }
                    }
                }
            }),
            json!({
                "id": "vmi.product", "parentId": "vm.product", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": { "name": false, "price": 99, "unknown": "kept nowhere" }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.viewmodel.invalid_default_value",
                    "$.document.nodes[vm.product].data.properties.name.defaultValue",
                    "ViewModel string property 'name' defaultValue must be a string.",
                ),
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.product].data.values.name",
                    "ViewModel instance string value 'name' must be a string.",
                ),
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.product].data.values.price",
                    "ViewModel instance string value 'price' must be a string.",
                ),
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.product].data.values.unknown",
                    "ViewModel instance value 'unknown' does not reference a string property on 'vm.product'.",
                ),
            ]
        );
        assert_eq!(
            lowered.view_models[0].instances[0].string_values,
            vec![
                SceneViewModelStringValue {
                    property_id: 3,
                    value: String::new(),
                },
                SceneViewModelStringValue {
                    property_id: 4,
                    value: "$0".to_string(),
                },
            ],
            "invalid values use typed defaults instead of stringifying their JSON"
        );
    }

    #[test]
    fn view_model_instance_graph_bridge_preserves_an_absent_authored_name() {
        let view_models = vec![SceneViewModel {
            node_id: "vm.motion".to_string(),
            name: "Motion".to_string(),
            view_model_path_id: 101,
            number_properties: vec![SceneViewModelNumberProperty {
                name: "duration".to_string(),
                property_id: 7,
            }],
            boolean_properties: Vec::new(),
            string_properties: Vec::new(),
            child_properties: Vec::new(),
            list_properties: Vec::new(),
            instances: vec![SceneViewModelInstance {
                node_id: "vmi.motion.default".to_string(),
                name: None,
                number_values: vec![SceneViewModelNumberValue {
                    property_id: 7,
                    value: 0.0,
                }],
                boolean_values: Vec::new(),
                string_values: Vec::new(),
                child_values: Vec::new(),
                list_values: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        }];

        let bridged = animation_graph_view_model_instance_values(&view_models)
            .expect("unnamed typed instance bridges without inventing display data");

        assert_eq!(
            bridged,
            vec![json!({
                "viewModelId": "vm.motion",
                "instanceId": "vmi.motion.default",
                "values": { "duration": 0.0 }
            })]
        );
        assert!(bridged[0].get("name").is_none());
    }

    #[test]
    fn view_model_instance_graph_bridge_rejects_an_unknown_numeric_property_id() {
        let view_models = vec![SceneViewModel {
            node_id: "vm.motion".to_string(),
            name: "Motion".to_string(),
            view_model_path_id: 101,
            number_properties: vec![SceneViewModelNumberProperty {
                name: "duration".to_string(),
                property_id: 7,
            }],
            boolean_properties: Vec::new(),
            string_properties: Vec::new(),
            child_properties: Vec::new(),
            list_properties: Vec::new(),
            instances: vec![SceneViewModelInstance {
                node_id: "vmi.motion.default".to_string(),
                name: None,
                number_values: vec![SceneViewModelNumberValue {
                    property_id: 8,
                    value: 0.0,
                }],
                boolean_values: Vec::new(),
                string_values: Vec::new(),
                child_values: Vec::new(),
                list_values: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        }];

        let error = animation_graph_view_model_instance_values(&view_models)
            .expect_err("the public typed bridge must reject unmatched property ids");

        assert_eq!(error.code, "animation.viewmodel.invalid_instance_value");
        assert_eq!(
            error.path,
            "$.viewModels[0].instances[0].numberValues[0].propertyId"
        );
        assert_eq!(
            error.message,
            "ViewModel instance 'vmi.motion.default' value references unknown numeric property id 8 on 'vm.motion'."
        );
    }

    #[test]
    fn view_model_instance_graph_bridge_rejects_an_unknown_string_property_id() {
        let view_models = vec![SceneViewModel {
            node_id: "vm.product".to_string(),
            name: "Product".to_string(),
            view_model_path_id: 101,
            number_properties: Vec::new(),
            boolean_properties: Vec::new(),
            string_properties: vec![SceneViewModelStringProperty {
                name: "name".to_string(),
                property_id: 3,
                default_value: String::new(),
            }],
            child_properties: Vec::new(),
            list_properties: Vec::new(),
            instances: vec![SceneViewModelInstance {
                node_id: "vmi.product".to_string(),
                name: None,
                number_values: Vec::new(),
                boolean_values: Vec::new(),
                string_values: vec![SceneViewModelStringValue {
                    property_id: 4,
                    value: "Pro".to_string(),
                }],
                child_values: Vec::new(),
                list_values: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        }];

        let error = animation_graph_view_model_instance_values(&view_models)
            .expect_err("the public typed bridge must reject unmatched string property ids");

        assert_eq!(error.code, "animation.viewmodel.invalid_instance_value");
        assert_eq!(
            error.path,
            "$.viewModels[0].instances[0].stringValues[0].propertyId"
        );
        assert_eq!(
            error.message,
            "ViewModel instance 'vmi.product' value references unknown string property id 4 on 'vm.product'."
        );
    }

    #[test]
    fn view_model_instance_graph_bridge_rejects_public_inputs_that_would_overwrite_or_coerce() {
        let base = SceneViewModel {
            node_id: "vm.motion".to_string(),
            name: "Motion".to_string(),
            view_model_path_id: 101,
            number_properties: vec![SceneViewModelNumberProperty {
                name: "duration".to_string(),
                property_id: 7,
            }],
            boolean_properties: Vec::new(),
            string_properties: Vec::new(),
            child_properties: Vec::new(),
            list_properties: Vec::new(),
            instances: vec![SceneViewModelInstance {
                node_id: "vmi.motion.default".to_string(),
                name: None,
                number_values: vec![SceneViewModelNumberValue {
                    property_id: 7,
                    value: 0.0,
                }],
                boolean_values: Vec::new(),
                string_values: Vec::new(),
                child_values: Vec::new(),
                list_values: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut duplicate_property_id = base.clone();
        duplicate_property_id
            .number_properties
            .push(SceneViewModelNumberProperty {
                name: "delay".to_string(),
                property_id: 7,
            });
        let mut duplicate_property_name = base.clone();
        duplicate_property_name
            .number_properties
            .push(SceneViewModelNumberProperty {
                name: "duration".to_string(),
                property_id: 8,
            });
        let mut duplicate_instance_value = base.clone();
        duplicate_instance_value.instances[0]
            .number_values
            .push(SceneViewModelNumberValue {
                property_id: 7,
                value: 1.0,
            });
        let mut nonfinite_instance_value = base;
        nonfinite_instance_value.instances[0].number_values[0].value = f32::NAN;

        for (label, view_model, code, path, message) in [
            (
                "duplicate model property id",
                duplicate_property_id,
                "animation.schema.duplicate_id",
                "$.viewModels[0].numberProperties[1].propertyId",
                "ViewModel 'vm.motion' numeric property id 7 is duplicated by 'duration' and 'delay'.",
            ),
            (
                "duplicate model property name",
                duplicate_property_name,
                "animation.schema.duplicate_id",
                "$.viewModels[0].numberProperties[1].name",
                "ViewModel 'vm.motion' numeric property name 'duration' is duplicated.",
            ),
            (
                "duplicate instance value property id",
                duplicate_instance_value,
                "animation.schema.duplicate_id",
                "$.viewModels[0].instances[0].numberValues[1].propertyId",
                "ViewModel instance 'vmi.motion.default' repeats numeric property id 7.",
            ),
            (
                "nonfinite instance value",
                nonfinite_instance_value,
                "animation.viewmodel.invalid_instance_value",
                "$.viewModels[0].instances[0].numberValues[0].value",
                "ViewModel instance 'vmi.motion.default' numeric property id 7 must be a finite f32 number.",
            ),
        ] {
            let error = match animation_graph_view_model_instance_values(&[view_model]) {
                Ok(_) => panic!("{label} must reject"),
                Err(error) => error,
            };
            assert_eq!(error.code, code, "{label} code");
            assert_eq!(error.path, path, "{label} path");
            assert_eq!(error.message, message, "{label} message");
        }
    }

    #[test]
    fn diagnoses_invalid_and_duplicate_view_model_semantic_ids() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.valid", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 10,
                    "properties": {
                        "first": { "type": "number", "propertyId": 7 },
                        "second": { "type": "number", "propertyId": 7 },
                        "missing": { "type": "number" }
                    }
                }
            }),
            json!({
                "id": "vm.duplicate", "parentId": "root", "orderKey": "2",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 10, "properties": {} }
            }),
            json!({
                "id": "vm.invalid", "parentId": "root", "orderKey": "3",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 1.5, "properties": {} }
            }),
            json!({
                "id": "vm.missing", "parentId": "root", "orderKey": "4",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "properties": {} }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.schema.duplicate_id",
                    "vm.valid",
                    "$.document.nodes[vm.valid].data.properties.second.propertyId",
                    "ViewModel 'vm.valid' property id 7 is duplicated by 'first' and 'second'.",
                ),
                (
                    "animation.viewmodel.invalid_path_id",
                    "vm.valid",
                    "$.document.nodes[vm.valid].data.properties.missing.propertyId",
                    "ViewModel numeric property 'missing' propertyId must be an unsigned 32-bit integer.",
                ),
                (
                    "animation.schema.duplicate_id",
                    "vm.duplicate",
                    "$.document.nodes[vm.duplicate].data.viewModelPathId",
                    "ViewModel path id 10 is duplicated by 'vm.valid' and 'vm.duplicate'.",
                ),
                (
                    "animation.viewmodel.invalid_path_id",
                    "vm.invalid",
                    "$.document.nodes[vm.invalid].data.viewModelPathId",
                    "ViewModel viewModelPathId must be an unsigned 32-bit integer.",
                ),
                (
                    "animation.viewmodel.invalid_path_id",
                    "vm.missing",
                    "$.document.nodes[vm.missing].data.viewModelPathId",
                    "ViewModel viewModelPathId must be an unsigned 32-bit integer.",
                ),
            ]
        );
    }

    #[test]
    fn diagnoses_unknown_non_number_and_non_finite_instance_values() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.motion", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 10,
                    "properties": {
                        "duration": { "type": "number", "propertyId": 7 },
                        "delay": { "type": "number", "propertyId": 8 }
                    }
                }
            }),
            json!({
                "id": "vmi.motion", "parentId": "vm.motion", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": {
                    "kind": "view_model_instance",
                    "values": {
                        "duration": "slow",
                        "delay": 1e100,
                        "unknown": 1
                    }
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.motion].data.values.duration",
                    "ViewModel instance numeric value 'duration' must be a finite f32 number.",
                ),
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.motion].data.values.delay",
                    "ViewModel instance numeric value 'delay' must be a finite f32 number.",
                ),
                (
                    "animation.viewmodel.invalid_instance_value",
                    "$.document.nodes[vmi.motion].data.values.unknown",
                    "ViewModel instance value 'unknown' does not reference a numeric property on 'vm.motion'.",
                ),
            ]
        );
    }

    #[test]
    fn diagnoses_instances_whose_durable_view_model_parent_does_not_lower() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({
                "id": "vm.invalid", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 10,
                    "properties": []
                }
            }),
            json!({
                "id": "vmi.orphaned-by-lowering", "parentId": "vm.invalid", "orderKey": "2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.view_models.is_empty());
        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.viewmodel.invalid_schema",
                    "vm.invalid",
                    "$.document.nodes[vm.invalid].data.properties",
                    "ViewModel properties must be an object.",
                ),
                (
                    "animation.viewmodel.invalid_instance_model",
                    "vmi.orphaned-by-lowering",
                    "$.document.nodes[vmi.orphaned-by-lowering].parentId",
                    "ViewModel instance parent 'vm.invalid' did not lower to an executable ViewModel.",
                ),
            ]
        );
    }

    #[test]
    fn orders_durable_view_models_instances_properties_and_binds_canonically() {
        let nodes = vec![
            json!({
                "id": "bind.late", "parentId": "tree", "orderKey": "n",
                "kind": "data_bind", "type": "data_bind",
                "data": {
                    "kind": "data_bind",
                    "source": { "viewModelPathIds": [20], "propertyId": 7 },
                    "target": { "kind": "transitionDuration", "transitionId": "transition.late" },
                    "direction": "toTarget"
                }
            }),
            json!({
                "id": "vm.late", "parentId": "root", "orderKey": "2",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 20,
                    "properties": {
                        "laterProperty": { "type": "number", "propertyId": 8 },
                        "earlierProperty": { "type": "number", "propertyId": 7 }
                    }
                }
            }),
            json!({ "id": "exit", "parentId": "layer", "orderKey": "9", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
            json!({
                "id": "vmi.late.second", "parentId": "vm.late", "orderKey": "4",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "tree", "parentId": "screen", "orderKey": "6", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "transition.late", "parentId": "layer", "orderKey": "b",
                "kind": "state_transition", "type": "state_transition",
                "data": { "kind": "state_transition", "fromStateId": "any", "toStateId": "exit", "mix": 0 }
            }),
            json!({
                "id": "vm.early", "parentId": "root", "orderKey": "1",
                "kind": "view_model", "type": "view_model",
                "data": {
                    "kind": "view_model", "viewModelPathId": 10,
                    "properties": {}
                }
            }),
            json!({ "id": "machine", "parentId": "tree", "orderKey": "7", "kind": "state_machine", "type": "state_machine", "data": { "kind": "state_machine" } }),
            json!({
                "id": "vmi.late.first", "parentId": "vm.late", "orderKey": "3",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "5", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "entry", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({
                "id": "transition.early", "parentId": "layer", "orderKey": "a",
                "kind": "state_transition", "type": "state_transition",
                "data": { "kind": "state_transition", "fromStateId": "entry", "toStateId": "exit", "mix": 0 }
            }),
            json!({ "id": "layer", "parentId": "machine", "orderKey": "8", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "any", "parentId": "layer", "orderKey": "8", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({
                "id": "bind.early", "parentId": "tree", "orderKey": "m",
                "kind": "data_bind", "type": "data_bind",
                "data": {
                    "kind": "data_bind",
                    "source": { "viewModelPathIds": [20], "propertyId": 7 },
                    "target": { "kind": "transitionDuration", "transitionId": "transition.early" },
                    "direction": "toTarget"
                }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty());
        assert_eq!(
            lowered
                .view_models
                .iter()
                .map(|model| model.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["vm.early", "vm.late"]
        );
        assert_eq!(
            lowered.view_models[1]
                .number_properties
                .iter()
                .map(|property| property.name.as_str())
                .collect::<Vec<_>>(),
            vec!["earlierProperty", "laterProperty"]
        );
        assert_eq!(
            lowered.view_models[1]
                .instances
                .iter()
                .map(|instance| instance.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["vmi.late.first", "vmi.late.second"]
        );
        assert_eq!(
            lowered.animation_trees[0]
                .data_binds
                .iter()
                .map(|bind| bind.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["bind.early", "bind.late"]
        );
    }

    #[test]
    fn diagnoses_view_model_topology_and_artboard_default_references() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "host", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({
                "id": "vm.a", "parentId": "root", "orderKey": "2",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 1, "properties": {} }
            }),
            json!({
                "id": "vmi.a", "parentId": "vm.a", "orderKey": "3",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vm.b", "parentId": "root", "orderKey": "4",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 2, "properties": {} }
            }),
            json!({
                "id": "vmi.b", "parentId": "vm.b", "orderKey": "5",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "vm.bad-parent", "parentId": "host", "orderKey": "6",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 3, "properties": {} }
            }),
            json!({
                "id": "vmi.bad-parent", "parentId": "root", "orderKey": "7",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {} }
            }),
            json!({
                "id": "default.missing-model", "parentId": "root", "orderKey": "8",
                "kind": "artboard", "type": "artboard",
                "data": { "kind": "artboard", "viewModelDefaults": { "viewModelId": "missing", "instanceId": "vmi.a" } }
            }),
            json!({
                "id": "default.missing-instance", "parentId": "root", "orderKey": "9",
                "kind": "artboard", "type": "artboard",
                "data": { "kind": "artboard", "viewModelDefaults": { "viewModelId": "vm.a", "instanceId": "missing" } }
            }),
            json!({
                "id": "default.mismatch", "parentId": "root", "orderKey": "a",
                "kind": "artboard", "type": "artboard",
                "data": { "kind": "artboard", "viewModelDefaults": { "viewModelId": "vm.a", "instanceId": "vmi.b" } }
            }),
            json!({
                "id": "default.invalid", "parentId": "root", "orderKey": "b",
                "kind": "artboard", "type": "artboard",
                "data": { "kind": "artboard", "viewModelDefaults": { "viewModelId": null, "instanceId": 42 } }
            }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.node_id.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.node.invalid_parent",
                    "vm.bad-parent",
                    "$.document.nodes[vm.bad-parent].parentId",
                    "ViewModel rows must be direct children of the durable project root.",
                ),
                (
                    "animation.node.invalid_parent",
                    "vmi.bad-parent",
                    "$.document.nodes[vmi.bad-parent].parentId",
                    "ViewModel instance rows must be direct children of a durable ViewModel row.",
                ),
                (
                    "animation.viewmodel.invalid_default",
                    "default.missing-model",
                    "$.document.nodes[default.missing-model].data.viewModelDefaults.viewModelId",
                    "Artboard default references unknown ViewModel node 'missing'.",
                ),
                (
                    "animation.viewmodel.invalid_default",
                    "default.missing-instance",
                    "$.document.nodes[default.missing-instance].data.viewModelDefaults.instanceId",
                    "Artboard default references unknown ViewModel instance node 'missing'.",
                ),
                (
                    "animation.viewmodel.invalid_default",
                    "default.mismatch",
                    "$.document.nodes[default.mismatch].data.viewModelDefaults.instanceId",
                    "Artboard default instance 'vmi.b' belongs to ViewModel 'vm.b', not 'vm.a'.",
                ),
                (
                    "animation.viewmodel.invalid_default",
                    "default.invalid",
                    "$.document.nodes[default.invalid].data.viewModelDefaults.viewModelId",
                    "Artboard default viewModelId must be a nonempty durable node id.",
                ),
                (
                    "animation.viewmodel.invalid_default",
                    "default.invalid",
                    "$.document.nodes[default.invalid].data.viewModelDefaults.instanceId",
                    "Artboard default instanceId must be a nonempty durable node id.",
                ),
            ]
        );
        assert!(lowered.artboard_view_model_defaults.is_empty());
    }

    #[test]
    fn diagnoses_transition_duration_bind_source_addresses() {
        let target = || json!({ "kind": "transitionDuration", "transitionId": "transition" });
        let nodes = transition_duration_bind_nodes(vec![
            (
                "bind.empty-path",
                "b",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": [], "propertyId": 7 }, "target": target(), "direction": "toTarget" }),
            ),
            (
                "bind.deep-path",
                "c",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": [101, 4], "propertyId": 7 }, "target": { "kind": "keyedProperty", "objectKey": "text/input", "propertyKey": 55 }, "direction": "toSource" }),
            ),
            (
                "bind.invalid-path",
                "d",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": ["101"], "propertyId": 7 }, "target": target(), "direction": "toTarget" }),
            ),
            (
                "bind.unknown-model",
                "e",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": [999], "propertyId": 7 }, "target": target(), "direction": "toTarget" }),
            ),
            (
                "bind.invalid-property",
                "f",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": [101], "propertyId": 7.5 }, "target": target(), "direction": "toTarget" }),
            ),
            (
                "bind.unknown-property",
                "g",
                json!({ "kind": "data_bind", "source": { "viewModelPathIds": [101], "propertyId": 8 }, "target": target(), "direction": "toTarget" }),
            ),
        ]);
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.viewmodel.invalid_path_id",
                    "$.document.nodes[bind.empty-path].data.source.viewModelPathIds",
                    "DataBind source must contain unsigned 32-bit ViewModel path ids.",
                ),
                (
                    "animation.viewmodel.invalid_path_id",
                    "$.document.nodes[bind.invalid-path].data.source.viewModelPathIds",
                    "DataBind source must contain unsigned 32-bit ViewModel path ids.",
                ),
                (
                    "animation.schema.invalid_reference",
                    "$.document.nodes[bind.unknown-model].data.source.viewModelPathIds",
                    "DataBind source references unknown ViewModel path id 999.",
                ),
                (
                    "animation.viewmodel.invalid_path_id",
                    "$.document.nodes[bind.invalid-property].data.source.propertyId",
                    "DataBind source propertyId must be an unsigned 32-bit integer.",
                ),
                (
                    "animation.schema.invalid_reference",
                    "$.document.nodes[bind.unknown-property].data.source.propertyId",
                    "DataBind source references unknown numeric property id 8 on 'vm.motion'.",
                ),
            ]
        );
        assert_eq!(
            lowered.animation_trees[0].data_binds,
            vec![SceneDataBind {
                node_id: "bind.deep-path".to_string(),
                source: SceneViewModelNumberRef {
                    view_model_node_id: "vm.motion".to_string(),
                    view_model_path_ids: vec![101, 4],
                    property_id: 7,
                },
                target: SceneDataBindTarget::KeyedProperty {
                    object_key: "text/input".to_string(),
                    property_key: 55,
                },
                direction: SceneDataBindDirection::ToSource,
            }]
        );
    }

    #[test]
    fn diagnoses_unsupported_and_duplicate_transition_duration_binds() {
        let source_ref = || json!({ "viewModelPathIds": [101], "propertyId": 7 });
        let target = || json!({ "kind": "transitionDuration", "transitionId": "transition" });
        let nodes = transition_duration_bind_nodes(vec![
            (
                "bind.target-kind",
                "b",
                json!({ "kind": "data_bind", "source": source_ref(), "target": { "kind": "blendValue", "stateId": "entry" }, "direction": "toTarget" }),
            ),
            (
                "bind.unknown-transition",
                "c",
                json!({ "kind": "data_bind", "source": source_ref(), "target": { "kind": "transitionDuration", "transitionId": "missing" }, "direction": "toTarget" }),
            ),
            (
                "bind.direction",
                "d",
                json!({ "kind": "data_bind", "source": source_ref(), "target": target(), "direction": "toSource" }),
            ),
            (
                "bind.converter",
                "e",
                json!({ "kind": "data_bind", "source": source_ref(), "target": target(), "direction": "toTarget", "converterId": "converter" }),
            ),
            (
                "bind.flags",
                "f",
                json!({ "kind": "data_bind", "source": source_ref(), "target": target(), "direction": "toTarget", "flags": { "once": false } }),
            ),
            (
                "bind.valid",
                "g",
                json!({ "kind": "data_bind", "source": source_ref(), "target": target(), "direction": "toTarget", "flags": {} }),
            ),
            (
                "bind.duplicate",
                "h",
                json!({ "kind": "data_bind", "source": source_ref(), "target": target(), "direction": "toTarget" }),
            ),
        ]);
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.databind.unsupported_target",
                    "$.document.nodes[bind.target-kind].data.target.kind",
                    "DataBind target kind is unsupported.",
                ),
                (
                    "animation.schema.invalid_reference",
                    "$.document.nodes[bind.unknown-transition].data.target.transitionId",
                    "Transition-duration DataBind references unknown transition 'missing' in animation tree 'tree'.",
                ),
                (
                    "animation.databind.unsupported_direction",
                    "$.document.nodes[bind.direction].data.direction",
                    "Transition-duration DataBinds must use toTarget.",
                ),
                (
                    "animation.converter.unsupported",
                    "$.document.nodes[bind.converter].data.converterId",
                    "DataBind converters are outside this authoring slice.",
                ),
                (
                    "animation.databind.unsupported_flags",
                    "$.document.nodes[bind.flags].data.flags",
                    "DataBind flags must be absent or an empty object.",
                ),
                (
                    "animation.schema.duplicate_id",
                    "$.document.nodes[bind.duplicate].data.target.transitionId",
                    "Transition 'transition' duration is already bound by 'bind.valid'; duplicate bind 'bind.duplicate'.",
                ),
            ]
        );
        assert_eq!(
            lowered.animation_trees[0]
                .data_binds
                .iter()
                .map(|bind| bind.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["bind.valid"]
        );
    }

    #[test]
    fn parses_native_formula_random_modes() {
        for (value, expected) in [
            ("cached", SceneConverterFormulaRandomMode::Cached),
            ("always", SceneConverterFormulaRandomMode::Always),
            (
                "source_change",
                SceneConverterFormulaRandomMode::SourceChange,
            ),
        ] {
            let node = json!({"id": "formula", "kind": "converter", "data": {"converter": {"type": "formula", "expr": "random()", "randomMode": value}}});
            assert_eq!(
                parse_durable_converter(&row(&node)).unwrap().kind,
                SceneDataConverterKind::Formula {
                    parameter_bindings: Vec::new(),
                    expression: "random()".into(),
                    random_mode: expected
                }
            );
        }
        let node = json!({"id": "formula", "kind": "converter", "data": {"converter": {"type": "formula", "expr": "value"}}});
        assert_eq!(
            parse_durable_converter(&row(&node)).unwrap().kind,
            SceneDataConverterKind::Formula {
                parameter_bindings: Vec::new(),
                expression: "value".into(),
                random_mode: SceneConverterFormulaRandomMode::Cached
            }
        );
        let mut invalid = node;
        invalid["data"]["converter"]["randomMode"] = json!("sometimes");
        assert!(
            parse_durable_converter(&row(&invalid))
                .unwrap_err()
                .0
                .ends_with("randomMode")
        );
    }

    #[test]
    fn parses_native_cubic_converter_easing() {
        let definition = json!({"type": "interpolate", "durationMs": 250, "easing": {"type": "cubic", "x1": 0.2, "y1": -0.5, "x2": 0.8, "y2": 1.5}});
        let node = |definition: Value| json!({"id": "smooth", "kind": "converter", "data": {"converter": definition}});
        let parsed = parse_durable_converter(&row(&node(definition.clone()))).unwrap();
        assert_eq!(
            parsed.kind,
            SceneDataConverterKind::Interpolate {
                duration_ms: 250.0,
                easing: Some(SceneConverterEasing::Cubic {
                    x1: 0.2,
                    y1: -0.5,
                    x2: 0.8,
                    y2: 1.5
                }),
                parameter_bindings: Vec::new(),
            }
        );
        for (field, value) in [
            ("x1", json!(-0.1)),
            ("x2", json!(1.1)),
            ("y1", Value::Null),
            ("y2", json!("1")),
        ] {
            let mut invalid = definition.clone();
            invalid["easing"][field] = value;
            let (path, _) = parse_durable_converter(&row(&node(invalid))).unwrap_err();
            assert!(path.ends_with(field), "{path}");
        }
        let mut invalid = definition;
        invalid["durationMs"] = json!(-1);
        let (path, _) = parse_durable_converter(&row(&node(invalid))).unwrap_err();
        assert!(path.ends_with("durationMs"), "{path}");
    }

    #[test]
    fn parses_native_rounder_and_remove_zeros_converters() {
        for decimals in [json!(0), json!(2), json!(4294967295u32)] {
            let node = json!({"id": "round", "kind": "converter", "data": {"converter": {"type": "rounder", "decimals": decimals}}});
            let parsed = parse_durable_converter(&row(&node)).unwrap();
            assert_eq!(
                parsed.kind,
                SceneDataConverterKind::Rounder {
                    decimals: decimals.as_f64().unwrap(),
                    parameter_bindings: Vec::new(),
                }
            );
        }
        for decimals in [
            json!(-1),
            json!(1.5),
            json!(4294967296u64),
            json!("2"),
            Value::Null,
        ] {
            let node = json!({"id": "round", "kind": "converter", "data": {"converter": {"type": "rounder", "decimals": decimals}}});
            let (path, _) = parse_durable_converter(&row(&node)).unwrap_err();
            assert!(path.ends_with(".decimals"), "{path}");
        }
        let node = json!({"id": "remove", "kind": "converter", "data": {"converter": {"type": "string_remove_zeros"}}});
        assert_eq!(
            parse_durable_converter(&row(&node)).unwrap().kind,
            SceneDataConverterKind::StringRemoveZeros
        );
    }

    #[test]
    fn parses_native_trigger_converter() {
        let node = json!({"id": "pulse", "kind": "converter", "data": {"converter": {
            "type": "trigger", "outputType": "trigger"
        }}});
        let parsed = parse_durable_converter(&row(&node)).unwrap();
        assert_eq!(parsed.kind, SceneDataConverterKind::Trigger);
        assert_eq!(parsed.output_type, Some(SceneConverterOutputType::Trigger));
    }

    #[test]
    fn parses_native_range_easing() {
        for (easing, expected) in [(json!("hold"), SceneConverterEasing::Hold),
            (json!("linear"), SceneConverterEasing::Linear),
            (json!("ease_in"), SceneConverterEasing::EaseIn),
            (json!("ease_out"), SceneConverterEasing::EaseOut),
            (json!({"type":"cubic","x1":0.3,"y1":-0.2,"x2":0.7,"y2":1.2}),
                SceneConverterEasing::Cubic { x1:0.3, y1:-0.2, x2:0.7, y2:1.2 })] {
            let node = json!({"id":"range","kind":"converter","data":{"converter":{
                "type":"range_map","minInput":0,"maxInput":10,"minOutput":0,"maxOutput":100,"easing":easing
            }}});
            let SceneDataConverterKind::RangeMap { easing, .. } = parse_durable_converter(&row(&node)).unwrap().kind else { panic!("range expected") };
            assert_eq!(easing, Some(expected));
        }
        for easing in [json!("ease_in_out"), json!("invalid"), json!({"type":"cubic","x1":-1,"y1":0,"x2":1,"y2":1})] {
            let node = json!({"id":"range","kind":"converter","data":{"converter":{
                "type":"range_map","minInput":0,"maxInput":10,"minOutput":0,"maxOutput":100,"easing":easing
            }}});
            assert!(parse_durable_converter(&row(&node)).unwrap_err().0.contains("easing"));
        }
    }

    #[test]
    fn parses_native_range_parameter_bindings() {
        let node = json!({"id":"range","kind":"converter","data":{"converter":{
            "type":"range_map","minInput":0,"maxInput":100,"minOutput":0,"maxOutput":1,
            "parameterBindings":{"maxOutput":{"kind":"path","path":"limit","isRelative":true}}
        }}});
        let SceneDataConverterKind::RangeMap { parameter_bindings, .. } =
            parse_durable_converter(&row(&node)).unwrap().kind else { panic!("range expected") };
        assert_eq!(parameter_bindings, vec![("maxOutput".into(), SceneConverterValuePath::Path {
            path:"limit".into(), view_model_name:None, is_relative:Some(true),
        })]);
        for invalid in [json!([]), json!({"maxOutput":"limit"}),
            json!({"unknown":{"kind":"path","path":"limit"}})] {
            let mut candidate = node.clone();
            candidate["data"]["converter"]["parameterBindings"] = invalid;
            let (path, _) = parse_durable_converter(&row(&candidate)).unwrap_err();
            assert!(path.contains("parameterBindings"), "{path}");
        }
    }

    #[test]
    fn parses_native_formatting_parameter_bindings() {
        for (mut definition, name) in [
            (json!({"type":"interpolate","durationMs":250}), "durationSeconds"),
            (json!({"type":"system_degs_to_rads","op":"multiply","value":0.01745}), "operationType"),
            (json!({"type":"system_normalizer","op":"multiply","value":0.01}), "value"),
            (json!({"type":"formula","expr":"random()"}), "randomMode"),
            (json!({"type":"math","op":"add","value":2}), "operationType"),
            (json!({"type":"string_trim","mode":"all"}), "trimType"),
            (json!({"type":"rounder","decimals":2}), "decimals"),
            (json!({"type":"to_string"}), "colorFormat"),
            (json!({"type":"string_pad","length":3,"text":"0","side":"start"}), "text"),
        ] {
            definition["parameterBindings"] = json!({name:{"kind":"path","path":"setting","isRelative":true}});
            let mut node = json!({"id":"convert","kind":"converter","data":{"converter":definition}});
            let parsed = parse_durable_converter(&row(&node)).unwrap();
            let bindings = match parsed.kind {
                SceneDataConverterKind::Rounder { parameter_bindings, .. }
                | SceneDataConverterKind::Interpolate { parameter_bindings, .. }
                | SceneDataConverterKind::SystemDegsToRads { parameter_bindings, .. }
                | SceneDataConverterKind::SystemNormalizer { parameter_bindings, .. }
                | SceneDataConverterKind::Formula { parameter_bindings, .. }
                | SceneDataConverterKind::Math { parameter_bindings, .. }
                | SceneDataConverterKind::StringTrim { parameter_bindings, .. }
                | SceneDataConverterKind::ToString { parameter_bindings, .. }
                | SceneDataConverterKind::StringPad { parameter_bindings, .. } => parameter_bindings,
                _ => panic!("unexpected converter"),
            };
            assert_eq!(bindings, vec![(name.into(), SceneConverterValuePath::Path {
                path:"setting".into(), view_model_name:None, is_relative:Some(true),
            })]);
            node["data"]["converter"]["parameterBindings"] = json!({"unknown":{"kind":"path","path":"setting"}});
            assert!(parse_durable_converter(&row(&node)).is_err());
        }
    }

    #[test]
    fn parses_native_system_unit_converters() {
        for (kind, expected) in [
            ("system_degs_to_rads", SceneDataConverterKind::SystemDegsToRads { op: SceneConverterMathOperation::Multiply, value: 0.01, parameter_bindings: Vec::new() }),
            ("system_normalizer", SceneDataConverterKind::SystemNormalizer { op: SceneConverterMathOperation::Multiply, value: 0.01, parameter_bindings: Vec::new() }),
        ] {
            let mut node = json!({"id": "units", "kind": "converter", "data": {"converter": {
                "type": kind, "op": "multiply", "value": 0.01
            }}});
            assert_eq!(parse_durable_converter(&row(&node)).unwrap().kind, expected);
            node["data"]["converter"]["valuePath"] = json!({"kind": "path", "path": "scale"});
            assert!(parse_durable_converter(&row(&node)).is_err());
        }
    }

    #[test]
    fn parses_scripted_converter_input_binding_paths() {
        let node = json!({"id": "custom", "kind": "converter", "data": {"converter": {
            "type": "scripted", "scriptAssetId": "asset",
            "inputBindings": {
                "offset": {"kind": "ids", "pathIds": [1, 2], "nameBased": true},
                "prefix": {"kind": "path", "viewModelName": "Settings", "path": "currency.prefix", "isRelative": false}
            }
        }}});
        let SceneDataConverterKind::Scripted { input_bindings, .. } =
            parse_durable_converter(&row(&node)).unwrap().kind else { panic!("scripted converter expected") };
        assert_eq!(input_bindings, vec![
            ("offset".into(), SceneConverterValuePath::Ids {
                path_ids: vec![1.0, 2.0], is_relative: None, name_based: Some(true),
            }),
            ("prefix".into(), SceneConverterValuePath::Path {
                path: "currency.prefix".into(), view_model_name: Some("Settings".into()), is_relative: Some(false),
            }),
        ]);
        for invalid_bindings in [json!([]), json!("offset"),
            json!({"": {"kind": "path", "path": "offset"}}),
            json!({"offset": {"kind": "invalid"}}),
            json!({"offset": {"kind": "ids", "pathIds": ["offset"]}})] {
            let mut invalid = node.clone();
            invalid["data"]["converter"]["inputBindings"] = invalid_bindings;
            let (path, _) = parse_durable_converter(&row(&invalid)).unwrap_err();
            assert!(path.contains(".inputBindings"), "{path}");
        }
    }

    #[test]
    fn parses_scripted_converter_asset_and_typed_input_overrides() {
        let node = json!({
            "id": "price-label", "kind": "converter", "data": {"converter": {
                "type": "scripted", "scriptAssetId": "asset-price-label", "outputType": "string",
                "scriptInputs": {
                    "version": 1, "schemaRevision": "sha256:inputs",
                    "definitions": [
                        {"key": "scale", "type": "number", "defaultValue": 1},
                        {"key": "enabled", "type": "boolean", "defaultValue": true},
                        {"key": "tint", "type": "color", "defaultValue": "#11223380"},
                        {"key": "suffix", "type": "string", "defaultValue": " / month"}
                    ],
                    "values": {"scale": 100, "suffix": " / année"}
                }
            }}
        });
        let parsed = parse_durable_converter(&row(&node)).unwrap();
        assert_eq!(parsed.output_type, Some(SceneConverterOutputType::String));
        assert_eq!(parsed.kind, SceneDataConverterKind::Scripted {
            script_asset_id: "asset-price-label".into(),
            input_bindings: vec![],
            input_bindings_once: false,
            script_inputs: vec![
                SceneScriptInput::Number { name: "scale".into(), value: 100.0 },
                SceneScriptInput::Boolean { name: "enabled".into(), value: true },
                SceneScriptInput::Color { name: "tint".into(), value: 0x80112233 },
                SceneScriptInput::String { name: "suffix".into(), value: " / année".into() },
            ],
        });
        let mut no_inputs = node.clone();
        no_inputs["data"]["converter"].as_object_mut().unwrap().remove("scriptInputs");
        assert!(matches!(parse_durable_converter(&row(&no_inputs)).unwrap().kind,
            SceneDataConverterKind::Scripted { script_inputs, .. } if script_inputs.is_empty()));

        for (key, value) in [("scale", json!("100")), ("enabled", json!(1)),
            ("tint", json!("not-a-color")), ("suffix", json!(false)), ("unknown", json!(1))] {
            let mut invalid = node.clone();
            invalid["data"]["converter"]["scriptInputs"]["values"][key] = value;
            let (path, reason) = parse_durable_converter(&row(&invalid)).unwrap_err();
            assert!(path.ends_with(".scriptInputs"), "{path}: {reason}");
        }
        for asset in [Value::Null, json!(""), json!("   "), json!(23)] {
            let mut invalid = node.clone();
            invalid["data"]["converter"]["scriptAssetId"] = asset;
            let (path, _) = parse_durable_converter(&row(&invalid)).unwrap_err();
            assert!(path.ends_with(".scriptAssetId"), "{path}");
        }
    }

    #[test]
    fn lowers_the_complete_durable_project_converter_catalog() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "template", "parentId": "root", "orderKey": "01", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "template", "template": "Hello {{value}}", "outputType": "string" } } }),
            json!({ "id": "validate", "parentId": "root", "orderKey": "02", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "validate", "rule": "range", "args": { "min": 2, "max": 8 }, "invert": true } } }),
            json!({ "id": "list-count", "parentId": "root", "orderKey": "03", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "list_count" } } }),
            json!({ "id": "format", "parentId": "root", "orderKey": "04", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "format", "format": "currency", "locale": "en-US", "timeZone": "UTC", "options": { "currency": "USD" }, "trimZeros": true, "commas": false, "decimals": 2 } } }),
            json!({ "id": "map", "parentId": "root", "orderKey": "05", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "map", "cases": { "true": "yes", "2": 4, "off": false }, "reverseMap": { "yes": "true" } } } }),
            json!({ "id": "math", "parentId": "root", "orderKey": "06", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "math", "op": "atan2", "valuePath": { "kind": "ids", "pathIds": [101, 7], "isRelative": true, "nameBased": false } } } }),
            json!({ "id": "range", "parentId": "root", "orderKey": "07", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "range_map", "minInput": 0, "maxInput": 10, "minOutput": 20, "maxOutput": 30, "clamp": "both", "reverse": true, "modulo": false } } }),
            json!({ "id": "number", "parentId": "root", "orderKey": "08", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "to_number" } } }),
            json!({ "id": "string", "parentId": "root", "orderKey": "09", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "to_string", "locale": "de-DE", "decimals": 3, "trimZeros": false, "commas": true } } }),
            json!({ "id": "trim", "parentId": "root", "orderKey": "10", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "string_trim", "mode": "all" } } }),
            json!({ "id": "not", "parentId": "root", "orderKey": "11", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "boolean_not" } } }),
            json!({ "id": "group", "parentId": "root", "orderKey": "12", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "group", "items": ["trim", "not"] } } }),
            json!({ "id": "formula", "parentId": "root", "orderKey": "13", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "formula", "expr": "value * 2 + 1" } } }),
            json!({ "id": "interpolate", "parentId": "root", "orderKey": "14", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "interpolate", "durationMs": 250, "easing": "ease_in_out" } } }),
            json!({ "id": "pad", "parentId": "root", "orderKey": "15", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "string_pad", "length": 5, "text": "0", "side": "start" } } }),
            json!({ "id": "number-list", "parentId": "root", "orderKey": "16", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "number_to_list", "viewModelId": "vm.item" } } }),
            json!({ "id": "custom", "parentId": "root", "orderKey": "17", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "scripted", "scriptAssetId": "custom-source" } } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert_eq!(lowered.converters.len(), 17);
        assert_eq!(
            lowered
                .converters
                .iter()
                .map(|converter| (converter.node_id.as_str(), converter.kind.kind_name()))
                .collect::<Vec<_>>(),
            vec![
                ("template", "template"),
                ("validate", "validate"),
                ("list-count", "list_count"),
                ("format", "format"),
                ("map", "map"),
                ("math", "math"),
                ("range", "range_map"),
                ("number", "to_number"),
                ("string", "to_string"),
                ("trim", "string_trim"),
                ("not", "boolean_not"),
                ("group", "group"),
                ("formula", "formula"),
                ("interpolate", "interpolate"),
                ("pad", "string_pad"),
                ("number-list", "number_to_list"),
                ("custom", "scripted"),
            ]
        );
        assert_eq!(
            lowered.converters[0].output_type,
            Some(SceneConverterOutputType::String)
        );
        assert!(matches!(
            &lowered.converters[0].kind,
            SceneDataConverterKind::Template { template } if template == "Hello {{value}}"
        ));
        assert!(matches!(
            &lowered.converters[1].kind,
            SceneDataConverterKind::Validate {
                rule: SceneConverterValidationRule::Range,
                args,
                invert: true,
            } if args == &json!({ "min": 2, "max": 8 }).as_object().unwrap().clone()
        ));
        assert!(matches!(
            &lowered.converters[3].kind,
            SceneDataConverterKind::Format {
                format: SceneConverterFormat::Currency,
                locale: Some(locale),
                time_zone: Some(time_zone),
                options,
                trim_zeros: Some(true),
                commas: Some(false),
                decimals: Some(2.0),
            } if locale == "en-US"
                && time_zone == "UTC"
                && options.get("currency") == Some(&json!("USD"))
        ));
        assert!(matches!(
            &lowered.converters[4].kind,
            SceneDataConverterKind::Map {
                cases,
                reverse_map: Some(reverse_map),
            } if cases.get("true") == Some(&json!("yes"))
                && cases.get("2") == Some(&json!(4))
                && cases.get("off") == Some(&json!(false))
                && reverse_map.get("yes") == Some(&json!("true"))
        ));
        assert!(matches!(
            &lowered.converters[5].kind,
            SceneDataConverterKind::Math {
                op: SceneConverterMathOperation::Atan2,
                value_path: Some(SceneConverterValuePath::Ids { path_ids, .. }),
                ..
            } if path_ids == &[101.0, 7.0]
        ));
        assert!(matches!(
            &lowered.converters[6].kind,
            SceneDataConverterKind::RangeMap {
                min_input: 0.0,
                max_input: 10.0,
                min_output: 20.0,
                max_output: 30.0,
                clamp: Some(SceneConverterRangeClamp::Both),
                reverse: true,
                modulo: false,
                ..
            }
        ));
        assert!(matches!(
            &lowered.converters[8].kind,
            SceneDataConverterKind::ToString {
                color_format: None,
                locale: Some(locale),
                decimals: Some(3.0),
                trim_zeros: Some(false),
                commas: Some(true),
                ..
            } if locale == "de-DE"
        ));
        assert!(matches!(
            &lowered.converters[11].kind,
            SceneDataConverterKind::Group { items } if items == &["trim", "not"]
        ));
        assert!(matches!(
            &lowered.converters[13].kind,
            SceneDataConverterKind::Interpolate {
                duration_ms: 250.0,
                easing: Some(SceneConverterEasing::EaseInOut),
                ..
            }
        ));
        assert!(matches!(
            &lowered.converters[14].kind,
            SceneDataConverterKind::StringPad {
                length: 5.0,
                text,
                side: SceneConverterStringPadSide::Start,
                ..
            } if text == "0"
        ));
        assert!(matches!(
            &lowered.converters[15].kind,
            SceneDataConverterKind::NumberToList { view_model_id } if view_model_id == "vm.item"
        ));
    }

    #[test]
    fn diagnoses_invalid_durable_converters_and_group_references() {
        let nodes = vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "missing", "parentId": "root", "orderKey": "1", "kind": "converter", "type": "converter", "data": { "kind": "converter" } }),
            json!({ "id": "bad-shape", "parentId": "root", "orderKey": "2", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "string_trim", "mode": "middle" } } }),
            json!({ "id": "cycle-a", "parentId": "root", "orderKey": "3", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "group", "items": ["cycle-b"] } } }),
            json!({ "id": "cycle-b", "parentId": "root", "orderKey": "4", "kind": "converter", "type": "converter", "data": { "kind": "converter", "converter": { "type": "group", "items": ["cycle-a", "unknown"] } } }),
        ];
        let source = DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        };

        let lowered = lower_document_animations(&source);

        assert_eq!(lowered.converters.len(), 2);
        assert_eq!(
            lowered
                .diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.node_id.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("projection.durable_converter.invalid", "missing"),
                ("projection.durable_converter.invalid", "bad-shape"),
                ("projection.durable_converter.invalid_reference", "cycle-b"),
                ("projection.durable_converter.cycle", "cycle-a"),
            ]
        );
    }
    #[test]
    fn blend_number_keeps_its_nested_path_and_rejects_a_missing_child() {
        let models = vec![
            SceneViewModel { node_id: "root".into(), view_model_path_id: 7,
                child_properties: vec![SceneViewModelChildProperty { name: "state".into(), property_id: 2, child_view_model_node_id: "state".into() }], ..Default::default() },
            SceneViewModel { node_id: "state".into(), view_model_path_id: 8,
                number_properties: vec![SceneViewModelNumberProperty { name: "progress".into(), property_id: 3 }], ..Default::default() },
        ];
        let mut problems = Vec::new();
        let source = json!({"kind":"bindableProperty","ref":{"viewModelPathIds":[7,2],"propertyId":3,"kind":"number"}});
        let actual = lower_blend_value_source(Some(&source), "blend", "$.value", &HashMap::new(), &models, &mut problems);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(actual, SceneBlendValueSource::ViewModelNumber(SceneViewModelNumberRef {
            view_model_node_id: "state".into(), view_model_path_ids: vec![7,2], property_id: 3,
        }));
        let missing = json!({"kind":"bindableProperty","ref":{"viewModelPathIds":[7,99],"propertyId":3,"kind":"number"}});
        lower_blend_value_source(Some(&missing), "blend", "$.value", &HashMap::new(), &models, &mut problems);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].code, "animation.schema.invalid_reference");
    }

}

/// Durable animation rows shared by authored and publication-generated tracks.
pub fn animation_row(id: &str, kind: &str, parent: &str, order: &str, data: Value) -> Value {
    serde_json::json!({"id":id,"kind":kind,"type":kind,"parentId":parent,"orderKey":order,"data":data})
}

/// Write one keyed object's durable identity and target.
pub fn keyed_object_row(id: &str, parent: &str, order: &str, mut target: Value) -> Value {
    target["kind"] = Value::from("keyed_object");
    animation_row(id, "keyed_object", parent, order, target)
}

/// Write a numeric, color or boolean property's canonical row.
pub fn keyed_property_row(
    id: &str,
    parent: &str,
    order: &str,
    property: u16,
    value_type: &str,
    script_input: Option<&str>,
) -> Value {
    let mut data = serde_json::json!({"kind":"keyed_property","propertyKey":property,"valueType":value_type,"mixBehavior":"interpolate"});
    if let Some(input) = script_input {
        data["scriptInput"] = Value::from(input);
    }
    animation_row(id, "keyed_property", parent, order, data)
}

/// Write one key with the interpolation for the segment leaving it.
pub fn key_frame_row(
    id: &str,
    parent: &str,
    order: &str,
    frame: u32,
    value_type: &str,
    value: Value,
    interpolation: Value,
) -> Value {
    animation_row(
        id,
        "key_frame",
        parent,
        order,
        serde_json::json!({"kind":"key_frame","frame":frame,"valueType":value_type,"value":value,"interpolation":interpolation}),
    )
}
