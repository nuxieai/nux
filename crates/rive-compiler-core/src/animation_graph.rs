use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::registry::is_known_property_key;
use crate::{
    encode_varuint_u32, DependencyReason, RuntimeGraphDependencySpec, RuntimeGraphObjectSpec,
    RuntimeGraphPropertySpec, RuntimeGraphPropertyValueSpec,
};
use nuxie_scene_compiler::animation_lowering::{hold_problem, StateKind as HoldStateKind};

const TYPE_KEYED_OBJECT: u16 = 25;
const TYPE_KEYED_PROPERTY: u16 = 26;
const TYPE_CUBIC_EASE_INTERPOLATOR: u16 = 28;
const TYPE_CUBIC_VALUE_INTERPOLATOR: u16 = 138;
const TYPE_ELASTIC_INTERPOLATOR: u16 = 174;
/// Nuxie's `SpringInterpolator` (nux-runtime defs/nuxie).
const TYPE_SPRING_INTERPOLATOR: u16 = 60004;
const TYPE_KEYFRAME_DOUBLE: u16 = 30;
const TYPE_LINEAR_ANIMATION: u16 = 31;
const TYPE_KEYFRAME_COLOR: u16 = 37;
const TYPE_KEYFRAME_ID: u16 = 50;
const TYPE_STATE_MACHINE: u16 = 53;
const TYPE_STATE_MACHINE_NUMBER: u16 = 56;
const TYPE_STATE_MACHINE_LAYER: u16 = 57;
const TYPE_STATE_MACHINE_TRIGGER: u16 = 58;
const TYPE_STATE_MACHINE_BOOL: u16 = 59;
const TYPE_ANIMATION_STATE: u16 = 61;
const TYPE_ANY_STATE: u16 = 62;
const TYPE_ENTRY_STATE: u16 = 63;
const TYPE_EXIT_STATE: u16 = 64;
pub(crate) const TYPE_STATE_TRANSITION: u16 = 65;
const TYPE_TRANSITION_TRIGGER_CONDITION: u16 = 68;
const TYPE_TRANSITION_NUMBER_CONDITION: u16 = 70;
const TYPE_TRANSITION_BOOL_CONDITION: u16 = 71;
const TYPE_BLEND_STATE_DIRECT: u16 = 73;
const TYPE_BLEND_ANIMATION_1D: u16 = 75;
const TYPE_BLEND_STATE_1D_INPUT: u16 = 76;
const TYPE_BLEND_ANIMATION_DIRECT: u16 = 77;
const TYPE_KEYFRAME_BOOL: u16 = 84;
const TYPE_KEYFRAME_STRING: u16 = 142;
const TYPE_KEYFRAME_CALLBACK: u16 = 171;
/// Nuxie's `KeyFrameHaptic` (`defs/nuxie/keyframe_haptic.json`).
const TYPE_KEYFRAME_HAPTIC: u16 = 60010;
const PROP_KEYFRAME_HAPTIC_DURATION_MS: u16 = 60055;
const PROP_KEYFRAME_HAPTIC_INTENSITY: u16 = 60056;
const TYPE_STATE_MACHINE_LISTENER_SINGLE: u16 = 114;
const TYPE_LISTENER_TRIGGER_CHANGE: u16 = 115;
const TYPE_LISTENER_BOOL_CHANGE: u16 = 117;
const TYPE_LISTENER_NUMBER_CHANGE: u16 = 118;
const TYPE_LISTENER_FIRE_EVENT: u16 = 168;
const TYPE_SCRIPTED_LISTENER_ACTION: u16 = 646;
const TYPE_STATE_MACHINE_FIRE_EVENT: u16 = 169;
const TYPE_VIEW_MODEL_INSTANCE_COLOR: u16 = 426;
const TYPE_VIEW_MODEL_INSTANCE_LIST_ITEM: u16 = 427;
const TYPE_VIEW_MODEL_PROPERTY_NUMBER: u16 = 431;
const TYPE_VIEW_MODEL_INSTANCE_ENUM: u16 = 432;
const TYPE_VIEW_MODEL_INSTANCE_STRING: u16 = 433;
const TYPE_VIEW_MODEL_PROPERTY_LIST: u16 = 434;
const TYPE_VIEW_MODEL: u16 = 435;
const TYPE_VIEW_MODEL_PROPERTY_VIEW_MODEL: u16 = 436;
const TYPE_VIEW_MODEL_INSTANCE: u16 = 437;
const TYPE_VIEW_MODEL_PROPERTY_COLOR: u16 = 440;
const TYPE_VIEW_MODEL_INSTANCE_LIST: u16 = 441;
const TYPE_VIEW_MODEL_INSTANCE_NUMBER: u16 = 442;
const TYPE_VIEW_MODEL_PROPERTY_STRING: u16 = 443;
const TYPE_VIEW_MODEL_INSTANCE_VIEW_MODEL: u16 = 444;
const TYPE_DATA_BIND_CONTEXT: u16 = 447;
const TYPE_VIEW_MODEL_PROPERTY_BOOLEAN: u16 = 448;
const TYPE_VIEW_MODEL_INSTANCE_BOOLEAN: u16 = 449;
const TYPE_KEYFRAME_UINT: u16 = 450;
const TYPE_CUSTOM_PROPERTY_NUMBER: u16 = 127;
const TYPE_EVENT: u16 = 128;
const TYPE_OPEN_URL_EVENT: u16 = 131;
const TYPE_CUSTOM_PROPERTY_BOOLEAN: u16 = 129;
const TYPE_CUSTOM_PROPERTY_STRING: u16 = 130;
const TYPE_BINDABLE_PROPERTY_STRING: u16 = 471;
const TYPE_BINDABLE_PROPERTY_BOOLEAN: u16 = 472;
const TYPE_BINDABLE_PROPERTY_NUMBER: u16 = 473;
const TYPE_BINDABLE_PROPERTY_ENUM: u16 = 474;
const TYPE_BINDABLE_PROPERTY_COLOR: u16 = 475;
const TYPE_TRANSITION_PROPERTY_VIEW_MODEL_COMPARATOR: u16 = 479;
const TYPE_TRANSITION_VALUE_BOOLEAN_COMPARATOR: u16 = 481;
const TYPE_TRANSITION_VIEW_MODEL_CONDITION: u16 = 482;
const TYPE_TRANSITION_VALUE_COLOR_COMPARATOR: u16 = 483;
const TYPE_TRANSITION_VALUE_NUMBER_COMPARATOR: u16 = 484;
const TYPE_TRANSITION_VALUE_ENUM_COMPARATOR: u16 = 485;
const TYPE_TRANSITION_VALUE_STRING_COMPARATOR: u16 = 486;
const TYPE_LISTENER_VIEW_MODEL_CHANGE: u16 = 487;
const TYPE_VIEW_MODEL_INSTANCE_TRIGGER: u16 = 501;
const TYPE_VIEW_MODEL_PROPERTY_TRIGGER: u16 = 502;
const TYPE_BINDABLE_PROPERTY_TRIGGER: u16 = 503;
const TYPE_TRANSITION_VALUE_TRIGGER_COMPARATOR: u16 = 505;
const TYPE_VIEW_MODEL_PROPERTY_ENUM: u16 = 509;
const TYPE_BLEND_STATE_1D_VIEW_MODEL: u16 = 528;
const TYPE_VIEW_MODEL_PROPERTY_SYMBOL_LIST_INDEX: u16 = 564;
const TYPE_VIEW_MODEL_INSTANCE_SYMBOL_LIST_INDEX: u16 = 566;
const TYPE_BINDABLE_PROPERTY_LIST: u16 = 590;
const TYPE_STATE_MACHINE_FIRE_TRIGGER: u16 = 614;

// These records are ImportContext-owned definitions, not visual artboard
// children. Keep their independent families after the scene compiler's
// visual/background scopes in the same construction order as typed Scene
// authoring: events, timelines, then machines. Dependencies below still order
// each family's descendants.
const EVENT_IMPORT_SORT_SCOPE: &str = "zzzz9000-event";
const LINEAR_ANIMATION_IMPORT_SORT_SCOPE: &str = "zzzzz-animation";
const STATE_MACHINE_IMPORT_SORT_SCOPE: &str = "zzzzzz-state-machine";

const PROP_COMPONENT_NAME: u16 = 4;
const PROP_OPEN_URL: u16 = 248;
const PROP_OPEN_URL_TARGET: u16 = 249;
const PROP_KEYED_OBJECT_OBJECT_ID: u16 = 51;
const PROP_KEYED_PROPERTY_PROPERTY_KEY: u16 = 53;
const PROP_TEXT_VALUE_RUN_TEXT: u16 = 268;
const PROP_ANIMATION_NAME: u16 = 55;
const PROP_LINEAR_FPS: u16 = 56;
const PROP_LINEAR_DURATION: u16 = 57;
const PROP_LINEAR_SPEED: u16 = 58;
const PROP_LINEAR_LOOP_VALUE: u16 = 59;
const PROP_LINEAR_WORK_START: u16 = 60;
const PROP_LINEAR_WORK_END: u16 = 61;
const PROP_LINEAR_ENABLE_WORK_AREA: u16 = 62;
const PROP_CUBIC_X1: u16 = 63;
const PROP_CUBIC_Y1: u16 = 64;
const PROP_CUBIC_X2: u16 = 65;
const PROP_CUBIC_Y2: u16 = 66;
const PROP_ELASTIC_EASING: u16 = 405;
const PROP_ELASTIC_AMPLITUDE: u16 = 406;
const PROP_ELASTIC_PERIOD: u16 = 407;
/// The spring's bounce, its duration form (nux-runtime defs/nuxie).
const PROP_SPRING_BOUNCE: u16 = 60029;
const PROP_KEYFRAME_FRAME: u16 = 67;
const PROP_KEYFRAME_INTERPOLATION_TYPE: u16 = 68;
const PROP_KEYFRAME_INTERPOLATOR_ID: u16 = 69;
const PROP_KEYFRAME_DOUBLE_VALUE: u16 = 70;
const PROP_KEYFRAME_COLOR_VALUE: u16 = 88;
const PROP_KEYFRAME_ID_VALUE: u16 = 122;
const PROP_STATE_MACHINE_COMPONENT_NAME: u16 = 138;
const PROP_STATE_MACHINE_NUMBER_VALUE: u16 = 140;
const PROP_STATE_MACHINE_BOOL_VALUE: u16 = 141;
const PROP_ANIMATION_STATE_ANIMATION_ID: u16 = 149;
const PROP_STATE_TRANSITION_STATE_TO_ID: u16 = 151;
const PROP_STATE_TRANSITION_FLAGS: u16 = 152;
const PROP_TRANSITION_INPUT_ID: u16 = 155;
const PROP_TRANSITION_OP_VALUE: u16 = 156;
const PROP_TRANSITION_NUMBER_VALUE: u16 = 157;
const PROP_STATE_TRANSITION_DURATION: u16 = 158;
pub(crate) const PROP_STATE_TRANSITION_EXIT_TIME: u16 = 160;
const PROP_BLEND_ANIMATION_ANIMATION_ID: u16 = 165;
const PROP_BLEND_ANIMATION_1D_VALUE: u16 = 166;
const PROP_BLEND_STATE_1D_INPUT_ID: u16 = 167;
const PROP_BLEND_ANIMATION_DIRECT_INPUT_ID: u16 = 168;
const PROP_KEYFRAME_BOOL_VALUE: u16 = 181;
const PROP_CUSTOM_PROPERTY_NUMBER_VALUE: u16 = 243;
const PROP_CUSTOM_PROPERTY_BOOLEAN_VALUE: u16 = 245;
const PROP_CUSTOM_PROPERTY_STRING_VALUE: u16 = 246;
const PROP_LISTENER_TARGET_ID: u16 = 224;
const PROP_LISTENER_TYPE_VALUE: u16 = 225;
const PROP_LISTENER_INPUT_ID: u16 = 227;
const PROP_LISTENER_BOOL_VALUE: u16 = 228;
const PROP_LISTENER_NUMBER_VALUE: u16 = 229;
const PROP_SCRIPTED_LISTENER_SCRIPT_ASSET_ID: u16 = 930;
const PROP_KEYFRAME_STRING_VALUE: u16 = 280;
const PROP_ADVANCEABLE_STATE_SPEED: u16 = 292;
const PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE: u16 = 297;
const PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE: u16 = 298;
const PROP_LISTENER_FIRE_EVENT_ID: u16 = 389;
const PROP_STATE_MACHINE_FIRE_EVENT_ID: u16 = 392;
const PROP_STATE_MACHINE_FIRE_OCCURS_VALUE: u16 = 393;
const PROP_STATE_MACHINE_LISTENER_EVENT_ID: u16 = 399;
const PROP_STATE_MACHINE_LISTENER_VIEW_MODEL_PATH_IDS: u16 = 868;
const PROP_LINEAR_QUANTIZE: u16 = 376;
const PROP_LAYER_STATE_FLAGS: u16 = 536;
const PROP_STATE_TRANSITION_RANDOM_WEIGHT: u16 = 537;
/// StateTransition's `isHold`, the runtime's fork-band augmentation
/// (UNIV-5820): a transition to its own state that holds the layer.
const PROP_STATE_TRANSITION_IS_HOLD: u16 = 60023;
const PROP_VIEW_MODEL_INSTANCE_LIST_ITEM_VIEW_MODEL_ID: u16 = 549;
const PROP_VIEW_MODEL_INSTANCE_LIST_ITEM_INSTANCE_ID: u16 = 550;
const PROP_VIEW_MODEL_INSTANCE_VALUE_PROPERTY_ID: u16 = 554;
const PROP_VIEW_MODEL_INSTANCE_COLOR_VALUE: u16 = 555;
const PROP_VIEW_MODEL_COMPONENT_NAME: u16 = 557;
const PROP_VIEW_MODEL_INSTANCE_ENUM_VALUE: u16 = 560;
const PROP_VIEW_MODEL_INSTANCE_STRING_VALUE: u16 = 561;
const PROP_VIEW_MODEL_PROPERTY_VIEW_MODEL_REFERENCE_ID: u16 = 565;
const PROP_VIEW_MODEL_INSTANCE_VIEW_MODEL_ID: u16 = 566;
const PROP_VIEW_MODEL_INSTANCE_NUMBER_VALUE: u16 = 575;
const PROP_VIEW_MODEL_INSTANCE_VIEW_MODEL_VALUE: u16 = 577;
const PROP_DATA_BIND_PROPERTY_KEY: u16 = 586;
const PROP_DATA_BIND_FLAGS: u16 = 587;
const PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS: u16 = 588;
// Data converters (safe-area env binds). converterId properties are ORDINAL
// indexes into the file-order converter list (BackboardImporter), not core
// ids — ordinals are assigned at emission and enforced by anchoring every
// converter to the backboard with sequenced sort keys.
const TYPE_DATA_CONVERTER_GROUP_ITEM: u16 = 498;
const TYPE_DATA_CONVERTER_GROUP: u16 = 499;
const TYPE_DATA_CONVERTER_OPERATION_VALUE: u16 = 500;
const TYPE_DATA_CONVERTER_BOOLEAN_NEGATE: u16 = 535;
const TYPE_DATA_CONVERTER_FORMULA: u16 = 536;
const TYPE_FORMULA_TOKEN_ARGUMENT_SEPARATOR: u16 = 538;
const TYPE_FORMULA_TOKEN_PARENTHESIS_CLOSE: u16 = 540;
const TYPE_FORMULA_TOKEN_FUNCTION: u16 = 542;
const TYPE_FORMULA_TOKEN_VALUE: u16 = 543;
const TYPE_FORMULA_TOKEN_INPUT: u16 = 545;
const PROP_DATA_BIND_CONVERTER_ID: u16 = 660;
const PROP_DATA_CONVERTER_GROUP_ITEM_CONVERTER_ID: u16 = 679;
const PROP_DATA_CONVERTER_OPERATION_TYPE: u16 = 682;
const PROP_DATA_CONVERTER_OPERATION_VALUE: u16 = 681;
const PROP_FORMULA_TOKEN_FUNCTION_TYPE: u16 = 776;
const PROP_FORMULA_TOKEN_VALUE: u16 = 777;
// rive::ArithmeticOperation / rive::FunctionType ordinals.
const ARITHMETIC_OPERATION_ADD: u32 = 0;
const ARITHMETIC_OPERATION_SUBTRACT: u32 = 1;
const ARITHMETIC_OPERATION_MULTIPLY: u32 = 2;
const ARITHMETIC_OPERATION_DIVIDE: u32 = 3;
// Historical rive::FunctionType ordinals.
const FORMULA_FUNCTION_TYPE_MIN: u32 = 0;
const FORMULA_FUNCTION_TYPE_MAX: u32 = 1;
const PROP_VIEW_MODEL_INSTANCE_BOOLEAN_VALUE: u16 = 593;
const PROP_KEYFRAME_UINT_VALUE: u16 = 631;
const PROP_BINDABLE_PROPERTY_BOOLEAN_VALUE: u16 = 634;
const PROP_BINDABLE_PROPERTY_STRING_VALUE: u16 = 635;
const PROP_BINDABLE_PROPERTY_NUMBER_VALUE: u16 = 636;
const PROP_BINDABLE_PROPERTY_ENUM_VALUE: u16 = 637;
const PROP_BINDABLE_PROPERTY_COLOR_VALUE: u16 = 638;
const PROP_TRANSITION_VALUE_BOOLEAN_VALUE: u16 = 647;
const PROP_TRANSITION_VIEW_MODEL_OP_VALUE: u16 = 650;
const PROP_TRANSITION_VALUE_COLOR_VALUE: u16 = 651;
const PROP_TRANSITION_VALUE_NUMBER_VALUE: u16 = 652;
const PROP_TRANSITION_VALUE_ENUM_VALUE: u16 = 653;
const PROP_TRANSITION_VALUE_STRING_VALUE: u16 = 654;
const PROP_BINDABLE_PROPERTY_INTEGER_VALUE: u16 = 686;
const PROP_VIEW_MODEL_INSTANCE_TRIGGER_VALUE: u16 = 687;
const PROP_TRANSITION_VALUE_TRIGGER_VALUE: u16 = 689;
const PROP_VIEW_MODEL_INSTANCE_SYMBOL_LIST_INDEX_VALUE: u16 = 814;
const PROP_BINDABLE_PROPERTY_LIST_VALUE: u16 = 835;
const PROP_STATE_MACHINE_FIRE_TRIGGER_PATH_IDS: u16 = 871;
const PROP_VIEW_MODEL_PROPERTY_SYMBOL_TYPE: u16 = 875;
const PROP_ARTBOARD_COMPONENT_LIST_SOURCE: u16 = 800;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationGraphValidationError {
    pub code: String,
    pub category: String,
    pub path: String,
}

impl AnimationGraphValidationError {
    fn new(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            category: animation_graph_diagnostic_category(code).to_string(),
            path: path.into(),
        }
    }
}

fn animation_graph_diagnostic_category(code: &str) -> &'static str {
    match code {
        "animation.keyed_object.unresolved_session_index"
        | "animation.keyed_object.unresolved_publish_object_id"
        | "animation.session.ffi_rejected"
        | "animation.publish.registry_mismatch" => "runtime_error",
        "animation.databind.unsupported_source"
        | "animation.databind.unsupported_target"
        | "animation.converter.unsupported"
        | "animation.viewmodel.unsupported_property_type"
        | "animation.viewmodel.native_parity_unsupported" => "unsupported_engine_binding",
        "animation.schema.unknown_primitive"
        | "animation.transition.unsupported_condition_type"
        | "animation.blend.unsupported_mix_source"
        | "animation.keyed_property.unsupported_value_type"
        | "animation.keyed_property.unsupported_mix_behavior"
        | "animation.listener.unsupported" => "unsupported_engine_primitive",
        _ => "invalid_payload",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnimationGraphSnapshot {
    pub schema_version: u32,
    pub kind: String,
    pub linear_animations: Vec<LinearAnimation>,
    #[serde(default)]
    pub events: Vec<AnimationEvent>,
    pub state_machines: Vec<StateMachine>,
    #[serde(default)]
    pub view_models: Vec<Value>,
    #[serde(default)]
    pub view_model_instances: Vec<Value>,
    #[serde(default)]
    pub converters: Option<Value>,
    #[serde(default)]
    pub data_binds: Vec<DataBind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnimationEvent {
    pub id: String,
    #[serde(default)]
    pub open_url: Option<AnimationOpenUrl>,
    pub name: Option<String>,
    #[serde(default)]
    pub artboard_id: Option<String>,
    #[serde(default)]
    pub properties: Vec<AnimationEventProperty>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnimationOpenUrl {
    pub url: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AnimationEventProperty {
    String {
        id: String,
        name: String,
        value: String,
    },
    Number {
        id: String,
        name: String,
        value: f32,
    },
    Boolean {
        id: String,
        name: String,
        value: bool,
    },
}

impl AnimationEventProperty {
    fn id(&self) -> &str {
        match self {
            Self::String { id, .. } | Self::Number { id, .. } | Self::Boolean { id, .. } => id,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::String { name, .. } | Self::Number { name, .. } | Self::Boolean { name, .. } => {
                name
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinearAnimation {
    pub id: String,
    pub name: Option<String>,
    #[serde(default)]
    pub artboard_id: Option<String>,
    pub fps: f32,
    pub duration: f32,
    pub speed: f32,
    pub loop_value: u8,
    pub enable_work_area: Option<bool>,
    pub work_start: Option<f32>,
    pub work_end: Option<f32>,
    pub quantize: Option<bool>,
    pub keyed_objects: Vec<KeyedObject>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyedObject {
    pub id: String,
    pub object_key: String,
    pub keyed_properties: Vec<KeyedProperty>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyedProperty {
    pub id: String,
    pub property_key: u16,
    pub value_type: KeyedPropertyValueType,
    pub mix_behavior: KeyedPropertyMixBehavior,
    pub key_frames: Vec<KeyFrame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyedPropertyValueType {
    Number,
    Color,
    Boolean,
    Uint,
    Id,
    String,
    /// A key that holds no value and reports its keyed property when the
    /// timeline plays past its frame (the engine's `KeyFrameCallback`), as
    /// an `Event`'s `trigger` keyed fires the event. Its value is not read,
    /// and it eases along nothing.
    Callback,
    /// A haptic pulse key (`KeyFrameHaptic`, type `60010`) carrying two
    /// properties (`durationMs` `60055` and `intensity` `60056`) encoded in
    /// `KeyFrame.value` as `{"durationMs": <u32>, "intensity": <f32>}`.
    /// Extends `KeyFrame` (not `InterpolatingKeyFrame`) and eases along nothing.
    Haptic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyedPropertyMixBehavior {
    Interpolate,
    Discrete,
    ForceFullMix,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyFrame {
    pub id: String,
    pub frame: f32,
    pub value_type: KeyedPropertyValueType,
    pub value: Value,
    pub interpolation: Option<KeyFrameInterpolation>,
}

impl KeyFrame {
    /// Construct a `KeyFrameHaptic` entry without requiring callers to depend on `serde_json`.
    pub fn haptic(id: String, frame: f32, duration_ms: u32, intensity: f32) -> Self {
        Self {
            id,
            frame,
            value_type: KeyedPropertyValueType::Haptic,
            value: serde_json::json!({
                "durationMs": duration_ms,
                "intensity": intensity,
            }),
            interpolation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum KeyFrameInterpolation {
    Hold,
    Linear,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    CubicValue { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// Rive's `ElasticInterpolator`: the segment rings about its end.
    Elastic { easing: KeyFrameElasticEasing, amplitude: f32, period: f32 },
    /// Nuxie's `SpringInterpolator` at bounce 0: it fills the segment and
    /// lands on its end without passing it. The strength, from 0 to 1, no
    /// longer changes the curve (`nuxie_scene_compiler::spring_easing`).
    Spring { strength: f32 },
    /// Nuxie's `SpringInterpolator` at the bounce its strength, from 0 to 1,
    /// stands for: it passes its end and settles on it.
    Bouncy { strength: f32 },
}

/// Whether a cubic key's time, `x(t)` from `x(0) = 0` through the controls
/// `x1` and `x2` to `x(1) = 1`, never moves backward as `t` runs from 0 to
/// 1: the one shape the runtime's solver plays, finding each time's `t`
/// along a time that only moves forward.
///
/// Decided from the derivative, with no sampling: `x'(t) / 3` is the
/// quadratic `a (1 - t)² + 2 b (1 - t) t + c t²` with `a = x1`,
/// `b = x2 - x1` and `c = 1 - x2`, which is at least 0 over 0 to 1 exactly
/// when `a` and `c` are, and `b` is too or `b² ≤ a c` (with `b` below 0
/// it is least at `t = (a - b) / (a - 2b + c)`, where it is
/// `(a c - b²) / (a - 2b + c)`). Every curve with `x1` and `x2` from 0
/// to 1 passes, as CSS's `cubic-bezier()` does; a part cut from one may
/// pass with either outside it.
pub fn cubic_time_moves_forward(x1: f32, x2: f32) -> bool {
    let (x1, x2) = (f64::from(x1), f64::from(x2));
    if !(x1.is_finite() && x2.is_finite() && x1 >= 0.0 && x2 <= 1.0) {
        return false;
    }
    // Both within 0 to 1: `x1 (1 - x2) - (x1 - x2)²` is
    // `x1 (1 - x1) + x2 (x1 - x2)`, at least 0 when `x1 > x2`.
    if x1 <= 1.0 && x2 >= 0.0 || x2 >= x1 {
        return true;
    }
    let middle = x2 - x1;
    middle * middle <= x1 * (1.0 - x2)
}

/// Which end of a segment an elastic interpolator rings at, Rive's
/// `easingValue` 0, 1 and 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyFrameElasticEasing {
    In,
    Out,
    InOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateMachine {
    pub id: String,
    pub name: Option<String>,
    #[serde(default)]
    pub artboard_id: Option<String>,
    #[serde(default)]
    pub inputs: Vec<StateMachineInput>,
    #[serde(default)]
    pub listeners: Vec<StateMachineListener>,
    pub layers: Vec<StateMachineLayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StateMachineInput {
    Number {
        id: String,
        name: String,
        default_value: Option<f32>,
    },
    Boolean {
        id: String,
        name: String,
        default_value: Option<bool>,
    },
    Trigger {
        id: String,
        name: String,
    },
}

impl StateMachineInput {
    fn id(&self) -> &str {
        match self {
            Self::Number { id, .. } | Self::Boolean { id, .. } | Self::Trigger { id, .. } => id,
        }
    }

    fn kind(&self) -> StateMachineInputKind {
        match self {
            Self::Number { .. } => StateMachineInputKind::Number,
            Self::Boolean { .. } => StateMachineInputKind::Boolean,
            Self::Trigger { .. } => StateMachineInputKind::Trigger,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateMachineLayer {
    pub id: String,
    /// Editor-only provenance for layers made from authored handlers and show rules.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated: bool,
    pub name: Option<String>,
    pub states: Vec<LayerState>,
    pub transitions: Vec<StateTransition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum LayerState {
    Entry {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
    Any {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
    Exit {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
    Animation {
        id: String,
        animation_id: Option<String>,
        speed: Option<f32>,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
    #[serde(rename = "blend1D")]
    Blend1D {
        id: String,
        value: BlendValueSource,
        animations: Vec<BlendAnimation1D>,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
    #[serde(rename = "blendDirect")]
    BlendDirect {
        id: String,
        animations: Vec<BlendAnimationDirect>,
        random: Option<bool>,
        reset: Option<bool>,
        #[serde(default)]
        fire_actions: Vec<StateFireAction>,
    },
}

impl LayerState {
    /// The state's kind, as the runtime's hold rule reads it.
    fn hold_kind(&self) -> HoldStateKind {
        match self {
            Self::Entry { .. } => HoldStateKind::Entry,
            Self::Any { .. } => HoldStateKind::Any,
            Self::Exit { .. } => HoldStateKind::Exit,
            Self::Animation { .. } | Self::Blend1D { .. } | Self::BlendDirect { .. } => {
                HoldStateKind::Other
            }
        }
    }

    fn id(&self) -> &str {
        match self {
            Self::Entry { id, .. }
            | Self::Any { id, .. }
            | Self::Exit { id, .. }
            | Self::Animation { id, .. }
            | Self::Blend1D { id, .. }
            | Self::BlendDirect { id, .. } => id,
        }
    }

    fn flags(&self) -> u32 {
        let (random, reset) = match self {
            Self::Entry { random, reset, .. }
            | Self::Any { random, reset, .. }
            | Self::Exit { random, reset, .. }
            | Self::Animation { random, reset, .. }
            | Self::Blend1D { random, reset, .. }
            | Self::BlendDirect { random, reset, .. } => (*random, *reset),
        };
        u32::from(random.unwrap_or(false)) | (u32::from(reset.unwrap_or(false)) << 1)
    }

    fn fire_actions(&self) -> &[StateFireAction] {
        match self {
            Self::Entry { fire_actions, .. }
            | Self::Any { fire_actions, .. }
            | Self::Exit { fire_actions, .. }
            | Self::Animation { fire_actions, .. }
            | Self::Blend1D { fire_actions, .. }
            | Self::BlendDirect { fire_actions, .. } => fire_actions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StateFireOccurs {
    AtStart,
    AtEnd,
}

impl StateFireOccurs {
    fn ffi_value(self) -> u32 {
        match self {
            Self::AtStart => 0,
            Self::AtEnd => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StateFireAction {
    FireEvent {
        id: String,
        event_object_key: String,
        occurs: Option<StateFireOccurs>,
    },
    FireTrigger {
        id: String,
        #[serde(rename = "ref")]
        property_ref: BindablePropertyRef,
        occurs: Option<StateFireOccurs>,
    },
}

impl StateFireAction {
    fn id(&self) -> &str {
        match self {
            Self::FireEvent { id, .. } | Self::FireTrigger { id, .. } => id,
        }
    }

    fn occurs(&self) -> StateFireOccurs {
        match self {
            Self::FireEvent { occurs, .. } | Self::FireTrigger { occurs, .. } => {
                occurs.unwrap_or(StateFireOccurs::AtStart)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlendAnimation1D {
    pub id: String,
    pub animation_id: String,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlendAnimationDirect {
    pub id: String,
    pub animation_id: String,
    pub mix: BlendValueSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BlendValueSource {
    Literal {
        value: f32,
    },
    StateMachineInput {
        input_id: String,
    },
    BindableProperty {
        #[serde(rename = "ref")]
        property_ref: BindablePropertyRef,
    },
    /// A 1D blend with no number to follow: Rive's blend with no input,
    /// which plays as if the number were 0. Never a direct blend's mix.
    Unset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateTransition {
    pub id: String,
    pub from_state_id: String,
    pub to_state_id: String,
    #[serde(default)]
    pub conditions: Vec<StateTransitionCondition>,
    #[serde(default)]
    pub fire_actions: Vec<StateFireAction>,
    pub mix: Option<f32>,
    pub mix_time_mode: Option<MixTimeMode>,
    pub exit_time: Option<f32>,
    pub exit_time_mode: Option<ExitTimeMode>,
    pub random_weight: Option<f32>,
    pub enable_exit_time: Option<bool>,
    pub enable_early_exit: Option<bool>,
    pub pause_on_exit: Option<bool>,
    /// A hold (UNIV-5820): a transition to its own state that the layer
    /// stands still on while its conditions pass.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MixTimeMode {
    Milliseconds,
    Normalized,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExitTimeMode {
    Seconds,
    Normalized,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StateTransitionCondition {
    Input {
        input_id: String,
        comparator: TransitionComparator,
        value: Option<Value>,
    },
    BindableProperty {
        #[serde(rename = "ref")]
        property_ref: BindablePropertyRef,
        comparator: BindableTransitionComparator,
        value: Option<Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateMachineListener {
    pub id: String,
    pub name: Option<String>,
    pub target_object_key: String,
    pub listener_type: StateMachineListenerType,
    pub event_object_key: Option<String>,
    pub source: Option<BindablePropertyRef>,
    pub actions: Vec<ListenerAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StateMachineListenerType {
    Enter,
    Exit,
    Down,
    Up,
    Move,
    Event,
    Click,
    DragStart,
    DragEnd,
    Drag,
    ViewModel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ListenerAction {
    TriggerChange {
        id: String,
        input_id: String,
    },
    BoolChange {
        id: String,
        input_id: String,
        value: Option<ListenerBoolValue>,
    },
    NumberChange {
        id: String,
        input_id: String,
        value: f32,
    },
    FireEvent {
        id: String,
        event_object_key: String,
    },
    ViewModelChange {
        id: String,
        #[serde(rename = "ref")]
        property_ref: BindablePropertyRef,
        value: Option<Value>,
        guard_ref: Option<BindablePropertyRef>,
        guard_converter_id: Option<String>,
    },
    /// Invokes an embedded ScriptAsset's `performAction` (rive-native
    /// ScriptedListenerAction) — the device-script-delivery invocation model.
    ScriptedAction {
        id: String,
        script_asset_id: u32,
    },
}

impl ListenerAction {
    fn id(&self) -> &str {
        match self {
            Self::TriggerChange { id, .. }
            | Self::BoolChange { id, .. }
            | Self::NumberChange { id, .. }
            | Self::FireEvent { id, .. }
            | Self::ViewModelChange { id, .. }
            | Self::ScriptedAction { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ListenerBoolValue {
    Boolean(bool),
    Toggle(ListenerBoolToggle),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ListenerBoolToggle {
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionComparator {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Fired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindableTransitionComparator {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Fired,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindablePropertyRef {
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DataBind {
    pub id: String,
    pub source: BindablePropertyRef,
    pub target: DataBindTarget,
    pub direction: DataBindDirection,
    pub converter_id: Option<String>,
    pub flags: Option<DataBindFlags>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DataBindTarget {
    StateMachineInput {
        machine_id: String,
        input_id: String,
    },
    TransitionDuration {
        transition_id: String,
    },
    BlendValue {
        state_id: String,
    },
    DirectBlendMix {
        blend_animation_id: String,
    },
    KeyedProperty {
        object_key: String,
        property_key: u16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DataBindDirection {
    ToTarget,
    ToSource,
    TwoWay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DataBindFlags {
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
    pub name_based: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPublishKeyedObjectTarget {
    pub animation_id: String,
    pub keyed_object_id: String,
    pub object_key: String,
    pub object_id: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationGraphRuntimeObjectOutput {
    pub objects: Vec<RuntimeGraphObjectSpec>,
    pub report: AnimationGraphPublishReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationGraphPublishReport {
    pub object_ids_by_object_key: BTreeMap<String, u32>,
    pub event_count: usize,
    pub custom_property_count: usize,
    pub view_model_count: usize,
    pub view_model_property_count: usize,
    pub view_model_instance_count: usize,
    pub view_model_instance_value_count: usize,
    pub linear_animation_count: usize,
    pub state_machine_count: usize,
    pub state_machine_input_count: usize,
    pub state_machine_listener_count: usize,
    pub listener_action_count: usize,
    pub state_fire_action_count: usize,
    pub state_machine_layer_count: usize,
    pub layer_state_count: usize,
    pub blend_animation_count: usize,
    pub state_transition_count: usize,
    pub transition_condition_count: usize,
    pub keyed_object_count: usize,
    pub keyed_property_count: usize,
    pub key_frame_count: usize,
    pub cubic_interpolator_count: usize,
    pub bindable_property_count: usize,
    pub data_bind_count: usize,
}

pub fn validate_animation_graph_snapshot(
    snapshot: &AnimationGraphSnapshot,
) -> Result<(), AnimationGraphValidationError> {
    validate_animation_graph_snapshot_with_empty_channels(snapshot, false)
}

/// Authored channels may remain after their last key is deleted. They retain
/// identities and metadata; runtime lowering must omit them before emission.
pub fn validate_authored_animation_graph_snapshot(
    snapshot: &AnimationGraphSnapshot,
) -> Result<(), AnimationGraphValidationError> {
    validate_animation_graph_snapshot_with_empty_channels(snapshot, true)
}

fn validate_animation_graph_snapshot_with_empty_channels(
    snapshot: &AnimationGraphSnapshot,
    allow_empty_channels: bool,
) -> Result<(), AnimationGraphValidationError> {
    if snapshot.schema_version != 1 {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.unknown_primitive",
            "$.schemaVersion",
        ));
    }
    if snapshot.kind != "animationGraphSnapshot" {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.unknown_primitive",
            "$.kind",
        ));
    }

    let mut ids = HashSet::new();
    let mut animation_ids = HashSet::new();
    let mut animation_artboard_ids_by_id = HashMap::new();
    let mut refs = AnimationGraphReferenceIndex::default();
    refs.converter_ids = parse_publish_converters(snapshot.converters.as_ref())
        .into_keys()
        .collect();
    for (animation_index, animation) in snapshot.linear_animations.iter().enumerate() {
        validate_linear_animation(
            animation,
            format!("$.linearAnimations[{animation_index}]"),
            &mut ids,
            &mut animation_ids,
            allow_empty_channels,
        )?;
        animation_artboard_ids_by_id.insert(animation.id.clone(), animation.artboard_id.clone());
    }
    for (event_index, event) in snapshot.events.iter().enumerate() {
        validate_animation_event(event, format!("$.events[{event_index}]"), &mut ids)?;
    }
    for (machine_index, machine) in snapshot.state_machines.iter().enumerate() {
        validate_state_machine(
            machine,
            format!("$.stateMachines[{machine_index}]"),
            &mut ids,
            &animation_artboard_ids_by_id,
            &snapshot.view_models,
            &mut refs,
        )?;
    }
    for (data_bind_index, data_bind) in snapshot.data_binds.iter().enumerate() {
        validate_data_bind(
            data_bind,
            format!("$.dataBinds[{data_bind_index}]"),
            &mut ids,
            &snapshot.view_models,
            &refs,
        )?;
    }
    Ok(())
}

pub fn resolve_publish_keyed_object_targets(
    snapshot: &AnimationGraphSnapshot,
    object_ids_by_key: &HashMap<String, u32>,
) -> Result<Vec<ResolvedPublishKeyedObjectTarget>, AnimationGraphValidationError> {
    validate_animation_graph_snapshot(snapshot)?;
    let mut targets = Vec::new();
    for animation in &snapshot.linear_animations {
        for keyed_object in &animation.keyed_objects {
            let object_id = object_ids_by_key
                .get(&keyed_object.object_key)
                .copied()
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.keyed_object.unresolved_publish_object_id",
                        format!("$.linearAnimations[{}].keyedObjects", animation.id),
                    )
                })?;
            targets.push(ResolvedPublishKeyedObjectTarget {
                animation_id: animation.id.clone(),
                keyed_object_id: keyed_object.id.clone(),
                object_key: keyed_object.object_key.clone(),
                object_id,
            });
        }
    }
    Ok(targets)
}

#[derive(Debug, Clone)]
struct EmittedViewModel {
    id: String,
    name: String,
    properties: Map<String, Value>,
}

#[derive(Debug, Clone)]
struct EmittedViewModelInstance {
    id: String,
    view_model_id: String,
    name: Option<String>,
    values: Map<String, Value>,
}

#[derive(Debug, Clone, Default)]
struct ViewModelPublishPlan {
    view_models: Vec<EmittedViewModel>,
    view_model_index_by_id: HashMap<String, u32>,
    instances: Vec<EmittedViewModelInstance>,
    instance_index_by_id: HashMap<String, u32>,
    instance_view_model_id_by_id: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default)]
struct ViewModelPublishCounts {
    view_model_count: usize,
    view_model_property_count: usize,
    view_model_instance_count: usize,
    view_model_instance_value_count: usize,
}

fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn object_string<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

fn object_u32(object: &Map<String, Value>, key: &str) -> Option<u32> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

fn object_property_type(property: &Value) -> Option<&str> {
    property
        .as_object()
        .and_then(|object| object_string(object, "type"))
}

fn object_property_id(property: &Value) -> Option<u32> {
    property
        .as_object()
        .and_then(|object| object_u32(object, "propertyId"))
}

fn sorted_view_model_properties(properties: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut entries = properties.iter().collect::<Vec<_>>();
    entries.sort_by(|(left_name, left), (right_name, right)| {
        object_property_id(left)
            .unwrap_or(u32::MAX)
            .cmp(&object_property_id(right).unwrap_or(u32::MAX))
            .then_with(|| left_name.cmp(right_name))
    });
    entries
}

fn inline_object_view_model_id(parent_id: &str, property_name: &str) -> String {
    format!("{parent_id}::{property_name}")
}

fn collect_inline_object_view_models(
    parent_id: &str,
    parent_name: &str,
    properties: &Map<String, Value>,
    out: &mut Vec<EmittedViewModel>,
    seen: &mut HashSet<String>,
) {
    for (property_name, property) in sorted_view_model_properties(properties) {
        if object_property_type(property) != Some("object") {
            continue;
        }
        let Some(schema) = property
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(Value::as_object)
            .cloned()
        else {
            continue;
        };
        let id = inline_object_view_model_id(parent_id, property_name);
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = format!("{parent_name}.{property_name}");
        out.push(EmittedViewModel {
            id: id.clone(),
            name: name.clone(),
            properties: schema.clone(),
        });
        collect_inline_object_view_models(&id, &name, &schema, out, seen);
    }
}

fn collect_emitted_view_models(view_models: &[Value]) -> Vec<EmittedViewModel> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for view_model in view_models {
        let Some(object) = as_object(view_model) else {
            continue;
        };
        let Some(id) = object_string(object, "id") else {
            continue;
        };
        if !seen.insert(id.to_string()) {
            continue;
        }
        let name = object_string(object, "name").unwrap_or(id).to_string();
        let properties = object
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        out.push(EmittedViewModel {
            id: id.to_string(),
            name: name.clone(),
            properties: properties.clone(),
        });
        collect_inline_object_view_models(id, &name, &properties, &mut out, &mut seen);
    }
    out
}

fn view_model_property_type_key(property: &Value) -> Option<u16> {
    match object_property_type(property)? {
        "number" => Some(TYPE_VIEW_MODEL_PROPERTY_NUMBER),
        "string" => Some(TYPE_VIEW_MODEL_PROPERTY_STRING),
        "boolean" => Some(TYPE_VIEW_MODEL_PROPERTY_BOOLEAN),
        "color" => Some(TYPE_VIEW_MODEL_PROPERTY_COLOR),
        "enum" => Some(TYPE_VIEW_MODEL_PROPERTY_ENUM),
        "trigger" => Some(TYPE_VIEW_MODEL_PROPERTY_TRIGGER),
        "list" => Some(TYPE_VIEW_MODEL_PROPERTY_LIST),
        "list_index" => Some(TYPE_VIEW_MODEL_PROPERTY_SYMBOL_LIST_INDEX),
        "object" | "viewModel" => Some(TYPE_VIEW_MODEL_PROPERTY_VIEW_MODEL),
        _ => None,
    }
}

fn view_model_instance_value_type_key(property: &Value) -> Option<u16> {
    match object_property_type(property)? {
        "number" => Some(TYPE_VIEW_MODEL_INSTANCE_NUMBER),
        "string" => Some(TYPE_VIEW_MODEL_INSTANCE_STRING),
        "boolean" => Some(TYPE_VIEW_MODEL_INSTANCE_BOOLEAN),
        "color" => Some(TYPE_VIEW_MODEL_INSTANCE_COLOR),
        "enum" => Some(TYPE_VIEW_MODEL_INSTANCE_ENUM),
        "trigger" => Some(TYPE_VIEW_MODEL_INSTANCE_TRIGGER),
        "list" => Some(TYPE_VIEW_MODEL_INSTANCE_LIST),
        "list_index" => Some(TYPE_VIEW_MODEL_INSTANCE_SYMBOL_LIST_INDEX),
        "object" | "viewModel" => Some(TYPE_VIEW_MODEL_INSTANCE_VIEW_MODEL),
        _ => None,
    }
}

fn view_model_reference_id(
    parent_id: &str,
    property_name: &str,
    property: &Value,
    plan: &ViewModelPublishPlan,
) -> Option<u32> {
    let property_object = property.as_object()?;
    let view_model_id = match object_property_type(property)? {
        "object" => inline_object_view_model_id(parent_id, property_name),
        "viewModel" => object_string(property_object, "viewModelId")?.to_string(),
        _ => return None,
    };
    plan.view_model_index_by_id.get(&view_model_id).copied()
}

fn collect_inline_object_instances(
    instance_id: &str,
    view_model_id: &str,
    values: &Map<String, Value>,
    view_models_by_id: &HashMap<String, EmittedViewModel>,
    out: &mut Vec<EmittedViewModelInstance>,
    seen: &mut HashSet<String>,
) {
    let Some(view_model) = view_models_by_id.get(view_model_id) else {
        return;
    };
    for (property_name, property) in sorted_view_model_properties(&view_model.properties) {
        if object_property_type(property) != Some("object") {
            continue;
        }
        let Some(child_values) = values
            .get(property_name)
            .and_then(Value::as_object)
            .cloned()
        else {
            continue;
        };
        let child_view_model_id = inline_object_view_model_id(view_model_id, property_name);
        let child_instance_id = inline_object_view_model_id(instance_id, property_name);
        if !seen.insert(child_instance_id.clone()) {
            continue;
        }
        out.push(EmittedViewModelInstance {
            id: child_instance_id.clone(),
            view_model_id: child_view_model_id.clone(),
            name: None,
            values: child_values.clone(),
        });
        collect_inline_object_instances(
            &child_instance_id,
            &child_view_model_id,
            &child_values,
            view_models_by_id,
            out,
            seen,
        );
    }
}

fn collect_emitted_view_model_instances(
    view_model_instances: &[Value],
    view_models: &[EmittedViewModel],
) -> Vec<EmittedViewModelInstance> {
    let view_models_by_id = view_models
        .iter()
        .map(|view_model| (view_model.id.clone(), view_model.clone()))
        .collect::<HashMap<_, _>>();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for instance in view_model_instances {
        let Some(object) = as_object(instance) else {
            continue;
        };
        let Some(id) = object_string(object, "instanceId") else {
            continue;
        };
        let Some(view_model_id) = object_string(object, "viewModelId") else {
            continue;
        };
        if !view_models_by_id.contains_key(view_model_id) || !seen.insert(id.to_string()) {
            continue;
        }
        let values = object
            .get("values")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        out.push(EmittedViewModelInstance {
            id: id.to_string(),
            view_model_id: view_model_id.to_string(),
            name: object_string(object, "name").map(ToString::to_string),
            values: values.clone(),
        });
        collect_inline_object_instances(
            id,
            view_model_id,
            &values,
            &view_models_by_id,
            &mut out,
            &mut seen,
        );
    }
    out
}

fn build_view_model_publish_plan(snapshot: &AnimationGraphSnapshot) -> ViewModelPublishPlan {
    let view_models = collect_emitted_view_models(&snapshot.view_models);
    let view_model_index_by_id = view_models
        .iter()
        .enumerate()
        .map(|(index, view_model)| (view_model.id.clone(), index as u32))
        .collect::<HashMap<_, _>>();
    let instances =
        collect_emitted_view_model_instances(&snapshot.view_model_instances, &view_models);
    let mut next_instance_index_by_view_model_id = HashMap::<String, u32>::new();
    let mut instance_index_by_id = HashMap::new();
    let mut instance_view_model_id_by_id = HashMap::new();
    for instance in &instances {
        let next_index = next_instance_index_by_view_model_id
            .entry(instance.view_model_id.clone())
            .or_insert(0);
        instance_index_by_id.insert(instance.id.clone(), *next_index);
        instance_view_model_id_by_id.insert(instance.id.clone(), instance.view_model_id.clone());
        *next_index = next_index.saturating_add(1);
    }
    ViewModelPublishPlan {
        view_models,
        view_model_index_by_id,
        instances,
        instance_index_by_id,
        instance_view_model_id_by_id,
    }
}

fn view_model_property_object_key(view_model_id: &str, property_name: &str) -> String {
    format!("viewModel/{view_model_id}/property/{property_name}")
}

fn view_model_instance_object_key(instance_id: &str) -> String {
    format!("viewModelInstance/{instance_id}")
}

fn view_model_instance_value_object_key(instance_id: &str, property_name: &str) -> String {
    format!(
        "{}/value/{property_name}",
        view_model_instance_object_key(instance_id)
    )
}

fn emit_view_model_property_objects(
    view_model: &EmittedViewModel,
    view_model_index: usize,
    plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
) -> usize {
    let view_model_key = format!("viewModel/{}", view_model.id);
    let mut count = 0usize;
    for (property_index, (property_name, property)) in
        sorted_view_model_properties(&view_model.properties)
            .into_iter()
            .enumerate()
    {
        let Some(type_key) = view_model_property_type_key(property) else {
            continue;
        };
        let property_key = view_model_property_object_key(&view_model.id, property_name);
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &property_key);
        let mut properties = vec![runtime_string(
            PROP_VIEW_MODEL_COMPONENT_NAME,
            property_name.to_string(),
        )];
        if object_property_type(property) == Some("list_index") {
            properties.push(runtime_uint(PROP_VIEW_MODEL_PROPERTY_SYMBOL_TYPE, 1));
        }
        if let Some(reference_id) =
            view_model_reference_id(&view_model.id, property_name, property, plan)
        {
            properties.push(runtime_uint(
                PROP_VIEW_MODEL_PROPERTY_VIEW_MODEL_REFERENCE_ID,
                reference_id,
            ));
        }
        count += 1;
        objects.push(RuntimeGraphObjectSpec {
            object_key: property_key,
            stable_sort_key: format!(
                "view-model/{view_model_index:04}/{:04}-property",
                property_index + 1
            ),
            type_key,
            properties,
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: view_model_key.clone(),
                reason: DependencyReason::ParentChild,
            }],
        });
    }
    count
}

fn runtime_instance_value_properties(
    property_index: u32,
    property: &Value,
    property_name: &str,
    value: Option<&Value>,
    instance: &EmittedViewModelInstance,
    plan: &ViewModelPublishPlan,
) -> Vec<RuntimeGraphPropertySpec> {
    let mut properties = vec![runtime_uint(
        PROP_VIEW_MODEL_INSTANCE_VALUE_PROPERTY_ID,
        property_index,
    )];
    match object_property_type(property) {
        Some("number") => properties.push(runtime_double(
            PROP_VIEW_MODEL_INSTANCE_NUMBER_VALUE,
            value.and_then(Value::as_f64).unwrap_or(0.0) as f32,
        )),
        Some("string") => properties.push(runtime_string(
            PROP_VIEW_MODEL_INSTANCE_STRING_VALUE,
            value.and_then(Value::as_str).unwrap_or("").to_string(),
        )),
        Some("boolean") => properties.push(runtime_bool(
            PROP_VIEW_MODEL_INSTANCE_BOOLEAN_VALUE,
            value.and_then(Value::as_bool).unwrap_or(false),
        )),
        Some("color") => properties.push(runtime_color(
            PROP_VIEW_MODEL_INSTANCE_COLOR_VALUE,
            value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        )),
        Some("enum") => properties.push(runtime_uint(
            PROP_VIEW_MODEL_INSTANCE_ENUM_VALUE,
            value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        )),
        Some("trigger") => properties.push(runtime_uint(
            PROP_VIEW_MODEL_INSTANCE_TRIGGER_VALUE,
            value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        )),
        Some("list_index") => properties.push(runtime_uint(
            PROP_VIEW_MODEL_INSTANCE_SYMBOL_LIST_INDEX_VALUE,
            value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        )),
        Some("object") => {
            let child_instance_id = inline_object_view_model_id(&instance.id, property_name);
            if let Some(instance_index) = plan.instance_index_by_id.get(&child_instance_id) {
                properties.push(runtime_uint(
                    PROP_VIEW_MODEL_INSTANCE_VIEW_MODEL_VALUE,
                    *instance_index,
                ));
            }
        }
        Some("viewModel") => {
            let referenced_instance_id = value
                .and_then(Value::as_object)
                .and_then(|object| object_string(object, "vmInstanceId"));
            if let Some(instance_index) =
                referenced_instance_id.and_then(|id| plan.instance_index_by_id.get(id))
            {
                properties.push(runtime_uint(
                    PROP_VIEW_MODEL_INSTANCE_VIEW_MODEL_VALUE,
                    *instance_index,
                ));
            }
        }
        _ => {}
    }
    properties
}

fn emit_view_model_instance_list_items(
    instance: &EmittedViewModelInstance,
    property_name: &str,
    property_index: usize,
    list_value_key: &str,
    value: Option<&Value>,
    plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
) -> usize {
    let Some(items) = value.and_then(Value::as_array) else {
        return 0;
    };
    let mut count = 0usize;
    for (item_index, item) in items.iter().enumerate() {
        let referenced_instance_id = item
            .as_object()
            .and_then(|object| object_string(object, "vmInstanceId"));
        let Some(referenced_instance_id) = referenced_instance_id else {
            continue;
        };
        let Some(referenced_view_model_id) = plan
            .instance_view_model_id_by_id
            .get(referenced_instance_id)
        else {
            continue;
        };
        let Some(view_model_index) = plan.view_model_index_by_id.get(referenced_view_model_id)
        else {
            continue;
        };
        let Some(instance_index) = plan.instance_index_by_id.get(referenced_instance_id) else {
            continue;
        };
        let item_key = format!(
            "{}/item/{}",
            view_model_instance_value_object_key(&instance.id, property_name),
            item_index
        );
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &item_key);
        count += 1;
        objects.push(RuntimeGraphObjectSpec {
            object_key: item_key,
            stable_sort_key: format!(
                "view-model-instance/{}/{:04}-value/{:04}-item",
                instance.id,
                property_index + 1,
                item_index
            ),
            type_key: TYPE_VIEW_MODEL_INSTANCE_LIST_ITEM,
            properties: vec![
                runtime_uint(
                    PROP_VIEW_MODEL_INSTANCE_LIST_ITEM_VIEW_MODEL_ID,
                    *view_model_index,
                ),
                runtime_uint(
                    PROP_VIEW_MODEL_INSTANCE_LIST_ITEM_INSTANCE_ID,
                    *instance_index,
                ),
            ],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: list_value_key.to_string(),
                reason: DependencyReason::ParentChild,
            }],
        });
    }
    count
}

fn emit_view_model_runtime_objects(
    plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
) -> ViewModelPublishCounts {
    let mut counts = ViewModelPublishCounts::default();

    for (view_model_index, view_model) in plan.view_models.iter().enumerate() {
        let object_key = format!("viewModel/{}", view_model.id);
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &object_key);
        counts.view_model_count += 1;
        objects.push(RuntimeGraphObjectSpec {
            object_key: object_key.clone(),
            stable_sort_key: format!("view-model/{view_model_index:04}/000-model"),
            type_key: TYPE_VIEW_MODEL,
            properties: vec![runtime_string(
                PROP_VIEW_MODEL_COMPONENT_NAME,
                view_model.name.clone(),
            )],
            dependencies: Vec::new(),
        });
        counts.view_model_property_count += emit_view_model_property_objects(
            view_model,
            view_model_index,
            plan,
            object_ids_by_object_key,
            next_object_id,
            objects,
        );
    }

    let view_model_by_id = plan
        .view_models
        .iter()
        .map(|view_model| (view_model.id.clone(), view_model))
        .collect::<HashMap<_, _>>();
    for instance in &plan.instances {
        let Some(view_model_index) = plan.view_model_index_by_id.get(&instance.view_model_id)
        else {
            continue;
        };
        let Some(view_model) = view_model_by_id.get(&instance.view_model_id) else {
            continue;
        };
        let object_key = view_model_instance_object_key(&instance.id);
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &object_key);
        let instance_index = plan
            .instance_index_by_id
            .get(&instance.id)
            .copied()
            .unwrap_or(0);
        counts.view_model_instance_count += 1;
        let mut properties = Vec::with_capacity(2);
        if let Some(name) = &instance.name {
            properties.push(runtime_string(PROP_COMPONENT_NAME, name.clone()));
        }
        properties.push(runtime_uint(
            PROP_VIEW_MODEL_INSTANCE_VIEW_MODEL_ID,
            *view_model_index,
        ));
        objects.push(RuntimeGraphObjectSpec {
            object_key: object_key.clone(),
            stable_sort_key: format!(
                "view-model/{view_model_index:04}/9999-instance/{instance_index:04}/000-instance"
            ),
            type_key: TYPE_VIEW_MODEL_INSTANCE,
            properties,
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: format!("viewModel/{}", instance.view_model_id),
                reason: DependencyReason::ParentChild,
            }],
        });

        for (property_index, (property_name, property)) in
            sorted_view_model_properties(&view_model.properties)
                .into_iter()
                .enumerate()
        {
            let Some(type_key) = view_model_instance_value_type_key(property) else {
                continue;
            };
            let value_key = view_model_instance_value_object_key(&instance.id, property_name);
            reserve_generated_object_id(object_ids_by_object_key, next_object_id, &value_key);
            counts.view_model_instance_value_count += 1;
            objects.push(RuntimeGraphObjectSpec {
                object_key: value_key.clone(),
                stable_sort_key: format!(
                    "view-model/{view_model_index:04}/9999-instance/{instance_index:04}/{:04}-value",
                    property_index + 1
                ),
                type_key,
                properties: runtime_instance_value_properties(
                    property_index as u32,
                    property,
                    property_name,
                    instance.values.get(property_name),
                    instance,
                    plan,
                ),
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: object_key.clone(),
                    reason: DependencyReason::ParentChild,
                }],
            });
            if object_property_type(property) == Some("list") {
                counts.view_model_instance_value_count += emit_view_model_instance_list_items(
                    instance,
                    property_name,
                    property_index,
                    &value_key,
                    instance.values.get(property_name),
                    plan,
                    object_ids_by_object_key,
                    next_object_id,
                    objects,
                );
            }
        }
    }

    counts
}

fn artboard_parent_dependencies(artboard_id: Option<&str>) -> Vec<RuntimeGraphDependencySpec> {
    artboard_id
        .map(|artboard_id| {
            vec![RuntimeGraphDependencySpec {
                target_key: format!("artboard/{artboard_id}"),
                reason: DependencyReason::ParentChild,
            }]
        })
        .unwrap_or_default()
}

pub fn build_animation_graph_runtime_objects(
    snapshot: &AnimationGraphSnapshot,
    object_ids_by_key: &HashMap<String, u32>,
) -> Result<AnimationGraphRuntimeObjectOutput, AnimationGraphValidationError> {
    build_animation_graph_runtime_objects_with_seed_ids(
        snapshot,
        object_ids_by_key,
        object_ids_by_key,
    )
}

pub(crate) fn build_animation_graph_runtime_objects_with_seed_ids(
    snapshot: &AnimationGraphSnapshot,
    target_object_ids_by_key: &HashMap<String, u32>,
    generated_seed_object_ids_by_key: &HashMap<String, u32>,
) -> Result<AnimationGraphRuntimeObjectOutput, AnimationGraphValidationError> {
    validate_animation_graph_snapshot(snapshot)?;
    let mut object_ids_by_object_key = generated_seed_object_ids_by_key
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect::<BTreeMap<_, _>>();
    let mut next_object_id = object_ids_by_object_key
        .values()
        .copied()
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut objects = Vec::new();
    let mut keyed_object_count = 0usize;
    let mut keyed_property_count = 0usize;
    let mut key_frame_count = 0usize;
    let mut cubic_interpolator_count = 0usize;
    let mut state_machine_input_count = 0usize;
    let mut state_machine_listener_count = 0usize;
    let mut listener_action_count = 0usize;
    let mut state_fire_action_count = 0usize;
    let mut state_machine_layer_count = 0usize;
    let mut layer_state_count = 0usize;
    let mut blend_animation_count = 0usize;
    let mut state_transition_count = 0usize;
    let mut transition_condition_count = 0usize;
    let mut bindable_property_count = 0usize;
    let mut data_bind_count = 0usize;
    let mut event_count = 0usize;
    let mut custom_property_count = 0usize;
    let mut animation_indices_by_artboard_id =
        HashMap::<Option<String>, HashMap<String, u32>>::new();
    for animation in &snapshot.linear_animations {
        let animation_indices_by_id = animation_indices_by_artboard_id
            .entry(animation.artboard_id.clone())
            .or_default();
        animation_indices_by_id.insert(animation.id.clone(), animation_indices_by_id.len() as u32);
    }
    let empty_animation_indices_by_id = HashMap::new();
    let converter_defs = parse_publish_converters(snapshot.converters.as_ref());
    let publish_binds = build_animation_graph_publish_bind_index(snapshot, &converter_defs)?;
    let view_model_publish_plan = build_view_model_publish_plan(snapshot);
    let view_model_counts = emit_view_model_runtime_objects(
        &view_model_publish_plan,
        &mut object_ids_by_object_key,
        &mut next_object_id,
        &mut objects,
    );
    let used_converter_ids = publish_binds
        .keyed_property_binds
        .iter()
        .filter_map(|(_, _, bind)| bind.converter_id.clone())
        .chain(snapshot.state_machines.iter().flat_map(|machine| {
            machine.listeners.iter().flat_map(|listener| {
                listener.actions.iter().filter_map(|action| match action {
                    ListenerAction::ViewModelChange {
                        guard_converter_id, ..
                    } => guard_converter_id.clone(),
                    _ => None,
                })
            })
        }))
        .collect::<Vec<_>>();
    let converter_emission = emit_publish_converter_objects(
        &used_converter_ids,
        &converter_defs,
        &mut object_ids_by_object_key,
        &mut next_object_id,
        &mut objects,
    )?;
    for (bind_index, (target_key, target_property_key, bind)) in
        publish_binds.keyed_property_binds.iter().enumerate()
    {
        if !target_object_ids_by_key.contains_key(target_key) {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("$.dataBinds.{}.target.objectKey", bind.id),
            ));
        }
        let converter_ordinal = bind
            .converter_id
            .as_deref()
            .and_then(|converter_id| converter_emission.ordinals_by_id.get(converter_id))
            .copied();
        emit_direct_target_data_bind(
            bind,
            target_key.clone(),
            *target_property_key,
            format!("dataBind/keyedProperty/{}", bind.id),
            format!("data-bind/keyed-property/{bind_index:04}"),
            converter_ordinal,
            &snapshot.view_models,
            &view_model_publish_plan,
            &mut object_ids_by_object_key,
            &mut next_object_id,
            &mut objects,
            &mut data_bind_count,
        )?;
    }

    for (event_index, event) in snapshot.events.iter().enumerate() {
        let event_key = format!("event/{}", event.id);
        reserve_generated_object_id(
            &mut object_ids_by_object_key,
            &mut next_object_id,
            &event_key,
        );
        objects.push(RuntimeGraphObjectSpec {
            object_key: event_key.clone(),
            stable_sort_key: format!("{EVENT_IMPORT_SORT_SCOPE}/{event_index:04}/000-event"),
            type_key: if event.open_url.is_some() {
                TYPE_OPEN_URL_EVENT
            } else {
                TYPE_EVENT
            },
            properties: {
                let mut properties: Vec<_> = event.name.iter().cloned()
                    .map(|name| runtime_string(PROP_COMPONENT_NAME, name))
                    .collect();
                if let Some(open_url) = &event.open_url {
                    properties.push(runtime_string(PROP_OPEN_URL, open_url.url.clone()));
                    let target = match open_url.target.as_str() {
                        "_self" => 1,
                        "_parent" => 2,
                        "_top" => 3,
                        _ => 0,
                    };
                    properties.push(runtime_uint(PROP_OPEN_URL_TARGET, target));
                }
                properties
            },
            dependencies: artboard_parent_dependencies(event.artboard_id.as_deref()),
        });
        event_count += 1;

        for (property_index, property) in event.properties.iter().enumerate() {
            let property_key = format!("{event_key}/property/{}", property.id());
            reserve_generated_object_id(
                &mut object_ids_by_object_key,
                &mut next_object_id,
                &property_key,
            );
            let (type_key, mut properties) = publish_animation_event_property(property);
            properties.push(runtime_string(
                PROP_COMPONENT_NAME,
                property.name().to_string(),
            ));
            objects.push(RuntimeGraphObjectSpec {
                object_key: property_key,
                stable_sort_key: format!(
                    "{EVENT_IMPORT_SORT_SCOPE}/{event_index:04}/{:04}-custom-property",
                    property_index + 1
                ),
                type_key,
                properties,
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: event_key.clone(),
                    reason: DependencyReason::ParentChild,
                }],
            });
            custom_property_count += 1;
        }
    }

    for (animation_index, animation) in snapshot.linear_animations.iter().enumerate() {
        let animation_path = format!("$.linearAnimations[{animation_index}]");
        let fps = finite_positive_u32(animation.fps, format!("{animation_path}.fps"))?;
        let duration =
            finite_non_negative_u32(animation.duration, format!("{animation_path}.duration"))?;
        let work_start = animation
            .work_start
            .map(|value| finite_non_negative_u32(value, format!("{animation_path}.workStart")))
            .transpose()?;
        let work_end = animation
            .work_end
            .map(|value| finite_non_negative_u32(value, format!("{animation_path}.workEnd")))
            .transpose()?;
        if work_end.unwrap_or(duration) < work_start.unwrap_or(0) {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{animation_path}.workEnd"),
            ));
        }
        let animation_key = format!("animation/{}/linear", animation.id);
        reserve_generated_object_id(
            &mut object_ids_by_object_key,
            &mut next_object_id,
            &animation_key,
        );
        let mut animation_properties = vec![runtime_uint(PROP_LINEAR_DURATION, duration)];
        if fps != 60 {
            animation_properties.push(runtime_uint(PROP_LINEAR_FPS, fps));
        }
        if animation.speed != 1.0 {
            animation_properties.push(runtime_double(PROP_LINEAR_SPEED, animation.speed));
        }
        if animation.loop_value != 0 {
            animation_properties.push(runtime_uint(
                PROP_LINEAR_LOOP_VALUE,
                u32::from(animation.loop_value),
            ));
        }
        if let Some(work_start) = work_start {
            animation_properties.push(runtime_uint(PROP_LINEAR_WORK_START, work_start));
        }
        if let Some(work_end) = work_end {
            animation_properties.push(runtime_uint(PROP_LINEAR_WORK_END, work_end));
        } else if animation.enable_work_area == Some(true) && duration != 0 {
            // The authoring shape defines an omitted work end as the timeline
            // duration, while the runtime record default is zero. Preserve the
            // semantic default whenever the work area is active.
            animation_properties.push(runtime_uint(PROP_LINEAR_WORK_END, duration));
        }
        if animation.enable_work_area == Some(true) {
            animation_properties.push(runtime_bool(PROP_LINEAR_ENABLE_WORK_AREA, true));
        }
        if animation.quantize == Some(true) {
            animation_properties.push(runtime_bool(PROP_LINEAR_QUANTIZE, true));
        }
        if let Some(name) = &animation.name {
            animation_properties.push(runtime_string(PROP_ANIMATION_NAME, name.clone()));
        }
        objects.push(RuntimeGraphObjectSpec {
            object_key: animation_key.clone(),
            stable_sort_key: format!(
                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/000-linear"
            ),
            type_key: TYPE_LINEAR_ANIMATION,
            properties: animation_properties,
            dependencies: artboard_parent_dependencies(animation.artboard_id.as_deref()),
        });

        for (keyed_object_index, keyed_object) in animation.keyed_objects.iter().enumerate() {
            let Some(target_object_id) = target_object_ids_by_key
                .get(&keyed_object.object_key)
                .copied()
            else {
                return Err(AnimationGraphValidationError::new(
                    "animation.keyed_object.unresolved_publish_object_id",
                    format!(
                        "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].objectKey"
                    ),
                ));
            };
            let keyed_object_key = format!("{animation_key}/keyedObject/{}", keyed_object.id);
            reserve_generated_object_id(
                &mut object_ids_by_object_key,
                &mut next_object_id,
                &keyed_object_key,
            );
            keyed_object_count += 1;
            objects.push(RuntimeGraphObjectSpec {
                object_key: keyed_object_key.clone(),
                stable_sort_key: format!(
                    "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-keyed-object",
                    keyed_object_index + 1
                ),
                type_key: TYPE_KEYED_OBJECT,
                properties: vec![runtime_uint(PROP_KEYED_OBJECT_OBJECT_ID, target_object_id)],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: animation_key.clone(),
                    reason: DependencyReason::ImportContext,
                }],
            });

            for (property_index, property) in keyed_object.keyed_properties.iter().enumerate() {
                let property_key = format!("{keyed_object_key}/property/{}", property.id);
                reserve_generated_object_id(
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &property_key,
                );
                keyed_property_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: property_key.clone(),
                    stable_sort_key: format!(
                        "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-{:04}-keyed-property",
                        keyed_object_index + 1,
                        property_index
                    ),
                    type_key: TYPE_KEYED_PROPERTY,
                    properties: vec![runtime_uint(
                        PROP_KEYED_PROPERTY_PROPERTY_KEY,
                        u32::from(property.property_key),
                    )],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: keyed_object_key.clone(),
                        reason: DependencyReason::ImportContext,
                    }],
                });

                let mut frame_entries = property
                    .key_frames
                    .iter()
                    .enumerate()
                    .map(|(frame_index, frame)| {
                        let frame_number = finite_non_negative_u32(
                            frame.frame,
                            format!(
                                "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].keyedProperties[{property_index}].keyFrames[{frame_index}].frame"
                            ),
                        )?;
                        Ok((frame_index, frame_number, frame))
                    })
                    .collect::<Result<Vec<_>, AnimationGraphValidationError>>()?;
                frame_entries.sort_by_key(|(_, frame_number, _)| *frame_number);

                for (frame_order_index, (frame_index, frame_number, frame)) in
                    frame_entries.into_iter().enumerate()
                {
                    if frame.value_type != property.value_type {
                        return Err(AnimationGraphValidationError::new(
                            "animation.keyed_property.unsupported_value_type",
                            format!(
                                "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].keyedProperties[{property_index}].keyFrames[{frame_index}].valueType"
                            ),
                        ));
                    }
                    let mut frame_dependencies = vec![RuntimeGraphDependencySpec {
                        target_key: property_key.clone(),
                        reason: DependencyReason::ImportContext,
                    }];
                    // Callback and haptic keys extend `KeyFrame` directly and ease along nothing.
                    let mut frame_properties = vec![runtime_uint(PROP_KEYFRAME_FRAME, frame_number)];
                    if !matches!(
                        property.value_type,
                        KeyedPropertyValueType::Callback | KeyedPropertyValueType::Haptic
                    ) {
                        frame_properties.push(runtime_uint(
                            PROP_KEYFRAME_INTERPOLATION_TYPE,
                            publish_interpolation_type(frame.interpolation.as_ref()),
                        ));
                    }
                    if let Some(KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }
                        | KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 }) =
                        frame.interpolation.as_ref()
                    {
                        let interpolator_key = format!("{property_key}/interpolator/{}", frame.id);
                        let interpolator_id = reserve_generated_object_id(
                            &mut object_ids_by_object_key,
                            &mut next_object_id,
                            &interpolator_key,
                        );
                        cubic_interpolator_count += 1;
                        objects.push(RuntimeGraphObjectSpec {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-{:04}-{:04}-interpolator",
                                keyed_object_index + 1,
                                property_index,
                                frame_order_index
                            ),
                            type_key: if matches!(frame.interpolation, Some(KeyFrameInterpolation::CubicValue { .. })) {
                                TYPE_CUBIC_VALUE_INTERPOLATOR
                            } else { TYPE_CUBIC_EASE_INTERPOLATOR },
                            properties: vec![
                                runtime_double(PROP_CUBIC_X1, *x1),
                                runtime_double(PROP_CUBIC_Y1, *y1),
                                runtime_double(PROP_CUBIC_X2, *x2),
                                runtime_double(PROP_CUBIC_Y2, *y2),
                            ],
                            dependencies: Vec::new(),
                        });
                        frame_properties
                            .push(runtime_uint(PROP_KEYFRAME_INTERPOLATOR_ID, interpolator_id));
                        frame_dependencies.push(RuntimeGraphDependencySpec {
                            target_key: interpolator_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }
                    if let Some(
                        KeyFrameInterpolation::Spring { strength }
                        | KeyFrameInterpolation::Bouncy { strength },
                    ) = frame.interpolation.as_ref()
                    {
                        let interpolator_key = format!("{property_key}/interpolator/{}", frame.id);
                        let interpolator_id = reserve_generated_object_id(
                            &mut object_ids_by_object_key,
                            &mut next_object_id,
                            &interpolator_key,
                        );
                        let bounce = nuxie_scene_compiler::spring_easing::bounce(
                            matches!(frame.interpolation, Some(KeyFrameInterpolation::Bouncy { .. })),
                            *strength,
                        );
                        objects.push(RuntimeGraphObjectSpec {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-{:04}-{:04}-interpolator",
                                keyed_object_index + 1,
                                property_index,
                                frame_order_index
                            ),
                            type_key: TYPE_SPRING_INTERPOLATOR,
                            properties: vec![runtime_double(PROP_SPRING_BOUNCE, bounce)],
                            dependencies: Vec::new(),
                        });
                        frame_properties
                            .push(runtime_uint(PROP_KEYFRAME_INTERPOLATOR_ID, interpolator_id));
                        frame_dependencies.push(RuntimeGraphDependencySpec {
                            target_key: interpolator_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }
                    if let Some(KeyFrameInterpolation::Elastic { easing, amplitude, period }) =
                        frame.interpolation.as_ref()
                    {
                        let interpolator_key = format!("{property_key}/interpolator/{}", frame.id);
                        let interpolator_id = reserve_generated_object_id(
                            &mut object_ids_by_object_key,
                            &mut next_object_id,
                            &interpolator_key,
                        );
                        objects.push(RuntimeGraphObjectSpec {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-{:04}-{:04}-interpolator",
                                keyed_object_index + 1,
                                property_index,
                                frame_order_index
                            ),
                            type_key: TYPE_ELASTIC_INTERPOLATOR,
                            properties: vec![
                                runtime_uint(
                                    PROP_ELASTIC_EASING,
                                    match easing {
                                        KeyFrameElasticEasing::In => 0,
                                        KeyFrameElasticEasing::Out => 1,
                                        KeyFrameElasticEasing::InOut => 2,
                                    },
                                ),
                                runtime_double(PROP_ELASTIC_AMPLITUDE, *amplitude),
                                runtime_double(PROP_ELASTIC_PERIOD, *period),
                            ],
                            dependencies: Vec::new(),
                        });
                        frame_properties
                            .push(runtime_uint(PROP_KEYFRAME_INTERPOLATOR_ID, interpolator_id));
                        frame_dependencies.push(RuntimeGraphDependencySpec {
                            target_key: interpolator_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }

                    let (frame_type_key, value_properties) =
                        publish_key_frame_value_property(property.value_type.clone(), &frame.value).ok_or_else(
                            || {
                                AnimationGraphValidationError::new(
                                    "animation.keyed_property.unsupported_value_type",
                                    format!(
                                        "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].keyedProperties[{property_index}].keyFrames[{frame_index}].value"
                                    ),
                                )
                            },
                        )?;
                    frame_properties.extend(value_properties);
                    let frame_key = format!("{property_key}/keyFrame/{}", frame.id);
                    reserve_generated_object_id(
                        &mut object_ids_by_object_key,
                        &mut next_object_id,
                        &frame_key,
                    );
                    key_frame_count += 1;
                    objects.push(RuntimeGraphObjectSpec {
                        object_key: frame_key,
                        stable_sort_key: format!(
                            "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{:04}-{:04}-{:04}-keyframe",
                            keyed_object_index + 1,
                            property_index,
                            frame_order_index
                        ),
                        type_key: frame_type_key,
                        properties: frame_properties,
                        dependencies: frame_dependencies,
                    });
                }
            }
        }
    }

    for (machine_index, machine) in snapshot.state_machines.iter().enumerate() {
        let animation_indices_by_id = animation_indices_by_artboard_id
            .get(&machine.artboard_id)
            .unwrap_or(&empty_animation_indices_by_id);
        let machine_key = format!("stateMachine/{}", machine.id);
        reserve_generated_object_id(
            &mut object_ids_by_object_key,
            &mut next_object_id,
            &machine_key,
        );
        let mut machine_properties = Vec::new();
        if let Some(name) = &machine.name {
            machine_properties.push(runtime_string(PROP_ANIMATION_NAME, name.clone()));
        }
        objects.push(RuntimeGraphObjectSpec {
            object_key: machine_key.clone(),
            stable_sort_key: format!(
                "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/000-machine"
            ),
            type_key: TYPE_STATE_MACHINE,
            properties: machine_properties,
            dependencies: artboard_parent_dependencies(machine.artboard_id.as_deref()),
        });

        let mut input_indices_by_id = HashMap::<String, u32>::new();
        let mut input_kinds_by_id = HashMap::<String, StateMachineInputKind>::new();
        let mut input_keys_by_id = HashMap::<String, String>::new();
        let mut next_input_index = machine.inputs.len() as u32;
        for (input_index, input) in machine.inputs.iter().enumerate() {
            let input_key = format!("{machine_key}/input/{}", input.id());
            reserve_generated_object_id(
                &mut object_ids_by_object_key,
                &mut next_object_id,
                &input_key,
            );
            let (input_type_key, input_properties, kind) = publish_state_machine_input(
                input,
                format!("$.stateMachines[{machine_index}].inputs[{input_index}]"),
            )?;
            input_indices_by_id.insert(input.id().to_string(), input_index as u32);
            input_kinds_by_id.insert(input.id().to_string(), kind);
            input_keys_by_id.insert(input.id().to_string(), input_key.clone());
            state_machine_input_count += 1;
            objects.push(RuntimeGraphObjectSpec {
                object_key: input_key,
                stable_sort_key: format!(
                    "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/{:04}-input",
                    input_index + 1
                ),
                type_key: input_type_key,
                properties: input_properties,
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: machine_key.clone(),
                    reason: DependencyReason::ImportContext,
                }],
            });
        }

        for (listener_index, listener) in machine.listeners.iter().enumerate() {
            publish_state_machine_listener(
                listener,
                format!("$.stateMachines[{machine_index}].listeners[{listener_index}]"),
                &machine_key,
                &input_indices_by_id,
                &input_kinds_by_id,
                target_object_ids_by_key,
                &snapshot.view_models,
                &view_model_publish_plan,
                &converter_emission,
                &mut object_ids_by_object_key,
                &mut next_object_id,
                &mut objects,
                &mut state_machine_listener_count,
                &mut listener_action_count,
                &mut bindable_property_count,
                &mut data_bind_count,
                machine_index,
                listener_index,
            )?;
        }

        let mut literal_blend_input_indices_by_state_id = HashMap::<String, u32>::new();
        let mut literal_blend_input_keys_by_state_id = HashMap::<String, String>::new();
        for (layer_index, layer) in machine.layers.iter().enumerate() {
            for (state_index, state) in layer.states.iter().enumerate() {
                let LayerState::Blend1D {
                    id,
                    value: BlendValueSource::Literal { value },
                    ..
                } = state
                else {
                    continue;
                };
                if publish_binds.blend_value_binds_by_state_id.contains_key(id) {
                    continue;
                }
                if !value.is_finite() {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!(
                            "$.stateMachines[{machine_index}].layers[{layer_index}].states[{state_index}].value.value"
                        ),
                    ));
                }
                let input_index = next_input_index;
                next_input_index = next_input_index.saturating_add(1);
                let input_key = format!("{machine_key}/generatedInput/blendValue/{id}");
                reserve_generated_object_id(
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &input_key,
                );
                literal_blend_input_indices_by_state_id.insert(id.clone(), input_index);
                literal_blend_input_keys_by_state_id.insert(id.clone(), input_key.clone());
                state_machine_input_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: input_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/{:04}-generated-blend-input",
                        input_index + 1
                    ),
                    type_key: TYPE_STATE_MACHINE_NUMBER,
                    properties: vec![
                        runtime_string(
                            PROP_STATE_MACHINE_COMPONENT_NAME,
                            format!("__nuxie_blend_value_{id}"),
                        ),
                        runtime_double(PROP_STATE_MACHINE_NUMBER_VALUE, *value),
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: machine_key.clone(),
                        reason: DependencyReason::ImportContext,
                    }],
                });
            }
        }

        for (layer_index, layer) in machine.layers.iter().enumerate() {
            let layer_key = format!("{machine_key}/layer/{}", layer.id);
            reserve_generated_object_id(
                &mut object_ids_by_object_key,
                &mut next_object_id,
                &layer_key,
            );
            let mut layer_properties = Vec::new();
            if let Some(name) = &layer.name {
                layer_properties.push(runtime_string(
                    PROP_STATE_MACHINE_COMPONENT_NAME,
                    name.clone(),
                ));
            }
            state_machine_layer_count += 1;
            objects.push(RuntimeGraphObjectSpec {
                object_key: layer_key.clone(),
                stable_sort_key: format!(
                    "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/000-layer"
                ),
                type_key: TYPE_STATE_MACHINE_LAYER,
                properties: layer_properties,
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: machine_key.clone(),
                    reason: DependencyReason::ImportContext,
                }],
            });

            let mut state_indices_by_id = HashMap::<String, u32>::new();
            let mut state_keys_by_id = HashMap::<String, String>::new();
            for (state_index, state) in layer.states.iter().enumerate() {
                let state_path = format!(
                    "$.stateMachines[{machine_index}].layers[{layer_index}].states[{state_index}]"
                );
                let blend_value_bind = blend_state_value_data_bind_plan(
                    state,
                    publish_binds.blend_value_binds_by_state_id.get(state.id()),
                    state_path.clone(),
                )?;
                let state_key = format!("{layer_key}/state/{}", state.id());
                reserve_generated_object_id(
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &state_key,
                );
                let (state_type_key, state_properties) = publish_layer_state(
                    state,
                    state_path.clone(),
                    animation_indices_by_id,
                    &input_indices_by_id,
                    &input_kinds_by_id,
                    &literal_blend_input_indices_by_state_id,
                    blend_value_bind.is_some(),
                )?;
                state_indices_by_id.insert(state.id().to_string(), state_index as u32);
                state_keys_by_id.insert(state.id().to_string(), state_key.clone());
                layer_state_count += 1;
                let mut state_dependencies = vec![RuntimeGraphDependencySpec {
                    target_key: layer_key.clone(),
                    reason: DependencyReason::ImportContext,
                }];
                if blend_value_bind.is_none() {
                    if let Some(input_key) = blend_state_input_dependency_key(
                        state,
                        &input_keys_by_id,
                        &literal_blend_input_keys_by_state_id,
                    )? {
                        state_dependencies.push(RuntimeGraphDependencySpec {
                            target_key: input_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }
                }
                if let Some(bind) = blend_value_bind.as_ref() {
                    let bindable_key = format!("{state_key}/bindableProperty/value");
                    let data_bind_key = format!("{state_key}/dataBind/value");
                    emit_bindable_number_data_bind(
                        BindableNumberDataBindEmit {
                            bind,
                            target_property_key: PROP_BINDABLE_PROPERTY_NUMBER_VALUE,
                            initial_value: match state {
                                LayerState::Blend1D { value, .. } => {
                                    blend_value_initial_value(value)
                                }
                                _ => 0.0,
                            },
                            bindable_key: bindable_key.clone(),
                            data_bind_key: data_bind_key.clone(),
                            stable_sort_prefix: format!(
                                "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/000-value-bind",
                                state_index + 1
                            ),
                            owner_key: layer_key.clone(),
                        },
                        &snapshot.view_models,
                        &view_model_publish_plan,
                        &mut object_ids_by_object_key,
                        &mut next_object_id,
                        &mut objects,
                        &mut bindable_property_count,
                        &mut data_bind_count,
                    )?;
                    state_dependencies.push(RuntimeGraphDependencySpec {
                        target_key: bindable_key,
                        reason: DependencyReason::ExplicitReference,
                    });
                    state_dependencies.push(RuntimeGraphDependencySpec {
                        target_key: data_bind_key,
                        reason: DependencyReason::ExplicitReference,
                    });
                }
                objects.push(RuntimeGraphObjectSpec {
                    object_key: state_key.clone(),
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state",
                        state_index + 1
                    ),
                    type_key: state_type_key,
                    properties: state_properties,
                    dependencies: state_dependencies,
                });
                publish_state_machine_fire_actions(
                    state.fire_actions(),
                    state_path.clone(),
                    &state_key,
                    target_object_ids_by_key,
                    &snapshot.view_models,
                    &view_model_publish_plan,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
                    &mut state_fire_action_count,
                    format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/fire-action",
                        state_index + 1
                    ),
                )?;
                publish_blend_animation_objects(
                    state,
                    format!(
                        "$.stateMachines[{machine_index}].layers[{layer_index}].states[{state_index}]"
                    ),
                    &state_key,
                    &input_indices_by_id,
                    &input_kinds_by_id,
                    &input_keys_by_id,
                    animation_indices_by_id,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
                    &mut blend_animation_count,
                    &mut bindable_property_count,
                    &mut data_bind_count,
                    &publish_binds,
                    &snapshot.view_models,
                    &view_model_publish_plan,
                    machine_index,
                    layer_index,
                    state_index,
                )?;
            }

            for (transition_index, transition) in layer.transitions.iter().enumerate() {
                let transition_path = format!(
                    "$.stateMachines[{machine_index}].layers[{layer_index}].transitions[{transition_index}]"
                );
                let transition_key = format!("{layer_key}/transition/{}", transition.id);
                reserve_generated_object_id(
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &transition_key,
                );
                let from_state_key = state_keys_by_id
                    .get(&transition.from_state_id)
                    .cloned()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{transition_path}.fromStateId"),
                        )
                    })?;
                let from_state_index = state_indices_by_id
                    .get(&transition.from_state_id)
                    .copied()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{transition_path}.fromStateId"),
                        )
                    })?;
                if !state_indices_by_id.contains_key(&transition.to_state_id) {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{transition_path}.toStateId"),
                    ));
                }
                let transition_properties = publish_state_transition(
                    transition,
                    transition_path.clone(),
                    &state_indices_by_id,
                )?;
                state_transition_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: transition_key.clone(),
                    stable_sort_key: transition_stable_sort_key(
                        machine_index,
                        layer_index,
                        from_state_index,
                        transition_index,
                        "000-transition",
                    ),
                    type_key: TYPE_STATE_TRANSITION,
                    properties: transition_properties,
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: from_state_key,
                        reason: DependencyReason::ImportContext,
                    }],
                });

                if let Some(bind) = publish_binds
                    .transition_duration_binds_by_transition_id
                    .get(&transition.id)
                {
                    emit_direct_target_data_bind(
                        bind,
                        transition_key.clone(),
                        PROP_STATE_TRANSITION_DURATION,
                        format!("{transition_key}/dataBind/duration"),
                        transition_stable_sort_key(
                            machine_index,
                            layer_index,
                            from_state_index,
                            transition_index,
                            "001-duration-data-bind",
                        ),
                        // Transition-duration binds keep rejecting converters
                        // (guard inside the emitter fires when converter_id is
                        // set with no resolved ordinal).
                        None,
                        &snapshot.view_models,
                        &view_model_publish_plan,
                        &mut object_ids_by_object_key,
                        &mut next_object_id,
                        &mut objects,
                        &mut data_bind_count,
                    )?;
                }

                publish_state_machine_fire_actions(
                    &transition.fire_actions,
                    transition_path.clone(),
                    &transition_key,
                    target_object_ids_by_key,
                    &snapshot.view_models,
                    &view_model_publish_plan,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
                    &mut state_fire_action_count,
                    transition_stable_sort_key(
                        machine_index,
                        layer_index,
                        from_state_index,
                        transition_index,
                        "002-fire-action",
                    ),
                )?;

                for (condition_index, condition) in transition.conditions.iter().enumerate() {
                    let condition_path = format!("{transition_path}.conditions[{condition_index}]");
                    let condition_key = format!("{transition_key}/condition/{condition_index:04}");
                    transition_condition_count += 1;
                    let stable_sort_prefix = transition_stable_sort_key(
                        machine_index,
                        layer_index,
                        from_state_index,
                        transition_index,
                        &format!("003-condition/{condition_index:04}"),
                    );
                    match condition {
                        StateTransitionCondition::Input { input_id, .. } => {
                            reserve_generated_object_id(
                                &mut object_ids_by_object_key,
                                &mut next_object_id,
                                &condition_key,
                            );
                            let (condition_type_key, condition_properties) =
                                publish_input_transition_condition(
                                    condition,
                                    condition_path,
                                    &input_indices_by_id,
                                    &input_kinds_by_id,
                                )?;
                            let input_path =
                                format!("{transition_path}.conditions[{condition_index}].inputId");
                            let input_key =
                                input_keys_by_id.get(input_id).cloned().ok_or_else(|| {
                                    AnimationGraphValidationError::new(
                                        "animation.schema.invalid_reference",
                                        input_path,
                                    )
                                })?;
                            objects.push(RuntimeGraphObjectSpec {
                                object_key: condition_key,
                                stable_sort_key: stable_sort_prefix,
                                type_key: condition_type_key,
                                properties: condition_properties,
                                dependencies: vec![
                                    RuntimeGraphDependencySpec {
                                        target_key: transition_key.clone(),
                                        reason: DependencyReason::ImportContext,
                                    },
                                    RuntimeGraphDependencySpec {
                                        target_key: input_key,
                                        reason: DependencyReason::ExplicitReference,
                                    },
                                ],
                            });
                        }
                        StateTransitionCondition::BindableProperty { .. } => {
                            publish_bindable_transition_condition(
                                condition,
                                condition_path,
                                condition_key,
                                transition_key.clone(),
                                stable_sort_prefix,
                                &snapshot.view_models,
                                &view_model_publish_plan,
                                &mut object_ids_by_object_key,
                                &mut next_object_id,
                                &mut objects,
                                &mut bindable_property_count,
                                &mut data_bind_count,
                            )?;
                        }
                    }
                }
            }
        }
    }

    Ok(AnimationGraphRuntimeObjectOutput {
        report: AnimationGraphPublishReport {
            object_ids_by_object_key,
            event_count,
            custom_property_count,
            view_model_count: view_model_counts.view_model_count,
            view_model_property_count: view_model_counts.view_model_property_count,
            view_model_instance_count: view_model_counts.view_model_instance_count,
            view_model_instance_value_count: view_model_counts.view_model_instance_value_count,
            linear_animation_count: snapshot.linear_animations.len(),
            state_machine_count: snapshot.state_machines.len(),
            state_machine_input_count,
            state_machine_listener_count,
            listener_action_count,
            state_fire_action_count,
            state_machine_layer_count,
            layer_state_count,
            blend_animation_count,
            state_transition_count,
            transition_condition_count,
            keyed_object_count,
            keyed_property_count,
            key_frame_count,
            cubic_interpolator_count,
            bindable_property_count,
            data_bind_count,
        },
        objects,
    })
}

fn reserve_generated_object_id(
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    object_key: &str,
) -> u32 {
    if let Some(existing) = object_ids_by_object_key.get(object_key).copied() {
        return existing;
    }
    let object_id = *next_object_id;
    *next_object_id = next_object_id.saturating_add(1);
    object_ids_by_object_key.insert(object_key.to_string(), object_id);
    object_id
}

fn finite_positive_u32(value: f32, path: String) -> Result<u32, AnimationGraphValidationError> {
    if !value.is_finite() || value <= 0.0 || value.fract() != 0.0 || value > u32::MAX as f32 {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ));
    }
    Ok(value as u32)
}

fn finite_non_negative_u32(value: f32, path: String) -> Result<u32, AnimationGraphValidationError> {
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > u32::MAX as f32 {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ));
    }
    Ok(value as u32)
}

fn finite_non_negative_rounded_u32(
    value: f32,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
    if !value.is_finite() || value < 0.0 || value > u32::MAX as f32 {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ));
    }
    Ok(value.round() as u32)
}

fn runtime_uint(key: u16, value: u32) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Uint(value),
    }
}

fn runtime_string(key: u16, value: String) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::String(value),
    }
}

fn runtime_double(key: u16, value: f32) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Double(value),
    }
}

fn runtime_color(key: u16, value: u32) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Color(value),
    }
}

fn runtime_bool(key: u16, value: bool) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Bool(value),
    }
}

fn runtime_bytes(key: u16, value: Vec<u8>) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Bytes(value),
    }
}

fn publish_interpolation_type(interpolation: Option<&KeyFrameInterpolation>) -> u32 {
    match interpolation {
        Some(KeyFrameInterpolation::Linear) => 1,
        Some(
            KeyFrameInterpolation::Cubic { .. }
            | KeyFrameInterpolation::CubicValue { .. }
            | KeyFrameInterpolation::Elastic { .. }
            | KeyFrameInterpolation::Spring { .. }
            | KeyFrameInterpolation::Bouncy { .. },
        ) => 2,
        Some(KeyFrameInterpolation::Hold) | None => 0,
    }
}

fn publish_key_frame_value_property(
    value_type: KeyedPropertyValueType,
    value: &Value,
) -> Option<(u16, Vec<RuntimeGraphPropertySpec>)> {
    if value_type == KeyedPropertyValueType::Callback {
        return Some((TYPE_KEYFRAME_CALLBACK, Vec::new()));
    }
    if value_type == KeyedPropertyValueType::Haptic {
        let obj = value.as_object()?;
        let duration_ms = u32::try_from(obj.get("durationMs")?.as_u64()?).ok()?;
        let intensity = obj.get("intensity")?.as_f64()?;
        if duration_ms == 0 || !intensity.is_finite() || !(0.0..=1.0).contains(&intensity) {
            return None;
        }
        return Some((
            TYPE_KEYFRAME_HAPTIC,
            vec![
                runtime_uint(PROP_KEYFRAME_HAPTIC_DURATION_MS, duration_ms),
                runtime_double(PROP_KEYFRAME_HAPTIC_INTENSITY, intensity as f32),
            ],
        ));
    }
    let (type_key, property) = match value_type {
        KeyedPropertyValueType::Number => Some((
            TYPE_KEYFRAME_DOUBLE,
            runtime_double(PROP_KEYFRAME_DOUBLE_VALUE, value.as_f64()? as f32),
        )),
        KeyedPropertyValueType::Color => Some((
            TYPE_KEYFRAME_COLOR,
            runtime_color(
                PROP_KEYFRAME_COLOR_VALUE,
                u32::try_from(value.as_u64()?).ok()?,
            ),
        )),
        KeyedPropertyValueType::Boolean => Some((
            TYPE_KEYFRAME_BOOL,
            runtime_bool(PROP_KEYFRAME_BOOL_VALUE, value.as_bool()?),
        )),
        KeyedPropertyValueType::Uint => Some((
            TYPE_KEYFRAME_UINT,
            runtime_uint(
                PROP_KEYFRAME_UINT_VALUE,
                u32::try_from(value.as_u64()?).ok()?,
            ),
        )),
        KeyedPropertyValueType::Id => Some((
            TYPE_KEYFRAME_ID,
            runtime_uint(PROP_KEYFRAME_ID_VALUE, u32::try_from(value.as_u64()?).ok()?),
        )),
        KeyedPropertyValueType::String => Some((
            TYPE_KEYFRAME_STRING,
            runtime_string(PROP_KEYFRAME_STRING_VALUE, value.as_str()?.to_string()),
        )),
        KeyedPropertyValueType::Callback | KeyedPropertyValueType::Haptic => None,
    }?;
    Some((type_key, vec![property]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateMachineInputKind {
    Number,
    Boolean,
    Trigger,
}

#[derive(Default)]
struct AnimationGraphReferenceIndex {
    input_kinds_by_target: HashMap<String, StateMachineInputKind>,
    // Converter ids with a parsed definition in snapshot.converters —
    // keyed-property binds may reference them; every other family rejects
    // at its emitter.
    converter_ids: HashSet<String>,
    transition_ids: HashSet<String>,
    blend_1d_state_ids: HashSet<String>,
    blend_animation_ids: HashSet<String>,
    direct_blend_animation_ids: HashSet<String>,
}

fn data_bind_input_target_key(machine_id: &str, input_id: &str) -> String {
    format!("{machine_id}\0{input_id}")
}

#[derive(Debug, Clone)]
struct PublishDataBindPlan {
    id: String,
    source: BindablePropertyRef,
    direction: DataBindDirection,
    converter_id: Option<String>,
    flags: Option<DataBindFlags>,
}

#[derive(Default)]
struct AnimationGraphPublishBindIndex {
    transition_duration_binds_by_transition_id: HashMap<String, PublishDataBindPlan>,
    blend_value_binds_by_state_id: HashMap<String, PublishDataBindPlan>,
    direct_mix_binds_by_blend_animation_id: HashMap<String, PublishDataBindPlan>,
    keyed_property_binds: Vec<(String, u16, PublishDataBindPlan)>,
}

#[derive(Debug, Clone, PartialEq)]
enum PublishConverterStage {
    OperationValue { op: u32, value: f32 },
    BooleanNegate,
    // A single-operand min/max formula (`function_type` is the runtime
    // FunctionType ordinal): `fn(input, operand)`.
    Formula { function_type: u32, operand: f32 },
}

// Parse `snapshot.converters` — Record<id, { stages: [...] }> with stage
// kinds `operationValue` (op add|subtract|multiply|divide, value),
// `booleanNegate`, and `max`/`min` (operand). Entries in any other shape (including legacy
// converter payloads that predate lowering) are simply NOT lowerable: they
// are skipped here, and a data bind referencing one rejects at the bind with
// the converterId path — the historical behavior.
fn parse_publish_converters(
    converters: Option<&Value>,
) -> BTreeMap<String, Vec<PublishConverterStage>> {
    let mut out = BTreeMap::new();
    let Some(converters) = converters.and_then(Value::as_object) else {
        return out;
    };
    'converter: for (converter_id, def) in converters {
        let Some(stages_value) = def.get("stages").and_then(Value::as_array) else {
            continue;
        };
        let mut stages = Vec::new();
        for stage in stages_value {
            let Some(stage) = stage.as_object() else {
                continue 'converter;
            };
            match stage.get("kind").and_then(Value::as_str) {
                Some("operationValue") => {
                    let op = match stage.get("op").and_then(Value::as_str) {
                        Some("add") => ARITHMETIC_OPERATION_ADD,
                        Some("subtract") => ARITHMETIC_OPERATION_SUBTRACT,
                        Some("multiply") => ARITHMETIC_OPERATION_MULTIPLY,
                        Some("divide") => ARITHMETIC_OPERATION_DIVIDE,
                        _ => continue 'converter,
                    };
                    let Some(value) = stage
                        .get("value")
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                    else {
                        continue 'converter;
                    };
                    stages.push(PublishConverterStage::OperationValue {
                        op,
                        value: value as f32,
                    });
                }
                Some(kind @ ("max" | "min")) => {
                    let Some(operand) = stage
                        .get("operand")
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                    else {
                        continue 'converter;
                    };
                    stages.push(PublishConverterStage::Formula {
                        function_type: if kind == "max" {
                            FORMULA_FUNCTION_TYPE_MAX
                        } else {
                            FORMULA_FUNCTION_TYPE_MIN
                        },
                        operand: operand as f32,
                    });
                }
                Some("booleanNegate") => stages.push(PublishConverterStage::BooleanNegate),
                _ => continue 'converter,
            }
        }
        if stages.is_empty() {
            continue;
        }
        out.insert(converter_id.clone(), stages);
    }
    out
}

struct ConverterEmission {
    ordinals_by_id: HashMap<String, u32>,
}

// Emit converter objects for every converter id the keyed-property binds
// reference, in first-use order. Every converter object anchors to the
// backboard with a sequenced sort key so its FILE order — and therefore its
// backboard ordinal — matches emission order exactly; formula tokens and
// group items ride the immediate-adjacency mechanism (DataBindTarget reason)
// so importStack.latest attaches them to their formula/group.
fn emit_publish_converter_objects(
    used_converter_ids: &[String],
    converter_defs: &BTreeMap<String, Vec<PublishConverterStage>>,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
) -> Result<ConverterEmission, AnimationGraphValidationError> {
    let mut ordinals_by_id = HashMap::new();
    let mut next_ordinal: u32 = 0;
    let mut sequence: usize = 0;
    let backboard_dependency = || RuntimeGraphDependencySpec {
        target_key: "backboard".to_string(),
        reason: DependencyReason::ExplicitReference,
    };
    for converter_id in used_converter_ids {
        if ordinals_by_id.contains_key(converter_id) {
            continue;
        }
        let stages = converter_defs.get(converter_id).ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.converter.unsupported",
                format!("$.dataBinds.{converter_id}.converterId"),
            )
        })?;
        let mut stage_ordinals = Vec::new();
        for (stage_index, stage) in stages.iter().enumerate() {
            let stage_key = format!("dataConverter/{converter_id}/stage/{stage_index}");
            let stage_sort = format!("data-converter/{sequence:06}");
            sequence += 1;
            reserve_generated_object_id(object_ids_by_object_key, next_object_id, &stage_key);
            match stage {
                PublishConverterStage::OperationValue { op, value } => {
                    objects.push(RuntimeGraphObjectSpec {
                        object_key: stage_key,
                        stable_sort_key: stage_sort,
                        type_key: TYPE_DATA_CONVERTER_OPERATION_VALUE,
                        properties: vec![
                            runtime_uint(PROP_DATA_CONVERTER_OPERATION_TYPE, *op),
                            runtime_double(PROP_DATA_CONVERTER_OPERATION_VALUE, *value),
                        ],
                        dependencies: vec![backboard_dependency()],
                    });
                }
                PublishConverterStage::BooleanNegate => {
                    objects.push(RuntimeGraphObjectSpec {
                        object_key: stage_key,
                        stable_sort_key: stage_sort,
                        type_key: TYPE_DATA_CONVERTER_BOOLEAN_NEGATE,
                        properties: Vec::new(),
                        dependencies: vec![backboard_dependency()],
                    });
                }
                PublishConverterStage::Formula {
                    function_type,
                    operand,
                } => {
                    objects.push(RuntimeGraphObjectSpec {
                        object_key: stage_key.clone(),
                        stable_sort_key: stage_sort.clone(),
                        type_key: TYPE_DATA_CONVERTER_FORMULA,
                        properties: Vec::new(),
                        dependencies: vec![backboard_dependency()],
                    });
                    // Infix token stream `min|max(input, operand)`; the runtime
                    // shunting-yards it at import. Tokens must be file-adjacent
                    // after the formula (importStack.latest). NO parenthesis-
                    // open token: the function token itself is the opening
                    // marker in the runtime's shunting yard — an explicit
                    // open paren after the function steals the argument-
                    // separator count and leaves the final RPN stack at size
                    // 2, which makes convert() silently fall back to the raw
                    // input (proven on-simulator: max(env(top), 20) returned
                    // 0 in landscape instead of 20).
                    let tokens: [(u16, Vec<RuntimeGraphPropertySpec>); 5] = [
                        (
                            TYPE_FORMULA_TOKEN_FUNCTION,
                            vec![runtime_uint(
                                PROP_FORMULA_TOKEN_FUNCTION_TYPE,
                                *function_type,
                            )],
                        ),
                        (TYPE_FORMULA_TOKEN_INPUT, Vec::new()),
                        (TYPE_FORMULA_TOKEN_ARGUMENT_SEPARATOR, Vec::new()),
                        (
                            TYPE_FORMULA_TOKEN_VALUE,
                            vec![runtime_double(PROP_FORMULA_TOKEN_VALUE, *operand)],
                        ),
                        (TYPE_FORMULA_TOKEN_PARENTHESIS_CLOSE, Vec::new()),
                    ];
                    for (token_index, (type_key, properties)) in tokens.into_iter().enumerate() {
                        let token_key = format!("{stage_key}/token/{token_index}");
                        reserve_generated_object_id(
                            object_ids_by_object_key,
                            next_object_id,
                            &token_key,
                        );
                        objects.push(RuntimeGraphObjectSpec {
                            object_key: token_key,
                            stable_sort_key: format!("{stage_sort}/token/{token_index:02}"),
                            type_key,
                            properties,
                            dependencies: vec![RuntimeGraphDependencySpec {
                                target_key: stage_key.clone(),
                                reason: DependencyReason::DataBindTarget,
                            }],
                        });
                    }
                }
            }
            stage_ordinals.push(next_ordinal);
            next_ordinal += 1;
        }
        let top_ordinal = if stage_ordinals.len() == 1 {
            stage_ordinals[0]
        } else {
            let group_key = format!("dataConverter/{converter_id}/group");
            let group_sort = format!("data-converter/{sequence:06}");
            sequence += 1;
            reserve_generated_object_id(object_ids_by_object_key, next_object_id, &group_key);
            objects.push(RuntimeGraphObjectSpec {
                object_key: group_key.clone(),
                stable_sort_key: group_sort.clone(),
                type_key: TYPE_DATA_CONVERTER_GROUP,
                properties: Vec::new(),
                dependencies: vec![backboard_dependency()],
            });
            for (item_index, stage_ordinal) in stage_ordinals.iter().enumerate() {
                let item_key = format!("{group_key}/item/{item_index}");
                reserve_generated_object_id(object_ids_by_object_key, next_object_id, &item_key);
                objects.push(RuntimeGraphObjectSpec {
                    object_key: item_key,
                    stable_sort_key: format!("{group_sort}/item/{item_index:02}"),
                    type_key: TYPE_DATA_CONVERTER_GROUP_ITEM,
                    properties: vec![runtime_uint(
                        PROP_DATA_CONVERTER_GROUP_ITEM_CONVERTER_ID,
                        *stage_ordinal,
                    )],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: group_key.clone(),
                        reason: DependencyReason::DataBindTarget,
                    }],
                });
            }
            let ordinal = next_ordinal;
            next_ordinal += 1;
            ordinal
        };
        ordinals_by_id.insert(converter_id.clone(), top_ordinal);
    }
    Ok(ConverterEmission { ordinals_by_id })
}

fn build_animation_graph_publish_bind_index(
    snapshot: &AnimationGraphSnapshot,
    known_converter_ids: &BTreeMap<String, Vec<PublishConverterStage>>,
) -> Result<AnimationGraphPublishBindIndex, AnimationGraphValidationError> {
    let mut index = AnimationGraphPublishBindIndex::default();
    for (data_bind_index, data_bind) in snapshot.data_binds.iter().enumerate() {
        if let Some(converter_id) = data_bind.converter_id.as_deref() {
            // Only converter ids with a parsed definition lower; keyed-property
            // binds consume them, every other bind family still rejects at its
            // own emitter.
            if !known_converter_ids.contains_key(converter_id) {
                return Err(AnimationGraphValidationError::new(
                    "animation.converter.unsupported",
                    format!("$.dataBinds[{data_bind_index}].converterId"),
                ));
            }
        }
        let plan = PublishDataBindPlan {
            id: data_bind.id.clone(),
            source: data_bind.source.clone(),
            direction: data_bind.direction,
            converter_id: data_bind.converter_id.clone(),
            flags: data_bind.flags.clone(),
        };
        match &data_bind.target {
            DataBindTarget::TransitionDuration { transition_id } => {
                insert_unique_publish_bind(
                    &mut index.transition_duration_binds_by_transition_id,
                    transition_id,
                    plan,
                    format!("$.dataBinds[{data_bind_index}].target.transitionId"),
                )?;
            }
            DataBindTarget::BlendValue { state_id } => {
                insert_unique_publish_bind(
                    &mut index.blend_value_binds_by_state_id,
                    state_id,
                    plan,
                    format!("$.dataBinds[{data_bind_index}].target.stateId"),
                )?;
            }
            DataBindTarget::DirectBlendMix { blend_animation_id } => {
                insert_unique_publish_bind(
                    &mut index.direct_mix_binds_by_blend_animation_id,
                    blend_animation_id,
                    plan,
                    format!("$.dataBinds[{data_bind_index}].target.blendAnimationId"),
                )?;
            }
            DataBindTarget::KeyedProperty {
                object_key,
                property_key,
            } => {
                if index.keyed_property_binds.iter().any(
                    |(existing_object_key, existing_property_key, _)| {
                        existing_object_key == object_key && existing_property_key == property_key
                    },
                ) {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.duplicate_id",
                        format!("$.dataBinds[{data_bind_index}].target"),
                    ));
                }
                index
                    .keyed_property_binds
                    .push((object_key.clone(), *property_key, plan));
            }
            DataBindTarget::StateMachineInput { .. } => {
                return Err(AnimationGraphValidationError::new(
                    "animation.databind.unsupported_target",
                    format!("$.dataBinds[{data_bind_index}].target"),
                ));
            }
        }
    }
    Ok(index)
}

fn insert_unique_publish_bind(
    binds_by_target_id: &mut HashMap<String, PublishDataBindPlan>,
    target_id: &str,
    plan: PublishDataBindPlan,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    if binds_by_target_id
        .insert(target_id.to_string(), plan)
        .is_some()
    {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.duplicate_id",
            path,
        ));
    }
    Ok(())
}

fn data_bind_flags(direction: DataBindDirection, flags: Option<&DataBindFlags>) -> u32 {
    let mut value = match direction {
        DataBindDirection::ToTarget => 0,
        DataBindDirection::ToSource => 1,
        DataBindDirection::TwoWay => 1 << 1,
    };
    if flags.and_then(|flags| flags.once).unwrap_or(false) {
        value |= 1 << 2;
    }
    if flags
        .and_then(|flags| flags.source_to_target_runs_first)
        .unwrap_or(false)
    {
        value |= 1 << 3;
    }
    if flags.and_then(|flags| flags.name_based).unwrap_or(false) {
        value |= 1 << 4;
    }
    value
}

fn emitted_view_model_by_id<'a>(
    plan: &'a ViewModelPublishPlan,
    view_model_id: &str,
) -> Option<&'a EmittedViewModel> {
    plan.view_models
        .iter()
        .find(|view_model| view_model.id == view_model_id)
}

fn emitted_view_model_property_by_id<'a>(
    view_model: &'a EmittedViewModel,
    property_id: u32,
) -> Option<(u32, &'a String, &'a Value)> {
    sorted_view_model_properties(&view_model.properties)
        .into_iter()
        .enumerate()
        .find_map(|(index, (property_name, property))| {
            (object_property_id(property) == Some(property_id)).then_some((
                index as u32,
                property_name,
                property,
            ))
        })
}

fn root_view_model_id_for_path(
    view_models: &[Value],
    root_path_id: u32,
    path: &str,
) -> Result<String, AnimationGraphValidationError> {
    view_models
        .iter()
        .find_map(|view_model| {
            let object = view_model.as_object()?;
            let view_model_path_id = object_u32(object, "viewModelPathId")?;
            if view_model_path_id == root_path_id {
                object_string(object, "id").map(ToString::to_string)
            } else {
                None
            }
        })
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                format!("{path}.viewModelPathIds"),
            )
        })
}

fn bindable_runtime_source_path(
    source: &BindablePropertyRef,
    view_models: &[Value],
    plan: &ViewModelPublishPlan,
    path: &str,
) -> Result<Vec<u32>, AnimationGraphValidationError> {
    if source.view_model_path_ids.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.viewmodel.invalid_path_id",
            format!("{path}.viewModelPathIds"),
        ));
    }

    let root_view_model_id =
        root_view_model_id_for_path(view_models, source.view_model_path_ids[0], path)?;
    let root_view_model_index = plan
        .view_model_index_by_id
        .get(&root_view_model_id)
        .copied()
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                format!("{path}.viewModelPathIds"),
            )
        })?;
    let mut runtime_path = vec![root_view_model_index];
    let mut current_view_model_id = root_view_model_id;
    let property_path_ids = source
        .view_model_path_ids
        .iter()
        .skip(1)
        .copied()
        .chain(std::iter::once(source.property_id))
        .collect::<Vec<_>>();

    for (index, property_id) in property_path_ids.iter().copied().enumerate() {
        let current_view_model = emitted_view_model_by_id(plan, &current_view_model_id)
            .ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.viewmodel.invalid_path_id",
                    format!("{path}.viewModelPathIds"),
                )
            })?;
        let Some((property_index, property_name, property)) =
            emitted_view_model_property_by_id(current_view_model, property_id)
        else {
            return Err(AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                if index == property_path_ids.len().saturating_sub(1) {
                    format!("{path}.propertyId")
                } else {
                    format!("{path}.viewModelPathIds")
                },
            ));
        };
        runtime_path.push(property_index);

        if index == property_path_ids.len().saturating_sub(1) {
            return Ok(runtime_path);
        }

        match object_property_type(property) {
            Some("object") => {
                current_view_model_id =
                    inline_object_view_model_id(&current_view_model_id, property_name);
            }
            Some("viewModel") => {
                let property_object = property.as_object().ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.viewmodel.invalid_path_id",
                        format!("{path}.viewModelPathIds"),
                    )
                })?;
                current_view_model_id = object_string(property_object, "viewModelId")
                    .map(ToString::to_string)
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.viewmodel.invalid_path_id",
                            format!("{path}.viewModelPathIds"),
                        )
                    })?;
            }
            _ => {
                return Err(AnimationGraphValidationError::new(
                    "animation.viewmodel.unsupported_property_type",
                    format!("{path}.viewModelPathIds"),
                ));
            }
        }
    }

    Err(AnimationGraphValidationError::new(
        "animation.viewmodel.invalid_path_id",
        format!("{path}.propertyId"),
    ))
}

fn encode_bindable_runtime_source_path(
    source: &BindablePropertyRef,
    view_models: &[Value],
    plan: &ViewModelPublishPlan,
    path: &str,
    name_based: bool,
) -> Result<Vec<u8>, AnimationGraphValidationError> {
    let mut out = Vec::new();
    let ids = if name_based {
        source
            .view_model_path_ids
            .iter()
            .copied()
            .chain(std::iter::once(source.property_id))
            .collect::<Vec<_>>()
    } else {
        bindable_runtime_source_path(source, view_models, plan, path)?
    };
    for id in ids {
        encode_varuint_u32(id, &mut out);
    }
    Ok(out)
}

struct BindableNumberDataBindEmit<'a> {
    bind: &'a PublishDataBindPlan,
    target_property_key: u16,
    initial_value: f32,
    bindable_key: String,
    data_bind_key: String,
    stable_sort_prefix: String,
    owner_key: String,
}

fn emit_bindable_number_data_bind(
    spec: BindableNumberDataBindEmit<'_>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
) -> Result<(), AnimationGraphValidationError> {
    if spec.bind.converter_id.is_some() {
        return Err(AnimationGraphValidationError::new(
            "animation.converter.unsupported",
            format!("$.dataBinds.{}.converterId", spec.bind.id),
        ));
    }
    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &spec.bindable_key);
    *bindable_property_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: spec.bindable_key.clone(),
        stable_sort_key: format!("{}/000-bindable-property", spec.stable_sort_prefix),
        type_key: TYPE_BINDABLE_PROPERTY_NUMBER,
        properties: vec![runtime_double(
            PROP_BINDABLE_PROPERTY_NUMBER_VALUE,
            spec.initial_value,
        )],
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: spec.owner_key,
            reason: DependencyReason::ImportContext,
        }],
    });

    reserve_generated_object_id(
        object_ids_by_object_key,
        next_object_id,
        &spec.data_bind_key,
    );
    *data_bind_count += 1;
    let properties = vec![
        runtime_uint(
            PROP_DATA_BIND_PROPERTY_KEY,
            u32::from(spec.target_property_key),
        ),
        runtime_uint(
            PROP_DATA_BIND_FLAGS,
            data_bind_flags(spec.bind.direction, spec.bind.flags.as_ref()),
        ),
        runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encode_bindable_runtime_source_path(
                &spec.bind.source,
                view_models,
                view_model_plan,
                &format!("$.dataBinds.{}.source", spec.bind.id),
                spec.bind
                    .flags
                    .as_ref()
                    .and_then(|flags| flags.name_based)
                    .unwrap_or(false),
            )?,
        ),
    ];
    objects.push(RuntimeGraphObjectSpec {
        object_key: spec.data_bind_key,
        stable_sort_key: format!("{}/001-data-bind", spec.stable_sort_prefix),
        type_key: TYPE_DATA_BIND_CONTEXT,
        properties,
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: spec.bindable_key,
            reason: DependencyReason::DataBindTarget,
        }],
    });
    Ok(())
}

fn emit_direct_target_data_bind(
    bind: &PublishDataBindPlan,
    target_key: String,
    target_property_key: u16,
    data_bind_key: String,
    stable_sort_key: String,
    converter_ordinal: Option<u32>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    data_bind_count: &mut usize,
) -> Result<(), AnimationGraphValidationError> {
    if bind.converter_id.is_some() && converter_ordinal.is_none() {
        return Err(AnimationGraphValidationError::new(
            "animation.converter.unsupported",
            format!("$.dataBinds.{}.converterId", bind.id),
        ));
    }
    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &data_bind_key);
    *data_bind_count += 1;
    let mut converter_properties = Vec::new();
    if let Some(ordinal) = converter_ordinal {
        converter_properties.push(runtime_uint(PROP_DATA_BIND_CONVERTER_ID, ordinal));
    }
    objects.push(RuntimeGraphObjectSpec {
        object_key: data_bind_key,
        stable_sort_key,
        type_key: TYPE_DATA_BIND_CONTEXT,
        properties: {
            let mut properties = converter_properties;
            properties.push(runtime_uint(
                PROP_DATA_BIND_PROPERTY_KEY,
                u32::from(target_property_key),
            ));
            properties.push(runtime_uint(
                PROP_DATA_BIND_FLAGS,
                data_bind_flags(bind.direction, bind.flags.as_ref()),
            ));
            properties.push(runtime_bytes(
                PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
                encode_bindable_runtime_source_path(
                    &bind.source,
                    view_models,
                    view_model_plan,
                    &format!("$.dataBinds.{}.source", bind.id),
                    bind.flags
                        .as_ref()
                        .and_then(|flags| flags.name_based)
                        .unwrap_or(false),
                )?,
            ));
            properties
        },
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key,
            reason: DependencyReason::DataBindTarget,
        }],
    });
    Ok(())
}

fn bindable_property_data_bind_plan(
    id: String,
    source: &BindablePropertyRef,
) -> PublishDataBindPlan {
    PublishDataBindPlan {
        id,
        source: source.clone(),
        direction: DataBindDirection::ToTarget,
        converter_id: None,
        flags: None,
    }
}

fn blend_state_value_data_bind_plan(
    state: &LayerState,
    explicit_bind: Option<&PublishDataBindPlan>,
    path: String,
) -> Result<Option<PublishDataBindPlan>, AnimationGraphValidationError> {
    let LayerState::Blend1D { id, value, .. } = state else {
        return Ok(None);
    };
    if let BlendValueSource::BindableProperty { property_ref } = value {
        if explicit_bind.is_some() {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.duplicate_id",
                format!("{path}.value"),
            ));
        }
        return Ok(Some(bindable_property_data_bind_plan(
            format!("{id}.value"),
            property_ref,
        )));
    }
    Ok(explicit_bind.cloned())
}

fn direct_blend_mix_data_bind_plan(
    animation: &BlendAnimationDirect,
    explicit_bind: Option<&PublishDataBindPlan>,
    path: String,
) -> Result<Option<PublishDataBindPlan>, AnimationGraphValidationError> {
    if let BlendValueSource::BindableProperty { property_ref } = &animation.mix {
        if explicit_bind.is_some() {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.duplicate_id",
                format!("{path}.mix"),
            ));
        }
        return Ok(Some(bindable_property_data_bind_plan(
            format!("{}.mix", animation.id),
            property_ref,
        )));
    }
    Ok(explicit_bind.cloned())
}

fn blend_value_initial_value(source: &BlendValueSource) -> f32 {
    match source {
        BlendValueSource::Literal { value } if value.is_finite() => *value,
        _ => 0.0,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum PublishBlendValueSource {
    Literal { value: f32 },
    StateMachineInput { input_id: String, input_index: u32 },
}

impl PublishBlendValueSource {
    fn direct_source_value(&self) -> u32 {
        match self {
            Self::StateMachineInput { .. } => 0,
            Self::Literal { .. } => 1,
        }
    }

    fn input_id(&self) -> Option<u32> {
        match self {
            Self::StateMachineInput { input_index, .. } => Some(*input_index),
            Self::Literal { .. } => None,
        }
    }

    fn literal_value(&self) -> Option<f32> {
        match self {
            Self::Literal { value } => Some(*value),
            Self::StateMachineInput { .. } => None,
        }
    }
}

fn publish_state_machine_input(
    input: &StateMachineInput,
    path: String,
) -> Result<
    (u16, Vec<RuntimeGraphPropertySpec>, StateMachineInputKind),
    AnimationGraphValidationError,
> {
    match input {
        StateMachineInput::Number {
            name,
            default_value,
            ..
        } => {
            let default_value = default_value.unwrap_or(0.0);
            if !default_value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.defaultValue"),
                ));
            }
            Ok((
                TYPE_STATE_MACHINE_NUMBER,
                vec![
                    runtime_string(PROP_STATE_MACHINE_COMPONENT_NAME, name.clone()),
                    runtime_double(PROP_STATE_MACHINE_NUMBER_VALUE, default_value),
                ],
                StateMachineInputKind::Number,
            ))
        }
        StateMachineInput::Boolean {
            name,
            default_value,
            ..
        } => Ok((
            TYPE_STATE_MACHINE_BOOL,
            vec![
                runtime_string(PROP_STATE_MACHINE_COMPONENT_NAME, name.clone()),
                runtime_bool(
                    PROP_STATE_MACHINE_BOOL_VALUE,
                    default_value.unwrap_or(false),
                ),
            ],
            StateMachineInputKind::Boolean,
        )),
        StateMachineInput::Trigger { name, .. } => Ok((
            TYPE_STATE_MACHINE_TRIGGER,
            vec![runtime_string(
                PROP_STATE_MACHINE_COMPONENT_NAME,
                name.clone(),
            )],
            StateMachineInputKind::Trigger,
        )),
    }
}

fn publish_animation_event_property(
    property: &AnimationEventProperty,
) -> (u16, Vec<RuntimeGraphPropertySpec>) {
    match property {
        AnimationEventProperty::String { value, .. } => (
            TYPE_CUSTOM_PROPERTY_STRING,
            vec![runtime_string(
                PROP_CUSTOM_PROPERTY_STRING_VALUE,
                value.clone(),
            )],
        ),
        AnimationEventProperty::Number { value, .. } => (
            TYPE_CUSTOM_PROPERTY_NUMBER,
            vec![runtime_double(PROP_CUSTOM_PROPERTY_NUMBER_VALUE, *value)],
        ),
        AnimationEventProperty::Boolean { value, .. } => (
            TYPE_CUSTOM_PROPERTY_BOOLEAN,
            vec![runtime_bool(PROP_CUSTOM_PROPERTY_BOOLEAN_VALUE, *value)],
        ),
    }
}

fn explicit_event_reference_object(
    object_key: &str,
    target_object_ids_by_key: &HashMap<String, u32>,
    generated_object_ids_by_key: &BTreeMap<String, u32>,
) -> Option<(String, u32)> {
    generated_object_ids_by_key
        .get(object_key)
        .copied()
        .map(|object_id| (object_key.to_string(), object_id))
        .or_else(|| {
            target_object_ids_by_key
                .get(object_key)
                .copied()
                .map(|object_id| (object_key.to_string(), object_id))
        })
        .or_else(|| {
            let generated_event_key = format!("event/{object_key}");
            generated_object_ids_by_key
                .get(&generated_event_key)
                .copied()
                .map(|object_id| (generated_event_key, object_id))
        })
}

#[allow(clippy::too_many_arguments)]
fn publish_state_machine_listener(
    listener: &StateMachineListener,
    path: String,
    machine_key: &str,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    object_ids_by_key: &HashMap<String, u32>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    converter_emission: &ConverterEmission,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    state_machine_listener_count: &mut usize,
    listener_action_count: &mut usize,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
    machine_index: usize,
    listener_index: usize,
) -> Result<(), AnimationGraphValidationError> {
    let target_id = object_ids_by_key
        .get(&listener.target_object_key)
        .copied()
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.targetObjectKey"),
            )
        })?;
    let listener_key = format!("{machine_key}/listener/{}", listener.id);
    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &listener_key);
    let mut properties = vec![
        runtime_uint(PROP_LISTENER_TARGET_ID, target_id),
        runtime_uint(
            PROP_LISTENER_TYPE_VALUE,
            listener_type_value(listener.listener_type),
        ),
    ];
    if let Some(name) = &listener.name {
        properties.push(runtime_string(
            PROP_STATE_MACHINE_COMPONENT_NAME,
            name.clone(),
        ));
    }
    let mut dependencies = vec![RuntimeGraphDependencySpec {
        target_key: machine_key.to_string(),
        reason: DependencyReason::ImportContext,
    }];
    if let Some(event_object_key) = &listener.event_object_key {
        let (event_reference_key, event_id) = explicit_event_reference_object(
            event_object_key,
            object_ids_by_key,
            object_ids_by_object_key,
        )
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.eventObjectKey"),
            )
        })?;
        properties.push(runtime_uint(PROP_STATE_MACHINE_LISTENER_EVENT_ID, event_id));
        dependencies.push(RuntimeGraphDependencySpec {
            target_key: event_reference_key,
            reason: DependencyReason::ExplicitReference,
        });
    }
    if let Some(source) = &listener.source {
        properties.push(runtime_bytes(
            PROP_STATE_MACHINE_LISTENER_VIEW_MODEL_PATH_IDS,
            encode_bindable_runtime_source_path(
                source,
                view_models,
                view_model_plan,
                &format!("{path}.source"),
                false,
            )?,
        ));
    }
    *state_machine_listener_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: listener_key.clone(),
        stable_sort_key: format!(
            "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/listener/{listener_index:04}/000-listener"
        ),
        type_key: TYPE_STATE_MACHINE_LISTENER_SINGLE,
        properties,
        dependencies,
    });

    for (action_index, action) in listener.actions.iter().enumerate() {
        publish_listener_action(
            action,
            format!("{path}.actions[{action_index}]"),
            &listener_key,
            input_indices_by_id,
            input_kinds_by_id,
            object_ids_by_key,
            view_models,
            view_model_plan,
            converter_emission,
            object_ids_by_object_key,
            next_object_id,
            objects,
            listener_action_count,
            bindable_property_count,
            data_bind_count,
            machine_index,
            listener_index,
            action_index,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn publish_listener_action(
    action: &ListenerAction,
    path: String,
    listener_key: &str,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    object_ids_by_key: &HashMap<String, u32>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    converter_emission: &ConverterEmission,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    listener_action_count: &mut usize,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
    machine_index: usize,
    listener_index: usize,
    action_index: usize,
) -> Result<(), AnimationGraphValidationError> {
    let action_key = format!("{listener_key}/action/{}", action.id());
    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &action_key);
    if let ListenerAction::ViewModelChange {
        property_ref,
        value,
        guard_ref,
        guard_converter_id,
        ..
    } = action
    {
        return publish_listener_view_model_change_action(
            action_key,
            path,
            listener_key,
            property_ref,
            value.as_ref(),
            guard_ref.as_ref(),
            guard_converter_id.as_deref(),
            view_models,
            view_model_plan,
            converter_emission,
            object_ids_by_object_key,
            next_object_id,
            objects,
            listener_action_count,
            bindable_property_count,
            data_bind_count,
            machine_index,
            listener_index,
            action_index,
        );
    }
    let mut dependencies = vec![RuntimeGraphDependencySpec {
        target_key: listener_key.to_string(),
        reason: DependencyReason::ImportContext,
    }];
    let (type_key, properties) = match action {
        ListenerAction::TriggerChange { input_id, .. } => {
            let input_index = listener_action_input_index(
                input_id,
                StateMachineInputKind::Trigger,
                format!("{path}.inputId"),
                input_indices_by_id,
                input_kinds_by_id,
            )?;
            (
                TYPE_LISTENER_TRIGGER_CHANGE,
                vec![runtime_uint(PROP_LISTENER_INPUT_ID, input_index)],
            )
        }
        ListenerAction::BoolChange {
            input_id, value, ..
        } => {
            let input_index = listener_action_input_index(
                input_id,
                StateMachineInputKind::Boolean,
                format!("{path}.inputId"),
                input_indices_by_id,
                input_kinds_by_id,
            )?;
            (
                TYPE_LISTENER_BOOL_CHANGE,
                vec![
                    runtime_uint(PROP_LISTENER_INPUT_ID, input_index),
                    runtime_uint(
                        PROP_LISTENER_BOOL_VALUE,
                        listener_bool_value(value.unwrap_or(ListenerBoolValue::Boolean(true))),
                    ),
                ],
            )
        }
        ListenerAction::NumberChange {
            input_id, value, ..
        } => {
            let input_index = listener_action_input_index(
                input_id,
                StateMachineInputKind::Number,
                format!("{path}.inputId"),
                input_indices_by_id,
                input_kinds_by_id,
            )?;
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
            (
                TYPE_LISTENER_NUMBER_CHANGE,
                vec![
                    runtime_uint(PROP_LISTENER_INPUT_ID, input_index),
                    runtime_double(PROP_LISTENER_NUMBER_VALUE, *value),
                ],
            )
        }
        ListenerAction::FireEvent {
            event_object_key, ..
        } => {
            let (_, event_id) = explicit_event_reference_object(
                event_object_key,
                object_ids_by_key,
                object_ids_by_object_key,
            )
            .ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                )
            })?;
            (
                TYPE_LISTENER_FIRE_EVENT,
                vec![runtime_uint(PROP_LISTENER_FIRE_EVENT_ID, event_id)],
            )
        }
        ListenerAction::ScriptedAction {
            script_asset_id, ..
        } => {
            if *script_asset_id == 0 {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.scriptAssetId"),
                ));
            }
            (
                TYPE_SCRIPTED_LISTENER_ACTION,
                vec![runtime_uint(
                    PROP_SCRIPTED_LISTENER_SCRIPT_ASSET_ID,
                    *script_asset_id,
                )],
            )
        }
        ListenerAction::ViewModelChange { .. } => unreachable!("handled before single action emit"),
    };
    if let ListenerAction::FireEvent {
        event_object_key, ..
    } = action
    {
        let (event_reference_key, _) = explicit_event_reference_object(
            event_object_key,
            object_ids_by_key,
            object_ids_by_object_key,
        )
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.eventObjectKey"),
            )
        })?;
        dependencies.push(RuntimeGraphDependencySpec {
            target_key: event_reference_key,
            reason: DependencyReason::ExplicitReference,
        });
    }
    *listener_action_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: action_key,
        stable_sort_key: format!(
            "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/listener/{listener_index:04}/{:04}-action",
            action_index + 1
        ),
        type_key,
        properties,
        dependencies,
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn publish_listener_view_model_change_action(
    action_key: String,
    path: String,
    listener_key: &str,
    property_ref: &BindablePropertyRef,
    value: Option<&Value>,
    guard_ref: Option<&BindablePropertyRef>,
    guard_converter_id: Option<&str>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    converter_emission: &ConverterEmission,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    listener_action_count: &mut usize,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
    machine_index: usize,
    listener_index: usize,
    action_index: usize,
) -> Result<(), AnimationGraphValidationError> {
    let guard = match (guard_ref, guard_converter_id) {
        (None, None) => None,
        (Some(guard_ref), Some(converter_id)) => {
            let (guard_type, _) =
                resolve_bindable_property_ref(guard_ref, format!("{path}.guardRef"), view_models)?;
            if guard_type != BindablePropertyType::Boolean {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.guardRef"),
                ));
            }
            let converter_ordinal = converter_emission
                .ordinals_by_id
                .get(converter_id)
                .copied()
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.converter.unsupported",
                        format!("{path}.guardConverterId"),
                    )
                })?;
            Some((guard_ref, converter_ordinal))
        }
        _ => {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.guardRef"),
            ));
        }
    };
    let (property_type, property) =
        resolve_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
    let source_path = format!("{path}.ref");
    let value =
        publish_listener_view_model_change_value(property_type, property, value, path.clone())?;
    let bindable_key = format!("{action_key}/bindableProperty/value");
    let data_bind_key = format!("{action_key}/dataBind/source");
    let guard_data_bind_key = format!("{action_key}/dataBind/guard");
    let stable_sort_prefix = format!(
        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/listener/{listener_index:04}/{:04}-action",
        action_index + 1
    );

    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &bindable_key);
    *bindable_property_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: bindable_key.clone(),
        stable_sort_key: format!("{stable_sort_prefix}/000-bindable-property"),
        type_key: property_type.publish_type_key(),
        properties: publish_listener_view_model_change_bindable_properties(value),
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: listener_key.to_string(),
            reason: DependencyReason::ImportContext,
        }],
    });

    if let Some((guard_ref, converter_ordinal)) = guard {
        reserve_generated_object_id(
            object_ids_by_object_key,
            next_object_id,
            &guard_data_bind_key,
        );
        *data_bind_count += 1;
        objects.push(RuntimeGraphObjectSpec {
            object_key: guard_data_bind_key.clone(),
            stable_sort_key: format!("{stable_sort_prefix}/001-data-bind-guard"),
            type_key: TYPE_DATA_BIND_CONTEXT,
            properties: vec![
                runtime_uint(
                    PROP_DATA_BIND_PROPERTY_KEY,
                    u32::from(property_type.bindable_property_value_key()),
                ),
                runtime_uint(PROP_DATA_BIND_FLAGS, 0),
                runtime_uint(PROP_DATA_BIND_CONVERTER_ID, converter_ordinal),
                runtime_bytes(
                    PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
                    encode_bindable_runtime_source_path(
                        guard_ref,
                        view_models,
                        view_model_plan,
                        &format!("{path}.guardRef"),
                        false,
                    )?,
                ),
            ],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: bindable_key.clone(),
                reason: DependencyReason::DataBindTarget,
            }],
        });
    }

    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &data_bind_key);
    *data_bind_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: data_bind_key.clone(),
        stable_sort_key: format!(
            "{stable_sort_prefix}/{index:03}-data-bind",
            index = if guard.is_some() { 2 } else { 1 }
        ),
        type_key: TYPE_DATA_BIND_CONTEXT,
        properties: vec![
            runtime_uint(
                PROP_DATA_BIND_PROPERTY_KEY,
                u32::from(property_type.bindable_property_value_key()),
            ),
            runtime_uint(PROP_DATA_BIND_FLAGS, 1),
            runtime_bytes(
                PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
                encode_bindable_runtime_source_path(
                    property_ref,
                    view_models,
                    view_model_plan,
                    &source_path,
                    false,
                )?,
            ),
        ],
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: bindable_key,
            reason: DependencyReason::DataBindTarget,
        }],
    });

    *listener_action_count += 1;
    let mut action_dependencies = vec![
        RuntimeGraphDependencySpec {
            target_key: listener_key.to_string(),
            reason: DependencyReason::ImportContext,
        },
        RuntimeGraphDependencySpec {
            target_key: data_bind_key,
            reason: DependencyReason::ExplicitReference,
        },
    ];
    if guard.is_some() {
        action_dependencies.push(RuntimeGraphDependencySpec {
            target_key: guard_data_bind_key,
            reason: DependencyReason::ExplicitReference,
        });
    }
    objects.push(RuntimeGraphObjectSpec {
        object_key: action_key,
        stable_sort_key: format!(
            "{stable_sort_prefix}/{index:03}-action",
            index = if guard.is_some() { 3 } else { 2 }
        ),
        type_key: TYPE_LISTENER_VIEW_MODEL_CHANGE,
        properties: Vec::new(),
        dependencies: action_dependencies,
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn publish_state_machine_fire_actions(
    actions: &[StateFireAction],
    component_path: String,
    component_key: &str,
    object_ids_by_key: &HashMap<String, u32>,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    state_fire_action_count: &mut usize,
    stable_sort_prefix: String,
) -> Result<(), AnimationGraphValidationError> {
    for (action_index, action) in actions.iter().enumerate() {
        let action_path = format!("{component_path}.fireActions[{action_index}]");
        let action_key = format!("{component_key}/fireAction/{}", action.id());
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &action_key);
        let mut properties = vec![runtime_uint(
            PROP_STATE_MACHINE_FIRE_OCCURS_VALUE,
            action.occurs().ffi_value(),
        )];
        let mut dependencies = vec![RuntimeGraphDependencySpec {
            target_key: component_key.to_string(),
            reason: DependencyReason::ImportContext,
        }];
        let type_key = match action {
            StateFireAction::FireEvent {
                event_object_key, ..
            } => {
                let (event_reference_key, event_id) = explicit_event_reference_object(
                    event_object_key,
                    object_ids_by_key,
                    object_ids_by_object_key,
                )
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{action_path}.eventObjectKey"),
                    )
                })?;
                properties.push(runtime_uint(PROP_STATE_MACHINE_FIRE_EVENT_ID, event_id));
                dependencies.push(RuntimeGraphDependencySpec {
                    target_key: event_reference_key,
                    reason: DependencyReason::ExplicitReference,
                });
                TYPE_STATE_MACHINE_FIRE_EVENT
            }
            StateFireAction::FireTrigger { property_ref, .. } => {
                properties.push(runtime_bytes(
                    PROP_STATE_MACHINE_FIRE_TRIGGER_PATH_IDS,
                    encode_bindable_runtime_source_path(
                        property_ref,
                        view_models,
                        view_model_plan,
                        &format!("{action_path}.ref"),
                        false,
                    )?,
                ));
                TYPE_STATE_MACHINE_FIRE_TRIGGER
            }
        };
        *state_fire_action_count += 1;
        objects.push(RuntimeGraphObjectSpec {
            object_key: action_key,
            stable_sort_key: format!("{stable_sort_prefix}/{action_index:04}-fire-action"),
            type_key,
            properties,
            dependencies,
        });
    }
    Ok(())
}

fn transition_stable_sort_key(
    machine_index: usize,
    layer_index: usize,
    from_state_index: u32,
    transition_index: usize,
    suffix: &str,
) -> String {
    format!(
        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/transition/{transition_index:04}/{suffix}",
        from_state_index + 1
    )
}

fn listener_action_input_index(
    input_id: &str,
    expected: StateMachineInputKind,
    path: String,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<u32, AnimationGraphValidationError> {
    if input_kinds_by_id.get(input_id) != Some(&expected) {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ));
    }
    input_indices_by_id.get(input_id).copied().ok_or_else(|| {
        AnimationGraphValidationError::new("animation.schema.invalid_reference", path)
    })
}

fn listener_type_value(listener_type: StateMachineListenerType) -> u32 {
    match listener_type {
        StateMachineListenerType::Enter => 0,
        StateMachineListenerType::Exit => 1,
        StateMachineListenerType::Down => 2,
        StateMachineListenerType::Up => 3,
        StateMachineListenerType::Move => 4,
        StateMachineListenerType::Event => 5,
        StateMachineListenerType::Click => 6,
        StateMachineListenerType::DragStart => 9,
        StateMachineListenerType::DragEnd => 10,
        StateMachineListenerType::ViewModel => 11,
        StateMachineListenerType::Drag => 12,
    }
}

fn listener_bool_value(value: ListenerBoolValue) -> u32 {
    match value {
        ListenerBoolValue::Boolean(false) => 0,
        ListenerBoolValue::Boolean(true) => 1,
        ListenerBoolValue::Toggle(ListenerBoolToggle::Toggle) => 2,
    }
}

fn publish_blend_value_source(
    source: &BlendValueSource,
    path: String,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<PublishBlendValueSource, AnimationGraphValidationError> {
    match source {
        BlendValueSource::Literal { value } => {
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
            Ok(PublishBlendValueSource::Literal { value: *value })
        }
        BlendValueSource::StateMachineInput { input_id } => {
            if input_kinds_by_id.get(input_id) != Some(&StateMachineInputKind::Number) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                ));
            }
            let input_index = input_indices_by_id.get(input_id).copied().ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                )
            })?;
            Ok(PublishBlendValueSource::StateMachineInput {
                input_id: input_id.clone(),
                input_index,
            })
        }
        BlendValueSource::BindableProperty { .. } | BlendValueSource::Unset => Err(
            AnimationGraphValidationError::new("animation.blend.unsupported_mix_source", path),
        ),
    }
}

fn publish_layer_state(
    state: &LayerState,
    path: String,
    animation_indices_by_id: &HashMap<String, u32>,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    literal_blend_input_indices_by_state_id: &HashMap<String, u32>,
    bindable_blend_value: bool,
) -> Result<(u16, Vec<RuntimeGraphPropertySpec>), AnimationGraphValidationError> {
    let mut properties = Vec::new();
    let flags = state.flags();
    if flags != 0 {
        properties.push(runtime_uint(PROP_LAYER_STATE_FLAGS, flags));
    }
    match state {
        LayerState::Entry { .. } => Ok((TYPE_ENTRY_STATE, properties)),
        LayerState::Any { .. } => Ok((TYPE_ANY_STATE, properties)),
        LayerState::Exit { .. } => Ok((TYPE_EXIT_STATE, properties)),
        LayerState::Animation {
            animation_id,
            speed,
            ..
        } => {
            if let Some(animation_id) = animation_id {
                let animation_index = animation_indices_by_id
                    .get(animation_id)
                    .copied()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{path}.animationId"),
                        )
                    })?;
                properties.push(runtime_uint(
                    PROP_ANIMATION_STATE_ANIMATION_ID,
                    animation_index,
                ));
            }
            let speed = speed.unwrap_or(1.0);
            if !speed.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.speed"),
                ));
            }
            properties.push(runtime_double(PROP_ADVANCEABLE_STATE_SPEED, speed));
            Ok((TYPE_ANIMATION_STATE, properties))
        }
        LayerState::Blend1D { id, value, .. } => {
            if bindable_blend_value {
                return Ok((TYPE_BLEND_STATE_1D_VIEW_MODEL, properties));
            }
            // No number: Rive's blend with no input, which plays at 0.
            if *value == BlendValueSource::Unset {
                return Ok((TYPE_BLEND_STATE_1D_INPUT, properties));
            }
            let input_index = match publish_blend_value_source(
                value,
                format!("{path}.value"),
                input_indices_by_id,
                input_kinds_by_id,
            )? {
                PublishBlendValueSource::Literal { .. } => literal_blend_input_indices_by_state_id
                    .get(id)
                    .copied()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{path}.value"),
                        )
                    })?,
                PublishBlendValueSource::StateMachineInput { input_index, .. } => input_index,
            };
            properties.push(runtime_uint(PROP_BLEND_STATE_1D_INPUT_ID, input_index));
            Ok((TYPE_BLEND_STATE_1D_INPUT, properties))
        }
        LayerState::BlendDirect { .. } => Ok((TYPE_BLEND_STATE_DIRECT, properties)),
    }
}

fn blend_state_input_dependency_key(
    state: &LayerState,
    input_keys_by_id: &HashMap<String, String>,
    literal_blend_input_keys_by_state_id: &HashMap<String, String>,
) -> Result<Option<String>, AnimationGraphValidationError> {
    let LayerState::Blend1D { id, value, .. } = state else {
        return Ok(None);
    };
    match value {
        BlendValueSource::Literal { .. } => {
            Ok(literal_blend_input_keys_by_state_id.get(id).cloned())
        }
        BlendValueSource::StateMachineInput { input_id } => {
            let input_key = input_keys_by_id.get(input_id).cloned().ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("$.stateMachines.inputs[{input_id}]"),
                )
            })?;
            Ok(Some(input_key))
        }
        BlendValueSource::BindableProperty { .. } | BlendValueSource::Unset => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_blend_animation_objects(
    state: &LayerState,
    state_path: String,
    state_key: &str,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    input_keys_by_id: &HashMap<String, String>,
    animation_indices_by_id: &HashMap<String, u32>,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    blend_animation_count: &mut usize,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
    publish_binds: &AnimationGraphPublishBindIndex,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    machine_index: usize,
    layer_index: usize,
    state_index: usize,
) -> Result<(), AnimationGraphValidationError> {
    match state {
        LayerState::Blend1D { animations, .. } => {
            let mut animation_entries = animations.iter().enumerate().collect::<Vec<_>>();
            animation_entries.sort_by(|(left_index, left), (right_index, right)| {
                left.value
                    .total_cmp(&right.value)
                    .then_with(|| left.id.cmp(&right.id))
                    .then_with(|| left_index.cmp(right_index))
            });
            for (order_index, (animation_index, animation)) in
                animation_entries.into_iter().enumerate()
            {
                if !animation.value.is_finite() {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{state_path}.animations[{animation_index}].value"),
                    ));
                }
                let animation_id = animation_indices_by_id
                    .get(&animation.animation_id)
                    .copied()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{state_path}.animations[{animation_index}].animationId"),
                        )
                    })?;
                let blend_animation_key = format!("{state_key}/blendAnimation/{}", animation.id);
                reserve_generated_object_id(
                    object_ids_by_object_key,
                    next_object_id,
                    &blend_animation_key,
                );
                *blend_animation_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: blend_animation_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/{order_index:04}-blend-animation",
                        state_index + 1
                    ),
                    type_key: TYPE_BLEND_ANIMATION_1D,
                    properties: vec![
                        runtime_uint(PROP_BLEND_ANIMATION_ANIMATION_ID, animation_id),
                        runtime_double(PROP_BLEND_ANIMATION_1D_VALUE, animation.value),
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: state_key.to_string(),
                            reason: DependencyReason::ImportContext,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: animation_object_key(&animation.animation_id),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                });
            }
        }
        LayerState::BlendDirect { animations, .. } => {
            for (animation_index, animation) in animations.iter().enumerate() {
                let animation_path = format!("{state_path}.animations[{animation_index}]");
                let animation_id = animation_indices_by_id
                    .get(&animation.animation_id)
                    .copied()
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{animation_path}.animationId"),
                        )
                    })?;
                let mix_bind = direct_blend_mix_data_bind_plan(
                    animation,
                    publish_binds
                        .direct_mix_binds_by_blend_animation_id
                        .get(&animation.id),
                    animation_path.clone(),
                )?;
                let source = if mix_bind.is_some() {
                    None
                } else {
                    Some(publish_blend_value_source(
                        &animation.mix,
                        format!("{animation_path}.mix"),
                        input_indices_by_id,
                        input_kinds_by_id,
                    )?)
                };
                let mut properties = vec![
                    runtime_uint(PROP_BLEND_ANIMATION_ANIMATION_ID, animation_id),
                    runtime_uint(
                        PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE,
                        source
                            .as_ref()
                            .map_or(2, PublishBlendValueSource::direct_source_value),
                    ),
                ];
                let mut dependencies = vec![
                    RuntimeGraphDependencySpec {
                        target_key: state_key.to_string(),
                        reason: DependencyReason::ImportContext,
                    },
                    RuntimeGraphDependencySpec {
                        target_key: animation_object_key(&animation.animation_id),
                        reason: DependencyReason::ExplicitReference,
                    },
                ];
                let blend_animation_key = format!("{state_key}/blendAnimation/{}", animation.id);
                reserve_generated_object_id(
                    object_ids_by_object_key,
                    next_object_id,
                    &blend_animation_key,
                );
                if let Some(bind) = mix_bind.as_ref() {
                    let bindable_key = format!("{blend_animation_key}/bindableProperty/mix");
                    let data_bind_key = format!("{blend_animation_key}/dataBind/mix");
                    emit_bindable_number_data_bind(
                        BindableNumberDataBindEmit {
                            bind,
                            target_property_key: PROP_BINDABLE_PROPERTY_NUMBER_VALUE,
                            initial_value: blend_value_initial_value(&animation.mix),
                            bindable_key: bindable_key.clone(),
                            data_bind_key: data_bind_key.clone(),
                            stable_sort_prefix: format!(
                                "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/{animation_index:04}-blend-animation/000-mix-bind",
                                state_index + 1
                            ),
                            owner_key: state_key.to_string(),
                        },
                        view_models,
                        view_model_plan,
                        object_ids_by_object_key,
                        next_object_id,
                        objects,
                        bindable_property_count,
                        data_bind_count,
                    )?;
                    dependencies.push(RuntimeGraphDependencySpec {
                        target_key: bindable_key,
                        reason: DependencyReason::ExplicitReference,
                    });
                    dependencies.push(RuntimeGraphDependencySpec {
                        target_key: data_bind_key,
                        reason: DependencyReason::ExplicitReference,
                    });
                } else if let Some(source) = source.as_ref() {
                    if let Some(value) = source.literal_value() {
                        properties
                            .push(runtime_double(PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE, value));
                    }
                    if let Some(input_index) = source.input_id() {
                        properties.push(runtime_uint(
                            PROP_BLEND_ANIMATION_DIRECT_INPUT_ID,
                            input_index,
                        ));
                        if let PublishBlendValueSource::StateMachineInput { input_id, .. } = source
                        {
                            let input_key =
                                input_keys_by_id.get(input_id).cloned().ok_or_else(|| {
                                    AnimationGraphValidationError::new(
                                        "animation.schema.invalid_reference",
                                        format!("{animation_path}.mix.inputId"),
                                    )
                                })?;
                            dependencies.push(RuntimeGraphDependencySpec {
                                target_key: input_key,
                                reason: DependencyReason::ExplicitReference,
                            });
                        }
                    }
                }
                *blend_animation_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: blend_animation_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{:04}-state/{animation_index:04}-blend-animation",
                        state_index + 1
                    ),
                    type_key: TYPE_BLEND_ANIMATION_DIRECT,
                    properties,
                    dependencies,
                });
            }
        }
        _ => {}
    }
    Ok(())
}

fn animation_object_key(animation_id: &str) -> String {
    format!("animation/{animation_id}/linear")
}

fn publish_state_transition(
    transition: &StateTransition,
    path: String,
    state_indices_by_id: &HashMap<String, u32>,
) -> Result<Vec<RuntimeGraphPropertySpec>, AnimationGraphValidationError> {
    let to_state_index = state_indices_by_id
        .get(&transition.to_state_id)
        .copied()
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.toStateId"),
            )
        })?;
    let duration = if matches!(transition.mix_time_mode, Some(MixTimeMode::Normalized)) {
        finite_non_negative_rounded_u32(
            transition.mix.unwrap_or(0.0) * 100.0,
            format!("{path}.mix"),
        )?
    } else {
        finite_non_negative_u32(transition.mix.unwrap_or(0.0), format!("{path}.mix"))?
    };
    let exit_time = transition
        .exit_time
        .map(|exit_time| {
            if matches!(transition.exit_time_mode, Some(ExitTimeMode::Normalized)) {
                finite_non_negative_rounded_u32(exit_time * 100.0, format!("{path}.exitTime"))
            } else {
                finite_non_negative_rounded_u32(exit_time * 1000.0, format!("{path}.exitTime"))
            }
        })
        .transpose()?
        .unwrap_or(0);
    let random_weight = finite_non_negative_u32(
        transition.random_weight.unwrap_or(1.0),
        format!("{path}.randomWeight"),
    )?;
    let mut flags = 0u32;
    if matches!(transition.mix_time_mode, Some(MixTimeMode::Normalized)) {
        flags |= 1 << 1;
    }
    if transition
        .enable_exit_time
        .unwrap_or(transition.exit_time.is_some())
    {
        flags |= 1 << 2;
    }
    if matches!(transition.exit_time_mode, Some(ExitTimeMode::Normalized)) {
        flags |= 1 << 3;
    }
    if transition.pause_on_exit.unwrap_or(false) {
        flags |= 1 << 4;
    }
    if transition.enable_early_exit.unwrap_or(false) {
        flags |= 1 << 5;
    }
    let mut properties = vec![
        runtime_uint(PROP_STATE_TRANSITION_STATE_TO_ID, to_state_index),
        runtime_uint(PROP_STATE_TRANSITION_FLAGS, flags),
        runtime_uint(PROP_STATE_TRANSITION_DURATION, duration),
        runtime_uint(PROP_STATE_TRANSITION_EXIT_TIME, exit_time),
        runtime_uint(PROP_STATE_TRANSITION_RANDOM_WEIGHT, random_weight),
    ];
    if transition.hold {
        properties.push(runtime_bool(PROP_STATE_TRANSITION_IS_HOLD, true));
    }
    Ok(properties)
}

fn publish_input_transition_condition(
    condition: &StateTransitionCondition,
    path: String,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<(u16, Vec<RuntimeGraphPropertySpec>), AnimationGraphValidationError> {
    match condition {
        StateTransitionCondition::Input {
            input_id,
            comparator,
            value,
        } => {
            let input_index = input_indices_by_id.get(input_id).copied().ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                )
            })?;
            let kind = input_kinds_by_id.get(input_id).copied().ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                )
            })?;
            match kind {
                StateMachineInputKind::Number => {
                    let op = transition_number_op(comparator, format!("{path}.comparator"))?;
                    let number = value
                        .as_ref()
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                        .ok_or_else(|| {
                            AnimationGraphValidationError::new(
                                "animation.transition.invalid_condition",
                                format!("{path}.value"),
                            )
                        })?;
                    Ok((
                        TYPE_TRANSITION_NUMBER_CONDITION,
                        vec![
                            runtime_uint(PROP_TRANSITION_INPUT_ID, input_index),
                            runtime_uint(PROP_TRANSITION_OP_VALUE, op),
                            runtime_double(PROP_TRANSITION_NUMBER_VALUE, number as f32),
                        ],
                    ))
                }
                StateMachineInputKind::Boolean => {
                    let op = transition_boolean_op(
                        comparator,
                        value.as_ref().and_then(Value::as_bool),
                        format!("{path}.comparator"),
                    )?;
                    Ok((
                        TYPE_TRANSITION_BOOL_CONDITION,
                        vec![
                            runtime_uint(PROP_TRANSITION_INPUT_ID, input_index),
                            runtime_uint(PROP_TRANSITION_OP_VALUE, op),
                        ],
                    ))
                }
                StateMachineInputKind::Trigger => {
                    if *comparator != TransitionComparator::Fired {
                        return Err(AnimationGraphValidationError::new(
                            "animation.transition.invalid_condition",
                            format!("{path}.comparator"),
                        ));
                    }
                    Ok((
                        TYPE_TRANSITION_TRIGGER_CONDITION,
                        vec![runtime_uint(PROP_TRANSITION_INPUT_ID, input_index)],
                    ))
                }
            }
        }
        StateTransitionCondition::BindableProperty { .. } => Err(
            AnimationGraphValidationError::new("animation.transition.invalid_condition", path),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_bindable_transition_condition(
    condition: &StateTransitionCondition,
    path: String,
    condition_key: String,
    transition_key: String,
    stable_sort_prefix: String,
    view_models: &[Value],
    view_model_plan: &ViewModelPublishPlan,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    bindable_property_count: &mut usize,
    data_bind_count: &mut usize,
) -> Result<(), AnimationGraphValidationError> {
    let StateTransitionCondition::BindableProperty {
        property_ref,
        comparator,
        value,
    } = condition
    else {
        return Err(AnimationGraphValidationError::new(
            "animation.transition.invalid_condition",
            path,
        ));
    };

    let (property_type, property) =
        resolve_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
    let op = bindable_transition_op(property_type, *comparator, format!("{path}.comparator"))?;
    let source_path = format!("{path}.ref");
    let value = publish_bindable_condition_value(
        property_type,
        property,
        *comparator,
        value.as_ref(),
        path,
    )?;

    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &condition_key);
    let bindable_key = format!("{condition_key}/bindableProperty/source");
    let data_bind_key = format!("{condition_key}/dataBind/source");
    let left_comparator_key = format!("{condition_key}/comparator/left");
    let right_comparator_key = format!("{condition_key}/comparator/right");

    objects.push(RuntimeGraphObjectSpec {
        object_key: condition_key.clone(),
        stable_sort_key: stable_sort_prefix.clone(),
        type_key: TYPE_TRANSITION_VIEW_MODEL_CONDITION,
        properties: vec![runtime_uint(PROP_TRANSITION_VIEW_MODEL_OP_VALUE, op)],
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: transition_key,
            reason: DependencyReason::ImportContext,
        }],
    });

    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &bindable_key);
    *bindable_property_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: bindable_key.clone(),
        stable_sort_key: format!("{stable_sort_prefix}/001-bindable-property"),
        type_key: property_type.publish_type_key(),
        properties: Vec::new(),
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: condition_key.clone(),
            reason: DependencyReason::ExplicitReference,
        }],
    });

    reserve_generated_object_id(object_ids_by_object_key, next_object_id, &data_bind_key);
    *data_bind_count += 1;
    objects.push(RuntimeGraphObjectSpec {
        object_key: data_bind_key.clone(),
        stable_sort_key: format!("{stable_sort_prefix}/002-data-bind"),
        type_key: TYPE_DATA_BIND_CONTEXT,
        properties: vec![
            runtime_uint(
                PROP_DATA_BIND_PROPERTY_KEY,
                u32::from(property_type.bindable_property_value_key()),
            ),
            runtime_uint(PROP_DATA_BIND_FLAGS, 0),
            runtime_bytes(
                PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
                encode_bindable_runtime_source_path(
                    property_ref,
                    view_models,
                    view_model_plan,
                    &source_path,
                    false,
                )?,
            ),
        ],
        dependencies: vec![RuntimeGraphDependencySpec {
            target_key: bindable_key.clone(),
            reason: DependencyReason::DataBindTarget,
        }],
    });

    reserve_generated_object_id(
        object_ids_by_object_key,
        next_object_id,
        &left_comparator_key,
    );
    objects.push(RuntimeGraphObjectSpec {
        object_key: left_comparator_key.clone(),
        stable_sort_key: format!("{stable_sort_prefix}/003-left-comparator"),
        type_key: TYPE_TRANSITION_PROPERTY_VIEW_MODEL_COMPARATOR,
        properties: Vec::new(),
        dependencies: vec![
            RuntimeGraphDependencySpec {
                target_key: condition_key.clone(),
                reason: DependencyReason::ImportContext,
            },
            RuntimeGraphDependencySpec {
                target_key: data_bind_key,
                reason: DependencyReason::ExplicitReference,
            },
        ],
    });

    reserve_generated_object_id(
        object_ids_by_object_key,
        next_object_id,
        &right_comparator_key,
    );
    let (right_type_key, right_properties) = publish_bindable_condition_value_comparator(value);
    objects.push(RuntimeGraphObjectSpec {
        object_key: right_comparator_key,
        stable_sort_key: format!("{stable_sort_prefix}/004-right-comparator"),
        type_key: right_type_key,
        properties: right_properties,
        dependencies: vec![
            RuntimeGraphDependencySpec {
                target_key: condition_key,
                reason: DependencyReason::ImportContext,
            },
            RuntimeGraphDependencySpec {
                target_key: left_comparator_key,
                reason: DependencyReason::ExplicitReference,
            },
        ],
    });

    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
enum PublishBindableConditionValue {
    Number(f32),
    Boolean(bool),
    String(String),
    Color(u32),
    Enum(u32),
    Trigger,
}

fn publish_bindable_condition_value(
    property_type: BindablePropertyType,
    property: &Value,
    comparator: BindableTransitionComparator,
    value: Option<&Value>,
    path: String,
) -> Result<PublishBindableConditionValue, AnimationGraphValidationError> {
    match property_type {
        BindablePropertyType::Number => {
            let number = value
                .and_then(Value::as_f64)
                .filter(|number| number.is_finite())
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.transition.invalid_condition",
                        format!("{path}.value"),
                    )
                })?;
            Ok(PublishBindableConditionValue::Number(number as f32))
        }
        BindablePropertyType::Boolean => {
            if !matches!(
                comparator,
                BindableTransitionComparator::Eq | BindableTransitionComparator::Neq
            ) {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.comparator"),
                ));
            }
            Ok(PublishBindableConditionValue::Boolean(
                value.and_then(Value::as_bool).unwrap_or(true),
            ))
        }
        BindablePropertyType::String => {
            let text = value.and_then(Value::as_str).ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                )
            })?;
            Ok(PublishBindableConditionValue::String(text.to_string()))
        }
        BindablePropertyType::Color => {
            let color = value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.transition.invalid_condition",
                        format!("{path}.value"),
                    )
                })?;
            Ok(PublishBindableConditionValue::Color(color))
        }
        BindablePropertyType::Enum => {
            let enum_value = bindable_enum_condition_value(property, value).ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                )
            })?;
            Ok(PublishBindableConditionValue::Enum(enum_value))
        }
        BindablePropertyType::Trigger => {
            if comparator != BindableTransitionComparator::Fired {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.comparator"),
                ));
            }
            Ok(PublishBindableConditionValue::Trigger)
        }
        BindablePropertyType::List => Err(AnimationGraphValidationError::new(
            "animation.transition.invalid_condition",
            format!("{path}.value"),
        )),
    }
}

fn publish_bindable_condition_value_comparator(
    value: PublishBindableConditionValue,
) -> (u16, Vec<RuntimeGraphPropertySpec>) {
    match value {
        PublishBindableConditionValue::Number(value) => (
            TYPE_TRANSITION_VALUE_NUMBER_COMPARATOR,
            vec![runtime_double(PROP_TRANSITION_VALUE_NUMBER_VALUE, value)],
        ),
        PublishBindableConditionValue::Boolean(value) => (
            TYPE_TRANSITION_VALUE_BOOLEAN_COMPARATOR,
            vec![runtime_bool(PROP_TRANSITION_VALUE_BOOLEAN_VALUE, value)],
        ),
        PublishBindableConditionValue::String(value) => (
            TYPE_TRANSITION_VALUE_STRING_COMPARATOR,
            vec![runtime_string(PROP_TRANSITION_VALUE_STRING_VALUE, value)],
        ),
        PublishBindableConditionValue::Color(value) => (
            TYPE_TRANSITION_VALUE_COLOR_COMPARATOR,
            vec![runtime_color(PROP_TRANSITION_VALUE_COLOR_VALUE, value)],
        ),
        PublishBindableConditionValue::Enum(value) => (
            TYPE_TRANSITION_VALUE_ENUM_COMPARATOR,
            vec![runtime_uint(PROP_TRANSITION_VALUE_ENUM_VALUE, value)],
        ),
        PublishBindableConditionValue::Trigger => (
            TYPE_TRANSITION_VALUE_TRIGGER_COMPARATOR,
            vec![runtime_uint(PROP_TRANSITION_VALUE_TRIGGER_VALUE, 0)],
        ),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum PublishListenerViewModelChangeValue {
    Number(f32),
    Boolean(bool),
    String(String),
    Color(u32),
    Enum(u32),
    Trigger,
}

fn publish_listener_view_model_change_value(
    property_type: BindablePropertyType,
    property: &Value,
    value: Option<&Value>,
    path: String,
) -> Result<PublishListenerViewModelChangeValue, AnimationGraphValidationError> {
    match property_type {
        BindablePropertyType::Number => {
            let number = value
                .and_then(Value::as_f64)
                .filter(|number| number.is_finite())
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{path}.value"),
                    )
                })?;
            Ok(PublishListenerViewModelChangeValue::Number(number as f32))
        }
        BindablePropertyType::Boolean => {
            let value = value.and_then(Value::as_bool).ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                )
            })?;
            Ok(PublishListenerViewModelChangeValue::Boolean(value))
        }
        BindablePropertyType::String => {
            let text = value.and_then(Value::as_str).ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                )
            })?;
            Ok(PublishListenerViewModelChangeValue::String(
                text.to_string(),
            ))
        }
        BindablePropertyType::Color => {
            let color = value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{path}.value"),
                    )
                })?;
            Ok(PublishListenerViewModelChangeValue::Color(color))
        }
        BindablePropertyType::Enum => {
            let enum_value = bindable_enum_condition_value(property, value).ok_or_else(|| {
                AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                )
            })?;
            Ok(PublishListenerViewModelChangeValue::Enum(enum_value))
        }
        BindablePropertyType::Trigger => {
            if value.is_some() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
            Ok(PublishListenerViewModelChangeValue::Trigger)
        }
        BindablePropertyType::List => Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.value"),
        )),
    }
}

fn publish_listener_view_model_change_bindable_properties(
    value: PublishListenerViewModelChangeValue,
) -> Vec<RuntimeGraphPropertySpec> {
    match value {
        PublishListenerViewModelChangeValue::Number(value) => {
            vec![runtime_double(PROP_BINDABLE_PROPERTY_NUMBER_VALUE, value)]
        }
        PublishListenerViewModelChangeValue::Boolean(value) => {
            vec![runtime_bool(PROP_BINDABLE_PROPERTY_BOOLEAN_VALUE, value)]
        }
        PublishListenerViewModelChangeValue::String(value) => {
            vec![runtime_string(PROP_BINDABLE_PROPERTY_STRING_VALUE, value)]
        }
        PublishListenerViewModelChangeValue::Color(value) => {
            vec![runtime_color(PROP_BINDABLE_PROPERTY_COLOR_VALUE, value)]
        }
        PublishListenerViewModelChangeValue::Enum(value) => {
            vec![runtime_uint(PROP_BINDABLE_PROPERTY_ENUM_VALUE, value)]
        }
        PublishListenerViewModelChangeValue::Trigger => {
            vec![runtime_uint(PROP_BINDABLE_PROPERTY_INTEGER_VALUE, 1)]
        }
    }
}

fn bindable_enum_condition_value(property: &Value, value: Option<&Value>) -> Option<u32> {
    if let Some(value) = value
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
    {
        return Some(value);
    }
    let text = value.and_then(Value::as_str)?;
    property
        .get("enumValues")
        .and_then(Value::as_array)
        .and_then(|values| {
            values
                .iter()
                .position(|entry| entry.as_str() == Some(text))
                .and_then(|index| u32::try_from(index).ok())
        })
}

fn bindable_transition_op(
    property_type: BindablePropertyType,
    comparator: BindableTransitionComparator,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
    match (property_type, comparator) {
        (BindablePropertyType::Trigger, BindableTransitionComparator::Fired) => Ok(0),
        (_, BindableTransitionComparator::Eq) => Ok(0),
        (_, BindableTransitionComparator::Neq) => Ok(1),
        (BindablePropertyType::Number, BindableTransitionComparator::Lte) => Ok(2),
        (BindablePropertyType::Number, BindableTransitionComparator::Gte) => Ok(3),
        (BindablePropertyType::Number, BindableTransitionComparator::Lt) => Ok(4),
        (BindablePropertyType::Number, BindableTransitionComparator::Gt) => Ok(5),
        (_, BindableTransitionComparator::Changed) => Err(AnimationGraphValidationError::new(
            "animation.viewmodel.native_parity_unsupported",
            path,
        )),
        _ => Err(AnimationGraphValidationError::new(
            "animation.transition.invalid_condition",
            path,
        )),
    }
}

fn transition_number_op(
    comparator: &TransitionComparator,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
    match comparator {
        TransitionComparator::Eq => Ok(0),
        TransitionComparator::Neq => Ok(1),
        TransitionComparator::Lte => Ok(2),
        TransitionComparator::Gte => Ok(3),
        TransitionComparator::Lt => Ok(4),
        TransitionComparator::Gt => Ok(5),
        TransitionComparator::Fired => Err(AnimationGraphValidationError::new(
            "animation.transition.invalid_condition",
            path,
        )),
    }
}

fn transition_boolean_op(
    comparator: &TransitionComparator,
    value: Option<bool>,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
    match (*comparator, value.unwrap_or(true)) {
        (TransitionComparator::Eq, true) | (TransitionComparator::Neq, false) => Ok(0),
        (TransitionComparator::Neq, true) | (TransitionComparator::Eq, false) => Ok(1),
        _ => Err(AnimationGraphValidationError::new(
            "animation.transition.invalid_condition",
            path,
        )),
    }
}

fn insert_id(
    id: &str,
    path: impl Into<String>,
    ids: &mut HashSet<String>,
) -> Result<(), AnimationGraphValidationError> {
    if id.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ));
    }
    if !ids.insert(id.to_string()) {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.duplicate_id",
            path,
        ));
    }
    Ok(())
}

fn validate_linear_animation(
    animation: &LinearAnimation,
    path: String,
    ids: &mut HashSet<String>,
    animation_ids: &mut HashSet<String>,
    allow_empty_channels: bool,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&animation.id, format!("{path}.id"), ids)?;
    animation_ids.insert(animation.id.clone());
    finite_positive_u32(animation.fps, format!("{path}.fps"))?;
    let duration = finite_non_negative_u32(animation.duration, format!("{path}.duration"))?;
    if !animation.speed.is_finite() {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.speed"),
        ));
    }
    if animation.loop_value > 2 {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.loopValue"),
        ));
    }
    let work_start = animation
        .work_start
        .map(|work_start| finite_non_negative_u32(work_start, format!("{path}.workStart")))
        .transpose()?;
    let work_end = animation
        .work_end
        .map(|work_end| finite_non_negative_u32(work_end, format!("{path}.workEnd")))
        .transpose()?;
    if let Some(work_start) = work_start {
        let resolved_work_end = work_end.unwrap_or(duration);
        if resolved_work_end < work_start {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.workEnd"),
            ));
        }
    }
    for (object_index, object) in animation.keyed_objects.iter().enumerate() {
        let object_path = format!("{path}.keyedObjects[{object_index}]");
        insert_id(&object.id, format!("{object_path}.id"), ids)?;
        if object.object_key.is_empty() {
            return Err(AnimationGraphValidationError::new(
                "animation.keyed_object.invalid_object_key",
                format!("{object_path}.objectKey"),
            ));
        }
        for (property_index, property) in object.keyed_properties.iter().enumerate() {
            let property_path = format!("{object_path}.keyedProperties[{property_index}]");
            insert_id(&property.id, format!("{property_path}.id"), ids)?;
            if !(property.value_type == KeyedPropertyValueType::Haptic && property.property_key == 0)
                && !is_known_property_key(property.property_key)
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.keyed_property.invalid_property_key",
                    format!("{property_path}.propertyKey"),
                ));
            }
            if property.key_frames.is_empty() && !allow_empty_channels {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{property_path}.keyFrames"),
                ));
            }
            let mut seen_frames = HashSet::new();
            for (frame_index, frame) in property.key_frames.iter().enumerate() {
                let frame_path = format!("{property_path}.keyFrames[{frame_index}]");
                insert_id(&frame.id, format!("{frame_path}.id"), ids)?;
                if frame.value_type != property.value_type {
                    return Err(AnimationGraphValidationError::new(
                        "animation.keyed_property.unsupported_value_type",
                        format!("{frame_path}.valueType"),
                    ));
                }
                if let Some(KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }
                    | KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 }) = &frame.interpolation {
                    if ![x1,y1,x2,y2].iter().all(|value| value.is_finite())
                        || !cubic_time_moves_forward(*x1, *x2)
                        || (matches!(frame.interpolation, Some(KeyFrameInterpolation::CubicValue { .. })) && property.value_type != KeyedPropertyValueType::Number) {
                        return Err(AnimationGraphValidationError::new("animation.keyframe.invalid_interpolation",format!("{frame_path}.interpolation")));
                    }
                }
                // Callback and haptic keys ease along nothing.
                if matches!(
                    property.value_type,
                    KeyedPropertyValueType::Callback | KeyedPropertyValueType::Haptic
                ) && !matches!(frame.interpolation, None | Some(KeyFrameInterpolation::Hold))
                {
                    return Err(AnimationGraphValidationError::new("animation.keyframe.invalid_interpolation", format!("{frame_path}.interpolation")));
                }
                // A spring eases any key a cubic does and a bounce, which
                // passes its end, only numbers. A strength past 0 to 1 is
                // held at 0 or 1 when the key publishes, never refused.
                if let Some(KeyFrameInterpolation::Bouncy { .. }) = &frame.interpolation {
                    if property.value_type != KeyedPropertyValueType::Number {
                        return Err(AnimationGraphValidationError::new("animation.keyframe.invalid_interpolation", format!("{frame_path}.interpolation")));
                    }
                }
                // A ring eases numbers, at an amplitude of 0 or more and a
                // period above 0.
                if let Some(KeyFrameInterpolation::Elastic { amplitude, period, .. }) = &frame.interpolation {
                    if !(amplitude.is_finite() && *amplitude >= 0.0 && period.is_finite() && *period > 0.0
                        && property.value_type == KeyedPropertyValueType::Number)
                    {
                        return Err(AnimationGraphValidationError::new("animation.keyframe.invalid_interpolation", format!("{frame_path}.interpolation")));
                    }
                }
                let frame_number =
                    finite_non_negative_u32(frame.frame, format!("{frame_path}.frame"))?;
                if !seen_frames.insert(frame_number) {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.duplicate_id",
                        format!("{frame_path}.frame"),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_animation_event(
    event: &AnimationEvent,
    path: String,
    ids: &mut HashSet<String>,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&event.id, format!("{path}.id"), ids)?;
    if let Some(open_url) = &event.open_url {
        if open_url.url.trim().is_empty() {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.openUrl.url"),
            ));
        }
        if !matches!(open_url.target.as_str(), "_blank" | "_self" | "_parent" | "_top") {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{path}.openUrl.target"),
            ));
        }
    }
    if event
        .name
        .as_deref()
        .map(|value| value.trim().is_empty())
        .unwrap_or(false)
    {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.name"),
        ));
    }

    for (property_index, property) in event.properties.iter().enumerate() {
        let property_path = format!("{path}.properties[{property_index}]");
        insert_id(property.id(), format!("{property_path}.id"), ids)?;
        if property.name().trim().is_empty() {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{property_path}.name"),
            ));
        }
        if let AnimationEventProperty::Number { value, .. } = property {
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{property_path}.value"),
                ));
            }
        }
    }

    Ok(())
}

fn validate_state_machine(
    machine: &StateMachine,
    path: String,
    ids: &mut HashSet<String>,
    animation_artboard_ids_by_id: &HashMap<String, Option<String>>,
    view_models: &[Value],
    refs: &mut AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&machine.id, format!("{path}.id"), ids)?;
    if machine.layers.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.state_machine.missing_layer",
            format!("{path}.layers"),
        ));
    }
    let mut input_kinds_by_id = HashMap::<String, StateMachineInputKind>::new();
    for (input_index, input) in machine.inputs.iter().enumerate() {
        insert_id(input.id(), format!("{path}.inputs[{input_index}].id"), ids)?;
        input_kinds_by_id.insert(input.id().to_string(), input.kind());
        refs.input_kinds_by_target.insert(
            data_bind_input_target_key(&machine.id, input.id()),
            input.kind(),
        );
    }
    for (listener_index, listener) in machine.listeners.iter().enumerate() {
        validate_state_machine_listener(
            listener,
            format!("{path}.listeners[{listener_index}]"),
            ids,
            &input_kinds_by_id,
            view_models,
            refs,
        )?;
    }
    for (layer_index, layer) in machine.layers.iter().enumerate() {
        validate_state_machine_layer(
            layer,
            format!("{path}.layers[{layer_index}]"),
            ids,
            machine.artboard_id.as_deref(),
            animation_artboard_ids_by_id,
            &input_kinds_by_id,
            view_models,
            refs,
        )?;
    }
    Ok(())
}

fn validate_state_machine_listener(
    listener: &StateMachineListener,
    path: String,
    ids: &mut HashSet<String>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    view_models: &[Value],
    refs: &AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&listener.id, format!("{path}.id"), ids)?;
    if listener.target_object_key.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.targetObjectKey"),
        ));
    }
    match listener.listener_type {
        StateMachineListenerType::Event => {
            if listener.source.is_some() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.source"),
                ));
            }
            if listener
                .event_object_key
                .as_deref()
                .unwrap_or("")
                .is_empty()
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                ));
            }
        }
        StateMachineListenerType::ViewModel => {
            if listener.event_object_key.is_some() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                ));
            }
            let Some(source) = &listener.source else {
                return Err(AnimationGraphValidationError::new(
                    "animation.viewmodel.invalid_path_id",
                    format!("{path}.source.viewModelPathIds"),
                ));
            };
            validate_bindable_property_ref(source, format!("{path}.source"), view_models)?;
        }
        _ => {
            if listener.event_object_key.is_some() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                ));
            }
            if listener.source.is_some() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.source"),
                ));
            }
        }
    }
    for (action_index, action) in listener.actions.iter().enumerate() {
        validate_listener_action(
            action,
            format!("{path}.actions[{action_index}]"),
            ids,
            input_kinds_by_id,
            view_models,
            refs,
        )?;
    }
    Ok(())
}

fn validate_listener_action(
    action: &ListenerAction,
    path: String,
    ids: &mut HashSet<String>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    view_models: &[Value],
    refs: &AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(action.id(), format!("{path}.id"), ids)?;
    match action {
        ListenerAction::TriggerChange { input_id, .. } => {
            require_listener_input_kind(
                input_id,
                StateMachineInputKind::Trigger,
                format!("{path}.inputId"),
                input_kinds_by_id,
            )?;
        }
        ListenerAction::BoolChange { input_id, .. } => {
            require_listener_input_kind(
                input_id,
                StateMachineInputKind::Boolean,
                format!("{path}.inputId"),
                input_kinds_by_id,
            )?;
        }
        ListenerAction::NumberChange {
            input_id, value, ..
        } => {
            require_listener_input_kind(
                input_id,
                StateMachineInputKind::Number,
                format!("{path}.inputId"),
                input_kinds_by_id,
            )?;
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
        }
        ListenerAction::FireEvent {
            event_object_key, ..
        } => {
            if event_object_key.is_empty() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                ));
            }
        }
        ListenerAction::ViewModelChange {
            property_ref,
            value,
            guard_ref,
            guard_converter_id,
            ..
        } => {
            let (property_type, property) =
                resolve_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
            publish_listener_view_model_change_value(
                property_type,
                property,
                value.as_ref(),
                path.clone(),
            )?;
            match (guard_ref, guard_converter_id) {
                (None, None) => {}
                (Some(guard_ref), Some(converter_id)) => {
                    let (guard_type, _) = resolve_bindable_property_ref(
                        guard_ref,
                        format!("{path}.guardRef"),
                        view_models,
                    )?;
                    if guard_type != BindablePropertyType::Boolean {
                        return Err(AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{path}.guardRef"),
                        ));
                    }
                    if !refs.converter_ids.contains(converter_id) {
                        return Err(AnimationGraphValidationError::new(
                            "animation.converter.unsupported",
                            format!("{path}.guardConverterId"),
                        ));
                    }
                }
                _ => {
                    return Err(AnimationGraphValidationError::new(
                        "animation.schema.invalid_reference",
                        format!("{path}.guardRef"),
                    ));
                }
            }
        }
        ListenerAction::ScriptedAction {
            script_asset_id, ..
        } => {
            if *script_asset_id == 0 {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.scriptAssetId"),
                ));
            }
        }
    }
    Ok(())
}

fn require_listener_input_kind(
    input_id: &str,
    expected: StateMachineInputKind,
    path: String,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<(), AnimationGraphValidationError> {
    if input_kinds_by_id.get(input_id) == Some(&expected) {
        Ok(())
    } else {
        Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            path,
        ))
    }
}

fn validate_state_machine_layer(
    layer: &StateMachineLayer,
    path: String,
    ids: &mut HashSet<String>,
    machine_artboard_id: Option<&str>,
    animation_artboard_ids_by_id: &HashMap<String, Option<String>>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    view_models: &[Value],
    refs: &mut AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&layer.id, format!("{path}.id"), ids)?;
    let mut state_ids = HashSet::new();
    let mut entry_count = 0;
    let mut any_count = 0;
    let mut exit_count = 0;
    for (state_index, state) in layer.states.iter().enumerate() {
        let state_path = format!("{path}.states[{state_index}]");
        insert_id(state.id(), format!("{state_path}.id"), ids)?;
        for (action_index, action) in state.fire_actions().iter().enumerate() {
            validate_state_fire_action(
                action,
                format!("{state_path}.fireActions[{action_index}]"),
                ids,
                view_models,
            )?;
        }
        state_ids.insert(state.id().to_string());
        match state {
            LayerState::Entry { .. } => entry_count += 1,
            LayerState::Any { .. } => any_count += 1,
            LayerState::Exit { .. } => exit_count += 1,
            LayerState::Animation { animation_id, .. } => {
                if let Some(animation_id) = animation_id {
                    validate_state_machine_animation_reference(
                        animation_id,
                        machine_artboard_id,
                        animation_artboard_ids_by_id,
                        format!("{state_path}.animationId"),
                    )?;
                }
            }
            LayerState::Blend1D {
                id,
                value,
                animations,
                ..
            } => {
                refs.blend_1d_state_ids.insert(id.clone());
                validate_blend_value_source(
                    value,
                    format!("{state_path}.value"),
                    input_kinds_by_id,
                    view_models,
                )?;
                for (animation_index, animation) in animations.iter().enumerate() {
                    let animation_path = format!("{state_path}.animations[{animation_index}]");
                    insert_id(&animation.id, format!("{animation_path}.id"), ids)?;
                    refs.blend_animation_ids.insert(animation.id.clone());
                    validate_state_machine_animation_reference(
                        &animation.animation_id,
                        machine_artboard_id,
                        animation_artboard_ids_by_id,
                        format!("{animation_path}.animationId"),
                    )?;
                }
            }
            LayerState::BlendDirect { animations, .. } => {
                for (animation_index, animation) in animations.iter().enumerate() {
                    let animation_path = format!("{state_path}.animations[{animation_index}]");
                    if animation.mix == BlendValueSource::Unset {
                        return Err(AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            format!("{animation_path}.mix"),
                        ));
                    }
                    insert_id(&animation.id, format!("{animation_path}.id"), ids)?;
                    validate_state_machine_animation_reference(
                        &animation.animation_id,
                        machine_artboard_id,
                        animation_artboard_ids_by_id,
                        format!("{animation_path}.animationId"),
                    )?;
                    validate_blend_value_source(
                        &animation.mix,
                        format!("{animation_path}.mix"),
                        input_kinds_by_id,
                        view_models,
                    )?;
                    refs.blend_animation_ids.insert(animation.id.clone());
                    refs.direct_blend_animation_ids.insert(animation.id.clone());
                }
            }
        }
    }
    if entry_count != 1 {
        return Err(AnimationGraphValidationError::new(
            "animation.layer.missing_entry_state",
            format!("{path}.states"),
        ));
    }
    if any_count != 1 {
        return Err(AnimationGraphValidationError::new(
            "animation.layer.missing_any_state",
            format!("{path}.states"),
        ));
    }
    if exit_count != 1 {
        return Err(AnimationGraphValidationError::new(
            "animation.layer.missing_exit_state",
            format!("{path}.states"),
        ));
    }
    for (transition_index, transition) in layer.transitions.iter().enumerate() {
        let transition_path = format!("{path}.transitions[{transition_index}]");
        insert_id(&transition.id, format!("{transition_path}.id"), ids)?;
        refs.transition_ids.insert(transition.id.clone());
        if !state_ids.contains(&transition.from_state_id) {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{transition_path}.fromStateId"),
            ));
        }
        if !state_ids.contains(&transition.to_state_id) {
            return Err(AnimationGraphValidationError::new(
                "animation.schema.invalid_reference",
                format!("{transition_path}.toStateId"),
            ));
        }
        if transition.hold {
            let from_kind = layer
                .states
                .iter()
                .find(|state| state.id() == transition.from_state_id)
                .map_or(HoldStateKind::Other, LayerState::hold_kind);
            if hold_problem(
                &transition.from_state_id,
                &transition.to_state_id,
                from_kind,
                transition
                    .enable_exit_time
                    .unwrap_or(transition.exit_time.is_some()),
                transition.conditions.len(),
            )
            .is_some()
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_hold",
                    transition_path,
                ));
            }
        }
        for (condition_index, condition) in transition.conditions.iter().enumerate() {
            validate_transition_condition(
                condition,
                format!("{transition_path}.conditions[{condition_index}]"),
                view_models,
            )?;
        }
        for (action_index, action) in transition.fire_actions.iter().enumerate() {
            validate_state_fire_action(
                action,
                format!("{transition_path}.fireActions[{action_index}]"),
                ids,
                view_models,
            )?;
        }
    }
    Ok(())
}

fn validate_state_machine_animation_reference(
    animation_id: &str,
    machine_artboard_id: Option<&str>,
    animation_artboard_ids_by_id: &HashMap<String, Option<String>>,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    let animation_artboard_id = animation_artboard_ids_by_id
        .get(animation_id)
        .map(|artboard_id| artboard_id.as_deref());
    if animation_artboard_id == Some(machine_artboard_id) {
        return Ok(());
    }
    Err(AnimationGraphValidationError::new(
        "animation.schema.invalid_reference",
        path,
    ))
}

fn validate_state_fire_action(
    action: &StateFireAction,
    path: String,
    ids: &mut HashSet<String>,
    view_models: &[Value],
) -> Result<(), AnimationGraphValidationError> {
    insert_id(action.id(), format!("{path}.id"), ids)?;
    match action {
        StateFireAction::FireEvent {
            event_object_key, ..
        } => {
            if event_object_key.is_empty() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.eventObjectKey"),
                ));
            }
        }
        StateFireAction::FireTrigger { property_ref, .. } => {
            let property_type =
                validate_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
            if property_type != BindablePropertyType::Trigger {
                return Err(AnimationGraphValidationError::new(
                    "animation.databind.unsupported_source",
                    format!("{path}.ref"),
                ));
            }
        }
    }
    Ok(())
}

fn validate_blend_value_source(
    source: &BlendValueSource,
    path: String,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    view_models: &[Value],
) -> Result<(), AnimationGraphValidationError> {
    match source {
        BlendValueSource::Literal { value } => {
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
        }
        BlendValueSource::StateMachineInput { input_id } => {
            if input_kinds_by_id.get(input_id) != Some(&StateMachineInputKind::Number) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                ));
            }
        }
        BlendValueSource::Unset => {}
        BlendValueSource::BindableProperty { property_ref } => {
            let property_type =
                validate_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
            if property_type != BindablePropertyType::Number {
                return Err(AnimationGraphValidationError::new(
                    "animation.databind.unsupported_source",
                    format!("{path}.ref"),
                ));
            }
        }
    }
    Ok(())
}

fn validate_transition_condition(
    condition: &StateTransitionCondition,
    path: String,
    view_models: &[Value],
) -> Result<(), AnimationGraphValidationError> {
    if let StateTransitionCondition::BindableProperty {
        property_ref,
        comparator,
        value,
    } = condition
    {
        let property_type =
            validate_bindable_property_ref(property_ref, format!("{path}.ref"), view_models)?;
        validate_bindable_condition(property_type, *comparator, value.as_ref(), path)?;
    }
    Ok(())
}

fn validate_data_bind(
    data_bind: &DataBind,
    path: String,
    ids: &mut HashSet<String>,
    view_models: &[Value],
    refs: &AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&data_bind.id, format!("{path}.id"), ids)?;
    let name_based_source = data_bind
        .flags
        .as_ref()
        .and_then(|flags| flags.name_based)
        .unwrap_or(false);
    let source_type = if name_based_source {
        if data_bind.source.property_id == 0 {
            return Err(AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                format!("{path}.source.propertyId"),
            ));
        }
        None
    } else {
        Some(validate_bindable_property_ref(
            &data_bind.source,
            format!("{path}.source"),
            view_models,
        )?)
    };
    validate_data_bind_converter(data_bind, &path, refs)?;
    match &data_bind.target {
        DataBindTarget::StateMachineInput { .. } => {
            return Err(AnimationGraphValidationError::new(
                "animation.databind.unsupported_target",
                format!("{path}.target"),
            ));
        }
        DataBindTarget::KeyedProperty { property_key, .. } => {
            if let Some(source_type) = source_type {
                if *property_key == PROP_ARTBOARD_COMPONENT_LIST_SOURCE {
                    require_list_bindable(source_type, format!("{path}.source"))?;
                } else if *property_key == PROP_TEXT_VALUE_RUN_TEXT {
                    require_string_bindable(source_type, format!("{path}.source"))?;
                } else {
                    require_number_bindable(source_type, format!("{path}.source"))?;
                }
            }
        }
        DataBindTarget::TransitionDuration { transition_id } => {
            if !refs.transition_ids.contains(transition_id) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.target.transitionId"),
                ));
            }
            if let Some(source_type) = source_type {
                require_number_bindable(source_type, format!("{path}.source"))?;
            }
        }
        DataBindTarget::BlendValue { state_id } => {
            if !refs.blend_1d_state_ids.contains(state_id) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.target.stateId"),
                ));
            }
            if let Some(source_type) = source_type {
                require_number_bindable(source_type, format!("{path}.source"))?;
            }
        }
        DataBindTarget::DirectBlendMix { blend_animation_id } => {
            if !refs.direct_blend_animation_ids.contains(blend_animation_id) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.target.blendAnimationId"),
                ));
            }
            if let Some(source_type) = source_type {
                require_number_bindable(source_type, format!("{path}.source"))?;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BindablePropertyType {
    Number,
    Boolean,
    String,
    Color,
    Enum,
    Trigger,
    List,
}

impl BindablePropertyType {
    fn publish_type_key(self) -> u16 {
        match self {
            Self::Number => TYPE_BINDABLE_PROPERTY_NUMBER,
            Self::Boolean => TYPE_BINDABLE_PROPERTY_BOOLEAN,
            Self::String => TYPE_BINDABLE_PROPERTY_STRING,
            Self::Color => TYPE_BINDABLE_PROPERTY_COLOR,
            Self::Enum => TYPE_BINDABLE_PROPERTY_ENUM,
            Self::Trigger => TYPE_BINDABLE_PROPERTY_TRIGGER,
            Self::List => TYPE_BINDABLE_PROPERTY_LIST,
        }
    }

    fn bindable_property_value_key(self) -> u16 {
        match self {
            Self::Number => PROP_BINDABLE_PROPERTY_NUMBER_VALUE,
            Self::Boolean => PROP_BINDABLE_PROPERTY_BOOLEAN_VALUE,
            Self::String => PROP_BINDABLE_PROPERTY_STRING_VALUE,
            Self::Color => PROP_BINDABLE_PROPERTY_COLOR_VALUE,
            Self::Enum => PROP_BINDABLE_PROPERTY_ENUM_VALUE,
            Self::Trigger => PROP_BINDABLE_PROPERTY_INTEGER_VALUE,
            Self::List => PROP_BINDABLE_PROPERTY_LIST_VALUE,
        }
    }
}

fn require_number_bindable(
    property_type: BindablePropertyType,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    if property_type == BindablePropertyType::Number {
        Ok(())
    } else {
        Err(AnimationGraphValidationError::new(
            "animation.databind.unsupported_source",
            path,
        ))
    }
}

fn require_string_bindable(
    property_type: BindablePropertyType,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    if property_type == BindablePropertyType::String {
        Ok(())
    } else {
        Err(AnimationGraphValidationError::new(
            "animation.databind.unsupported_source",
            path,
        ))
    }
}

fn require_list_bindable(
    property_type: BindablePropertyType,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    if property_type == BindablePropertyType::List {
        Ok(())
    } else {
        Err(AnimationGraphValidationError::new(
            "animation.databind.unsupported_source",
            path,
        ))
    }
}

fn validate_bindable_condition(
    property_type: BindablePropertyType,
    comparator: BindableTransitionComparator,
    value: Option<&Value>,
    path: String,
) -> Result<(), AnimationGraphValidationError> {
    if comparator == BindableTransitionComparator::Changed {
        return Err(AnimationGraphValidationError::new(
            "animation.viewmodel.native_parity_unsupported",
            format!("{path}.comparator"),
        ));
    }
    match property_type {
        BindablePropertyType::Number => {
            if comparator == BindableTransitionComparator::Fired
                || value
                    .and_then(Value::as_f64)
                    .filter(|number| number.is_finite())
                    .is_none()
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                ));
            }
        }
        BindablePropertyType::Boolean => {
            if !matches!(
                comparator,
                BindableTransitionComparator::Eq | BindableTransitionComparator::Neq
            ) || value.is_some_and(|value| !value.is_boolean())
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                ));
            }
        }
        BindablePropertyType::Trigger => {
            if comparator != BindableTransitionComparator::Fired {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.comparator"),
                ));
            }
        }
        BindablePropertyType::String => {
            if !matches!(
                comparator,
                BindableTransitionComparator::Eq | BindableTransitionComparator::Neq
            ) || value.and_then(Value::as_str).is_none()
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                ));
            }
        }
        BindablePropertyType::Color => {
            if !matches!(
                comparator,
                BindableTransitionComparator::Eq | BindableTransitionComparator::Neq
            ) || value
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .is_none()
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                ));
            }
        }
        BindablePropertyType::Enum => {
            let has_enum_value = value
                .map(|value| value.is_string() || value.as_u64().is_some())
                .unwrap_or(false);
            if !matches!(
                comparator,
                BindableTransitionComparator::Eq | BindableTransitionComparator::Neq
            ) || !has_enum_value
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.transition.invalid_condition",
                    format!("{path}.value"),
                ));
            }
        }
        BindablePropertyType::List => {
            return Err(AnimationGraphValidationError::new(
                "animation.transition.invalid_condition",
                format!("{path}.value"),
            ));
        }
    }
    Ok(())
}

fn validate_bindable_property_ref(
    property_ref: &BindablePropertyRef,
    path: String,
    view_models: &[Value],
) -> Result<BindablePropertyType, AnimationGraphValidationError> {
    resolve_bindable_property_ref(property_ref, path, view_models)
        .map(|(property_type, _)| property_type)
}

fn resolve_bindable_property_ref<'a>(
    property_ref: &BindablePropertyRef,
    path: String,
    view_models: &'a [Value],
) -> Result<(BindablePropertyType, &'a Value), AnimationGraphValidationError> {
    if property_ref.view_model_path_ids.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.viewmodel.invalid_path_id",
            format!("{path}.viewModelPathIds"),
        ));
    }
    if view_models.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.viewmodel.invalid_path_id",
            format!("{path}.viewModelPathIds"),
        ));
    }
    let root_id = property_ref.view_model_path_ids[0];
    let root = view_models
        .iter()
        .find(|view_model| {
            view_model
                .get("viewModelPathId")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                == Some(root_id)
        })
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                format!("{path}.viewModelPathIds"),
            )
        })?;
    let mut schema = root
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                format!("{path}.viewModelPathIds"),
            )
        })?;
    let mut property_path_ids = property_ref
        .view_model_path_ids
        .iter()
        .skip(1)
        .copied()
        .collect::<Vec<_>>();
    property_path_ids.push(property_ref.property_id);

    for (index, property_id) in property_path_ids.iter().enumerate() {
        let Some(property) = find_view_model_property_by_id(schema, *property_id) else {
            return Err(AnimationGraphValidationError::new(
                "animation.viewmodel.invalid_path_id",
                if index == property_path_ids.len().saturating_sub(1) {
                    format!("{path}.propertyId")
                } else {
                    format!("{path}.viewModelPathIds")
                },
            ));
        };
        if index == property_path_ids.len().saturating_sub(1) {
            return Ok((
                bindable_property_type(property, format!("{path}.propertyId"))?,
                property,
            ));
        }
        match property.get("type").and_then(Value::as_str) {
            Some("object") => {
                schema = property
                    .get("schema")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.viewmodel.invalid_path_id",
                            format!("{path}.viewModelPathIds"),
                        )
                    })?;
            }
            Some("viewModel") => {
                let nested_id = property
                    .get("viewModelId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.viewmodel.invalid_path_id",
                            format!("{path}.viewModelPathIds"),
                        )
                    })?;
                let nested = view_models
                    .iter()
                    .find(|view_model| {
                        view_model.get("id").and_then(Value::as_str) == Some(nested_id)
                    })
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.viewmodel.invalid_path_id",
                            format!("{path}.viewModelPathIds"),
                        )
                    })?;
                schema = nested
                    .get("properties")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.viewmodel.invalid_path_id",
                            format!("{path}.viewModelPathIds"),
                        )
                    })?;
            }
            _ => {
                return Err(AnimationGraphValidationError::new(
                    "animation.viewmodel.unsupported_property_type",
                    format!("{path}.viewModelPathIds"),
                ));
            }
        }
    }

    Err(AnimationGraphValidationError::new(
        "animation.viewmodel.invalid_path_id",
        format!("{path}.propertyId"),
    ))
}

fn find_view_model_property_by_id<'a>(
    schema: &'a serde_json::Map<String, Value>,
    property_id: u32,
) -> Option<&'a Value> {
    schema.values().find(|property| {
        property
            .get("propertyId")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            == Some(property_id)
    })
}

fn bindable_property_type(
    property: &Value,
    path: String,
) -> Result<BindablePropertyType, AnimationGraphValidationError> {
    match property.get("type").and_then(Value::as_str) {
        Some("number") => Ok(BindablePropertyType::Number),
        Some("boolean") => Ok(BindablePropertyType::Boolean),
        Some("string") => Ok(BindablePropertyType::String),
        Some("color") => Ok(BindablePropertyType::Color),
        Some("enum") => Ok(BindablePropertyType::Enum),
        Some("trigger") => Ok(BindablePropertyType::Trigger),
        Some("list") => Ok(BindablePropertyType::List),
        _ => Err(AnimationGraphValidationError::new(
            "animation.viewmodel.unsupported_property_type",
            path,
        )),
    }
}

fn validate_data_bind_converter(
    data_bind: &DataBind,
    path: &str,
    refs: &AnimationGraphReferenceIndex,
) -> Result<(), AnimationGraphValidationError> {
    let Some(converter_id) = data_bind.converter_id.as_deref() else {
        return Ok(());
    };
    // Defined converters are only lowerable on keyed-property targets; the
    // other bind families reject converter_ids at their emitters.
    if refs.converter_ids.contains(converter_id)
        && matches!(data_bind.target, DataBindTarget::KeyedProperty { .. })
    {
        return Ok(());
    }
    Err(AnimationGraphValidationError::new(
        "animation.converter.unsupported",
        format!("{path}.converterId"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_animation_graph_validation_errors() {
        assert_eq!(
            AnimationGraphValidationError::new("animation.schema.invalid_reference", "$").category,
            "invalid_payload"
        );
        assert_eq!(
            AnimationGraphValidationError::new(
                "animation.keyed_property.unsupported_value_type",
                "$",
            )
            .category,
            "unsupported_engine_primitive"
        );
        assert_eq!(
            AnimationGraphValidationError::new("animation.converter.unsupported", "$").category,
            "unsupported_engine_binding"
        );
        assert_eq!(
            AnimationGraphValidationError::new("animation.publish.registry_mismatch", "$").category,
            "runtime_error"
        );
    }

    #[test]
    fn open_url_events_write_native_objects_and_validate_payloads() {
        for (target, number) in [("_blank", 0), ("_self", 1), ("_parent", 2), ("_top", 3)] {
            let mut value = valid_graph();
            value["events"] = json!([
                { "id": "link", "name": "Terms", "openUrl": { "url": "https://example.com/terms", "target": target } },
                { "id": "ordinary", "name": "Done" }
            ]);
            let graph: AnimationGraphSnapshot = serde_json::from_value(value.clone()).unwrap();
            let output = build_animation_graph_runtime_objects(&graph, &HashMap::from([("object.alpha".to_string(), 1)])).unwrap();
            let link = output.objects.iter().find(|o| o.object_key == "event/link").unwrap();
            assert_eq!(link.type_key, 131);
            assert!(link.properties.contains(&runtime_string(248, "https://example.com/terms".into())));
            assert!(link.properties.contains(&runtime_uint(249, number)));
            assert!(link.properties.contains(&runtime_string(4, "Terms".into())));
            assert_eq!(output.objects.iter().find(|o| o.object_key == "event/ordinary").unwrap().type_key, 128);
            for (field, invalid) in [("url", ""), ("target", "unknown")] {
                let mut bad = value.clone();
                bad["events"][0]["openUrl"][field] = json!(invalid);
                let graph = serde_json::from_value(bad).unwrap();
                let error = validate_animation_graph_snapshot(&graph).unwrap_err();
                assert_eq!(error.path, format!("$.events[0].openUrl.{field}"));
            }
        }
    }

    fn valid_graph() -> Value {
        json!({
            "schemaVersion": 1,
            "kind": "animationGraphSnapshot",
            "linearAnimations": [{
                "id": "animation.alpha",
                "fps": 60,
                "duration": 120,
                "speed": 1,
                "loopValue": 0,
                "keyedObjects": [{
                    "id": "keyed.object.alpha",
                    "objectKey": "object.alpha",
                    "keyedProperties": [{
                        "id": "keyed.property.x",
                        "propertyKey": 13,
                        "valueType": "number",
                        "mixBehavior": "interpolate",
                        "keyFrames": [{
                            "id": "keyframe.0",
                            "frame": 0,
                            "valueType": "number",
                            "value": 0,
                            "interpolation": { "type": "linear" }
                        }]
                    }]
                }]
            }],
            "stateMachines": [{
                "id": "machine.alpha",
                "inputs": [{ "id": "input.progress", "name": "progress", "type": "number", "defaultValue": 0 }],
                "layers": [{
                    "id": "layer.alpha",
                    "states": [
                        { "id": "state.entry", "type": "entry" },
                        { "id": "state.any", "type": "any" },
                        { "id": "state.exit", "type": "exit" },
                        { "id": "state.animation", "type": "animation", "animationId": "animation.alpha" }
                    ],
                    "transitions": [{
                        "id": "transition.entry",
                        "fromStateId": "state.entry",
                        "toStateId": "state.animation"
                    }]
                }]
            }],
            "viewModels": [{
                "id": "vm.root",
                "name": "Root",
                "viewModelPathId": 1,
                "properties": {
                    "progress": { "type": "number", "propertyId": 2, "defaultValue": 0 }
                }
            }],
            "dataBinds": [{
                "id": "bind.progress",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "transitionDuration", "transitionId": "transition.entry" },
                "direction": "toTarget"
            }]
        })
    }

    fn two_artboard_state_machine_graph() -> Value {
        let animation = |id: &str, artboard_id: &str| {
            json!({
                "id": id,
                "artboardId": artboard_id,
                "fps": 60,
                "duration": 120,
                "speed": 1,
                "loopValue": 0,
                "keyedObjects": []
            })
        };
        let machine = |id: &str, artboard_id: &str, suffix: &str, animation_id: &str| {
            json!({
                "id": id,
                "artboardId": artboard_id,
                "layers": [{
                    "id": format!("layer.{suffix}"),
                    "states": [
                        { "id": format!("state.entry.{suffix}"), "type": "entry" },
                        { "id": format!("state.any.{suffix}"), "type": "any" },
                        { "id": format!("state.exit.{suffix}"), "type": "exit" },
                        {
                            "id": format!("state.animation.{suffix}"),
                            "type": "animation",
                            "animationId": animation_id
                        }
                    ],
                    "transitions": []
                }]
            })
        };
        json!({
            "schemaVersion": 1,
            "kind": "animationGraphSnapshot",
            "linearAnimations": [
                animation("animation.alpha", "artboard.alpha"),
                animation("animation.beta", "artboard.beta")
            ],
            "stateMachines": [
                machine(
                    "machine.alpha",
                    "artboard.alpha",
                    "alpha",
                    "animation.alpha"
                ),
                machine(
                    "machine.beta",
                    "artboard.beta",
                    "beta",
                    "animation.beta"
                )
            ]
        })
    }

    fn encoded_runtime_path(ids: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        for id in ids {
            encode_varuint_u32(*id, &mut out);
        }
        out
    }

    #[test]
    fn name_hashed_properties_publish_as_model_local_sorted_indexes() {
        // Literal FNV-1a ids from the projection contract. These exceed the
        // old counter range, and the same leaf id is valid in another model.
        let mut value = valid_graph();
        value["viewModels"] = json!([
            {"id":"vm.s", "name":"S", "viewModelPathId":101, "properties":{
                "vars":{"type":"object", "propertyId":860491797_u32, "schema":{
                    "Content":{"type":"object", "propertyId":1265896614_u32, "schema":{
                        "headline":{"type":"string", "propertyId":245841736_u32},
                        "count":{"type":"number", "propertyId":4091766135_u32}
                    }}
                }},
                "controls":{"type":"object", "propertyId":1773038041_u32, "schema":{
                    "input":{"type":"object", "propertyId":2451367307_u32, "schema":{
                        "value":{"type":"string", "propertyId":1224744564_u32},
                        "commit":{"type":"trigger", "propertyId":865229014_u32}
                    }}
                }},
                "screen":{"type":"object", "propertyId":763616179_u32, "schema":{
                    "phase":{"type":"string", "propertyId":1619169794_u32},
                    "appearances":{"type":"number", "propertyId":3322004762_u32},
                    "transition":{"type":"string", "propertyId":4025046888_u32}
                }}
            }},
            {"id":"vm.other", "name":"Other", "viewModelPathId":102, "properties":{
                "unrelated":{"type":"string", "propertyId":245841736_u32}
            }}
        ]);
        value["dataBinds"] = json!([{
            "id":"bind.count", "source":{"viewModelPathIds":[101, 860491797_u32, 1265896614_u32], "propertyId":4091766135_u32},
            "target":{"kind":"transitionDuration", "transitionId":"transition.entry"}, "direction":"toTarget"
        }]);
        let graph: AnimationGraphSnapshot = serde_json::from_value(value).unwrap();
        let plan = build_view_model_publish_plan(&graph);
        // Root properties sort by their hashed ids. Check every formerly
        // counted property, including trigger/string controls and lifecycle.
        for (path, expected) in [
            (
                vec![101, 860491797_u32, 1265896614_u32, 245841736_u32],
                vec![0, 1, 0, 0],
            ),
            (
                vec![101, 860491797_u32, 1265896614_u32, 4091766135_u32],
                vec![0, 1, 0, 1],
            ),
            (
                vec![101, 1773038041_u32, 2451367307_u32, 1224744564_u32],
                vec![0, 2, 0, 1],
            ),
            (
                vec![101, 1773038041_u32, 2451367307_u32, 865229014_u32],
                vec![0, 2, 0, 0],
            ),
            (vec![101, 763616179_u32, 1619169794_u32], vec![0, 0, 0]),
            (vec![101, 763616179_u32, 3322004762_u32], vec![0, 0, 1]),
            (vec![101, 763616179_u32, 4025046888_u32], vec![0, 0, 2]),
        ] {
            let source = BindablePropertyRef {
                view_model_path_ids: path[..path.len() - 1].to_vec(),
                property_id: *path.last().unwrap(),
            };
            assert_eq!(
                bindable_runtime_source_path(&source, &graph.view_models, &plan, "test").unwrap(),
                expected
            );
        }
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".into(), 42)]),
        )
        .unwrap();
        let bind = output
            .objects
            .iter()
            .find(|o| o.object_key.ends_with("/dataBind/duration"))
            .unwrap();
        assert!(bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 1, 0, 1])
        )));
        let source = BindablePropertyRef {
            view_model_path_ids: vec![102],
            property_id: 245841736_u32,
        };
        assert_eq!(
            bindable_runtime_source_path(&source, &graph.view_models, &plan, "test").unwrap(),
            vec![plan.view_model_index_by_id["vm.other"], 0]
        );
    }

    #[test]
    fn validates_animation_graph_snapshot() {
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(valid_graph()).expect("valid graph should parse");
        validate_animation_graph_snapshot(&graph).expect("valid graph should validate");
    }

    #[test]
    fn rejects_state_machine_animation_references_owned_by_another_artboard() {
        let mut value = two_artboard_state_machine_graph();
        value["stateMachines"][1]["layers"][0]["states"][3]["animationId"] =
            json!("animation.alpha");
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("cross-artboard graph should parse");

        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("state machines must only reference animations on their artboard");
        assert_eq!(error.code, "animation.schema.invalid_reference");
        assert_eq!(
            error.path,
            "$.stateMachines[1].layers[0].states[3].animationId"
        );
    }

    #[test]
    fn assigns_state_machine_animation_ordinals_per_artboard() {
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(two_artboard_state_machine_graph())
                .expect("two-artboard graph should parse");

        let output = build_animation_graph_runtime_objects(&graph, &HashMap::new())
            .expect("two-artboard graph should lower");

        for state_key in [
            "stateMachine/machine.alpha/layer/layer.alpha/state/state.animation.alpha",
            "stateMachine/machine.beta/layer/layer.beta/state/state.animation.beta",
        ] {
            let state = output
                .objects
                .iter()
                .find(|object| object.object_key == state_key)
                .unwrap_or_else(|| panic!("missing animation state {state_key}"));
            assert!(
                state
                    .properties
                    .contains(&runtime_uint(PROP_ANIMATION_STATE_ANIMATION_ID, 0)),
                "{state_key} must reference its artboard-local first animation"
            );
        }
    }

    #[test]
    fn generated_layer_marker_does_not_change_published_objects() {
        let original = valid_graph();
        let mut marked = original.clone();
        marked["stateMachines"][0]["layers"][0]["generated"] = json!(true);
        let original: AnimationGraphSnapshot = serde_json::from_value(original).unwrap();
        let marked: AnimationGraphSnapshot = serde_json::from_value(marked).unwrap();
        assert!(marked.state_machines[0].layers[0].generated);
        let ids = HashMap::from([("object.alpha".to_string(), 42)]);
        let a = build_animation_graph_runtime_objects(&original, &ids).unwrap();
        let b = build_animation_graph_runtime_objects(&marked, &ids).unwrap();
        assert_eq!(a.objects, b.objects);
    }

    #[test]
    fn publishes_animation_state_without_timeline_as_native_empty_state() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["layers"][0]["states"][3]
            .as_object_mut()
            .expect("animation state object")
            .remove("animationId");

        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("a timeline-less AnimationState should parse");
        validate_animation_graph_snapshot(&graph)
            .expect("a timeline-less AnimationState should validate");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("a timeline-less AnimationState should lower");
        let empty_state = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/state/state.animation"))
            .expect("empty animation state object");

        assert_eq!(empty_state.type_key, TYPE_ANIMATION_STATE);
        assert!(
            empty_state
                .properties
                .iter()
                .all(|property| property.key != PROP_ANIMATION_STATE_ANIMATION_ID),
            "omitting animationId must preserve Rive's native empty animation handle",
        );
    }

    #[test]
    fn rejects_list_sources_for_non_list_data_bind_targets() {
        let mut value = valid_graph();
        value["viewModels"][0]["properties"]["items"] =
            json!({ "type": "list", "propertyId": 3, "itemType": { "type": "number" } });
        value["dataBinds"][0]["source"]["propertyId"] = json!(3);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");

        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("list bindable sources must match list targets");
        assert_eq!(error.code, "animation.databind.unsupported_source");
        assert_eq!(error.path, "$.dataBinds[0].source");
    }

    #[test]
    fn rejects_native_data_bind_converters() {
        let mut value = valid_graph();
        value["converters"] = json!({
            "format.progress": { "type": "template", "template": "{{value}}" }
        });
        value["dataBinds"][0]["direction"] = json!("toTarget");
        value["dataBinds"][0]["converterId"] = json!("format.progress");
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");

        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("native animation graph converters must be rejected");
        assert_eq!(error.code, "animation.converter.unsupported");
        assert_eq!(error.path, "$.dataBinds[0].converterId");
    }

    #[test]
    fn rejects_native_data_bind_targets_that_are_not_supported() {
        let mut value = valid_graph();
        value["dataBinds"][0]["target"] = json!({
            "kind": "stateMachineInput",
            "machineId": "machine.alpha",
            "inputId": "input.progress"
        });
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");
        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("state-machine input DataBinds are not native-supported");
        assert_eq!(error.code, "animation.databind.unsupported_target");
        assert_eq!(error.path, "$.dataBinds[0].target");

        let mut value = valid_graph();
        value["converters"] = json!({
            "progress.converter": { "type": "boolean_not" }
        });
        value["dataBinds"] = json!([{
            "id": "bind.transition.duration",
            "source": { "viewModelPathIds": [1], "propertyId": 2 },
            "target": { "kind": "transitionDuration", "transitionId": "transition.entry" },
            "direction": "toTarget",
            "converterId": "progress.converter"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");
        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("native animation graphs reject DataBind converters");
        assert_eq!(error.code, "animation.converter.unsupported");
        assert_eq!(error.path, "$.dataBinds[0].converterId");
    }

    #[test]
    fn builds_publish_runtime_objects_for_keyed_property_data_binds() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([{
            "id": "bind.geometry.x",
            "source": { "viewModelPathIds": [1], "propertyId": 2 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 13 },
            "direction": "toSource"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("keyed-property data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("keyed-property data bind should publish");

        let data_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.geometry.x")
            .expect("keyed-property data bind object");
        assert!(data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_PROPERTY_KEY, 13)));
        assert!(data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_FLAGS, 1)));
        assert!(data_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 0]),
        )));
        assert!(data_bind
            .dependencies
            .contains(&RuntimeGraphDependencySpec {
                target_key: "object.alpha".to_string(),
                reason: DependencyReason::DataBindTarget,
            }));
    }

    #[test]
    fn builds_publish_converter_chain_for_keyed_property_data_binds() {
        let mut value = valid_graph();
        value["converters"] = json!({
            // max(input, 24) then flip sign then re-anchor: the bottom-CTA
            // env-binding chain shape.
            "env.bottom.cta": { "stages": [
                { "kind": "max", "operand": 24.0 },
                { "kind": "operationValue", "op": "multiply", "value": -1.0 },
                { "kind": "operationValue", "op": "add", "value": 800.0 }
            ]},
            // single-stage: bare linear re-anchor
            "env.top.shift": { "stages": [
                { "kind": "operationValue", "op": "add", "value": 24.0 }
            ]}
        });
        value["dataBinds"] = json!([
            {
                "id": "bind.cta.y",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 14 },
                "direction": "toTarget",
                "converterId": "env.bottom.cta"
            },
            {
                "id": "bind.hero.y",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 13 },
                "direction": "toTarget",
                "converterId": "env.top.shift"
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("converter data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("keyed-property converter binds should publish");

        // Converter ordinals are file-order over converter-typed objects.
        // First-use order: env.bottom.cta stages (formula 0, multiply 1,
        // add 2), its group 3, then env.top.shift's single stage 4.
        let formula = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_DATA_CONVERTER_FORMULA)
            .expect("formula converter object");
        assert_eq!(formula.object_key, "dataConverter/env.bottom.cta/stage/0");
        let tokens = output
            .objects
            .iter()
            .filter(|object| {
                object
                    .object_key
                    .starts_with("dataConverter/env.bottom.cta/stage/0/token/")
            })
            .collect::<Vec<_>>();
        // Function, Input, ArgSeparator, Value, ParenClose — NO paren-open:
        // the function token is the opening marker in the runtime's shunting
        // yard, and an explicit open paren makes the formula fall back to
        // identity at runtime.
        assert_eq!(
            tokens
                .iter()
                .map(|token| token.type_key)
                .collect::<Vec<_>>(),
            vec![
                TYPE_FORMULA_TOKEN_FUNCTION,
                TYPE_FORMULA_TOKEN_INPUT,
                TYPE_FORMULA_TOKEN_ARGUMENT_SEPARATOR,
                TYPE_FORMULA_TOKEN_VALUE,
                TYPE_FORMULA_TOKEN_PARENTHESIS_CLOSE,
            ]
        );
        assert!(tokens[0]
            .properties
            .contains(&runtime_uint(PROP_FORMULA_TOKEN_FUNCTION_TYPE, 1)));
        assert!(tokens[3]
            .properties
            .contains(&runtime_double(PROP_FORMULA_TOKEN_VALUE, 24.0)));
        // Tokens ride the immediate-adjacency mechanism to their formula.
        assert!(tokens.iter().all(|token| token.dependencies.contains(
            &RuntimeGraphDependencySpec {
                target_key: formula.object_key.clone(),
                reason: DependencyReason::DataBindTarget,
            }
        )));

        let group = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_DATA_CONVERTER_GROUP)
            .expect("group converter object");
        let group_items = output
            .objects
            .iter()
            .filter(|object| object.type_key == TYPE_DATA_CONVERTER_GROUP_ITEM)
            .collect::<Vec<_>>();
        assert_eq!(group_items.len(), 3);
        for (index, item) in group_items.iter().enumerate() {
            assert!(item.properties.contains(&runtime_uint(
                PROP_DATA_CONVERTER_GROUP_ITEM_CONVERTER_ID,
                index as u32,
            )));
            assert!(item.dependencies.contains(&RuntimeGraphDependencySpec {
                target_key: group.object_key.clone(),
                reason: DependencyReason::DataBindTarget,
            }));
        }

        let cta_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.cta.y")
            .expect("cta bind object");
        assert!(cta_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_CONVERTER_ID, 3)));
        let hero_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.hero.y")
            .expect("hero bind object");
        assert!(hero_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_CONVERTER_ID, 4)));
    }

    #[test]
    fn builds_publish_min_formula_stage_for_clamped_env_chains() {
        let mut value = valid_graph();
        value["converters"] = json!({
            // clamp(8, input, 32) then re-anchor: the clamp()/min() env-
            // binding chain shape — max (lo) then min (hi) then add.
            "env.bottom.clamped": { "stages": [
                { "kind": "max", "operand": 8.0 },
                { "kind": "min", "operand": 32.0 },
                { "kind": "operationValue", "op": "add", "value": 4.0 }
            ]}
        });
        value["dataBinds"] = json!([{
            "id": "bind.sheet.y",
            "source": { "viewModelPathIds": [1], "propertyId": 2 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 14 },
            "direction": "toTarget",
            "converterId": "env.bottom.clamped"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("min converter data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("clamped converter bind should publish");

        let formulas = output
            .objects
            .iter()
            .filter(|object| object.type_key == TYPE_DATA_CONVERTER_FORMULA)
            .collect::<Vec<_>>();
        assert_eq!(formulas.len(), 2, "max and min stages each emit a formula");
        // Stage 0 = max(input, 8) with FunctionType::max (1); stage 1 =
        // min(input, 32) with FunctionType::min (0). Both share the exact
        // 5-token stream shape proven for max.
        for (stage_index, function_type, operand) in [
            (0, FORMULA_FUNCTION_TYPE_MAX, 8.0),
            (1, FORMULA_FUNCTION_TYPE_MIN, 32.0),
        ] {
            let prefix = format!("dataConverter/env.bottom.clamped/stage/{stage_index}/token/");
            let tokens = output
                .objects
                .iter()
                .filter(|object| object.object_key.starts_with(prefix.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(
                tokens
                    .iter()
                    .map(|token| token.type_key)
                    .collect::<Vec<_>>(),
                vec![
                    TYPE_FORMULA_TOKEN_FUNCTION,
                    TYPE_FORMULA_TOKEN_INPUT,
                    TYPE_FORMULA_TOKEN_ARGUMENT_SEPARATOR,
                    TYPE_FORMULA_TOKEN_VALUE,
                    TYPE_FORMULA_TOKEN_PARENTHESIS_CLOSE,
                ],
                "stage {stage_index} token stream"
            );
            assert!(
                tokens[0].properties.contains(&runtime_uint(
                    PROP_FORMULA_TOKEN_FUNCTION_TYPE,
                    function_type,
                )),
                "stage {stage_index} function type"
            );
            assert!(
                tokens[3]
                    .properties
                    .contains(&runtime_double(PROP_FORMULA_TOKEN_VALUE, operand)),
                "stage {stage_index} operand"
            );
        }
    }

    #[test]
    fn rejects_keyed_property_converter_ids_without_definitions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([{
            "id": "bind.cta.y",
            "source": { "viewModelPathIds": [1], "propertyId": 2 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 14 },
            "direction": "toTarget",
            "converterId": "missing.converter"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("graph should parse");
        let error = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect_err("undefined converter ids must reject");
        assert_eq!(error.code, "animation.converter.unsupported");
    }

    #[test]
    fn builds_publish_runtime_objects_for_text_run_string_data_binds() {
        let mut value = valid_graph();
        value["viewModels"][0]["properties"]["title"] =
            json!({ "type": "string", "propertyId": 3, "defaultValue": "Hello" });
        value["dataBinds"] = json!([{
            "id": "bind.title.text",
            "source": { "viewModelPathIds": [1], "propertyId": 3 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 268 },
            "direction": "toTarget"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("text run data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("text run data bind should publish");

        let data_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.title.text")
            .expect("text run data bind object");
        assert!(data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_PROPERTY_KEY, 268)));
    }

    #[test]
    fn builds_publish_runtime_objects_for_name_based_data_binds() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([{
            "id": "bind.relative.text",
            "source": { "viewModelPathIds": [], "propertyId": 12345 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 268 },
            "direction": "toTarget",
            "flags": { "nameBased": true }
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("name-based data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("name-based data bind should publish");

        let data_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.relative.text")
            .expect("name-based data bind object");
        assert!(data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_FLAGS, 1 << 4)));
        assert!(data_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[12345]),
        )));
    }

    #[test]
    fn builds_publish_runtime_objects_for_artboard_component_list_data_binds() {
        let mut value = valid_graph();
        value["viewModels"].as_array_mut().unwrap().push(json!({
            "id": "vm.product",
            "name": "Product",
            "viewModelPathId": 200,
            "properties": {
                "name": { "type": "string", "propertyId": 21, "defaultValue": "Pro" }
            }
        }));
        value["viewModels"][0]["properties"]["products"] = json!({
            "type": "list",
            "propertyId": 3,
            "itemType": { "type": "viewModel", "viewModelId": "vm.product" }
        });
        value["dataBinds"] = json!([{
            "id": "bind.products.list",
            "source": { "viewModelPathIds": [1], "propertyId": 3 },
            "target": { "kind": "keyedProperty", "objectKey": "object.alpha", "propertyKey": 800 },
            "direction": "toTarget"
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("list data bind graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("list data bind should publish");

        let data_bind = output
            .objects
            .iter()
            .find(|object| object.object_key == "dataBind/keyedProperty/bind.products.list")
            .expect("list source data bind object");
        assert!(data_bind.properties.contains(&runtime_uint(
            PROP_DATA_BIND_PROPERTY_KEY,
            u32::from(PROP_ARTBOARD_COMPONENT_LIST_SOURCE),
        )));
        assert_eq!(output.report.data_bind_count, 1);
    }

    #[test]
    fn rejects_data_bind_targets_for_wrong_blend_primitive_family() {
        let mut value = valid_graph();
        value["stateMachines"][0]["layers"][0]["states"] = json!([
            { "id": "state.entry", "type": "entry" },
            { "id": "state.any", "type": "any" },
            { "id": "state.exit", "type": "exit" },
            {
                "id": "state.blend.1d",
                "type": "blend1D",
                "value": { "kind": "literal", "value": 0 },
                "animations": [
                    { "id": "blend.1d.alpha", "animationId": "animation.alpha", "value": 0 }
                ]
            },
            {
                "id": "state.blend.direct",
                "type": "blendDirect",
                "animations": [
                    { "id": "blend.direct.alpha", "animationId": "animation.alpha", "mix": { "kind": "literal", "value": 1 } }
                ]
            }
        ]);
        value["stateMachines"][0]["layers"][0]["transitions"] = json!([]);
        value["dataBinds"] = json!([
            {
                "id": "bind.wrongState",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "blendValue", "stateId": "state.entry" },
                "direction": "toTarget"
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value.clone()).expect("shape should parse");
        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("blend value targets must be 1D blend states");
        assert_eq!(error.code, "animation.schema.invalid_reference");
        assert_eq!(error.path, "$.dataBinds[0].target.stateId");

        value["dataBinds"] = json!([
            {
                "id": "bind.wrongBlendAnimation",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "directBlendMix", "blendAnimationId": "blend.1d.alpha" },
                "direction": "toTarget"
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");
        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("direct mix targets must be direct blend animations");
        assert_eq!(error.code, "animation.schema.invalid_reference");
        assert_eq!(error.path, "$.dataBinds[0].target.blendAnimationId");
    }

    #[test]
    fn rejects_work_start_after_implicit_work_end() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["linearAnimations"][0]["duration"] = json!(60);
        value["linearAnimations"][0]["enableWorkArea"] = json!(true);
        value["linearAnimations"][0]["workStart"] = json!(80);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");

        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("workStart after implicit workEnd must be rejected");
        assert_eq!(error.code, "animation.schema.invalid_reference");
        assert_eq!(error.path, "$.linearAnimations[0].workEnd");

        let build_error = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".into(), 42)]),
        )
        .expect_err("publish runtime object building must reject the same range");
        assert_eq!(build_error.code, "animation.schema.invalid_reference");
        assert_eq!(build_error.path, "$.linearAnimations[0].workEnd");
    }

    #[test]
    fn active_work_area_emits_its_implicit_duration_end() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["linearAnimations"][0]["duration"] = json!(60);
        value["linearAnimations"][0]["enableWorkArea"] = json!(true);
        value["linearAnimations"][0]
            .as_object_mut()
            .expect("linear animation object")
            .remove("workEnd");
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("implicit work end shape should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("implicit work end should lower");
        let animation = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_LINEAR_ANIMATION)
            .expect("linear animation object");

        assert!(animation
            .properties
            .contains(&runtime_uint(PROP_LINEAR_WORK_END, 60)));
    }

    #[test]
    fn rejects_string_property_keys() {
        let mut value = valid_graph();
        value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["propertyKey"] =
            json!("x");
        let error = serde_json::from_value::<AnimationGraphSnapshot>(value)
            .expect_err("string propertyKey must be rejected");
        assert!(error.to_string().contains("invalid type"));
    }

    #[test]
    fn rejects_unknown_publish_property_keys() {
        let mut value = valid_graph();
        value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["propertyKey"] =
            json!(9999);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("numeric property key should parse");
        let error = validate_animation_graph_snapshot(&graph).expect_err("key is not known");
        assert_eq!(error.code, "animation.keyed_property.invalid_property_key");
        assert!(error.path.ends_with(".propertyKey"));
    }

    #[test]
    fn rejects_final_object_ids_in_authoring_shape() {
        let mut value = valid_graph();
        value["linearAnimations"][0]["keyedObjects"][0]["objectId"] = json!(42);
        let error = serde_json::from_value::<AnimationGraphSnapshot>(value)
            .expect_err("objectId must be rejected");
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn reports_missing_required_layer_sentinels() {
        let mut value = valid_graph();
        value["stateMachines"][0]["layers"][0]["states"] = json!([
            { "id": "state.entry", "type": "entry" },
            { "id": "state.exit", "type": "exit" }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("shape should parse");
        let error = validate_animation_graph_snapshot(&graph).expect_err("any state is required");
        assert_eq!(error.code, "animation.layer.missing_any_state");
    }

    #[test]
    fn resolves_publish_keyed_object_targets_by_object_key() {
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(valid_graph()).expect("valid graph should parse");
        let targets = resolve_publish_keyed_object_targets(
            &graph,
            &HashMap::from([("object.alpha".into(), 42)]),
        )
        .expect("object key should resolve");
        assert_eq!(targets[0].object_id, 42);
    }

    /// A cubic key validates when its time never moves backward, whatever
    /// its `x1` and `x2`. The part of `cubic-bezier(0.995, 0.009, 0.148,
    /// 1.372)` from 1 to 0 up to `t = 0.7478619`, where it reaches 0, has
    /// its time controls at 1.1947828 and 0.7354080, the first past 1, and
    /// its time still only moves forward (from its own derivative:
    /// `a = 1.1947828`, `b = -0.4593748`, `c = 0.2645920`, so `b² =
    /// 0.2110252` is at most `a c = 0.3161321`). A curve with `x1 = 1.5`
    /// and `x2 = 0` goes backward (`x(0.5) = 0.6875`, `x(0.75) = 0.6328125`)
    /// and is refused, as is one with `x1` below 0 or `x2` above 1, which
    /// start or end moving backward.
    #[test]
    fn a_cubic_key_validates_while_its_time_only_moves_forward() {
        let keyed = |interpolation: serde_json::Value| {
            let mut value = valid_graph();
            value["dataBinds"] = json!([]);
            value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["keyFrames"][0]["interpolation"] =
                interpolation;
            serde_json::from_value::<AnimationGraphSnapshot>(value).unwrap()
        };
        for kind in ["cubic", "cubicValue"] {
            let forward = keyed(json!({"type":kind,"x1":1.1947828,"y1":0.9932692,"x2":0.7354080,"y2":0.2292498}));
            assert_eq!(validate_animation_graph_snapshot(&forward).err().map(|e| e.code), None, "{kind}");
            for (x1, x2) in [(1.5, 0.0), (-0.1, 0.5), (0.5, 1.1)] {
                let backward = keyed(json!({"type":kind,"x1":x1,"y1":0.0,"x2":x2,"y2":1.0}));
                assert_eq!(
                    validate_animation_graph_snapshot(&backward).err().map(|e| e.code),
                    Some("animation.keyframe.invalid_interpolation".to_string()),
                    "{kind} {x1} {x2}"
                );
            }
        }
        // Every curve CSS writes passes, the two controls at opposite ends
        // among them, where the time stops for an instant and goes on.
        for (x1, x2) in [(0.0, 0.0), (1.0, 1.0), (1.0, 0.0), (0.42, 0.58)] {
            assert!(cubic_time_moves_forward(x1, x2), "{x1} {x2}");
        }
    }

    #[test]
    fn publishes_absolute_value_controls_as_cubic_value_interpolators() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["keyFrames"][0]["interpolation"] =
            json!({"type":"cubicValue","x1":0.25,"y1":30.0,"x2":0.75,"y2":-10.0});
        let graph: AnimationGraphSnapshot = serde_json::from_value(value).unwrap();
        let output = build_animation_graph_runtime_objects(&graph,
            &HashMap::from([("object.alpha".to_string(), 42)])).unwrap();
        let curve = output.objects.iter().find(|object| object.type_key == TYPE_CUBIC_VALUE_INTERPOLATOR).unwrap();
        assert!(curve.properties.contains(&runtime_double(PROP_CUBIC_Y1, 30.0)));
        assert!(curve.properties.contains(&runtime_double(PROP_CUBIC_Y2, -10.0)));
        assert!(!output.objects.iter().any(|object| object.type_key == TYPE_CUBIC_EASE_INTERPOLATOR));
    }

    /// An elastic key reads, validates and publishes as Rive's
    /// `ElasticInterpolator` (file format decision 141); a period of 0 or a
    /// negative amplitude doesn't validate.
    #[test]
    fn publishes_elastic_keys_as_elastic_interpolators() {
        let elastic = |interpolation: serde_json::Value| {
            let mut value = valid_graph();
            value["dataBinds"] = json!([]);
            value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["keyFrames"][0]["interpolation"] =
                interpolation;
            serde_json::from_value::<AnimationGraphSnapshot>(value).unwrap()
        };
        let graph = elastic(json!({"type":"elastic","easing":"inOut","amplitude":1.5,"period":0.3}));
        assert_eq!(validate_authored_animation_graph_snapshot(&graph).err().map(|e| e.code), None);
        let output = build_animation_graph_runtime_objects(&graph,
            &HashMap::from([("object.alpha".to_string(), 42)])).unwrap();
        let curve = output.objects.iter().find(|object| object.type_key == TYPE_ELASTIC_INTERPOLATOR).unwrap();
        assert!(curve.properties.contains(&runtime_uint(PROP_ELASTIC_EASING, 2)));
        assert!(curve.properties.contains(&runtime_double(PROP_ELASTIC_AMPLITUDE, 1.5)));
        assert!(curve.properties.contains(&runtime_double(PROP_ELASTIC_PERIOD, 0.3)));
        for bad in [
            json!({"type":"elastic","easing":"out","amplitude":1.0,"period":0.0}),
            json!({"type":"elastic","easing":"out","amplitude":-1.0,"period":0.5}),
        ] {
            assert_eq!(
                validate_authored_animation_graph_snapshot(&elastic(bad)).err().map(|e| e.code),
                Some("animation.keyframe.invalid_interpolation".to_string())
            );
        }
    }

    /// A spring or bouncy key reads, validates and publishes as Nuxie's
    /// `SpringInterpolator` with the bounce its strength stands for; a
    /// strength outside 0 to 1 is held at 0 or 1.
    #[test]
    fn publishes_spring_keys_as_spring_interpolators() {
        let spring = |interpolation: serde_json::Value| {
            let mut value = valid_graph();
            value["dataBinds"] = json!([]);
            value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"][0]["keyFrames"][0]["interpolation"] =
                interpolation;
            serde_json::from_value::<AnimationGraphSnapshot>(value).unwrap()
        };
        for (interpolation, bounce) in [
            (json!({"type":"spring","strength":0.6}), 0.0),
            (json!({"type":"bouncy","strength":0.25}), 0.37 + 0.40 * 0.25 - 0.13 * 0.25 * 0.25),
            (json!({"type":"spring","strength":1.5}), 0.0),
            (json!({"type":"bouncy","strength":-0.1}), 0.37),
            (json!({"type":"bouncy","strength":1.5}), 0.37 + 0.40 - 0.13),
        ] {
            let graph = spring(interpolation);
            assert_eq!(validate_authored_animation_graph_snapshot(&graph).err().map(|e| e.code), None);
            let output = build_animation_graph_runtime_objects(&graph,
                &HashMap::from([("object.alpha".to_string(), 42)])).unwrap();
            let curve = output.objects.iter().find(|object| object.type_key == TYPE_SPRING_INTERPOLATOR).unwrap();
            assert_eq!(curve.properties, vec![runtime_double(PROP_SPRING_BOUNCE, bounce)]);
        }
    }

    #[test]
    fn builds_publish_runtime_objects_for_linear_animation_keyframe_families() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["linearAnimations"][0]["name"] = json!("Alpha");
        value["linearAnimations"][0]["speed"] = json!(-1);
        value["linearAnimations"][0]["loopValue"] = json!(2);
        value["linearAnimations"][0]["enableWorkArea"] = json!(true);
        value["linearAnimations"][0]["workStart"] = json!(12);
        value["linearAnimations"][0]["workEnd"] = json!(72);
        value["linearAnimations"][0]["quantize"] = json!(true);
        value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"] = json!([
            {
                "id": "keyed.property.number",
                "propertyKey": 13,
                "valueType": "number",
                "mixBehavior": "interpolate",
                "keyFrames": [
                    {
                        "id": "keyframe.number.0",
                        "frame": 0,
                        "valueType": "number",
                        "value": 0,
                        "interpolation": { "type": "hold" }
                    },
                    {
                        "id": "keyframe.number.1",
                        "frame": 60,
                        "valueType": "number",
                        "value": 100,
                        "interpolation": { "type": "cubic", "x1": 0.42, "y1": 0, "x2": 0.58, "y2": 1 }
                    }
                ]
            },
            {
                "id": "keyed.property.color",
                "propertyKey": 37,
                "valueType": "color",
                "mixBehavior": "interpolate",
                "keyFrames": [{
                    "id": "keyframe.color.0",
                    "frame": 0,
                    "valueType": "color",
                    "value": 4278255360u64
                }]
            },
            {
                "id": "keyed.property.bool",
                "propertyKey": 94,
                "valueType": "boolean",
                "mixBehavior": "discrete",
                "keyFrames": [{
                    "id": "keyframe.bool.0",
                    "frame": 0,
                    "valueType": "boolean",
                    "value": true
                }]
            },
            {
                "id": "keyed.property.uint",
                "propertyKey": 59,
                "valueType": "uint",
                "mixBehavior": "discrete",
                "keyFrames": [{
                    "id": "keyframe.uint.0",
                    "frame": 0,
                    "valueType": "uint",
                    "value": 2
                }]
            },
            {
                "id": "keyed.property.id",
                "propertyKey": 5,
                "valueType": "id",
                "mixBehavior": "discrete",
                "keyFrames": [{
                    "id": "keyframe.id.0",
                    "frame": 0,
                    "valueType": "id",
                    "value": 1
                }]
            },
            {
                "id": "keyed.property.string",
                "propertyKey": 268,
                "valueType": "string",
                "mixBehavior": "forceFullMix",
                "keyFrames": [{
                    "id": "keyframe.string.0",
                    "frame": 0,
                    "valueType": "string",
                    "value": "Hello"
                }]
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.linear_animation_count, 1);
        assert_eq!(output.report.keyed_object_count, 1);
        assert_eq!(output.report.keyed_property_count, 6);
        assert_eq!(output.report.key_frame_count, 7);
        assert_eq!(output.report.cubic_interpolator_count, 1);
        assert_eq!(
            output
                .report
                .object_ids_by_object_key
                .get("object.alpha")
                .copied(),
            Some(42)
        );
        let linear_animation = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_LINEAR_ANIMATION)
            .expect("linear animation object");
        assert!(linear_animation
            .properties
            .contains(&runtime_double(PROP_LINEAR_SPEED, -1.0)));
        assert!(linear_animation
            .properties
            .contains(&runtime_uint(PROP_LINEAR_LOOP_VALUE, 2)));
        assert!(linear_animation
            .properties
            .contains(&runtime_uint(PROP_LINEAR_WORK_START, 12)));
        assert!(linear_animation
            .properties
            .contains(&runtime_uint(PROP_LINEAR_WORK_END, 72)));
        assert!(linear_animation
            .properties
            .contains(&runtime_bool(PROP_LINEAR_ENABLE_WORK_AREA, true)));
        assert!(linear_animation
            .properties
            .contains(&runtime_bool(PROP_LINEAR_QUANTIZE, true)));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_DOUBLE));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_COLOR));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_BOOL));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_UINT));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_ID));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_KEYFRAME_STRING));
        let hold_frame = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/keyFrame/keyframe.number.0"))
            .expect("hold keyframe");
        assert!(hold_frame
            .properties
            .contains(&runtime_uint(PROP_KEYFRAME_INTERPOLATION_TYPE, 0)));
        let cubic_frame = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/keyFrame/keyframe.number.1"))
            .expect("cubic keyframe");
        assert!(cubic_frame
            .properties
            .contains(&runtime_uint(PROP_KEYFRAME_INTERPOLATION_TYPE, 2)));
        assert!(cubic_frame
            .properties
            .iter()
            .any(|property| property.key == PROP_KEYFRAME_INTERPOLATOR_ID));
    }

    /// A callback key is the engine's `KeyFrameCallback` (type 171): its
    /// frame alone, no value and no interpolation, as upstream's
    /// `keyframe_callback.json` extends `keyframe.json`, which holds only
    /// `frame`. A callback key that names a curve is refused.
    #[test]
    fn publishes_a_callback_key_as_its_frame_alone() {
        let callback = |interpolation: Value| {
            let mut value = valid_graph();
            value["dataBinds"] = json!([]);
            value["linearAnimations"][0]["keyedObjects"][0]["keyedProperties"] = json!([{
                "id": "keyed.property.trigger",
                "propertyKey": 395,
                "valueType": "callback",
                "mixBehavior": "discrete",
                "keyFrames": [{
                    "id": "keyframe.trigger.0",
                    "frame": 450,
                    "valueType": "callback",
                    "value": null,
                    "interpolation": interpolation
                }]
            }]);
            serde_json::from_value::<AnimationGraphSnapshot>(value).expect("valid graph should parse")
        };
        let graph = callback(Value::Null);
        assert_eq!(validate_authored_animation_graph_snapshot(&graph).err().map(|e| e.code), None);
        let output = build_animation_graph_runtime_objects(&graph, &HashMap::from([("object.alpha".to_string(), 42)])).expect("animation graph should lower");
        let frames: Vec<_> = output.objects.iter().filter(|object| object.object_key.ends_with("/keyFrame/keyframe.trigger.0")).collect();
        let [frame] = frames[..] else { panic!("one callback key: {frames:?}") };
        assert_eq!(frame.type_key, TYPE_KEYFRAME_CALLBACK);
        assert_eq!(frame.properties, vec![runtime_uint(PROP_KEYFRAME_FRAME, 450)]);
        let linear = callback(json!({ "type": "linear" }));
        assert_eq!(validate_authored_animation_graph_snapshot(&linear).err().map(|e| e.code), Some("animation.keyframe.invalid_interpolation".to_owned()));
    }

    #[test]
    fn builds_publish_runtime_objects_for_native_view_model_contract() {
        let mut value = valid_graph();
        value["viewModels"] = json!([
            {
                "id": "vm.nuxie.runtime",
                "name": "Nuxie Runtime",
                "viewModelPathId": 100,
                "properties": {
                    "safeArea": {
                        "type": "object",
                        "propertyId": 10,
                        "schema": {
                            "top": { "type": "number", "propertyId": 11, "defaultValue": 0 },
                            "bottom": { "type": "number", "propertyId": 12, "defaultValue": 0 }
                        }
                    },
                    "paywall": {
                        "type": "object",
                        "propertyId": 20,
                        "schema": {
                            "products": {
                                "type": "list",
                                "propertyId": 21,
                                "itemType": { "type": "viewModel", "viewModelId": "vm.nuxie.paywall.product" }
                            },
                            "selectedProductId": { "type": "string", "propertyId": 22, "defaultValue": "" },
                            "selectedIndex": { "type": "number", "propertyId": 23, "defaultValue": 0 }
                        }
                    },
                    "response": {
                        "type": "object",
                        "propertyId": 30,
                        "schema": {
                            "schemaId": { "type": "string", "propertyId": 31, "defaultValue": "" },
                            "submitted": { "type": "boolean", "propertyId": 32, "defaultValue": false },
                            "values": {
                                "type": "object",
                                "propertyId": 33,
                                "schema": {
                                    "email": { "type": "string", "propertyId": 34, "defaultValue": "" },
                                    "seats": { "type": "number", "propertyId": 35, "defaultValue": 0 }
                                }
                            }
                        }
                    },
                    "submit": { "type": "trigger", "propertyId": 40 }
                }
            },
            {
                "id": "vm.nuxie.paywall.product",
                "name": "Paywall Product",
                "properties": {
                    "productId": { "type": "string", "propertyId": 1, "defaultValue": "" },
                    "price": { "type": "string", "propertyId": 2, "defaultValue": "" },
                    "listIndex": { "type": "list_index", "propertyId": 3, "defaultValue": 0 }
                }
            }
        ]);
        value["viewModelInstances"] = json!([
            {
                "viewModelId": "vm.nuxie.paywall.product",
                "instanceId": "vmi.product.annual",
                "name": "Annual",
                "values": {
                    "productId": "annual",
                    "price": "$39.99",
                    "listIndex": 0
                }
            },
            {
                "viewModelId": "vm.nuxie.runtime",
                "instanceId": "vmi.runtime.screen1",
                "name": "Screen Runtime",
                "values": {
                    "safeArea": { "top": 47, "bottom": 34 },
                    "paywall": {
                        "products": [{ "vmInstanceId": "vmi.product.annual" }],
                        "selectedProductId": "annual",
                        "selectedIndex": 0
                    },
                    "response": {
                        "schemaId": "signup",
                        "submitted": false,
                        "values": { "email": "", "seats": 1 }
                    },
                    "submit": 0
                }
            }
        ]);
        value["dataBinds"] = json!([{
            "id": "bind.safeAreaTop",
            "source": { "viewModelPathIds": [100, 10], "propertyId": 11 },
            "target": { "kind": "transitionDuration", "transitionId": "transition.entry" },
            "direction": "toTarget"
        }]);
        value["stateMachines"][0]["inputs"] =
            json!([{ "id": "input.submit", "name": "Submit", "type": "trigger" }]);
        value["stateMachines"][0]["listeners"] = json!([{
            "id": "listener.submit",
            "targetObjectKey": "object.alpha",
            "listenerType": "viewModel",
            "source": { "viewModelPathIds": [100], "propertyId": 40 },
            "actions": [
                { "id": "action.submit", "type": "triggerChange", "inputId": "input.submit" }
            ]
        }]);

        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("runtime VM graph should parse");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("runtime VM graph should lower");

        assert_eq!(output.report.view_model_count, 6);
        assert!(output.report.view_model_property_count >= 17);
        assert_eq!(output.report.view_model_instance_count, 6);
        assert!(output.report.view_model_instance_value_count >= 18);
        assert_eq!(output.report.data_bind_count, 1);
        assert_eq!(output.report.state_machine_listener_count, 1);
        assert_eq!(output.report.listener_action_count, 1);

        let object_keys = output
            .report
            .object_ids_by_object_key
            .keys()
            .cloned()
            .collect::<HashSet<_>>();
        for key in [
            "viewModel/vm.nuxie.runtime",
            "viewModel/vm.nuxie.runtime/property/safeArea",
            "viewModel/vm.nuxie.runtime::safeArea",
            "viewModel/vm.nuxie.runtime::safeArea/property/top",
            "viewModel/vm.nuxie.runtime/property/paywall",
            "viewModel/vm.nuxie.runtime::paywall/property/products",
            "viewModel/vm.nuxie.runtime/property/response",
            "viewModel/vm.nuxie.runtime::response/property/values",
            "viewModel/vm.nuxie.runtime/property/submit",
            "viewModel/vm.nuxie.paywall.product/property/listIndex",
            "viewModelInstance/vmi.runtime.screen1",
            "viewModelInstance/vmi.runtime.screen1::safeArea",
            "viewModelInstance/vmi.runtime.screen1::paywall",
            "viewModelInstance/vmi.runtime.screen1::paywall/value/products/item/0",
            "viewModelInstance/vmi.product.annual",
        ] {
            assert!(object_keys.contains(key), "missing native VM object {key}");
        }

        let transition_bind = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/dataBind/duration"))
            .expect("transition data bind object");
        assert!(transition_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 0, 0]),
        )));

        let listener = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_STATE_MACHINE_LISTENER_SINGLE)
            .expect("view model listener object");
        assert!(listener.properties.contains(&runtime_bytes(
            PROP_STATE_MACHINE_LISTENER_VIEW_MODEL_PATH_IDS,
            encoded_runtime_path(&[0, 3]),
        )));
    }

    #[test]
    fn builds_publish_runtime_objects_for_state_machine_layers_transitions_and_conditions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["name"] = json!("Main Machine");
        value["stateMachines"][0]["inputs"] = json!([
            { "id": "input.progress", "name": "progress", "type": "number", "defaultValue": 0.25 },
            { "id": "input.enabled", "name": "enabled", "type": "boolean", "defaultValue": true },
            { "id": "input.go", "name": "go", "type": "trigger" }
        ]);
        value["stateMachines"][0]["layers"][0]["name"] = json!("Base Layer");
        value["stateMachines"][0]["layers"][0]["states"][3]["speed"] = json!(2);
        value["stateMachines"][0]["layers"][0]["states"][3]["random"] = json!(true);
        value["stateMachines"][0]["layers"][0]["transitions"] = json!([
            {
                "id": "transition.entry",
                "fromStateId": "state.entry",
                "toStateId": "state.animation",
                "conditions": [{ "kind": "input", "inputId": "input.go", "comparator": "fired" }]
            },
            {
                "id": "transition.exit",
                "fromStateId": "state.animation",
                "toStateId": "state.exit",
                "mix": 250,
                "exitTime": 0.5,
                "exitTimeMode": "normalized",
                "randomWeight": 3,
                "enableEarlyExit": true,
                "pauseOnExit": true,
                "conditions": [
                    { "kind": "input", "inputId": "input.progress", "comparator": "gt", "value": 0.5 },
                    { "kind": "input", "inputId": "input.enabled", "comparator": "eq", "value": false }
                ]
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.state_machine_count, 1);
        assert_eq!(output.report.state_machine_input_count, 3);
        assert_eq!(output.report.state_machine_layer_count, 1);
        assert_eq!(output.report.layer_state_count, 4);
        assert_eq!(output.report.state_transition_count, 2);
        assert_eq!(output.report.transition_condition_count, 3);
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_STATE_MACHINE));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_STATE_MACHINE_LAYER));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_ANIMATION_STATE));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_STATE_TRANSITION));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_TRANSITION_NUMBER_CONDITION));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_TRANSITION_BOOL_CONDITION));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_TRANSITION_TRIGGER_CONDITION));

        let animation_state = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_ANIMATION_STATE)
            .expect("animation state object");
        assert!(animation_state
            .properties
            .contains(&runtime_uint(PROP_ANIMATION_STATE_ANIMATION_ID, 0)));
        assert!(animation_state
            .properties
            .contains(&runtime_uint(PROP_LAYER_STATE_FLAGS, 1)));

        let exit_transition = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/transition/transition.exit"))
            .expect("exit transition object");
        assert!(exit_transition
            .properties
            .contains(&runtime_uint(PROP_STATE_TRANSITION_STATE_TO_ID, 2)));
        assert!(exit_transition
            .properties
            .contains(&runtime_uint(PROP_STATE_TRANSITION_FLAGS, 60)));
        assert!(exit_transition
            .properties
            .contains(&runtime_uint(PROP_STATE_TRANSITION_EXIT_TIME, 50)));
    }

    /// G1 (UNIV-5820): a hold in the graph validates as the runtime reads
    /// one and is emitted as StateTransition's `isHold`, the key the
    /// runtime's schema names (SCHEMA:9131-9168), set true. A hold to
    /// another state fails `animation.transition.invalid_hold` at the
    /// transition's path. A graph without one serializes no `hold` and its
    /// transitions carry no `isHold`.
    #[test]
    fn a_graph_hold_validates_and_emits_is_hold() {
        let is_hold = nux_schema::generated::DEFINITIONS
            .iter()
            .find(|definition| definition.name == "StateTransition")
            .and_then(|definition| definition.properties.iter().find(|property| property.name == "isHold"))
            .map(|property| property.key.int)
            .expect("the runtime's StateTransition carries isHold");
        assert!(nux_schema::object_supports_property(TYPE_STATE_TRANSITION, is_hold));
        let graph_with = |transition: Value| {
            let mut value = valid_graph();
            value["dataBinds"] = json!([]);
            value["stateMachines"][0]["layers"][0]["transitions"] = json!([
                { "id": "transition.entry", "fromStateId": "state.entry", "toStateId": "state.animation" },
                transition
            ]);
            value
        };
        let condition = json!([{ "kind": "input", "inputId": "input.progress", "comparator": "gt", "value": 0.5 }]);
        let objects = |graph: &AnimationGraphSnapshot| {
            build_animation_graph_runtime_objects(graph, &HashMap::from([("object.alpha".to_string(), 42)]))
                .expect("the graph lowers")
                .objects
        };

        // The positive control: a graph without a hold.
        let plain: AnimationGraphSnapshot = serde_json::from_value(graph_with(json!({
            "id": "transition.under-test", "fromStateId": "state.animation", "toStateId": "state.exit",
            "conditions": condition
        })))
        .expect("a graph without a hold parses");
        let serialized = serde_json::to_value(&plain).unwrap();
        for transition in serialized["stateMachines"][0]["layers"][0]["transitions"].as_array().unwrap() {
            assert_eq!(transition.get("hold"), None, "a graph without a hold serializes none: {transition}");
        }
        for object in objects(&plain).iter().filter(|object| object.type_key == TYPE_STATE_TRANSITION) {
            assert!(
                object.properties.iter().all(|property| property.key != is_hold),
                "a transition that is not a hold carries no isHold: {object:?}"
            );
        }

        let held: AnimationGraphSnapshot = serde_json::from_value(graph_with(json!({
            "id": "transition.under-test", "fromStateId": "state.animation", "toStateId": "state.animation",
            "conditions": condition, "hold": true
        })))
        .expect("a graph with a hold parses");
        let emitted = objects(&held);
        let hold = emitted
            .iter()
            .find(|object| object.object_key.ends_with("/transition/transition.under-test"))
            .expect("the hold's transition object");
        assert_eq!(hold.type_key, TYPE_STATE_TRANSITION);
        assert!(
            hold.properties.contains(&RuntimeGraphPropertySpec {
                key: is_hold,
                value: RuntimeGraphPropertyValueSpec::Bool(true),
            }),
            "the hold carries isHold true: {hold:?}"
        );
        let entry = emitted
            .iter()
            .find(|object| object.object_key.ends_with("/transition/transition.entry"))
            .expect("the entry transition object");
        assert!(entry.properties.iter().all(|property| property.key != is_hold));

        let elsewhere: AnimationGraphSnapshot = serde_json::from_value(graph_with(json!({
            "id": "transition.under-test", "fromStateId": "state.animation", "toStateId": "state.exit",
            "conditions": condition, "hold": true
        })))
        .expect("a graph with a hold to another state parses");
        let error = validate_animation_graph_snapshot(&elsewhere)
            .expect_err("a hold to another state is refused");
        assert_eq!(error.code, "animation.transition.invalid_hold");
        assert_eq!(error.path, "$.stateMachines[0].layers[0].transitions[1]");
    }

    #[test]
    fn builds_publish_runtime_objects_for_bindable_transition_conditions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["viewModels"][0]["properties"] = json!({
            "progress": { "type": "number", "propertyId": 2, "defaultValue": 0 },
            "enabled": { "type": "boolean", "propertyId": 3, "defaultValue": true },
            "label": { "type": "string", "propertyId": 4, "defaultValue": "idle" },
            "tint": { "type": "color", "propertyId": 5, "defaultValue": 4278255360u32 },
            "variant": { "type": "enum", "propertyId": 6, "enumValues": ["primary", "secondary"], "defaultValue": "primary" },
            "go": { "type": "trigger", "propertyId": 7 }
        });
        value["stateMachines"][0]["layers"][0]["transitions"][0]["conditions"] = json!([
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 2 },
                "comparator": "gte",
                "value": 0.5
            },
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 3 },
                "comparator": "neq",
                "value": false
            },
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 4 },
                "comparator": "eq",
                "value": "ready"
            },
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 5 },
                "comparator": "eq",
                "value": 4278255360u32
            },
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 6 },
                "comparator": "eq",
                "value": "secondary"
            },
            {
                "kind": "bindableProperty",
                "ref": { "viewModelPathIds": [1], "propertyId": 7 },
                "comparator": "fired"
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.transition_condition_count, 6);
        assert_eq!(output.report.bindable_property_count, 6);
        assert_eq!(output.report.data_bind_count, 6);
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_TRANSITION_VIEW_MODEL_CONDITION)
                .count(),
            6
        );
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| {
                    object.type_key == TYPE_TRANSITION_PROPERTY_VIEW_MODEL_COMPARATOR
                })
                .count(),
            6
        );

        let first_condition = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/condition/0000"))
            .expect("first bindable condition");
        assert!(first_condition
            .properties
            .contains(&runtime_uint(PROP_TRANSITION_VIEW_MODEL_OP_VALUE, 3)));

        let number_value = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/condition/0000/comparator/right")
            })
            .expect("number value comparator");
        assert_eq!(
            number_value.type_key,
            TYPE_TRANSITION_VALUE_NUMBER_COMPARATOR
        );
        assert!(number_value
            .properties
            .contains(&runtime_double(PROP_TRANSITION_VALUE_NUMBER_VALUE, 0.5)));

        let boolean_value = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/condition/0001/comparator/right")
            })
            .expect("boolean value comparator");
        assert_eq!(
            boolean_value.type_key,
            TYPE_TRANSITION_VALUE_BOOLEAN_COMPARATOR
        );
        assert!(boolean_value
            .properties
            .contains(&runtime_bool(PROP_TRANSITION_VALUE_BOOLEAN_VALUE, false)));

        let enum_value = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/condition/0004/comparator/right")
            })
            .expect("enum value comparator");
        assert_eq!(enum_value.type_key, TYPE_TRANSITION_VALUE_ENUM_COMPARATOR);
        assert!(enum_value
            .properties
            .contains(&runtime_uint(PROP_TRANSITION_VALUE_ENUM_VALUE, 1)));

        let trigger_data_bind = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/condition/0005/dataBind/source")
            })
            .expect("trigger data bind");
        assert!(trigger_data_bind.properties.contains(&runtime_uint(
            PROP_DATA_BIND_PROPERTY_KEY,
            u32::from(PROP_BINDABLE_PROPERTY_INTEGER_VALUE),
        )));
        assert!(trigger_data_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 5]),
        )));

        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_STRING));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_BOOLEAN));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_NUMBER));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_ENUM));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_COLOR));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BINDABLE_PROPERTY_TRIGGER));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_TRANSITION_VALUE_TRIGGER_COMPARATOR));
        crate::compile_runtime_graph_bundle(&crate::RuntimeGraphCompileSpec {
            objects: output.objects.clone(),
            ..Default::default()
        })
        .expect("bindable transition condition objects should compile");
    }

    #[test]
    fn builds_publish_runtime_objects_for_state_machine_listener_write_actions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["inputs"] = json!([
            { "id": "input.go", "name": "go", "type": "trigger" },
            { "id": "input.enabled", "name": "enabled", "type": "boolean", "defaultValue": false },
            { "id": "input.progress", "name": "progress", "type": "number", "defaultValue": 0 }
        ]);
        value["stateMachines"][0]["listeners"] = json!([
            {
                "id": "listener.click",
                "name": "On Click",
                "targetObjectKey": "object.alpha",
                "listenerType": "click",
                "actions": [
                    { "id": "action.go", "type": "triggerChange", "inputId": "input.go" },
                    { "id": "action.enabled", "type": "boolChange", "inputId": "input.enabled", "value": "toggle" },
                    { "id": "action.progress", "type": "numberChange", "inputId": "input.progress", "value": 0.75 },
                    { "id": "action.done", "type": "fireEvent", "eventObjectKey": "event.done" }
                ]
            },
            {
                "id": "listener.event",
                "targetObjectKey": "object.alpha",
                "listenerType": "event",
                "eventObjectKey": "event.done",
                "actions": []
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([
                ("object.alpha".to_string(), 42),
                ("event.done".to_string(), 99),
            ]),
        )
        .expect("listener graph should lower");

        assert_eq!(output.report.state_machine_listener_count, 2);
        assert_eq!(output.report.listener_action_count, 4);
        let listener = output
            .objects
            .iter()
            .find(|object| {
                object.type_key == TYPE_STATE_MACHINE_LISTENER_SINGLE
                    && object
                        .properties
                        .contains(&runtime_uint(PROP_LISTENER_TYPE_VALUE, 6))
            })
            .expect("click listener object");
        assert!(listener
            .properties
            .contains(&runtime_uint(PROP_LISTENER_TARGET_ID, 42)));
        assert!(listener
            .properties
            .contains(&runtime_uint(PROP_LISTENER_TYPE_VALUE, 6)));
        let event_listener = output
            .objects
            .iter()
            .find(|object| {
                object.type_key == TYPE_STATE_MACHINE_LISTENER_SINGLE
                    && object
                        .properties
                        .contains(&runtime_uint(PROP_LISTENER_TYPE_VALUE, 5))
            })
            .expect("event listener object");
        assert!(event_listener
            .properties
            .contains(&runtime_uint(PROP_STATE_MACHINE_LISTENER_EVENT_ID, 99)));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_LISTENER_TRIGGER_CHANGE));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_LISTENER_NUMBER_CHANGE));

        let bool_action = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_LISTENER_BOOL_CHANGE)
            .expect("bool listener action");
        assert!(bool_action
            .properties
            .contains(&runtime_uint(PROP_LISTENER_INPUT_ID, 1)));
        assert!(bool_action
            .properties
            .contains(&runtime_uint(PROP_LISTENER_BOOL_VALUE, 2)));

        let fire_event = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_LISTENER_FIRE_EVENT)
            .expect("fire event action");
        assert!(fire_event
            .properties
            .contains(&runtime_uint(PROP_LISTENER_FIRE_EVENT_ID, 99)));
    }

    #[test]
    fn builds_publish_runtime_objects_for_scripted_listener_actions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["listeners"] = json!([{
            "id": "listener.press",
            "targetObjectKey": "object.alpha",
            "listenerType": "up",
            "actions": [
                { "id": "action.script", "type": "scriptedAction", "scriptAssetId": 12345 }
            ]
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("scripted listener action graph should lower");

        assert_eq!(output.report.listener_action_count, 1);
        let scripted_action = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_SCRIPTED_LISTENER_ACTION)
            .expect("scripted listener action object");
        assert!(scripted_action
            .properties
            .contains(&runtime_uint(PROP_SCRIPTED_LISTENER_SCRIPT_ASSET_ID, 12345)));
        assert!(scripted_action.dependencies.iter().any(|dependency| {
            dependency.reason == DependencyReason::ImportContext
                && dependency.target_key.contains("listener.press")
        }));

        // The compile remaps the stable script-asset reference to the
        // asset's ordinal index in the encoded stream (the runtime resolves
        // FileAssetReferencer.assetId as an index), so compiling requires
        // the referenced ScriptAsset to exist.
        let mut objects = output.objects.clone();
        objects.push(crate::RuntimeGraphObjectSpec {
            object_key: "script_asset".to_string(),
            stable_sort_key: "0000_script_asset".to_string(),
            type_key: 529,
            properties: vec![
                crate::RuntimeGraphPropertySpec {
                    key: 203,
                    value: crate::RuntimeGraphPropertyValueSpec::String("script".to_string()),
                },
                crate::RuntimeGraphPropertySpec {
                    key: 204,
                    value: crate::RuntimeGraphPropertyValueSpec::Uint(12345),
                },
            ],
            dependencies: vec![],
        });
        crate::compile_runtime_graph_bundle(&crate::RuntimeGraphCompileSpec {
            objects,
            ..Default::default()
        })
        .expect("scripted listener action objects should compile");

        // Without the referenced ScriptAsset the compile must fail loudly —
        // the runtime silently skips out-of-range asset references.
        let error = crate::compile_runtime_graph_bundle(&crate::RuntimeGraphCompileSpec {
            objects: output.objects.clone(),
            ..Default::default()
        })
        .expect_err("dangling script asset reference should fail compile");
        assert!(matches!(
            error,
            crate::RuntimeGraphCompileError::UnresolvedScriptAssetReference {
                script_asset_id: 12345,
                ..
            }
        ));
    }

    #[test]
    fn rejects_scripted_listener_action_without_asset_id() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["listeners"] = json!([{
            "id": "listener.press",
            "targetObjectKey": "object.alpha",
            "listenerType": "up",
            "actions": [
                { "id": "action.script", "type": "scriptedAction", "scriptAssetId": 0 }
            ]
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let error = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect_err("zero script asset id should be rejected");
        assert_eq!(error.code, "animation.schema.invalid_reference");
    }

    #[test]
    fn builds_publish_runtime_objects_for_view_model_listeners() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["viewModels"][0]["properties"]["selected"] =
            json!({ "type": "boolean", "propertyId": 4, "defaultValue": false });
        value["stateMachines"][0]["inputs"] = json!([
            { "id": "input.go", "name": "go", "type": "trigger" }
        ]);
        value["stateMachines"][0]["listeners"] = json!([{
            "id": "listener.selected",
            "targetObjectKey": "object.alpha",
            "listenerType": "viewModel",
            "source": { "viewModelPathIds": [1], "propertyId": 4 },
            "actions": [
                { "id": "action.go", "type": "triggerChange", "inputId": "input.go" }
            ]
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("view model listener graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("view model listener should publish");

        let listener = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_STATE_MACHINE_LISTENER_SINGLE)
            .expect("view model listener object");
        assert!(listener
            .properties
            .contains(&runtime_uint(PROP_LISTENER_TYPE_VALUE, 11)));
        assert!(listener.properties.contains(&runtime_bytes(
            PROP_STATE_MACHINE_LISTENER_VIEW_MODEL_PATH_IDS,
            encoded_runtime_path(&[0, 1]),
        )));
    }

    #[test]
    fn builds_publish_runtime_objects_for_listener_view_model_change_actions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["viewModels"][0]["properties"] = json!({
            "progress": { "type": "number", "propertyId": 2, "defaultValue": 0 },
            "enabled": { "type": "boolean", "propertyId": 3, "defaultValue": false },
            "label": { "type": "string", "propertyId": 4, "defaultValue": "idle" },
            "tint": { "type": "color", "propertyId": 5, "defaultValue": 4278255360u32 },
            "variant": { "type": "enum", "propertyId": 6, "enumValues": ["primary", "secondary"], "defaultValue": "primary" },
            "go": { "type": "trigger", "propertyId": 7 },
            "disabled": { "type": "boolean", "propertyId": 8, "defaultValue": false }
        });
        value["converters"] = json!({
            "generated.nuxieComponentPress.button.disabled.not": {
                "stages": [{ "kind": "booleanNegate" }]
            }
        });
        value["stateMachines"][0]["inputs"] = json!([]);
        value["stateMachines"][0]["listeners"] = json!([{
            "id": "listener.click",
            "targetObjectKey": "object.alpha",
            "listenerType": "click",
            "actions": [
                { "id": "action.progress", "type": "viewModelChange", "ref": { "viewModelPathIds": [1], "propertyId": 2 }, "value": 0.75 },
                {
                    "id": "action.enabled", "type": "viewModelChange",
                    "ref": { "viewModelPathIds": [1], "propertyId": 3 }, "value": true,
                    "guardRef": { "viewModelPathIds": [1], "propertyId": 8 },
                    "guardConverterId": "generated.nuxieComponentPress.button.disabled.not"
                },
                { "id": "action.label", "type": "viewModelChange", "ref": { "viewModelPathIds": [1], "propertyId": 4 }, "value": "ready" },
                { "id": "action.tint", "type": "viewModelChange", "ref": { "viewModelPathIds": [1], "propertyId": 5 }, "value": 4278255360u32 },
                { "id": "action.variant", "type": "viewModelChange", "ref": { "viewModelPathIds": [1], "propertyId": 6 }, "value": "secondary" },
                { "id": "action.go", "type": "viewModelChange", "ref": { "viewModelPathIds": [1], "propertyId": 7 } }
            ]
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("listener ViewModel write graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("listener ViewModel writes should publish");

        assert_eq!(output.report.listener_action_count, 6);
        assert_eq!(output.report.bindable_property_count, 6);
        assert_eq!(output.report.data_bind_count, 7);
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_LISTENER_VIEW_MODEL_CHANGE)
                .count(),
            6
        );

        let number_bindable = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/action/action.progress/bindableProperty/value")
            })
            .expect("number bindable action value");
        assert_eq!(number_bindable.type_key, TYPE_BINDABLE_PROPERTY_NUMBER);
        assert!(number_bindable
            .properties
            .contains(&runtime_double(PROP_BINDABLE_PROPERTY_NUMBER_VALUE, 0.75)));

        let enum_bindable = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/action/action.variant/bindableProperty/value")
            })
            .expect("enum bindable action value");
        assert_eq!(enum_bindable.type_key, TYPE_BINDABLE_PROPERTY_ENUM);
        assert!(enum_bindable
            .properties
            .contains(&runtime_uint(PROP_BINDABLE_PROPERTY_ENUM_VALUE, 1)));

        let trigger_bind = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/action/action.go/dataBind/source")
            })
            .expect("trigger listener data bind");
        assert!(trigger_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_FLAGS, 1)));
        assert!(trigger_bind.properties.contains(&runtime_uint(
            PROP_DATA_BIND_PROPERTY_KEY,
            u32::from(PROP_BINDABLE_PROPERTY_INTEGER_VALUE),
        )));
        assert!(trigger_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 5]),
        )));

        let boolean_not = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_DATA_CONVERTER_BOOLEAN_NEGATE)
            .expect("generated disabled guard BooleanNot converter");
        assert!(boolean_not.properties.is_empty());
        let guard_bind = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/action/action.enabled/dataBind/guard")
            })
            .expect("disabled guard data bind");
        assert_eq!(guard_bind.type_key, TYPE_DATA_BIND_CONTEXT);
        assert!(guard_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_FLAGS, 0)));
        assert!(guard_bind.properties.contains(&runtime_uint(
            PROP_DATA_BIND_PROPERTY_KEY,
            u32::from(PROP_BINDABLE_PROPERTY_BOOLEAN_VALUE),
        )));
        assert!(guard_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_CONVERTER_ID, 0,)));
        assert!(guard_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 6]),
        )));
        let guarded_action = output
            .objects
            .iter()
            .find(|object| {
                object.type_key == TYPE_LISTENER_VIEW_MODEL_CHANGE
                    && object.object_key.ends_with("/action/action.enabled")
            })
            .expect("guarded listener action");
        assert!(guarded_action.dependencies.iter().any(|dependency| {
            dependency.target_key == guard_bind.object_key
                && dependency.reason == DependencyReason::ExplicitReference
        }));

        let mut compilable_objects = output.objects.clone();
        compilable_objects.push(RuntimeGraphObjectSpec {
            object_key: "backboard".to_string(),
            stable_sort_key: "000_backboard".to_string(),
            type_key: 23,
            properties: Vec::new(),
            dependencies: Vec::new(),
        });
        crate::compile_runtime_graph_bundle(&crate::RuntimeGraphCompileSpec {
            objects: compilable_objects,
            ..Default::default()
        })
        .expect("listener ViewModel change objects should compile");
    }

    #[test]
    fn builds_publish_runtime_objects_for_state_and_transition_fire_actions() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["events"] = json!([{
            "id": "event.ready",
            "name": "Ready"
        }]);
        value["viewModels"][0]["properties"]["go"] = json!({ "type": "trigger", "propertyId": 3 });
        value["stateMachines"][0]["layers"][0]["states"][3]["fireActions"] = json!([
            {
                "id": "fire.ready",
                "type": "fireEvent",
                "eventObjectKey": "event.ready",
                "occurs": "atStart"
            },
            {
                "id": "fire.go",
                "type": "fireTrigger",
                "ref": { "viewModelPathIds": [1], "propertyId": 3 },
                "occurs": "atEnd"
            }
        ]);
        value["stateMachines"][0]["layers"][0]["transitions"][0]["fireActions"] = json!([
            {
                "id": "fire.transition.ready",
                "type": "fireEvent",
                "eventObjectKey": "event.ready",
                "occurs": "atEnd"
            },
            {
                "id": "fire.transition.go",
                "type": "fireTrigger",
                "ref": { "viewModelPathIds": [1], "propertyId": 3 }
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("fire action graph should parse");

        validate_animation_graph_snapshot(&graph).expect("fire actions should validate");
        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("fire actions should publish");

        assert_eq!(output.report.state_fire_action_count, 4);
        let ready_event_id = *output
            .report
            .object_ids_by_object_key
            .get("event/event.ready")
            .expect("generated event object id");
        let fire_event = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_STATE_MACHINE_FIRE_EVENT)
            .expect("state fire event action");
        assert!(fire_event.properties.contains(&runtime_uint(
            PROP_STATE_MACHINE_FIRE_EVENT_ID,
            ready_event_id
        )));
        assert!(fire_event
            .properties
            .contains(&runtime_uint(PROP_STATE_MACHINE_FIRE_OCCURS_VALUE, 0)));

        let fire_trigger = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_STATE_MACHINE_FIRE_TRIGGER)
            .expect("state fire trigger action");
        assert!(fire_trigger
            .properties
            .contains(&runtime_uint(PROP_STATE_MACHINE_FIRE_OCCURS_VALUE, 1)));
        assert!(fire_trigger.properties.contains(&runtime_bytes(
            PROP_STATE_MACHINE_FIRE_TRIGGER_PATH_IDS,
            encoded_runtime_path(&[0, 1]),
        )));
        assert!(fire_trigger
            .dependencies
            .contains(&RuntimeGraphDependencySpec {
                target_key: "stateMachine/machine.alpha/layer/layer.alpha/state/state.animation"
                    .to_string(),
                reason: DependencyReason::ImportContext,
            }));
        assert!(output.objects.iter().any(|object| {
            object.type_key == TYPE_STATE_MACHINE_FIRE_EVENT
                && object.dependencies.contains(&RuntimeGraphDependencySpec {
                    target_key:
                        "stateMachine/machine.alpha/layer/layer.alpha/transition/transition.entry"
                            .to_string(),
                    reason: DependencyReason::ImportContext,
                })
                && object
                    .properties
                    .contains(&runtime_uint(PROP_STATE_MACHINE_FIRE_OCCURS_VALUE, 1))
        }));
    }

    #[test]
    fn rejects_state_fire_triggers_bound_to_non_trigger_properties() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        value["stateMachines"][0]["layers"][0]["states"][3]["fireActions"] = json!([{
            "id": "fire.bad",
            "type": "fireTrigger",
            "ref": { "viewModelPathIds": [1], "propertyId": 2 }
        }]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("state fire graph should parse");

        let error = validate_animation_graph_snapshot(&graph)
            .expect_err("state fire triggers require trigger properties");
        assert_eq!(error.code, "animation.databind.unsupported_source");
        assert_eq!(
            error.path,
            "$.stateMachines[0].layers[0].states[3].fireActions[0].ref"
        );
    }

    #[test]
    fn builds_publish_runtime_objects_for_blend_states_and_blend_animations() {
        let mut value = valid_graph();
        value["dataBinds"] = json!([]);
        let mut beta_animation = value["linearAnimations"][0].clone();
        beta_animation["id"] = json!("animation.beta");
        beta_animation["keyedObjects"][0]["id"] = json!("keyed.object.beta");
        beta_animation["keyedObjects"][0]["keyedProperties"][0]["id"] =
            json!("keyed.property.beta.x");
        beta_animation["keyedObjects"][0]["keyedProperties"][0]["keyFrames"][0]["id"] =
            json!("keyframe.beta.0");
        value["linearAnimations"]
            .as_array_mut()
            .expect("linearAnimations array")
            .push(beta_animation);
        value["stateMachines"][0]["inputs"] = json!([
            { "id": "input.progress", "name": "progress", "type": "number", "defaultValue": 25 },
            { "id": "input.weight", "name": "weight", "type": "number", "defaultValue": 50 }
        ]);
        value["stateMachines"][0]["layers"][0]["states"] = json!([
            { "id": "state.entry", "type": "entry" },
            { "id": "state.any", "type": "any" },
            { "id": "state.exit", "type": "exit" },
            {
                "id": "state.blend.1d.literal",
                "type": "blend1D",
                "value": { "kind": "literal", "value": 25 },
                "animations": [
                    { "id": "blend.1d.beta", "animationId": "animation.beta", "value": 100 },
                    { "id": "blend.1d.alpha", "animationId": "animation.alpha", "value": 0 }
                ]
            },
            {
                "id": "state.blend.direct",
                "type": "blendDirect",
                "animations": [
                    { "id": "blend.direct.alpha", "animationId": "animation.alpha", "mix": { "kind": "literal", "value": 50 } },
                    { "id": "blend.direct.beta", "animationId": "animation.beta", "mix": { "kind": "stateMachineInput", "inputId": "input.weight" } }
                ]
            }
        ]);
        value["stateMachines"][0]["layers"][0]["transitions"] = json!([
            { "id": "transition.entry", "fromStateId": "state.entry", "toStateId": "state.blend.1d.literal" },
            { "id": "transition.direct", "fromStateId": "state.blend.1d.literal", "toStateId": "state.blend.direct" }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.linear_animation_count, 2);
        assert_eq!(output.report.layer_state_count, 5);
        assert_eq!(output.report.blend_animation_count, 4);
        assert_eq!(output.report.state_machine_input_count, 3);
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BLEND_STATE_1D_INPUT));
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BLEND_STATE_DIRECT));
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_BLEND_ANIMATION_1D)
                .count(),
            2
        );
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_BLEND_ANIMATION_DIRECT)
                .count(),
            2
        );

        let blend_state = output
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_BLEND_STATE_1D_INPUT)
            .expect("1D blend state");
        assert!(blend_state
            .properties
            .contains(&runtime_uint(PROP_BLEND_STATE_1D_INPUT_ID, 2)));

        let direct_literal = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/blendAnimation/blend.direct.alpha")
            })
            .expect("direct literal blend animation");
        assert!(direct_literal
            .properties
            .contains(&runtime_uint(PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE, 1)));
        assert!(direct_literal
            .properties
            .contains(&runtime_double(PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE, 50.0)));

        let direct_input = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/blendAnimation/blend.direct.beta")
            })
            .expect("direct input blend animation");
        assert!(direct_input
            .properties
            .contains(&runtime_uint(PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE, 0)));
        assert!(direct_input
            .properties
            .contains(&runtime_uint(PROP_BLEND_ANIMATION_DIRECT_INPUT_ID, 1)));
    }

    #[test]
    fn builds_publish_runtime_objects_for_view_model_blend_and_transition_data_binds() {
        let mut value = valid_graph();
        value["stateMachines"][0]["inputs"] = json!([
            { "id": "input.progress", "name": "progress", "type": "number", "defaultValue": 0 }
        ]);
        value["stateMachines"][0]["layers"][0]["states"] = json!([
            { "id": "state.entry", "type": "entry" },
            { "id": "state.any", "type": "any" },
            { "id": "state.exit", "type": "exit" },
            {
                "id": "state.blend.1d",
                "type": "blend1D",
                "value": { "kind": "literal", "value": 25 },
                "animations": [
                    { "id": "blend.1d.alpha", "animationId": "animation.alpha", "value": 0 }
                ]
            },
            {
                "id": "state.blend.direct",
                "type": "blendDirect",
                "animations": [
                    { "id": "blend.direct.alpha", "animationId": "animation.alpha", "mix": { "kind": "literal", "value": 50 } }
                ]
            }
        ]);
        value["stateMachines"][0]["layers"][0]["transitions"] = json!([
            { "id": "transition.entry", "fromStateId": "state.entry", "toStateId": "state.blend.1d" },
            { "id": "transition.direct", "fromStateId": "state.blend.1d", "toStateId": "state.blend.direct", "mix": 250 }
        ]);
        value["dataBinds"] = json!([
            {
                "id": "bind.transition.duration",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "transitionDuration", "transitionId": "transition.direct" },
                "direction": "toTarget"
            },
            {
                "id": "bind.blend.value",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "blendValue", "stateId": "state.blend.1d" },
                "direction": "twoWay",
                "flags": { "sourceToTargetRunsFirst": true }
            },
            {
                "id": "bind.direct.mix",
                "source": { "viewModelPathIds": [1], "propertyId": 2 },
                "target": { "kind": "directBlendMix", "blendAnimationId": "blend.direct.alpha" },
                "direction": "toSource"
            }
        ]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.bindable_property_count, 2);
        assert_eq!(output.report.data_bind_count, 3);
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_DATA_BIND_CONTEXT)
                .count(),
            3
        );
        assert_eq!(
            output
                .objects
                .iter()
                .filter(|object| object.type_key == TYPE_BINDABLE_PROPERTY_NUMBER)
                .count(),
            2
        );

        let blend_state = output
            .objects
            .iter()
            .find(|object| object.object_key.ends_with("/state/state.blend.1d"))
            .expect("view-model blend state");
        assert_eq!(blend_state.type_key, TYPE_BLEND_STATE_1D_VIEW_MODEL);
        assert!(!blend_state
            .properties
            .iter()
            .any(|property| property.key == PROP_BLEND_STATE_1D_INPUT_ID));

        let blend_bindable = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/state/state.blend.1d/bindableProperty/value")
            })
            .expect("blend value bindable property");
        assert!(blend_bindable
            .properties
            .contains(&runtime_double(PROP_BINDABLE_PROPERTY_NUMBER_VALUE, 25.0)));

        let blend_data_bind = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/state/state.blend.1d/dataBind/value")
            })
            .expect("blend value data bind");
        assert!(blend_data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_PROPERTY_KEY, 636)));
        assert!(blend_data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_FLAGS, (1 << 1) | (1 << 3))));
        assert!(blend_data_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 0]),
        )));

        let direct_blend = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/blendAnimation/blend.direct.alpha")
            })
            .expect("direct blend animation");
        assert!(direct_blend
            .properties
            .contains(&runtime_uint(PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE, 2)));
        assert!(!direct_blend
            .properties
            .contains(&runtime_double(PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE, 50.0)));

        let direct_bindable = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/blendAnimation/blend.direct.alpha/bindableProperty/mix")
            })
            .expect("direct mix bindable property");
        assert!(direct_bindable
            .properties
            .contains(&runtime_double(PROP_BINDABLE_PROPERTY_NUMBER_VALUE, 50.0)));

        let transition_data_bind = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/transition/transition.direct/dataBind/duration")
            })
            .expect("transition duration data bind");
        assert!(transition_data_bind
            .properties
            .contains(&runtime_uint(PROP_DATA_BIND_PROPERTY_KEY, 158)));
        assert!(transition_data_bind.properties.contains(&runtime_bytes(
            PROP_DATA_BIND_CONTEXT_SOURCE_PATH_IDS,
            encoded_runtime_path(&[0, 0]),
        )));
    }

    #[test]
    fn builds_publish_runtime_objects_for_inline_bindable_blend_sources() {
        let mut value = valid_graph();
        value["stateMachines"][0]["layers"][0]["states"] = json!([
            { "id": "state.entry", "type": "entry" },
            { "id": "state.any", "type": "any" },
            { "id": "state.exit", "type": "exit" },
            {
                "id": "state.blend.1d",
                "type": "blend1D",
                "value": { "kind": "bindableProperty", "ref": { "viewModelPathIds": [1], "propertyId": 2 } },
                "animations": [
                    { "id": "blend.1d.alpha", "animationId": "animation.alpha", "value": 0 }
                ]
            },
            {
                "id": "state.blend.direct",
                "type": "blendDirect",
                "animations": [
                    { "id": "blend.direct.alpha", "animationId": "animation.alpha", "mix": { "kind": "bindableProperty", "ref": { "viewModelPathIds": [1], "propertyId": 2 } } }
                ]
            }
        ]);
        value["stateMachines"][0]["layers"][0]["transitions"] = json!([
            { "id": "transition.entry", "fromStateId": "state.entry", "toStateId": "state.blend.1d" },
            { "id": "transition.direct", "fromStateId": "state.blend.1d", "toStateId": "state.blend.direct" }
        ]);
        value["dataBinds"] = json!([]);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(value).expect("valid graph should parse");

        let output = build_animation_graph_runtime_objects(
            &graph,
            &HashMap::from([("object.alpha".to_string(), 42)]),
        )
        .expect("animation graph should lower");

        assert_eq!(output.report.bindable_property_count, 2);
        assert_eq!(output.report.data_bind_count, 2);
        assert!(output
            .objects
            .iter()
            .any(|object| object.type_key == TYPE_BLEND_STATE_1D_VIEW_MODEL));

        let direct_blend = output
            .objects
            .iter()
            .find(|object| {
                object
                    .object_key
                    .ends_with("/blendAnimation/blend.direct.alpha")
            })
            .expect("direct blend animation");
        assert!(direct_blend
            .properties
            .contains(&runtime_uint(PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE, 2)));
    }
}
