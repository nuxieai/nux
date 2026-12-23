//! Minimal command-mode animation graph builder, object IR, and topological sorter
//! for `primer-compile`.
//!
//! Extracted from the former `rive-compiler-core` crate, retaining only the
//! linear animation, state machine, interpolator, and dependency ordering surface
//! used to lower Primer `keyframes`, `animator`, `follow`, and presentation
//! transitions into command-mode records.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use nuxie_scene_compiler::animation_lowering::{StateKind as HoldStateKind, hold_problem};

use super::engine_keys::is_known_property_key;

const TYPE_KEYED_OBJECT: u16 = 25;
const TYPE_KEYED_PROPERTY: u16 = 26;
const TYPE_CUBIC_EASE_INTERPOLATOR: u16 = 28;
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
const TYPE_STATE_TRANSITION: u16 = 65;
const TYPE_TRANSITION_TRIGGER_CONDITION: u16 = 68;
const TYPE_TRANSITION_NUMBER_CONDITION: u16 = 70;
const TYPE_TRANSITION_BOOL_CONDITION: u16 = 71;
const TYPE_BLEND_STATE_DIRECT: u16 = 73;
const TYPE_BLEND_ANIMATION_1D: u16 = 75;
const TYPE_BLEND_STATE_1D_INPUT: u16 = 76;
const TYPE_BLEND_ANIMATION_DIRECT: u16 = 77;
const TYPE_KEYFRAME_BOOL: u16 = 84;
const TYPE_CUBIC_VALUE_INTERPOLATOR: u16 = 138;
const TYPE_KEYFRAME_STRING: u16 = 142;
const TYPE_STATE_MACHINE_FIRE_EVENT: u16 = 169;
const TYPE_KEYFRAME_CALLBACK: u16 = 171;
const TYPE_ELASTIC_INTERPOLATOR: u16 = 174;
const TYPE_KEYFRAME_UINT: u16 = 450;
const TYPE_SPRING_INTERPOLATOR: u16 = 60004;
const TYPE_KEYFRAME_HAPTIC: u16 = 60010;

const LINEAR_ANIMATION_IMPORT_SORT_SCOPE: &str = "zzzzz-animation";
const STATE_MACHINE_IMPORT_SORT_SCOPE: &str = "zzzzzz-state-machine";

const PROP_KEYED_OBJECT_OBJECT_ID: u16 = 51;
const PROP_KEYED_PROPERTY_PROPERTY_KEY: u16 = 53;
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
const PROP_STATE_TRANSITION_EXIT_TIME: u16 = 160;
const PROP_BLEND_ANIMATION_ANIMATION_ID: u16 = 165;
const PROP_BLEND_ANIMATION_1D_VALUE: u16 = 166;
const PROP_BLEND_STATE_1D_INPUT_ID: u16 = 167;
const PROP_BLEND_ANIMATION_DIRECT_INPUT_ID: u16 = 168;
const PROP_KEYFRAME_BOOL_VALUE: u16 = 181;
const PROP_KEYFRAME_STRING_VALUE: u16 = 280;
const PROP_ADVANCEABLE_STATE_SPEED: u16 = 292;
const PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE: u16 = 297;
const PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE: u16 = 298;
const PROP_LINEAR_QUANTIZE: u16 = 376;
const PROP_STATE_MACHINE_FIRE_EVENT_ID: u16 = 392;
const PROP_STATE_MACHINE_FIRE_OCCURS_VALUE: u16 = 393;
const PROP_ELASTIC_EASING: u16 = 405;
const PROP_ELASTIC_AMPLITUDE: u16 = 406;
const PROP_ELASTIC_PERIOD: u16 = 407;
const PROP_LAYER_STATE_FLAGS: u16 = 536;
const PROP_STATE_TRANSITION_RANDOM_WEIGHT: u16 = 537;
const PROP_KEYFRAME_UINT_VALUE: u16 = 631;
const PROP_STATE_TRANSITION_IS_HOLD: u16 = 60023;
const PROP_SPRING_BOUNCE: u16 = 60029;
const PROP_KEYFRAME_HAPTIC_DURATION_MS: u16 = 60055;
const PROP_KEYFRAME_HAPTIC_INTENSITY: u16 = 60056;

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum RuntimePropertyValue {
    Uint(u32),
    String(String),
    Double(f32),
    Color(u32),
    Bool(bool),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeProperty {
    pub key: u16,
    pub value: RuntimePropertyValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeObjectRecord {
    pub type_key: u16,
    pub properties: Vec<RuntimeProperty>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DependencyReason {
    ParentChild,
    ImportContext,
    DataBindTarget,
    ExplicitReference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDependency {
    pub target_key: String,
    pub reason: DependencyReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderableRuntimeObject {
    pub object_key: String,
    pub stable_sort_key: String,
    pub record: RuntimeObjectRecord,
    pub dependencies: Vec<ObjectDependency>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ObjectOrderingError {
    DuplicateObjectKey {
        object_key: String,
    },
    DuplicateStableSortKey {
        stable_sort_key: String,
    },
    MissingDependency {
        object_key: String,
        dependency_key: String,
        reason: DependencyReason,
    },
    CycleDetected {
        object_keys: Vec<String>,
    },
}

impl fmt::Display for ObjectOrderingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateObjectKey { object_key } => {
                write!(f, "duplicate object key '{object_key}'")
            }
            Self::DuplicateStableSortKey { stable_sort_key } => {
                write!(f, "duplicate stable sort key '{stable_sort_key}'")
            }
            Self::MissingDependency {
                object_key,
                dependency_key,
                reason,
            } => write!(
                f,
                "missing dependency '{dependency_key}' for object '{object_key}' (reason: {reason:?})"
            ),
            Self::CycleDetected { object_keys } => {
                write!(
                    f,
                    "ordering graph cycle detected involving objects: {object_keys:?}"
                )
            }
        }
    }
}

pub fn order_runtime_objects(
    objects: &[OrderableRuntimeObject],
) -> Result<Vec<OrderableRuntimeObject>, ObjectOrderingError> {
    if objects.is_empty() {
        return Ok(Vec::new());
    }

    let mut key_to_index: HashMap<&str, usize> = HashMap::new();
    let mut stable_sort_keys = BTreeSet::new();
    for (index, object) in objects.iter().enumerate() {
        if key_to_index
            .insert(object.object_key.as_str(), index)
            .is_some()
        {
            return Err(ObjectOrderingError::DuplicateObjectKey {
                object_key: object.object_key.clone(),
            });
        }
        if !stable_sort_keys.insert(object.stable_sort_key.clone()) {
            return Err(ObjectOrderingError::DuplicateStableSortKey {
                stable_sort_key: object.stable_sort_key.clone(),
            });
        }
    }

    let mut indegrees = vec![0usize; objects.len()];
    let mut edges: Vec<Vec<(usize, DependencyReason)>> = vec![Vec::new(); objects.len()];

    for (dependent_index, object) in objects.iter().enumerate() {
        for dependency in &object.dependencies {
            let Some(&dependency_index) = key_to_index.get(dependency.target_key.as_str()) else {
                return Err(ObjectOrderingError::MissingDependency {
                    object_key: object.object_key.clone(),
                    dependency_key: dependency.target_key.clone(),
                    reason: dependency.reason,
                });
            };
            if let Some(edge_list) = edges.get_mut(dependency_index) {
                edge_list.push((dependent_index, dependency.reason));
            }
            if let Some(deg) = indegrees.get_mut(dependent_index) {
                *deg = deg.saturating_add(1);
            }
        }
    }

    let mut ready: BTreeSet<(String, usize)> = BTreeSet::new();
    for (index, object) in objects.iter().enumerate() {
        if indegrees.get(index).copied() == Some(0) {
            ready.insert((object.stable_sort_key.clone(), index));
        }
    }

    let mut sorted = Vec::with_capacity(objects.len());
    while let Some((_, index)) = ready.pop_first() {
        let mut immediate = vec![index];
        while let Some(current) = immediate.pop() {
            if let Some(object) = objects.get(current) {
                sorted.push(object.clone());
            }
            let mut target_data_binds: Vec<(String, usize)> = Vec::new();
            if let Some(edge_list) = edges.get(current) {
                for &(dependent_index, reason) in edge_list {
                    if let Some(deg) = indegrees.get_mut(dependent_index) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0
                            && let Some(dep_obj) = objects.get(dependent_index)
                        {
                            if reason == DependencyReason::DataBindTarget {
                                target_data_binds
                                    .push((dep_obj.stable_sort_key.clone(), dependent_index));
                            } else {
                                ready.insert((dep_obj.stable_sort_key.clone(), dependent_index));
                            }
                        }
                    }
                }
            }
            target_data_binds.sort();
            for (_, data_bind_index) in target_data_binds.into_iter().rev() {
                immediate.push(data_bind_index);
            }
        }
    }

    if sorted.len() != objects.len() {
        let mut blocked_keys: Vec<String> = objects
            .iter()
            .enumerate()
            .filter_map(|(index, object)| {
                if indegrees.get(index).copied().unwrap_or(0) > 0 {
                    Some(object.object_key.clone())
                } else {
                    None
                }
            })
            .collect();
        blocked_keys.sort();
        return Err(ObjectOrderingError::CycleDetected {
            object_keys: blocked_keys,
        });
    }

    Ok(sorted)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationGraphValidationError {
    pub code: &'static str,
    pub path: String,
}

impl AnimationGraphValidationError {
    fn new(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnimationGraphSnapshot {
    pub linear_animations: Vec<LinearAnimation>,
    pub state_machines: Vec<StateMachine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearAnimation {
    pub id: String,
    pub name: Option<String>,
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

#[derive(Debug, Clone, PartialEq)]
pub struct KeyedObject {
    pub id: String,
    pub object_key: String,
    pub keyed_properties: Vec<KeyedProperty>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyedProperty {
    pub id: String,
    pub property_key: u16,
    pub value_type: KeyedPropertyValueType,
    pub mix_behavior: KeyedPropertyMixBehavior,
    pub key_frames: Vec<KeyFrame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum KeyedPropertyValueType {
    Number,
    Color,
    Boolean,
    Uint,
    Id,
    String,
    Callback,
    Haptic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum KeyedPropertyMixBehavior {
    Interpolate,
    Discrete,
    ForceFullMix,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum KeyFrameValue {
    Number(f32),
    U32(u32),
    Bool(bool),
    String(String),
    Unit,
    Haptic { duration_ms: u32, intensity: f32 },
}

impl From<f32> for KeyFrameValue {
    fn from(value: f32) -> Self {
        Self::Number(value)
    }
}

impl From<u32> for KeyFrameValue {
    fn from(value: u32) -> Self {
        Self::U32(value)
    }
}

impl From<bool> for KeyFrameValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for KeyFrameValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<()> for KeyFrameValue {
    fn from((): ()) -> Self {
        Self::Unit
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyFrame {
    pub id: String,
    pub frame: f32,
    pub value_type: KeyedPropertyValueType,
    pub value: KeyFrameValue,
    pub interpolation: Option<KeyFrameInterpolation>,
}

impl KeyFrame {
    pub fn haptic(id: String, frame: f32, duration_ms: u32, intensity: f32) -> Self {
        Self {
            id,
            frame,
            value_type: KeyedPropertyValueType::Haptic,
            value: KeyFrameValue::Haptic {
                duration_ms,
                intensity,
            },
            interpolation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum KeyFrameInterpolation {
    Hold,
    Linear,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    CubicValue { x1: f32, y1: f32, x2: f32, y2: f32 },
    Elastic {
        easing: KeyFrameElasticEasing,
        amplitude: f32,
        period: f32,
    },
    Spring { strength: f32 },
    Bouncy { strength: f32 },
}

/// Whether a cubic key's time `x(t)` never moves backward on `[0, 1]`.
pub fn cubic_time_moves_forward(x1: f32, x2: f32) -> bool {
    let (x1, x2) = (f64::from(x1), f64::from(x2));
    if !(x1.is_finite() && x2.is_finite() && x1 >= 0.0 && x2 <= 1.0) {
        return false;
    }
    if x1 <= 1.0 && x2 >= 0.0 || x2 >= x1 {
        return true;
    }
    let middle = x2 - x1;
    middle * middle <= x1 * (1.0 - x2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum KeyFrameElasticEasing {
    In,
    Out,
    InOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StateMachine {
    pub id: String,
    pub name: Option<String>,
    pub artboard_id: Option<String>,
    pub inputs: Vec<StateMachineInput>,
    pub layers: Vec<StateMachineLayer>,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateMachineInputKind {
    Number,
    Boolean,
    Trigger,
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

#[derive(Debug, Clone, PartialEq)]
pub struct StateMachineLayer {
    pub id: String,
    pub name: Option<String>,
    pub states: Vec<LayerState>,
    pub transitions: Vec<StateTransition>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayerState {
    Entry {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
    Any {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
    Exit {
        id: String,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
    Animation {
        id: String,
        animation_id: Option<String>,
        speed: Option<f32>,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
    Blend1D {
        id: String,
        value: BlendValueSource,
        animations: Vec<BlendAnimation1D>,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
    BlendDirect {
        id: String,
        animations: Vec<BlendAnimationDirect>,
        random: Option<bool>,
        reset: Option<bool>,
        fire_actions: Vec<StateFireAction>,
    },
}

impl LayerState {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum StateFireOccurs {
    AtStart,
    AtEnd,
}

impl StateFireOccurs {
    fn wire_value(self) -> u32 {
        match self {
            Self::AtStart => 0,
            Self::AtEnd => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateFireAction {
    FireEvent {
        id: String,
        event_object_key: String,
        occurs: Option<StateFireOccurs>,
    },
}

impl StateFireAction {
    fn id(&self) -> &str {
        match self {
            Self::FireEvent { id, .. } => id,
        }
    }

    fn occurs(&self) -> StateFireOccurs {
        match self {
            Self::FireEvent { occurs, .. } => occurs.unwrap_or(StateFireOccurs::AtStart),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlendAnimation1D {
    pub id: String,
    pub animation_id: String,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlendAnimationDirect {
    pub id: String,
    pub animation_id: String,
    pub mix: BlendValueSource,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum BlendValueSource {
    Literal { value: f32 },
    StateMachineInput { input_id: String },
    Unset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum MixTimeMode {
    Milliseconds,
    Normalized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitTimeMode {
    Seconds,
    Normalized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum TransitionComparator {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Fired,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum TransitionConditionValue {
    Number(f32),
    Bool(bool),
}

impl From<f32> for TransitionConditionValue {
    fn from(value: f32) -> Self {
        Self::Number(value)
    }
}

impl From<bool> for TransitionConditionValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StateTransitionCondition {
    Input {
        input_id: String,
        comparator: TransitionComparator,
        value: Option<TransitionConditionValue>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct StateTransition {
    pub id: String,
    pub from_state_id: String,
    pub to_state_id: String,
    pub conditions: Vec<StateTransitionCondition>,
    pub fire_actions: Vec<StateFireAction>,
    pub mix: Option<f32>,
    pub mix_time_mode: Option<MixTimeMode>,
    pub exit_time: Option<f32>,
    pub exit_time_mode: Option<ExitTimeMode>,
    pub random_weight: Option<f32>,
    pub enable_exit_time: Option<bool>,
    pub enable_early_exit: Option<bool>,
    pub pause_on_exit: Option<bool>,
    pub hold: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BuiltRuntimeObject {
    pub object_key: String,
    pub stable_sort_key: String,
    pub type_key: u16,
    pub properties: Vec<RuntimeProperty>,
    pub dependencies: Vec<ObjectDependency>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnimationGraphRuntimeObjectOutput {
    pub objects: Vec<BuiltRuntimeObject>,
}

pub fn build_animation_graph_runtime_objects(
    snapshot: &AnimationGraphSnapshot,
    target_object_ids_by_key: &HashMap<String, u32>,
) -> Result<AnimationGraphRuntimeObjectOutput, AnimationGraphValidationError> {
    validate_animation_graph_snapshot(snapshot)?;

    let mut object_ids_by_object_key: BTreeMap<String, u32> = target_object_ids_by_key
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect();
    let mut next_object_id = object_ids_by_object_key
        .values()
        .copied()
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut objects = Vec::new();

    let mut animation_indices_by_artboard_id =
        HashMap::<Option<String>, HashMap<String, u32>>::new();
    for animation in &snapshot.linear_animations {
        let animation_indices_by_id = animation_indices_by_artboard_id
            .entry(animation.artboard_id.clone())
            .or_default();
        let next_idx = u32::try_from(animation_indices_by_id.len()).unwrap_or(u32::MAX);
        animation_indices_by_id.insert(animation.id.clone(), next_idx);
    }
    let empty_animation_indices_by_id = HashMap::new();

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
        objects.push(BuiltRuntimeObject {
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
            let ko_ord = keyed_object_index.saturating_add(1);
            objects.push(BuiltRuntimeObject {
                object_key: keyed_object_key.clone(),
                stable_sort_key: format!(
                    "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-keyed-object"
                ),
                type_key: TYPE_KEYED_OBJECT,
                properties: vec![runtime_uint(PROP_KEYED_OBJECT_OBJECT_ID, target_object_id)],
                dependencies: vec![ObjectDependency {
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
                objects.push(BuiltRuntimeObject {
                    object_key: property_key.clone(),
                    stable_sort_key: format!(
                        "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-{property_index:04}-keyed-property"
                    ),
                    type_key: TYPE_KEYED_PROPERTY,
                    properties: vec![runtime_uint(
                        PROP_KEYED_PROPERTY_PROPERTY_KEY,
                        u32::from(property.property_key),
                    )],
                    dependencies: vec![ObjectDependency {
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
                    let mut frame_dependencies = vec![ObjectDependency {
                        target_key: property_key.clone(),
                        reason: DependencyReason::ImportContext,
                    }];
                    let mut frame_properties =
                        vec![runtime_uint(PROP_KEYFRAME_FRAME, frame_number)];
                    if !matches!(
                        property.value_type,
                        KeyedPropertyValueType::Callback | KeyedPropertyValueType::Haptic
                    ) {
                        frame_properties.push(runtime_uint(
                            PROP_KEYFRAME_INTERPOLATION_TYPE,
                            publish_interpolation_type(frame.interpolation.as_ref()),
                        ));
                    }
                    if let Some(
                        KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }
                        | KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 },
                    ) = frame.interpolation.as_ref()
                    {
                        let interpolator_key = format!("{property_key}/interpolator/{}", frame.id);
                        let interpolator_id = reserve_generated_object_id(
                            &mut object_ids_by_object_key,
                            &mut next_object_id,
                            &interpolator_key,
                        );
                        objects.push(BuiltRuntimeObject {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-{property_index:04}-{frame_order_index:04}-interpolator"
                            ),
                            type_key: if matches!(
                                frame.interpolation,
                                Some(KeyFrameInterpolation::CubicValue { .. })
                            ) {
                                TYPE_CUBIC_VALUE_INTERPOLATOR
                            } else {
                                TYPE_CUBIC_EASE_INTERPOLATOR
                            },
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
                        frame_dependencies.push(ObjectDependency {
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
                        objects.push(BuiltRuntimeObject {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-{property_index:04}-{frame_order_index:04}-interpolator"
                            ),
                            type_key: TYPE_SPRING_INTERPOLATOR,
                            properties: vec![runtime_double(PROP_SPRING_BOUNCE, bounce)],
                            dependencies: Vec::new(),
                        });
                        frame_properties
                            .push(runtime_uint(PROP_KEYFRAME_INTERPOLATOR_ID, interpolator_id));
                        frame_dependencies.push(ObjectDependency {
                            target_key: interpolator_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }
                    if let Some(KeyFrameInterpolation::Elastic {
                        easing,
                        amplitude,
                        period,
                    }) = frame.interpolation.as_ref()
                    {
                        let interpolator_key = format!("{property_key}/interpolator/{}", frame.id);
                        let interpolator_id = reserve_generated_object_id(
                            &mut object_ids_by_object_key,
                            &mut next_object_id,
                            &interpolator_key,
                        );
                        objects.push(BuiltRuntimeObject {
                            object_key: interpolator_key.clone(),
                            stable_sort_key: format!(
                                "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-{property_index:04}-{frame_order_index:04}-interpolator"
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
                        frame_dependencies.push(ObjectDependency {
                            target_key: interpolator_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }

                    let (frame_type_key, value_properties) =
                        publish_key_frame_value_property(property.value_type, &frame.value)
                            .ok_or_else(|| {
                                AnimationGraphValidationError::new(
                                    "animation.keyed_property.unsupported_value_type",
                                    format!(
                                        "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].keyedProperties[{property_index}].keyFrames[{frame_index}].value"
                                    ),
                                )
                            })?;
                    frame_properties.extend(value_properties);
                    let frame_key = format!("{property_key}/keyFrame/{}", frame.id);
                    reserve_generated_object_id(
                        &mut object_ids_by_object_key,
                        &mut next_object_id,
                        &frame_key,
                    );
                    objects.push(BuiltRuntimeObject {
                        object_key: frame_key,
                        stable_sort_key: format!(
                            "{LINEAR_ANIMATION_IMPORT_SORT_SCOPE}/{animation_index:04}/{ko_ord:04}-{property_index:04}-{frame_order_index:04}-keyframe"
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
        objects.push(BuiltRuntimeObject {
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
        let mut next_input_index = u32::try_from(machine.inputs.len()).unwrap_or(u32::MAX);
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
            let idx_u32 = u32::try_from(input_index).unwrap_or(u32::MAX);
            input_indices_by_id.insert(input.id().to_string(), idx_u32);
            input_kinds_by_id.insert(input.id().to_string(), kind);
            input_keys_by_id.insert(input.id().to_string(), input_key.clone());
            let input_ord = input_index.saturating_add(1);
            objects.push(BuiltRuntimeObject {
                object_key: input_key,
                stable_sort_key: format!(
                    "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/{input_ord:04}-input"
                ),
                type_key: input_type_key,
                properties: input_properties,
                dependencies: vec![ObjectDependency {
                    target_key: machine_key.clone(),
                    reason: DependencyReason::ImportContext,
                }],
            });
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
                let gen_ord = input_index.saturating_add(1);
                objects.push(BuiltRuntimeObject {
                    object_key: input_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/{gen_ord:04}-generated-blend-input"
                    ),
                    type_key: TYPE_STATE_MACHINE_NUMBER,
                    properties: vec![
                        runtime_string(
                            PROP_STATE_MACHINE_COMPONENT_NAME,
                            format!("__nuxie_blend_value_{id}"),
                        ),
                        runtime_double(PROP_STATE_MACHINE_NUMBER_VALUE, *value),
                    ],
                    dependencies: vec![ObjectDependency {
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
            objects.push(BuiltRuntimeObject {
                object_key: layer_key.clone(),
                stable_sort_key: format!(
                    "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/000-layer"
                ),
                type_key: TYPE_STATE_MACHINE_LAYER,
                properties: layer_properties,
                dependencies: vec![ObjectDependency {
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
                )?;
                let state_idx_u32 = u32::try_from(state_index).unwrap_or(u32::MAX);
                state_indices_by_id.insert(state.id().to_string(), state_idx_u32);
                state_keys_by_id.insert(state.id().to_string(), state_key.clone());
                let mut state_dependencies = vec![ObjectDependency {
                    target_key: layer_key.clone(),
                    reason: DependencyReason::ImportContext,
                }];
                if let Some(input_key) = blend_state_input_dependency_key(
                    state,
                    &input_keys_by_id,
                    &literal_blend_input_keys_by_state_id,
                )? {
                    state_dependencies.push(ObjectDependency {
                        target_key: input_key,
                        reason: DependencyReason::ExplicitReference,
                    });
                }
                let state_ord = state_index.saturating_add(1);
                objects.push(BuiltRuntimeObject {
                    object_key: state_key.clone(),
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{state_ord:04}-state"
                    ),
                    type_key: state_type_key,
                    properties: state_properties,
                    dependencies: state_dependencies,
                });
                publish_state_machine_fire_actions(
                    state.fire_actions(),
                    &state_path,
                    &state_key,
                    target_object_ids_by_key,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
                    &format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{state_ord:04}-state/fire-action"
                    ),
                )?;
                publish_blend_animation_objects(
                    state,
                    &state_path,
                    &state_key,
                    &input_indices_by_id,
                    &input_kinds_by_id,
                    &input_keys_by_id,
                    animation_indices_by_id,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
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
                    &transition_path,
                    &state_indices_by_id,
                )?;
                objects.push(BuiltRuntimeObject {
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
                    dependencies: vec![ObjectDependency {
                        target_key: from_state_key,
                        reason: DependencyReason::ImportContext,
                    }],
                });

                publish_state_machine_fire_actions(
                    &transition.fire_actions,
                    &transition_path,
                    &transition_key,
                    target_object_ids_by_key,
                    &mut object_ids_by_object_key,
                    &mut next_object_id,
                    &mut objects,
                    &transition_stable_sort_key(
                        machine_index,
                        layer_index,
                        from_state_index,
                        transition_index,
                        "002-fire-action",
                    ),
                )?;

                for (condition_index, condition) in transition.conditions.iter().enumerate() {
                    let condition_path =
                        format!("{transition_path}.conditions[{condition_index}]");
                    let condition_key =
                        format!("{transition_key}/condition/{condition_index:04}");
                    let stable_sort_prefix = transition_stable_sort_key(
                        machine_index,
                        layer_index,
                        from_state_index,
                        transition_index,
                        &format!("003-condition/{condition_index:04}"),
                    );
                    let StateTransitionCondition::Input { input_id, .. } = condition;
                    reserve_generated_object_id(
                        &mut object_ids_by_object_key,
                        &mut next_object_id,
                        &condition_key,
                    );
                    let (condition_type_key, condition_properties) =
                        publish_input_transition_condition(
                            condition,
                            &condition_path,
                            &input_indices_by_id,
                            &input_kinds_by_id,
                        )?;
                    let input_path =
                        format!("{transition_path}.conditions[{condition_index}].inputId");
                    let input_key = input_keys_by_id.get(input_id).cloned().ok_or_else(|| {
                        AnimationGraphValidationError::new(
                            "animation.schema.invalid_reference",
                            input_path,
                        )
                    })?;
                    objects.push(BuiltRuntimeObject {
                        object_key: condition_key,
                        stable_sort_key: stable_sort_prefix,
                        type_key: condition_type_key,
                        properties: condition_properties,
                        dependencies: vec![
                            ObjectDependency {
                                target_key: transition_key.clone(),
                                reason: DependencyReason::ImportContext,
                            },
                            ObjectDependency {
                                target_key: input_key,
                                reason: DependencyReason::ExplicitReference,
                            },
                        ],
                    });
                }
            }
        }
    }

    Ok(AnimationGraphRuntimeObjectOutput { objects })
}

fn artboard_parent_dependencies(artboard_id: Option<&str>) -> Vec<ObjectDependency> {
    artboard_id
        .map(|artboard_id| {
            vec![ObjectDependency {
                target_key: artboard_id.to_string(),
                reason: DependencyReason::ParentChild,
            }]
        })
        .unwrap_or_default()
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

fn finite_non_negative_u32(
    value: f32,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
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

fn runtime_uint(key: u16, value: u32) -> RuntimeProperty {
    RuntimeProperty {
        key,
        value: RuntimePropertyValue::Uint(value),
    }
}

fn runtime_string(key: u16, value: String) -> RuntimeProperty {
    RuntimeProperty {
        key,
        value: RuntimePropertyValue::String(value),
    }
}

fn runtime_double(key: u16, value: f32) -> RuntimeProperty {
    RuntimeProperty {
        key,
        value: RuntimePropertyValue::Double(value),
    }
}

fn runtime_color(key: u16, value: u32) -> RuntimeProperty {
    RuntimeProperty {
        key,
        value: RuntimePropertyValue::Color(value),
    }
}

fn runtime_bool(key: u16, value: bool) -> RuntimeProperty {
    RuntimeProperty {
        key,
        value: RuntimePropertyValue::Bool(value),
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
    value: &KeyFrameValue,
) -> Option<(u16, Vec<RuntimeProperty>)> {
    match (value_type, value) {
        (KeyedPropertyValueType::Callback, _) => Some((TYPE_KEYFRAME_CALLBACK, Vec::new())),
        (
            KeyedPropertyValueType::Haptic,
            KeyFrameValue::Haptic {
                duration_ms,
                intensity,
            },
        ) => {
            if *duration_ms == 0 || !intensity.is_finite() || !(0.0..=1.0).contains(intensity) {
                return None;
            }
            Some((
                TYPE_KEYFRAME_HAPTIC,
                vec![
                    runtime_uint(PROP_KEYFRAME_HAPTIC_DURATION_MS, *duration_ms),
                    runtime_double(PROP_KEYFRAME_HAPTIC_INTENSITY, *intensity),
                ],
            ))
        }
        (KeyedPropertyValueType::Number, KeyFrameValue::Number(v)) => Some((
            TYPE_KEYFRAME_DOUBLE,
            vec![runtime_double(PROP_KEYFRAME_DOUBLE_VALUE, *v)],
        )),
        (KeyedPropertyValueType::Color, KeyFrameValue::U32(v)) => Some((
            TYPE_KEYFRAME_COLOR,
            vec![runtime_color(PROP_KEYFRAME_COLOR_VALUE, *v)],
        )),
        (KeyedPropertyValueType::Boolean, KeyFrameValue::Bool(v)) => Some((
            TYPE_KEYFRAME_BOOL,
            vec![runtime_bool(PROP_KEYFRAME_BOOL_VALUE, *v)],
        )),
        (KeyedPropertyValueType::Uint, KeyFrameValue::U32(v)) => Some((
            TYPE_KEYFRAME_UINT,
            vec![runtime_uint(PROP_KEYFRAME_UINT_VALUE, *v)],
        )),
        (KeyedPropertyValueType::Id, KeyFrameValue::U32(v)) => Some((
            TYPE_KEYFRAME_ID,
            vec![runtime_uint(PROP_KEYFRAME_ID_VALUE, *v)],
        )),
        (KeyedPropertyValueType::String, KeyFrameValue::String(s)) => Some((
            TYPE_KEYFRAME_STRING,
            vec![runtime_string(PROP_KEYFRAME_STRING_VALUE, s.clone())],
        )),
        _ => None,
    }
}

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
) -> Result<(u16, Vec<RuntimeProperty>, StateMachineInputKind), AnimationGraphValidationError> {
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
fn publish_state_machine_fire_actions(
    actions: &[StateFireAction],
    component_path: &str,
    component_key: &str,
    object_ids_by_key: &HashMap<String, u32>,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<BuiltRuntimeObject>,
    stable_sort_prefix: &str,
) -> Result<(), AnimationGraphValidationError> {
    for (action_index, action) in actions.iter().enumerate() {
        let action_path = format!("{component_path}.fireActions[{action_index}]");
        let action_key = format!("{component_key}/fireAction/{}", action.id());
        reserve_generated_object_id(object_ids_by_object_key, next_object_id, &action_key);
        let mut properties = vec![runtime_uint(
            PROP_STATE_MACHINE_FIRE_OCCURS_VALUE,
            action.occurs().wire_value(),
        )];
        let mut dependencies = vec![ObjectDependency {
            target_key: component_key.to_string(),
            reason: DependencyReason::ImportContext,
        }];
        let StateFireAction::FireEvent {
            event_object_key, ..
        } = action;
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
        dependencies.push(ObjectDependency {
            target_key: event_reference_key,
            reason: DependencyReason::ExplicitReference,
        });
        objects.push(BuiltRuntimeObject {
            object_key: action_key,
            stable_sort_key: format!("{stable_sort_prefix}/{action_index:04}-fire-action"),
            type_key: TYPE_STATE_MACHINE_FIRE_EVENT,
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
    let state_ord = from_state_index.saturating_add(1);
    format!(
        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{state_ord:04}-state/transition/{transition_index:04}/{suffix}"
    )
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
        BlendValueSource::Unset => Err(AnimationGraphValidationError::new(
            "animation.blend.unsupported_mix_source",
            path,
        )),
    }
}

fn publish_layer_state(
    state: &LayerState,
    path: String,
    animation_indices_by_id: &HashMap<String, u32>,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    literal_blend_input_indices_by_state_id: &HashMap<String, u32>,
) -> Result<(u16, Vec<RuntimeProperty>), AnimationGraphValidationError> {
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
        BlendValueSource::Unset => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_blend_animation_objects(
    state: &LayerState,
    state_path: &str,
    state_key: &str,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
    input_keys_by_id: &HashMap<String, String>,
    animation_indices_by_id: &HashMap<String, u32>,
    object_ids_by_object_key: &mut BTreeMap<String, u32>,
    next_object_id: &mut u32,
    objects: &mut Vec<BuiltRuntimeObject>,
    machine_index: usize,
    layer_index: usize,
    state_index: usize,
) -> Result<(), AnimationGraphValidationError> {
    let state_ord = state_index.saturating_add(1);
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
                objects.push(BuiltRuntimeObject {
                    object_key: blend_animation_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{state_ord:04}-state/{order_index:04}-blend-animation"
                    ),
                    type_key: TYPE_BLEND_ANIMATION_1D,
                    properties: vec![
                        runtime_uint(PROP_BLEND_ANIMATION_ANIMATION_ID, animation_id),
                        runtime_double(PROP_BLEND_ANIMATION_1D_VALUE, animation.value),
                    ],
                    dependencies: vec![
                        ObjectDependency {
                            target_key: state_key.to_string(),
                            reason: DependencyReason::ImportContext,
                        },
                        ObjectDependency {
                            target_key: format!("animation/{}/linear", animation.animation_id),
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
                let source = publish_blend_value_source(
                    &animation.mix,
                    format!("{animation_path}.mix"),
                    input_indices_by_id,
                    input_kinds_by_id,
                )?;
                let mut properties = vec![
                    runtime_uint(PROP_BLEND_ANIMATION_ANIMATION_ID, animation_id),
                    runtime_uint(
                        PROP_BLEND_ANIMATION_DIRECT_BLEND_SOURCE,
                        source.direct_source_value(),
                    ),
                ];
                let mut dependencies = vec![
                    ObjectDependency {
                        target_key: state_key.to_string(),
                        reason: DependencyReason::ImportContext,
                    },
                    ObjectDependency {
                        target_key: format!("animation/{}/linear", animation.animation_id),
                        reason: DependencyReason::ExplicitReference,
                    },
                ];
                let blend_animation_key = format!("{state_key}/blendAnimation/{}", animation.id);
                reserve_generated_object_id(
                    object_ids_by_object_key,
                    next_object_id,
                    &blend_animation_key,
                );
                if let Some(value) = source.literal_value() {
                    properties.push(runtime_double(PROP_BLEND_ANIMATION_DIRECT_MIX_VALUE, value));
                }
                if let Some(input_index) = source.input_id() {
                    properties.push(runtime_uint(
                        PROP_BLEND_ANIMATION_DIRECT_INPUT_ID,
                        input_index,
                    ));
                    if let PublishBlendValueSource::StateMachineInput { input_id, .. } = &source {
                        let input_key = input_keys_by_id.get(input_id).cloned().ok_or_else(|| {
                            AnimationGraphValidationError::new(
                                "animation.schema.invalid_reference",
                                format!("{animation_path}.mix.inputId"),
                            )
                        })?;
                        dependencies.push(ObjectDependency {
                            target_key: input_key,
                            reason: DependencyReason::ExplicitReference,
                        });
                    }
                }
                objects.push(BuiltRuntimeObject {
                    object_key: blend_animation_key,
                    stable_sort_key: format!(
                        "{STATE_MACHINE_IMPORT_SORT_SCOPE}/{machine_index:04}/layer/{layer_index:04}/{state_ord:04}-state/{animation_index:04}-blend-animation"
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

fn publish_state_transition(
    transition: &StateTransition,
    path: &str,
    state_indices_by_id: &HashMap<String, u32>,
) -> Result<Vec<RuntimeProperty>, AnimationGraphValidationError> {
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
    path: &str,
    input_indices_by_id: &HashMap<String, u32>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<(u16, Vec<RuntimeProperty>), AnimationGraphValidationError> {
    let StateTransitionCondition::Input {
        input_id,
        comparator,
        value,
    } = condition;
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
            let op = transition_number_op(*comparator, format!("{path}.comparator"))?;
            let number = match value {
                Some(TransitionConditionValue::Number(v)) if v.is_finite() => *v,
                _ => {
                    return Err(AnimationGraphValidationError::new(
                        "animation.transition.invalid_condition",
                        format!("{path}.value"),
                    ));
                }
            };
            Ok((
                TYPE_TRANSITION_NUMBER_CONDITION,
                vec![
                    runtime_uint(PROP_TRANSITION_INPUT_ID, input_index),
                    runtime_uint(PROP_TRANSITION_OP_VALUE, op),
                    runtime_double(PROP_TRANSITION_NUMBER_VALUE, number),
                ],
            ))
        }
        StateMachineInputKind::Boolean => {
            let bool_val = match value {
                Some(TransitionConditionValue::Bool(b)) => Some(*b),
                None => None,
                Some(TransitionConditionValue::Number(_)) => {
                    return Err(AnimationGraphValidationError::new(
                        "animation.transition.invalid_condition",
                        format!("{path}.value"),
                    ));
                }
            };
            let op = transition_boolean_op(*comparator, bool_val, format!("{path}.comparator"))?;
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

fn transition_number_op(
    comparator: TransitionComparator,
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
    comparator: TransitionComparator,
    value: Option<bool>,
    path: String,
) -> Result<u32, AnimationGraphValidationError> {
    match (comparator, value.unwrap_or(true)) {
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

fn validate_animation_graph_snapshot(
    snapshot: &AnimationGraphSnapshot,
) -> Result<(), AnimationGraphValidationError> {
    let mut ids = HashSet::new();
    let mut animation_artboard_ids_by_id = HashMap::new();
    for (animation_index, animation) in snapshot.linear_animations.iter().enumerate() {
        validate_linear_animation(
            animation,
            format!("$.linearAnimations[{animation_index}]"),
            &mut ids,
        )?;
        animation_artboard_ids_by_id.insert(animation.id.clone(), animation.artboard_id.clone());
    }
    for (machine_index, machine) in snapshot.state_machines.iter().enumerate() {
        validate_state_machine(
            machine,
            format!("$.stateMachines[{machine_index}]"),
            &mut ids,
            &animation_artboard_ids_by_id,
        )?;
    }
    Ok(())
}

fn validate_linear_animation(
    animation: &LinearAnimation,
    path: String,
    ids: &mut HashSet<String>,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&animation.id, format!("{path}.id"), ids)?;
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
        .map(|ws| finite_non_negative_u32(ws, format!("{path}.workStart")))
        .transpose()?;
    let work_end = animation
        .work_end
        .map(|we| finite_non_negative_u32(we, format!("{path}.workEnd")))
        .transpose()?;
    if let Some(work_start) = work_start
        && work_end.unwrap_or(duration) < work_start
    {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.workEnd"),
        ));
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
            if !(property.value_type == KeyedPropertyValueType::Haptic
                && property.property_key == 0)
                && !is_known_property_key(property.property_key)
            {
                return Err(AnimationGraphValidationError::new(
                    "animation.keyed_property.invalid_property_key",
                    format!("{property_path}.propertyKey"),
                ));
            }
            if property.key_frames.is_empty() {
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
                if let Some(
                    KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }
                    | KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 },
                ) = &frame.interpolation
                    && (![x1, y1, x2, y2].iter().all(|v| v.is_finite())
                        || !cubic_time_moves_forward(*x1, *x2)
                        || (matches!(
                            frame.interpolation,
                            Some(KeyFrameInterpolation::CubicValue { .. })
                        ) && property.value_type != KeyedPropertyValueType::Number))
                {
                    return Err(AnimationGraphValidationError::new(
                        "animation.keyframe.invalid_interpolation",
                        format!("{frame_path}.interpolation"),
                    ));
                }
                if matches!(
                    property.value_type,
                    KeyedPropertyValueType::Callback | KeyedPropertyValueType::Haptic
                ) && !matches!(frame.interpolation, None | Some(KeyFrameInterpolation::Hold))
                {
                    return Err(AnimationGraphValidationError::new(
                        "animation.keyframe.invalid_interpolation",
                        format!("{frame_path}.interpolation"),
                    ));
                }
                if let Some(KeyFrameInterpolation::Bouncy { .. }) = &frame.interpolation
                    && property.value_type != KeyedPropertyValueType::Number
                {
                    return Err(AnimationGraphValidationError::new(
                        "animation.keyframe.invalid_interpolation",
                        format!("{frame_path}.interpolation"),
                    ));
                }
                if let Some(KeyFrameInterpolation::Elastic {
                    amplitude, period, ..
                }) = &frame.interpolation
                    && !(amplitude.is_finite()
                        && *amplitude >= 0.0
                        && period.is_finite()
                        && *period > 0.0
                        && property.value_type == KeyedPropertyValueType::Number)
                {
                    return Err(AnimationGraphValidationError::new(
                        "animation.keyframe.invalid_interpolation",
                        format!("{frame_path}.interpolation"),
                    ));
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

fn validate_state_machine(
    machine: &StateMachine,
    path: String,
    ids: &mut HashSet<String>,
    animation_artboard_ids_by_id: &HashMap<String, Option<String>>,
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
    }
    for (layer_index, layer) in machine.layers.iter().enumerate() {
        validate_state_machine_layer(
            layer,
            format!("{path}.layers[{layer_index}]"),
            ids,
            machine.artboard_id.as_deref(),
            animation_artboard_ids_by_id,
            &input_kinds_by_id,
        )?;
    }
    Ok(())
}

fn validate_state_machine_layer(
    layer: &StateMachineLayer,
    path: String,
    ids: &mut HashSet<String>,
    machine_artboard_id: Option<&str>,
    animation_artboard_ids_by_id: &HashMap<String, Option<String>>,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<(), AnimationGraphValidationError> {
    insert_id(&layer.id, format!("{path}.id"), ids)?;
    let mut state_ids = HashSet::new();
    let mut entry_count = 0usize;
    let mut any_count = 0usize;
    let mut exit_count = 0usize;
    for (state_index, state) in layer.states.iter().enumerate() {
        let state_path = format!("{path}.states[{state_index}]");
        insert_id(state.id(), format!("{state_path}.id"), ids)?;
        for (action_index, action) in state.fire_actions().iter().enumerate() {
            validate_state_fire_action(
                action,
                format!("{state_path}.fireActions[{action_index}]"),
                ids,
            )?;
        }
        state_ids.insert(state.id().to_string());
        match state {
            LayerState::Entry { .. } => entry_count = entry_count.saturating_add(1),
            LayerState::Any { .. } => any_count = any_count.saturating_add(1),
            LayerState::Exit { .. } => exit_count = exit_count.saturating_add(1),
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
                value, animations, ..
            } => {
                validate_blend_value_source(value, format!("{state_path}.value"), input_kinds_by_id)?;
                for (animation_index, animation) in animations.iter().enumerate() {
                    let animation_path = format!("{state_path}.animations[{animation_index}]");
                    insert_id(&animation.id, format!("{animation_path}.id"), ids)?;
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
                    )?;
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
        for (action_index, action) in transition.fire_actions.iter().enumerate() {
            validate_state_fire_action(
                action,
                format!("{transition_path}.fireActions[{action_index}]"),
                ids,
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
) -> Result<(), AnimationGraphValidationError> {
    insert_id(action.id(), format!("{path}.id"), ids)?;
    let StateFireAction::FireEvent {
        event_object_key, ..
    } = action;
    if event_object_key.is_empty() {
        return Err(AnimationGraphValidationError::new(
            "animation.schema.invalid_reference",
            format!("{path}.eventObjectKey"),
        ));
    }
    Ok(())
}

fn validate_blend_value_source(
    source: &BlendValueSource,
    path: String,
    input_kinds_by_id: &HashMap<String, StateMachineInputKind>,
) -> Result<(), AnimationGraphValidationError> {
    match source {
        BlendValueSource::Literal { value } => {
            if !value.is_finite() {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.value"),
                ));
            }
            Ok(())
        }
        BlendValueSource::StateMachineInput { input_id } => {
            if input_kinds_by_id.get(input_id) != Some(&StateMachineInputKind::Number) {
                return Err(AnimationGraphValidationError::new(
                    "animation.schema.invalid_reference",
                    format!("{path}.inputId"),
                ));
            }
            Ok(())
        }
        BlendValueSource::Unset => Ok(()),
    }
}
