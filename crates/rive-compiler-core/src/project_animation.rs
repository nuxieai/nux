use std::collections::{BTreeMap, HashMap, HashSet};

use nuxie_scene_compiler::{
    animation_lowering::{
        animation_graph_data_bind_values, animation_graph_event_values,
        animation_graph_generated_converter_values, animation_graph_linear_animation_values,
        animation_graph_state_machine_values, animation_graph_view_model_instance_values,
        animation_graph_view_model_values,
    },
    authored_border_width_edges, color_field,
    document_lowering::{
        document_node_kind, lower_document_for_compatibility_animation_projection,
        DesignSystemSource, DocumentEnvironment, DocumentRow, DocumentSource,
    },
    first_color_field, flatten_style_value, number_field,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{validate_animation_graph_snapshot, AnimationGraphSnapshot};

const ANIMATION_TREE_NODE_TYPE: &str = "animation_tree";
const LINEAR_ANIMATION_NODE_TYPE: &str = "linear_animation";
const KEYED_OBJECT_NODE_TYPE: &str = "keyed_object";
const KEYED_PROPERTY_NODE_TYPE: &str = "keyed_property";
const KEY_FRAME_NODE_TYPE: &str = "key_frame";
const STATE_MACHINE_NODE_TYPE: &str = "state_machine";
const STATE_MACHINE_LAYER_NODE_TYPE: &str = "state_machine_layer";
const LAYER_STATE_NODE_TYPE: &str = "layer_state";
const STATE_TRANSITION_NODE_TYPE: &str = "state_transition";
const BLEND_ANIMATION_NODE_TYPE: &str = "blend_animation";
const DATA_BIND_NODE_TYPE: &str = "data_bind";
const VIEW_MODEL_NODE_TYPE: &str = "view_model";
const VIEW_MODEL_INSTANCE_NODE_TYPE: &str = "view_model_instance";
const ARTBOARD_NODE_TYPE: &str = "artboard";
const VIEW_NODE_TYPE: &str = "view";
const RIVE_PROPERTY_WORLD_OPACITY: u16 = 18;
const RIVE_PROPERTY_SOLID_COLOR_VALUE: u16 = 37;
const TRANSPARENT_COLOR: u32 = 0x00000000;
const DEFAULT_OPACITY: f32 = 1.0;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationNodePayload {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub order_key: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default, rename = "type")]
    pub node_type: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub data: Value,
    #[serde(flatten)]
    pub _extra: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationSnapshotDocumentPayload {
    pub root_id: String,
    #[serde(default)]
    pub nodes: Vec<ProjectAnimationNodePayload>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationSnapshotPayload {
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub project: Value,
    pub document: ProjectAnimationSnapshotDocumentPayload,
    #[serde(default)]
    pub design_system: Value,
    /// Screen scripts bound at publish (device script delivery): each entry
    /// attaches a ScriptedListenerAction to the artboard's generated
    /// pressable press-release listener, referencing the embedded
    /// ScriptAsset by its stable asset id.
    #[serde(default)]
    pub screen_scripts: Vec<ProjectAnimationScreenScript>,
    #[serde(flatten)]
    pub _extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationScreenScript {
    pub artboard_id: String,
    pub script_id: String,
    pub script_asset_id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationProjectionDiagnostic {
    pub code: String,
    pub severity: String,
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationGraphProjection {
    pub snapshot: Value,
    pub diagnostics: Vec<ProjectAnimationProjectionDiagnostic>,
    pub artboard_view_model_defaults: Vec<ProjectAnimationArtboardViewModelDefault>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnimationArtboardViewModelDefault {
    pub artboard_id: String,
    pub view_model_node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_node_id: Option<String>,
}

fn project_animation_document_source(
    project: &ProjectAnimationSnapshotPayload,
) -> DocumentSource<'_> {
    let design_system = project.design_system.as_object();
    DocumentSource {
        project_data: project
            .project
            .as_object()
            .and_then(|project| project.get("data")),
        design_system: DesignSystemSource {
            screen_design_systems: design_system
                .and_then(|design_system| design_system.get("screenDesignSystems"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            design_systems: design_system
                .and_then(|design_system| design_system.get("designSystems"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        },
        rows: project
            .document
            .nodes
            .iter()
            .map(|node| DocumentRow {
                id: &node.id,
                parent_id: node.parent_id.as_deref(),
                order_key: node.order_key.as_deref(),
                kind: node.kind.as_deref(),
                node_type: node.node_type.as_deref(),
                name: node.name.as_deref(),
                data: &node.data,
            })
            .collect(),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ProjectAnimationNodeProjection {
    id: String,
    parent_id: Option<String>,
    order_key: Option<String>,
    kind: String,
    name: Option<String>,
    artboard_id: Option<String>,
    data: Value,
}

fn is_project_animation_node_kind(kind: &str) -> bool {
    matches!(
        kind,
        ANIMATION_TREE_NODE_TYPE
            | LINEAR_ANIMATION_NODE_TYPE
            | KEYED_OBJECT_NODE_TYPE
            | KEYED_PROPERTY_NODE_TYPE
            | KEY_FRAME_NODE_TYPE
            | STATE_MACHINE_NODE_TYPE
            | STATE_MACHINE_LAYER_NODE_TYPE
            | LAYER_STATE_NODE_TYPE
            | STATE_TRANSITION_NODE_TYPE
            | BLEND_ANIMATION_NODE_TYPE
            | DATA_BIND_NODE_TYPE
    )
}

fn animation_node_kind(
    node: &ProjectAnimationNodePayload,
    diagnostics: &mut Vec<ProjectAnimationProjectionDiagnostic>,
) -> String {
    let kind = document_node_kind(node.kind.as_deref(), node.node_type.as_deref());
    if kind != "unknown" {
        return kind.to_string();
    }
    diagnostics.push(ProjectAnimationProjectionDiagnostic {
        code: "animation.schema.unknown_primitive".to_string(),
        severity: "error".to_string(),
        path: format!("$.document.nodes[{}].kind", node.id),
        message: "Project node does not declare a usable canonical kind.".to_string(),
    });
    "unknown".to_string()
}

fn animation_projection_node_order_key(node: &ProjectAnimationNodeProjection) -> &str {
    node.order_key.as_deref().unwrap_or("")
}

fn compare_animation_projection_nodes(
    left: &ProjectAnimationNodeProjection,
    right: &ProjectAnimationNodeProjection,
) -> std::cmp::Ordering {
    animation_projection_node_order_key(left)
        .cmp(animation_projection_node_order_key(right))
        .then_with(|| left.id.cmp(&right.id))
}

fn raw_project_node_kind(node: &ProjectAnimationNodePayload) -> &str {
    node.kind
        .as_deref()
        .filter(|value| !value.is_empty())
        .or_else(|| node.node_type.as_deref().filter(|value| !value.is_empty()))
        .unwrap_or("")
}

fn project_animation_nodes(
    project: &ProjectAnimationSnapshotPayload,
) -> (
    Vec<ProjectAnimationNodeProjection>,
    Vec<ProjectAnimationProjectionDiagnostic>,
) {
    let mut diagnostics = Vec::new();
    let mut nodes = Vec::new();
    let parent_id_by_id = project
        .document
        .nodes
        .iter()
        .filter_map(|node| {
            node.parent_id
                .as_ref()
                .map(|parent_id| (node.id.as_str(), parent_id.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let kind_by_id = project
        .document
        .nodes
        .iter()
        .map(|node| {
            let kind = node
                .kind
                .as_deref()
                .filter(|value| !value.is_empty())
                .or_else(|| node.node_type.as_deref())
                .unwrap_or("");
            (node.id.as_str(), kind)
        })
        .collect::<HashMap<_, _>>();
    for node in &project.document.nodes {
        let kind = animation_node_kind(node, &mut diagnostics);
        if !is_project_animation_node_kind(&kind) {
            continue;
        }
        nodes.push(ProjectAnimationNodeProjection {
            id: node.id.clone(),
            parent_id: node.parent_id.clone(),
            order_key: node.order_key.clone(),
            kind,
            name: node.name.clone(),
            artboard_id: animation_node_artboard_id(node, &parent_id_by_id, &kind_by_id),
            data: node.data.clone(),
        });
    }
    (nodes, diagnostics)
}

fn animation_node_artboard_id(
    node: &ProjectAnimationNodePayload,
    parent_id_by_id: &HashMap<&str, &str>,
    kind_by_id: &HashMap<&str, &str>,
) -> Option<String> {
    let mut current = node.parent_id.as_deref();
    let mut visited = HashSet::new();
    while let Some(node_id) = current {
        if !visited.insert(node_id) {
            // Shared document lowering owns the user-facing ancestry-cycle
            // diagnostic. This legacy projection must still be total so the
            // compiler can return that diagnostic instead of looping.
            return None;
        }
        if kind_by_id.get(node_id).copied() == Some("artboard") {
            return Some(node_id.to_string());
        }
        current = parent_id_by_id.get(node_id).copied();
    }
    None
}

fn data_object(node: &ProjectAnimationNodeProjection) -> Option<&Map<String, Value>> {
    node.data.as_object()
}

fn data_string(data: Option<&Map<String, Value>>, key: &str, fallback: &str) -> String {
    data.and_then(|data| data.get(key))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn optional_data_string(
    data: Option<&Map<String, Value>>,
    key: &str,
    fallback: Option<&str>,
) -> Option<String> {
    if let Some(value) = data
        .and_then(|data| data.get(key))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        return Some(value.to_string());
    }
    fallback
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn data_number(data: Option<&Map<String, Value>>, key: &str, fallback: f64) -> Value {
    data.and_then(|data| data.get(key))
        .filter(|value| value.as_f64().is_some())
        .cloned()
        .unwrap_or_else(|| json!(fallback))
}

fn data_boolean(data: Option<&Map<String, Value>>, key: &str) -> Option<bool> {
    data.and_then(|data| data.get(key)).and_then(Value::as_bool)
}

fn data_array(data: Option<&Map<String, Value>>, key: &str) -> Vec<Value> {
    data.and_then(|data| data.get(key))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Converts durable semantic `fireEvent.eventId` references into the private
/// compatibility key consumed by the runtime animation graph wire format.
pub fn normalize_semantic_fire_event_reference(value: Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(normalize_semantic_fire_event_reference)
                .collect(),
        ),
        Value::Object(mut object) => {
            for value in object.values_mut() {
                *value = normalize_semantic_fire_event_reference(std::mem::take(value));
            }
            let is_fire_event = object.get("type").and_then(Value::as_str) == Some("fireEvent");
            let semantic_event_id = is_fire_event
                .then(|| {
                    object
                        .get("eventId")
                        .and_then(Value::as_str)
                        .filter(|event_id| !event_id.is_empty())
                        .map(str::to_string)
                })
                .flatten();
            if is_fire_event {
                object.remove("eventId");
            }
            if let Some(event_id) = semantic_event_id {
                object.insert(
                    "eventObjectKey".to_string(),
                    Value::String(format!("event/{event_id}")),
                );
            }
            Value::Object(object)
        }
        value => value,
    }
}

fn data_array_with_semantic_event_references(
    data: Option<&Map<String, Value>>,
    key: &str,
) -> Vec<Value> {
    data_array(data, key)
        .into_iter()
        .map(normalize_semantic_fire_event_reference)
        .collect()
}

fn data_record(data: Option<&Map<String, Value>>, key: &str) -> Option<Map<String, Value>> {
    data.and_then(|data| data.get(key))
        .and_then(Value::as_object)
        .cloned()
}

fn data_valid_string(
    data: Option<&Map<String, Value>>,
    key: &str,
    fallback: &str,
    is_valid: impl Fn(&str) -> bool,
) -> String {
    data.and_then(|data| data.get(key))
        .and_then(Value::as_str)
        .filter(|value| is_valid(value))
        .unwrap_or(fallback)
        .to_string()
}

fn insert_optional_string(object: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(value) = value {
        object.insert(key.to_string(), Value::String(value));
    }
}

fn insert_optional_bool(object: &mut Map<String, Value>, key: &str, value: Option<bool>) {
    if let Some(value) = value {
        object.insert(key.to_string(), Value::Bool(value));
    }
}

fn insert_optional_number(
    object: &mut Map<String, Value>,
    data: Option<&Map<String, Value>>,
    key: &str,
) {
    if data
        .and_then(|data| data.get(key))
        .and_then(Value::as_f64)
        .is_some()
    {
        object.insert(key.to_string(), data_number(data, key, 0.0));
    }
}

fn layer_state_type_is_valid(value: &str) -> bool {
    matches!(
        value,
        "entry" | "any" | "exit" | "animation" | "blend1D" | "blendDirect"
    )
}

fn blend_value_source_kind_is_valid(value: &str) -> bool {
    matches!(value, "literal" | "stateMachineInput" | "bindableProperty")
}

fn sorted_children_of_kind<'a>(
    children_by_parent_id: &HashMap<String, Vec<&'a ProjectAnimationNodeProjection>>,
    parent_id: &str,
    kind: &str,
) -> Vec<&'a ProjectAnimationNodeProjection> {
    let mut children = children_by_parent_id
        .get(parent_id)
        .map(|children| {
            children
                .iter()
                .copied()
                .filter(|child| child.kind == kind)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    children.sort_by(|left, right| compare_animation_projection_nodes(left, right));
    children
}

fn project_blend_value_source(value: Option<&Value>) -> Value {
    if let Some(Value::Object(object)) = value {
        if object
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(blend_value_source_kind_is_valid)
        {
            return Value::Object(object.clone());
        }
    }
    json!({ "kind": "literal", "value": 0 })
}

fn project_blend_animation_1d(node: &ProjectAnimationNodeProjection) -> Value {
    let data = data_object(node);
    json!({
        "id": data_string(data, "id", &node.id),
        "animationId": data_string(data, "animationId", ""),
        "value": data_number(data, "value", 0.0),
    })
}

fn project_blend_animation_direct(node: &ProjectAnimationNodeProjection) -> Value {
    let data = data_object(node);
    json!({
        "id": data_string(data, "id", &node.id),
        "animationId": data_string(data, "animationId", ""),
        "mix": project_blend_value_source(data.and_then(|data| data.get("mix"))),
    })
}

fn project_layer_state(
    node: &ProjectAnimationNodeProjection,
    children_by_parent_id: &HashMap<String, Vec<&ProjectAnimationNodeProjection>>,
) -> Value {
    let data = data_object(node);
    let state_type = data_valid_string(data, "type", "animation", layer_state_type_is_valid);
    let mut object = Map::new();
    object.insert(
        "id".to_string(),
        Value::String(data_string(data, "id", &node.id)),
    );
    object.insert("type".to_string(), Value::String(state_type.clone()));
    insert_optional_bool(&mut object, "random", data_boolean(data, "random"));
    insert_optional_bool(&mut object, "reset", data_boolean(data, "reset"));
    if data
        .and_then(|data| data.get("fireActions"))
        .and_then(Value::as_array)
        .is_some()
    {
        object.insert(
            "fireActions".to_string(),
            Value::Array(data_array_with_semantic_event_references(
                data,
                "fireActions",
            )),
        );
    }

    if matches!(state_type.as_str(), "entry" | "any" | "exit") {
        return Value::Object(object);
    }

    if state_type == "blend1D" {
        let blend_animation_children =
            sorted_children_of_kind(children_by_parent_id, &node.id, BLEND_ANIMATION_NODE_TYPE);
        object.insert(
            "value".to_string(),
            project_blend_value_source(data.and_then(|data| data.get("value"))),
        );
        object.insert(
            "animations".to_string(),
            Value::Array(if blend_animation_children.is_empty() {
                data_array(data, "animations")
            } else {
                blend_animation_children
                    .iter()
                    .map(|animation| project_blend_animation_1d(animation))
                    .collect()
            }),
        );
        return Value::Object(object);
    }

    if state_type == "blendDirect" {
        let blend_animation_children =
            sorted_children_of_kind(children_by_parent_id, &node.id, BLEND_ANIMATION_NODE_TYPE);
        object.insert(
            "animations".to_string(),
            Value::Array(if blend_animation_children.is_empty() {
                data_array(data, "animations")
            } else {
                blend_animation_children
                    .iter()
                    .map(|animation| project_blend_animation_direct(animation))
                    .collect()
            }),
        );
        return Value::Object(object);
    }

    object.insert(
        "animationId".to_string(),
        Value::String(data_string(data, "animationId", "")),
    );
    insert_optional_number(&mut object, data, "speed");
    Value::Object(object)
}

fn project_state_transition(node: &ProjectAnimationNodeProjection) -> Value {
    let data = data_object(node);
    let mut object = Map::new();
    object.insert(
        "id".to_string(),
        Value::String(data_string(data, "id", &node.id)),
    );
    object.insert(
        "fromStateId".to_string(),
        Value::String(data_string(data, "fromStateId", "")),
    );
    object.insert(
        "toStateId".to_string(),
        Value::String(data_string(data, "toStateId", "")),
    );
    object.insert(
        "conditions".to_string(),
        Value::Array(data_array(data, "conditions")),
    );
    if data
        .and_then(|data| data.get("fireActions"))
        .and_then(Value::as_array)
        .is_some()
    {
        object.insert(
            "fireActions".to_string(),
            Value::Array(data_array_with_semantic_event_references(
                data,
                "fireActions",
            )),
        );
    }
    insert_optional_number(&mut object, data, "mix");
    if let Some(mode) = data
        .and_then(|data| data.get("mixTimeMode"))
        .and_then(Value::as_str)
        .filter(|mode| *mode == "milliseconds" || *mode == "normalized")
    {
        object.insert("mixTimeMode".to_string(), Value::String(mode.to_string()));
    }
    // The document keeps a non-normalized exit time in milliseconds, with or
    // without the mode written, as the shared lowering reads it. The graph's
    // non-normalized exit-time vocabulary is seconds, which the compiler
    // converts back to the runtime's millisecond integer.
    let exit_time = data
        .and_then(|data| data.get("exitTime"))
        .and_then(Value::as_f64);
    match data
        .and_then(|data| data.get("exitTimeMode"))
        .and_then(Value::as_str)
    {
        Some(mode @ ("seconds" | "normalized")) => {
            insert_optional_number(&mut object, data, "exitTime");
            object.insert("exitTimeMode".to_string(), Value::String(mode.to_string()));
        }
        None | Some("milliseconds") => {
            if let Some(exit_time) = exit_time {
                object.insert("exitTime".to_string(), json!(exit_time / 1000.0));
                object.insert("exitTimeMode".to_string(), json!("seconds"));
            }
        }
        Some(_) => insert_optional_number(&mut object, data, "exitTime"),
    }
    insert_optional_number(&mut object, data, "randomWeight");
    insert_optional_bool(
        &mut object,
        "enableExitTime",
        data_boolean(data, "enableExitTime"),
    );
    insert_optional_bool(
        &mut object,
        "enableEarlyExit",
        data_boolean(data, "enableEarlyExit"),
    );
    insert_optional_bool(
        &mut object,
        "pauseOnExit",
        data_boolean(data, "pauseOnExit"),
    );
    Value::Object(object)
}

fn project_state_machine_layer(
    node: &ProjectAnimationNodeProjection,
    children_by_parent_id: &HashMap<String, Vec<&ProjectAnimationNodeProjection>>,
) -> Value {
    let data = data_object(node);
    let state_children =
        sorted_children_of_kind(children_by_parent_id, &node.id, LAYER_STATE_NODE_TYPE);
    let transition_children =
        sorted_children_of_kind(children_by_parent_id, &node.id, STATE_TRANSITION_NODE_TYPE);
    let states = if state_children.is_empty() {
        data_array_with_semantic_event_references(data, "states")
    } else {
        state_children
            .iter()
            .map(|state| project_layer_state(state, children_by_parent_id))
            .collect()
    };
    let transitions = if transition_children.is_empty() {
        data_array_with_semantic_event_references(data, "transitions")
    } else {
        transition_children
            .iter()
            .map(|transition| project_state_transition(transition))
            .collect()
    };

    let mut object = Map::new();
    object.insert(
        "id".to_string(),
        Value::String(data_string(data, "id", &node.id)),
    );
    insert_optional_string(
        &mut object,
        "name",
        optional_data_string(data, "name", node.name.as_deref()),
    );
    object.insert("states".to_string(), Value::Array(states));
    object.insert("transitions".to_string(), Value::Array(transitions));
    Value::Object(object)
}

fn project_state_machine(
    node: &ProjectAnimationNodeProjection,
    children_by_parent_id: &HashMap<String, Vec<&ProjectAnimationNodeProjection>>,
) -> Value {
    let data = data_object(node);
    let layer_children = sorted_children_of_kind(
        children_by_parent_id,
        &node.id,
        STATE_MACHINE_LAYER_NODE_TYPE,
    );
    let layers = if layer_children.is_empty() {
        data_array_with_semantic_event_references(data, "layers")
    } else {
        layer_children
            .iter()
            .map(|layer| project_state_machine_layer(layer, children_by_parent_id))
            .collect()
    };

    let mut object = Map::new();
    object.insert(
        "id".to_string(),
        Value::String(data_string(data, "id", &node.id)),
    );
    insert_optional_string(
        &mut object,
        "name",
        optional_data_string(data, "name", node.name.as_deref()),
    );
    if let Some(artboard_id) = &node.artboard_id {
        object.insert("artboardId".to_string(), Value::String(artboard_id.clone()));
    }
    object.insert(
        "inputs".to_string(),
        Value::Array(data_array(data, "inputs")),
    );
    object.insert(
        "listeners".to_string(),
        Value::Array(data_array_with_semantic_event_references(data, "listeners")),
    );
    object.insert("layers".to_string(), Value::Array(layers));
    Value::Object(object)
}

fn raw_data_object(node: &ProjectAnimationNodePayload) -> Option<&Map<String, Value>> {
    node.data.as_object()
}

fn resolve_raw_node_artboard_id(
    node_id: &str,
    parent_id_by_id: &HashMap<&str, &str>,
    kind_by_id: &HashMap<&str, &str>,
) -> Option<String> {
    let mut current = Some(node_id);
    while let Some(current_id) = current {
        if kind_by_id.get(current_id).copied() == Some(ARTBOARD_NODE_TYPE) {
            return Some(current_id.to_string());
        }
        if let Some(artboard_id) = current_id
            .strip_suffix("::view_tree")
            .or_else(|| current_id.strip_suffix("::animation_tree"))
        {
            if kind_by_id.get(artboard_id).copied() == Some(ARTBOARD_NODE_TYPE) {
                return Some(artboard_id.to_string());
            }
        }
        current = parent_id_by_id.get(current_id).copied();
    }
    None
}

fn generated_start_animation_id_part(value: &str) -> String {
    let mut out = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed
    }
}

fn read_project_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn design_system_tokens_by_id(
    project: &ProjectAnimationSnapshotPayload,
) -> HashMap<String, Map<String, Value>> {
    let mut out = HashMap::new();
    let Some(design_system) = project.design_system.as_object() else {
        return out;
    };
    let Some(design_systems) = design_system.get("designSystems").and_then(Value::as_array) else {
        return out;
    };

    for entry in design_systems {
        let Some(object) = entry.as_object() else {
            continue;
        };
        let id = read_project_string(object.get("designSystemId"))
            .or_else(|| read_project_string(object.get("id")));
        let Some(id) = id else {
            continue;
        };
        let Some(tokens) = object.get("tokens").and_then(Value::as_object) else {
            continue;
        };
        out.insert(id, tokens.clone());
    }

    out
}

fn project_default_design_system_id(project: &ProjectAnimationSnapshotPayload) -> Option<String> {
    project
        .project
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("designSystem"))
        .and_then(Value::as_object)
        .and_then(|design_system| read_project_string(design_system.get("defaultDesignSystemId")))
}

fn design_tokens_for_artboard(
    project: &ProjectAnimationSnapshotPayload,
    tokens_by_id: &HashMap<String, Map<String, Value>>,
    artboard_id: &str,
) -> Map<String, Value> {
    let binding = project
        .design_system
        .as_object()
        .and_then(|design_system| design_system.get("screenDesignSystems"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .find(|entry| read_project_string(entry.get("screenId")).as_deref() == Some(artboard_id));
    let design_system_id = binding
        .and_then(|entry| read_project_string(entry.get("designSystemId")))
        .or_else(|| project_default_design_system_id(project));
    let mut out = design_system_id
        .and_then(|id| tokens_by_id.get(&id).cloned())
        .unwrap_or_default();

    if let Some(overrides) = binding
        .and_then(|entry| entry.get("overrides"))
        .and_then(Value::as_object)
    {
        for (key, value) in overrides {
            out.insert(key.clone(), value.clone());
        }
    }

    out
}

fn raw_project_view_hidden(node: &ProjectAnimationNodePayload) -> bool {
    raw_data_object(node)
        .and_then(|data| data.get("view"))
        .and_then(Value::as_object)
        .and_then(|view| view.get("hidden"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn raw_project_view_or_ancestor_hidden(
    node_id: &str,
    nodes_by_id: &HashMap<&str, &ProjectAnimationNodePayload>,
    parent_id_by_id: &HashMap<&str, &str>,
    kind_by_id: &HashMap<&str, &str>,
) -> bool {
    let mut current = Some(node_id);
    while let Some(current_id) = current {
        if kind_by_id.get(current_id).copied() == Some(VIEW_NODE_TYPE) {
            if nodes_by_id
                .get(current_id)
                .is_some_and(|node| raw_project_view_hidden(node))
            {
                return true;
            }
        }
        current = parent_id_by_id.get(current_id).copied();
    }
    false
}

fn component_type_eq(component_type: Option<&str>, expected: &str) -> bool {
    component_type
        .map(|value| value.eq_ignore_ascii_case(expected))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Default)]
struct PressableVisualStyle {
    fill_color: Option<u32>,
    border_color: Option<u32>,
    opacity: Option<f32>,
}

#[derive(Debug, Clone)]
struct PressableVisualProperty {
    id_part: &'static str,
    object_key: String,
    property_key: u16,
    value_type: &'static str,
    mix_behavior: &'static str,
    base_value: Value,
    pressed_value: Value,
}

#[derive(Debug, Clone, Default)]
struct GeneratedPressableVisualStateMachineParts {
    inputs: Vec<Value>,
    listeners: Vec<Value>,
    layers: Vec<Value>,
}

struct GeneratedPressableVisualStateArtifacts {
    linear_animations: Vec<Value>,
    parts_by_artboard_id: BTreeMap<String, GeneratedPressableVisualStateMachineParts>,
}

fn flattened_authored_style(value: Option<&Value>) -> Map<String, Value> {
    let mut style = Map::new();
    if let Some(value) = value {
        flatten_style_value(value, &mut style);
    }
    style
}

fn positive_finite_style_number(value: f32) -> Option<f32> {
    (value > 0.0 && value.is_finite()).then_some(value)
}

fn raw_view_props_style(props: &Map<String, Value>) -> Option<&Value> {
    props.get("style")
}

fn raw_style_uniform_border_width(
    style: Option<&Value>,
    design_tokens: &Map<String, Value>,
) -> Option<f32> {
    let style = flattened_authored_style(style);
    let edges = authored_border_width_edges(&style, design_tokens)?;
    let values = [edges.top?, edges.right?, edges.bottom?, edges.left?];
    let first = positive_finite_style_number(values[0])?;
    values
        .iter()
        .all(|value| positive_finite_style_number(*value) == Some(first))
        .then_some(first)
}

fn pressable_visual_style_from_style(
    style: Option<&Value>,
    design_tokens: &Map<String, Value>,
    fill_color_keys: &[&str],
) -> PressableVisualStyle {
    let Some(style) = style else {
        return PressableVisualStyle::default();
    };
    let style = flattened_authored_style(Some(style));
    PressableVisualStyle {
        fill_color: first_color_field(&style, design_tokens, fill_color_keys),
        border_color: color_field(&style, design_tokens, "borderColor"),
        opacity: number_field(&style, design_tokens, "opacity").map(|value| value.clamp(0.0, 1.0)),
    }
}

fn pressable_base_visual_style(
    props: &Map<String, Value>,
    design_tokens: &Map<String, Value>,
) -> PressableVisualStyle {
    pressable_visual_style_from_style(
        raw_view_props_style(props),
        design_tokens,
        &["backgroundColor", "background", "fill", "color"],
    )
}

fn pressable_state_visual_style(
    props: &Map<String, Value>,
    prop_key: &str,
    design_tokens: &Map<String, Value>,
) -> PressableVisualStyle {
    pressable_visual_style_from_style(
        props.get(prop_key),
        design_tokens,
        &["backgroundColor", "background", "fill"],
    )
}

fn pressable_visual_properties(
    node_id: &str,
    props: &Map<String, Value>,
    design_tokens: &Map<String, Value>,
    base_style: &PressableVisualStyle,
    pressed_style: &PressableVisualStyle,
) -> Vec<PressableVisualProperty> {
    let mut properties = Vec::new();
    if let Some(pressed_color) = pressed_style.fill_color {
        properties.push(PressableVisualProperty {
            id_part: "background",
            object_key: format!("view_color/{node_id}"),
            property_key: RIVE_PROPERTY_SOLID_COLOR_VALUE,
            value_type: "color",
            mix_behavior: "discrete",
            base_value: json!(base_style.fill_color.unwrap_or(TRANSPARENT_COLOR)),
            pressed_value: json!(pressed_color),
        });
    }

    if let Some(pressed_opacity) = pressed_style.opacity {
        properties.push(PressableVisualProperty {
            id_part: "opacity",
            object_key: format!("view_shape/{node_id}"),
            property_key: RIVE_PROPERTY_WORLD_OPACITY,
            value_type: "number",
            mix_behavior: "interpolate",
            base_value: json!(base_style.opacity.unwrap_or(DEFAULT_OPACITY)),
            pressed_value: json!(pressed_opacity),
        });
    }

    if let Some(pressed_color) = pressed_style.border_color {
        if raw_style_uniform_border_width(raw_view_props_style(props), design_tokens).is_some() {
            properties.push(PressableVisualProperty {
                id_part: "border",
                object_key: format!("view_stroke_color/{node_id}"),
                property_key: RIVE_PROPERTY_SOLID_COLOR_VALUE,
                value_type: "color",
                mix_behavior: "discrete",
                base_value: json!(base_style
                    .border_color
                    .or(base_style.fill_color)
                    .unwrap_or(TRANSPARENT_COLOR)),
                pressed_value: json!(pressed_color),
            });
        }
    }

    properties
}

fn generated_pressable_visual_animation(
    host_id_part: &str,
    state_name: &str,
    artboard_id: &str,
    properties: &[PressableVisualProperty],
    value_for_property: impl Fn(&PressableVisualProperty) -> Value,
) -> Value {
    let mut keyed_objects_by_key = BTreeMap::<String, Vec<&PressableVisualProperty>>::new();
    for property in properties {
        keyed_objects_by_key
            .entry(property.object_key.clone())
            .or_default()
            .push(property);
    }

    let keyed_objects = keyed_objects_by_key
        .into_iter()
        .map(|(object_key, object_properties)| {
            json!({
                "id": format!("generated.nuxiePressable.{host_id_part}.{state_name}.object.{}", generated_start_animation_id_part(&object_key)),
                "objectKey": object_key,
                "keyedProperties": object_properties
                    .into_iter()
                    .map(|property| {
                        json!({
                            "id": format!("generated.nuxiePressable.{host_id_part}.{state_name}.property.{}", property.id_part),
                            "propertyKey": property.property_key,
                            "valueType": property.value_type,
                            "mixBehavior": property.mix_behavior,
                            "keyFrames": [{
                                "id": format!("generated.nuxiePressable.{host_id_part}.{state_name}.keyframe.{}", property.id_part),
                                "frame": 0,
                                "valueType": property.value_type,
                                "value": value_for_property(property),
                                "interpolation": { "type": "hold" }
                            }]
                        })
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect::<Vec<_>>();

    json!({
        "id": format!("generated.nuxiePressable.{host_id_part}.{state_name}"),
        "name": format!("Generated Nuxie Pressable {state_name}"),
        "artboardId": artboard_id,
        "fps": 60,
        "duration": 1,
        "speed": 1,
        "loopValue": 0,
        "keyedObjects": keyed_objects
    })
}

fn generated_pressable_visual_layer(host_id_part: &str) -> Value {
    let base = format!("generated.nuxiePressable.{host_id_part}");
    json!({
        "id": format!("{base}.layer"),
        "name": "Pressable Visual State",
        "states": [
            { "id": format!("{base}.entry"), "type": "entry" },
            { "id": format!("{base}.any"), "type": "any" },
            { "id": format!("{base}.exit"), "type": "exit" },
            {
                "id": format!("{base}.baseState"),
                "type": "animation",
                "animationId": format!("{base}.base"),
                "reset": true
            },
            {
                "id": format!("{base}.pressedState"),
                "type": "animation",
                "animationId": format!("{base}.pressed"),
                "reset": true
            }
        ],
        "transitions": [
            {
                "id": format!("{base}.transition.entryToBase"),
                "fromStateId": format!("{base}.entry"),
                "toStateId": format!("{base}.baseState"),
                "mix": 0
            },
            {
                "id": format!("{base}.transition.baseToPressed"),
                "fromStateId": format!("{base}.baseState"),
                "toStateId": format!("{base}.pressedState"),
                "mix": 0,
                "conditions": [{
                    "kind": "input",
                    "inputId": format!("{base}.isPressed"),
                    "comparator": "eq",
                    "value": true
                }]
            },
            {
                "id": format!("{base}.transition.pressedToBase"),
                "fromStateId": format!("{base}.pressedState"),
                "toStateId": format!("{base}.baseState"),
                "mix": 0,
                "conditions": [{
                    "kind": "input",
                    "inputId": format!("{base}.isPressed"),
                    "comparator": "eq",
                    "value": false
                }]
            }
        ]
    })
}

fn generated_pressable_visual_listener(
    host_id_part: &str,
    listener_type: &str,
    value: bool,
    target_object_key: &str,
) -> Value {
    let base = format!("generated.nuxiePressable.{host_id_part}");
    json!({
        "id": format!("{base}.listener.{listener_type}"),
        "targetObjectKey": target_object_key,
        "listenerType": listener_type,
        "actions": [{
            "id": format!("{base}.listener.{listener_type}.isPressed"),
            "type": "boolChange",
            "inputId": format!("{base}.isPressed"),
            "value": value
        }]
    })
}

fn append_json_array_property(machine: &mut Map<String, Value>, key: &str, mut values: Vec<Value>) {
    if values.is_empty() {
        return;
    }
    match machine.get_mut(key) {
        Some(Value::Array(existing)) => existing.append(&mut values),
        _ => {
            machine.insert(key.to_string(), Value::Array(values));
        }
    }
}

fn append_generated_pressable_visual_state_machines(
    state_machines: &mut Vec<Value>,
    parts_by_artboard_id: BTreeMap<String, GeneratedPressableVisualStateMachineParts>,
) {
    for (artboard_id, parts) in parts_by_artboard_id {
        if parts.inputs.is_empty() && parts.listeners.is_empty() && parts.layers.is_empty() {
            continue;
        }
        let active_machine_index = state_machines.iter().position(|machine| {
            machine
                .get("artboardId")
                .and_then(Value::as_str)
                .is_some_and(|machine_artboard_id| machine_artboard_id == artboard_id)
        });
        if let Some(index) = active_machine_index {
            let Value::Object(machine) = &mut state_machines[index] else {
                continue;
            };
            append_json_array_property(machine, "inputs", parts.inputs);
            append_json_array_property(machine, "listeners", parts.listeners);
            append_json_array_property(machine, "layers", parts.layers);
            continue;
        }

        let base = format!(
            "generated.nuxiePressable.{}",
            generated_start_animation_id_part(&artboard_id)
        );
        state_machines.push(json!({
            "id": base,
            "name": "Generated Nuxie Pressable Visual State",
            "artboardId": artboard_id,
            "inputs": parts.inputs,
            "listeners": parts.listeners,
            "layers": parts.layers
        }));
    }
}

fn append_missing_shared_generated_state_machines(
    state_machines: &mut Vec<Value>,
    mut generated_machines: Vec<Value>,
) {
    generated_machines.sort_by(|left, right| {
        let left_artboard_id = left
            .get("artboardId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let right_artboard_id = right
            .get("artboardId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        left_artboard_id.cmp(right_artboard_id).then_with(|| {
            left.get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .cmp(right.get("id").and_then(Value::as_str).unwrap_or_default())
        })
    });

    for generated_machine in generated_machines {
        let Some(artboard_id) = generated_machine.get("artboardId").and_then(Value::as_str) else {
            state_machines.push(generated_machine);
            continue;
        };
        if state_machines.iter().any(|machine| {
            machine
                .get("artboardId")
                .and_then(Value::as_str)
                .is_some_and(|machine_artboard_id| machine_artboard_id == artboard_id)
        }) {
            continue;
        }
        state_machines.push(generated_machine);
    }
}

#[derive(Debug, Clone)]
struct PressableVisualCandidate {
    id: String,
    artboard_id: String,
    props: Map<String, Value>,
}

fn project_node_view_object(node: &ProjectAnimationNodePayload) -> Option<Map<String, Value>> {
    raw_data_object(node)
        .and_then(|data| data.get("view"))
        .and_then(Value::as_object)
        .cloned()
}

fn view_object_node_type(object: &Map<String, Value>) -> String {
    read_project_string(object.get("type")).unwrap_or_else(|| "View".to_string())
}

fn view_object_component_type(object: &Map<String, Value>) -> Option<&str> {
    object
        .get("systemId")
        .or_else(|| object.get("componentType"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn view_object_props(object: &Map<String, Value>) -> Map<String, Value> {
    object
        .get("props")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn view_object_hidden(object: &Map<String, Value>) -> bool {
    object
        .get("hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn pressable_props_have_visual_state(props: &Map<String, Value>) -> bool {
    let pressed_style = flattened_authored_style(props.get("pressedStyle"));
    [
        "backgroundColor",
        "background",
        "fill",
        "borderColor",
        "opacity",
    ]
    .iter()
    .any(|key| pressed_style.contains_key(*key))
}

fn projection_result_contains_pressable_visual_state(result: Option<&Value>) -> bool {
    let Some(result) = result.and_then(Value::as_object) else {
        return false;
    };
    if result.get("kind").and_then(Value::as_str) != Some("Nodes") {
        return false;
    }
    result
        .get("nodes")
        .and_then(Value::as_array)
        .map(|nodes| {
            nodes.iter().any(|node| {
                node.as_object()
                    .is_some_and(|object| view_object_contains_pressable_visual_state(object, true))
            })
        })
        .unwrap_or(false)
}

fn view_object_contains_pressable_visual_state(
    object: &Map<String, Value>,
    parent_visible: bool,
) -> bool {
    if !parent_visible || view_object_hidden(object) {
        return false;
    }
    let node_type = view_object_node_type(object);
    if node_type == "Projection" {
        return ["body", "empty", "consequent", "alternate"]
            .iter()
            .any(|key| projection_result_contains_pressable_visual_state(object.get(*key)));
    }
    if node_type != "View" {
        return false;
    }
    let props = view_object_props(object);
    if component_type_eq(view_object_component_type(object), "Pressable")
        && pressable_props_have_visual_state(&props)
    {
        return true;
    }
    object
        .get("children")
        .and_then(Value::as_array)
        .map(|children| {
            children.iter().any(|child| {
                child.as_object().is_some_and(|child_object| {
                    view_object_contains_pressable_visual_state(child_object, true)
                })
            })
        })
        .unwrap_or(false)
}

fn collect_view_object_pressable_visual_candidates(
    object: &Map<String, Value>,
    fallback_id: String,
    artboard_id: &str,
    parent_visible: bool,
    out: &mut Vec<PressableVisualCandidate>,
    diagnostics: &mut Vec<ProjectAnimationProjectionDiagnostic>,
) {
    if !parent_visible {
        return;
    }
    let node_type = view_object_node_type(object);
    if node_type == "Projection" {
        let projection_id = read_project_string(object.get("id")).unwrap_or(fallback_id);
        let projection_kind = object
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if !view_object_contains_pressable_visual_state(object, true) {
            return;
        }
        let code = match projection_kind {
            "List" => "projection.list.backend_unsupported",
            "Conditional" => "projection.conditional.backend_unsupported",
            "Value" => "projection.scalar.backend_unsupported",
            _ => "projection.backend_unsupported",
        };
        diagnostics.push(ProjectAnimationProjectionDiagnostic {
            code: code.to_string(),
            severity: "error".to_string(),
            path: format!("$.document.nodes[{projection_id}].data.view"),
            message: format!(
                "Projection node '{projection_kind}' is not lowered by the native Rive animation projection yet."
            ),
        });
        return;
    }
    if node_type != "View" || view_object_hidden(object) {
        return;
    }
    let id = read_project_string(object.get("id")).unwrap_or(fallback_id);
    let props = view_object_props(object);
    if component_type_eq(view_object_component_type(object), "Pressable") {
        out.push(PressableVisualCandidate {
            id: id.clone(),
            artboard_id: artboard_id.to_string(),
            props: props.clone(),
        });
    }
    if let Some(children) = object.get("children").and_then(Value::as_array) {
        for (index, child) in children.iter().enumerate() {
            let Some(child_object) = child.as_object() else {
                continue;
            };
            collect_view_object_pressable_visual_candidates(
                child_object,
                format!("{id}::child_{index}"),
                artboard_id,
                true,
                out,
                diagnostics,
            );
        }
    }
}

fn collect_pressable_visual_candidates(
    project: &ProjectAnimationSnapshotPayload,
    nodes_by_id: &HashMap<&str, &ProjectAnimationNodePayload>,
    parent_id_by_id: &HashMap<&str, &str>,
    kind_by_id: &HashMap<&str, &str>,
    diagnostics: &mut Vec<ProjectAnimationProjectionDiagnostic>,
) -> Vec<PressableVisualCandidate> {
    let mut candidates = Vec::new();
    for node in project
        .document
        .nodes
        .iter()
        .filter(|node| raw_project_node_kind(node) == VIEW_NODE_TYPE)
    {
        if raw_project_view_or_ancestor_hidden(&node.id, nodes_by_id, parent_id_by_id, kind_by_id) {
            continue;
        }
        let Some(artboard_id) = resolve_raw_node_artboard_id(&node.id, parent_id_by_id, kind_by_id)
        else {
            continue;
        };
        let Some(object) = project_node_view_object(node) else {
            continue;
        };
        collect_view_object_pressable_visual_candidates(
            &object,
            node.id.clone(),
            &artboard_id,
            true,
            &mut candidates,
            diagnostics,
        );
    }
    candidates
}

fn generated_pressable_visual_state_artifacts(
    project: &ProjectAnimationSnapshotPayload,
    diagnostics: &mut Vec<ProjectAnimationProjectionDiagnostic>,
) -> GeneratedPressableVisualStateArtifacts {
    let nodes_by_id = project
        .document
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let parent_id_by_id = project
        .document
        .nodes
        .iter()
        .filter_map(|node| {
            node.parent_id
                .as_ref()
                .map(|parent_id| (node.id.as_str(), parent_id.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let kind_by_id = project
        .document
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), raw_project_node_kind(node)))
        .collect::<HashMap<_, _>>();

    let mut linear_animations = Vec::new();
    let mut parts_by_artboard_id =
        BTreeMap::<String, GeneratedPressableVisualStateMachineParts>::new();
    let tokens_by_id = design_system_tokens_by_id(project);

    let candidates = collect_pressable_visual_candidates(
        project,
        &nodes_by_id,
        &parent_id_by_id,
        &kind_by_id,
        diagnostics,
    );
    for candidate in candidates {
        let design_tokens =
            design_tokens_for_artboard(project, &tokens_by_id, &candidate.artboard_id);
        let target_object_key = format!("view_shape/{}", candidate.id);

        let base_style = pressable_base_visual_style(&candidate.props, &design_tokens);
        let pressed_style =
            pressable_state_visual_style(&candidate.props, "pressedStyle", &design_tokens);
        let properties = pressable_visual_properties(
            &candidate.id,
            &candidate.props,
            &design_tokens,
            &base_style,
            &pressed_style,
        );
        if properties.is_empty() {
            continue;
        }

        let host_id_part = generated_start_animation_id_part(&candidate.id);
        linear_animations.push(generated_pressable_visual_animation(
            &host_id_part,
            "base",
            &candidate.artboard_id,
            &properties,
            |property| property.base_value.clone(),
        ));
        linear_animations.push(generated_pressable_visual_animation(
            &host_id_part,
            "pressed",
            &candidate.artboard_id,
            &properties,
            |property| property.pressed_value.clone(),
        ));

        let parts = parts_by_artboard_id
            .entry(candidate.artboard_id.clone())
            .or_default();
        parts.inputs.push(json!({
            "id": format!("generated.nuxiePressable.{host_id_part}.isPressed"),
            "name": format!("__nuxie_pressable_{host_id_part}_is_pressed"),
            "type": "boolean",
            "defaultValue": false
        }));
        parts.listeners.push(generated_pressable_visual_listener(
            &host_id_part,
            "down",
            true,
            &target_object_key,
        ));
        let mut up_listener =
            generated_pressable_visual_listener(&host_id_part, "up", false, &target_object_key);
        // Contract (device-script-delivery plan, locked with the editor
        // preview workstream): screens with bound scripts invoke them via a
        // riv-native ScriptedListenerAction on the pressable's press-release
        // listener — the same objects the editor's in-editor script
        // execution consumes.
        if let Some(actions) = up_listener.get_mut("actions").and_then(Value::as_array_mut) {
            for script in project
                .screen_scripts
                .iter()
                .filter(|script| script.artboard_id == candidate.artboard_id)
            {
                actions.push(json!({
                    "id": format!(
                        "generated.nuxiePressable.{host_id_part}.listener.up.script.{}",
                        script.script_id
                    ),
                    "type": "scriptedAction",
                    "scriptAssetId": script.script_asset_id
                }));
            }
        }
        parts.listeners.push(up_listener);
        parts.listeners.push(generated_pressable_visual_listener(
            &host_id_part,
            "exit",
            false,
            &target_object_key,
        ));
        parts
            .layers
            .push(generated_pressable_visual_layer(&host_id_part));
    }

    GeneratedPressableVisualStateArtifacts {
        linear_animations,
        parts_by_artboard_id,
    }
}

fn project_data_bind(node: &ProjectAnimationNodeProjection) -> Value {
    let data = data_object(node);
    let mut object = Map::new();
    object.insert(
        "id".to_string(),
        Value::String(data_string(data, "id", &node.id)),
    );
    object.insert(
        "source".to_string(),
        data_record(data, "source")
            .map(Value::Object)
            .unwrap_or_else(|| json!({ "viewModelPathIds": [], "propertyId": 0 })),
    );
    object.insert(
        "target".to_string(),
        data_record(data, "target")
            .map(Value::Object)
            .unwrap_or_else(|| json!({ "kind": "blendValue", "stateId": "" })),
    );
    object.insert(
        "direction".to_string(),
        Value::String(
            data.and_then(|data| data.get("direction"))
                .and_then(Value::as_str)
                .filter(|direction| *direction == "toSource" || *direction == "twoWay")
                .unwrap_or("toTarget")
                .to_string(),
        ),
    );
    insert_optional_string(
        &mut object,
        "converterId",
        data.and_then(|data| data.get("converterId"))
            .and_then(Value::as_str)
            .map(ToString::to_string),
    );
    if let Some(flags) = data_record(data, "flags") {
        object.insert("flags".to_string(), Value::Object(flags));
    }
    Value::Object(object)
}

fn project_data_object(project: &ProjectAnimationSnapshotPayload) -> Option<&Map<String, Value>> {
    project
        .project
        .as_object()
        .and_then(|project| project.get("data"))
        .and_then(Value::as_object)
}

fn read_array_from_project_data(
    project: &ProjectAnimationSnapshotPayload,
    key: &str,
) -> Vec<Value> {
    project_data_object(project)
        .and_then(|data| data.get(key))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn read_converters_from_project_data(project: &ProjectAnimationSnapshotPayload) -> Value {
    project_data_object(project)
        .and_then(|data| data.get("converters"))
        .cloned()
        .unwrap_or_else(|| json!({}))
}

fn graph_projection_validation_diagnostics(
    snapshot: &Value,
) -> Vec<ProjectAnimationProjectionDiagnostic> {
    match serde_json::from_value::<AnimationGraphSnapshot>(snapshot.clone()) {
        Ok(snapshot) => validate_animation_graph_snapshot(&snapshot)
            .err()
            .map(|error| {
                vec![ProjectAnimationProjectionDiagnostic {
                    code: error.code.to_string(),
                    severity: "error".to_string(),
                    path: error.path,
                    message: "Animation graph snapshot failed native validation.".to_string(),
                }]
            })
            .unwrap_or_default(),
        Err(error) => vec![ProjectAnimationProjectionDiagnostic {
            code: "animation.schema.unknown_primitive".to_string(),
            severity: "error".to_string(),
            path: "$".to_string(),
            message: format!("Animation graph snapshot could not be decoded: {error}."),
        }],
    }
}

fn containing_deferred_state_machine_ids(
    project: &ProjectAnimationSnapshotPayload,
    deferred_node_ids: &HashSet<String>,
) -> HashSet<String> {
    let nodes_by_id = project
        .document
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let mut machine_ids = HashSet::new();
    for deferred_node_id in deferred_node_ids {
        let mut current = Some(deferred_node_id.as_str());
        let mut visited = HashSet::new();
        while let Some(node_id) = current {
            if !visited.insert(node_id) {
                break;
            }
            let Some(node) = nodes_by_id.get(node_id).copied() else {
                break;
            };
            if raw_project_node_kind(node) == STATE_MACHINE_NODE_TYPE {
                machine_ids.insert(node.id.clone());
                break;
            }
            current = node.parent_id.as_deref();
        }
    }
    machine_ids
}

fn legacy_artboard_view_model_defaults(
    project: &ProjectAnimationSnapshotPayload,
) -> Vec<ProjectAnimationArtboardViewModelDefault> {
    let Some(defaults) = project_data_object(project)
        .and_then(|data| data.get("defaultViewModelsByArtboardId"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = defaults
        .iter()
        .filter_map(|(artboard_id, value)| {
            let value = value.as_object()?;
            let view_model_node_id = value
                .get("viewModelId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())?;
            let instance_node_id = value
                .get("instanceId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(ToString::to_string);
            Some(ProjectAnimationArtboardViewModelDefault {
                artboard_id: artboard_id.clone(),
                view_model_node_id: view_model_node_id.to_string(),
                instance_node_id,
            })
        })
        .collect::<Vec<_>>();
    out.sort_by(|left, right| left.artboard_id.cmp(&right.artboard_id));
    out
}

fn has_durable_animation_authority(project: &ProjectAnimationSnapshotPayload) -> bool {
    let kind_by_node_id = project
        .document
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), raw_project_node_kind(node)))
        .collect::<HashMap<_, _>>();

    project.document.nodes.iter().any(|node| {
        let kind = raw_project_node_kind(node);
        kind == VIEW_MODEL_NODE_TYPE
            || kind == VIEW_MODEL_INSTANCE_NODE_TYPE
            || (kind == ARTBOARD_NODE_TYPE
                && node
                    .data
                    .as_object()
                    .is_some_and(|data| data.contains_key("viewModelDefaults")))
            || (kind == DATA_BIND_NODE_TYPE
                && node.parent_id.as_deref().is_some_and(|parent_id| {
                    kind_by_node_id.get(parent_id).copied() == Some(ANIMATION_TREE_NODE_TYPE)
                }))
    })
}

pub fn project_animation_graph_projection(
    project: &ProjectAnimationSnapshotPayload,
) -> ProjectAnimationGraphProjection {
    let document_source = project_animation_document_source(project);
    let document_lowering = lower_document_for_compatibility_animation_projection(
        &document_source,
        &DocumentEnvironment::default(),
    );
    let has_durable_authority = has_durable_animation_authority(project);
    let durable_view_models = animation_graph_view_model_values(&document_lowering.view_models);
    let (durable_view_model_instances, view_model_instance_bridge_error) =
        match animation_graph_view_model_instance_values(&document_lowering.view_models) {
            Ok(instances) => (instances, None),
            Err(error) => (Vec::new(), Some(error)),
        };
    let durable_data_binds = animation_graph_data_bind_values(&document_lowering.animation_trees);
    // Compatibility state is a whole-snapshot mode, never a per-row merge.
    // Once any durable ViewModel authority exists, project.data contributes no
    // executable ViewModel state.
    let mut defaults_by_artboard_id = if has_durable_authority {
        BTreeMap::new()
    } else {
        legacy_artboard_view_model_defaults(project)
            .into_iter()
            .map(|default| (default.artboard_id.clone(), default))
            .collect::<BTreeMap<_, _>>()
    };
    for artboard in &document_lowering.artboards {
        let Some(defaults) = &artboard.view_model_defaults else {
            continue;
        };
        defaults_by_artboard_id.insert(
            artboard.id.clone(),
            ProjectAnimationArtboardViewModelDefault {
                artboard_id: artboard.id.clone(),
                view_model_node_id: defaults.view_model_node_id.clone(),
                instance_node_id: Some(defaults.instance_node_id.clone()),
            },
        );
    }
    let artboard_view_model_defaults = defaults_by_artboard_id.into_values().collect::<Vec<_>>();
    let deferred_node_ids = document_lowering
        .animation_diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "animation.family.deferred")
        .map(|diagnostic| diagnostic.node_id.clone())
        .collect::<HashSet<_>>();
    let deferred_machine_ids = containing_deferred_state_machine_ids(project, &deferred_node_ids);
    let compatibility_data_bind_node_ids = (!has_durable_authority)
        .then(|| {
            project
                .document
                .nodes
                .iter()
                .filter(|node| {
                    raw_project_node_kind(node) == DATA_BIND_NODE_TYPE
                        && node.parent_id.as_deref() == Some(project.document.root_id.as_str())
                })
                .map(|node| node.id.as_str())
                .collect::<HashSet<_>>()
        })
        .unwrap_or_default();
    let mut diagnostics = document_lowering
        .animation_diagnostics
        .into_iter()
        // Deferred families remain visible to the editor mount preflight, but
        // this compiler already projects those families through its existing
        // state-machine/composition lowering below. Do not turn that explicit
        // editor capability boundary into a publish warning or regression.
        .filter(|diagnostic| {
            diagnostic.code != "animation.family.deferred"
                && !(!has_durable_authority
                    && diagnostic.code == "animation.viewmodel.legacy_project_data")
                && !(diagnostic.code == "animation.node.invalid_parent"
                    && compatibility_data_bind_node_ids.contains(diagnostic.node_id.as_str()))
        })
        .map(|diagnostic| ProjectAnimationProjectionDiagnostic {
            code: diagnostic.code,
            severity: diagnostic.severity,
            path: diagnostic.path,
            message: diagnostic.message,
        })
        .collect::<Vec<_>>();
    if let Some(error) = view_model_instance_bridge_error {
        diagnostics.push(ProjectAnimationProjectionDiagnostic {
            code: error.code,
            severity: "error".to_string(),
            path: error.path,
            message: error.message,
        });
    }
    let mut linear_animations =
        animation_graph_linear_animation_values(&document_lowering.animation_trees);
    let events = animation_graph_event_values(&document_lowering.animation_trees);
    let mut shared_state_machines_by_id =
        animation_graph_state_machine_values(&document_lowering.animation_trees)
            .into_iter()
            .filter_map(|machine| {
                let id = machine.get("id")?.as_str()?.to_string();
                (!deferred_machine_ids.contains(&id)).then_some((id, machine))
            })
            .collect::<HashMap<_, _>>();
    let (nodes, node_diagnostics) = project_animation_nodes(project);
    diagnostics.extend(node_diagnostics);
    let mut children_by_parent_id: HashMap<String, Vec<&ProjectAnimationNodeProjection>> =
        HashMap::new();
    for node in &nodes {
        if let Some(parent_id) = &node.parent_id {
            children_by_parent_id
                .entry(parent_id.clone())
                .or_default()
                .push(node);
        }
    }

    let mut sorted_nodes = nodes.iter().collect::<Vec<_>>();
    sorted_nodes.sort_by(|left, right| compare_animation_projection_nodes(left, right));
    let mut state_machines = sorted_nodes
        .iter()
        .filter(|node| node.kind == STATE_MACHINE_NODE_TYPE)
        .map(|node| {
            shared_state_machines_by_id
                .remove(&node.id)
                .unwrap_or_else(|| project_state_machine(node, &children_by_parent_id))
        })
        .collect::<Vec<_>>();
    let shared_generated_state_machines = shared_state_machines_by_id
        .into_values()
        .collect::<Vec<_>>();
    let pressable_visual_state_artifacts =
        generated_pressable_visual_state_artifacts(project, &mut diagnostics);
    linear_animations.extend(pressable_visual_state_artifacts.linear_animations);
    append_generated_pressable_visual_state_machines(
        &mut state_machines,
        pressable_visual_state_artifacts.parts_by_artboard_id,
    );
    // Retain shared-lowering machines only for artboards that remain
    // otherwise unplayable after native Pressable visual generation.
    append_missing_shared_generated_state_machines(
        &mut state_machines,
        shared_generated_state_machines,
    );
    let mut durable_data_binds_by_node_id = durable_data_binds
        .into_iter()
        .filter_map(|data_bind| {
            let node_id = data_bind.get("id")?.as_str()?.to_string();
            Some((node_id, data_bind))
        })
        .collect::<HashMap<_, _>>();
    let raw_kind_by_node_id = project
        .document
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), raw_project_node_kind(node)))
        .collect::<HashMap<_, _>>();
    let data_binds = sorted_nodes
        .iter()
        .filter(|node| node.kind == DATA_BIND_NODE_TYPE)
        .filter_map(|node| {
            let is_retained_tree_bind = node.parent_id.as_deref().is_some_and(|parent_id| {
                raw_kind_by_node_id.get(parent_id).copied() == Some(ANIMATION_TREE_NODE_TYPE)
            });
            if has_durable_authority {
                return is_retained_tree_bind
                    .then(|| durable_data_binds_by_node_id.remove(&node.id))
                    .flatten();
            }
            (node.parent_id.as_deref() == Some(project.document.root_id.as_str()))
                .then(|| project_data_bind(node))
        })
        .collect::<Vec<_>>();

    let view_models = if has_durable_authority {
        durable_view_models
    } else {
        read_array_from_project_data(project, "viewModels")
    };
    let view_model_instances = if has_durable_authority {
        durable_view_model_instances
    } else {
        read_array_from_project_data(project, "viewModelInstances")
    };

    let mut converters = read_converters_from_project_data(project);
    let generated_converters =
        animation_graph_generated_converter_values(&document_lowering.converters);
    if !generated_converters.is_empty() {
        if let Some(converters) = converters.as_object_mut() {
            converters.extend(generated_converters);
        }
    }
    let snapshot = json!({
        "schemaVersion": 1,
        "kind": "animationGraphSnapshot",
        "linearAnimations": linear_animations,
        "events": events,
        "stateMachines": state_machines,
        "viewModels": view_models,
        "viewModelInstances": view_model_instances,
        "converters": converters,
        "dataBinds": data_binds,
    });
    diagnostics.extend(graph_projection_validation_diagnostics(&snapshot));

    ProjectAnimationGraphProjection {
        snapshot,
        diagnostics,
        artboard_view_model_defaults,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_generated_machine_fills_only_an_unplayable_artboard() {
        let generated = json!({
            "id": "generated.nuxieNestedDispatch.screen",
            "artboardId": "screen",
            "inputs": [],
            "listeners": [],
            "layers": []
        });
        let mut state_machines = Vec::new();

        append_missing_shared_generated_state_machines(
            &mut state_machines,
            vec![generated.clone()],
        );

        assert_eq!(state_machines, vec![generated]);
    }

    #[test]
    fn shared_generated_machine_does_not_mutate_an_existing_player() {
        let existing = json!({
            "id": "generated.nuxiePressable.screen",
            "artboardId": "screen",
            "inputs": [{ "id": "pressed" }],
            "listeners": [{ "id": "down" }],
            "layers": [{ "id": "visual" }]
        });
        let mut state_machines = vec![existing.clone()];

        append_missing_shared_generated_state_machines(
            &mut state_machines,
            vec![json!({
                "id": "generated.nuxieNestedDispatch.screen",
                "artboardId": "screen",
                "inputs": [],
                "listeners": [],
                "layers": [{ "id": "nested-dispatch" }]
            })],
        );

        assert_eq!(state_machines, vec![existing]);
    }

    #[test]
    fn shared_generated_machines_are_appended_deterministically() {
        let mut state_machines = Vec::new();

        append_missing_shared_generated_state_machines(
            &mut state_machines,
            vec![
                json!({ "id": "machine.z", "artboardId": "screen-b" }),
                json!({ "id": "machine.b", "artboardId": "screen-a" }),
                json!({ "id": "machine.a", "artboardId": "screen-a" }),
            ],
        );

        assert_eq!(
            state_machines
                .iter()
                .map(|machine| machine["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["machine.a", "machine.z"]
        );
    }

    fn node(id: &str, parent_id: Option<&str>, order_key: &str, kind: &str, data: Value) -> Value {
        json!({
            "id": id,
            "projectId": "project-1",
            "parentId": parent_id,
            "orderKey": order_key,
            "kind": kind,
            "type": kind,
            "data": data
        })
    }

    #[test]
    fn projects_animation_graph_from_project_snapshot_nodes() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": {
                "id": "project-1",
                "data": {
                    "viewModels": [],
                    "viewModelInstances": [],
                    "converters": {}
                }
            },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1::animation_tree", Some("root"), "1", "animation_tree", json!({ "kind": "animation_tree" })),
                    node("animation.fade", Some("screen-1::animation_tree"), "2", "linear_animation", json!({
                        "fps": 60,
                        "duration": 60,
                        "speed": 1,
                        "loopValue": 0
                    })),
                    node("object.fade", Some("animation.fade"), "3", "keyed_object", json!({
                        "objectKey": "view_shape/title"
                    })),
                    node("property.fade", Some("object.fade"), "4", "keyed_property", json!({
                        "propertyKey": 13,
                        "valueType": "number",
                        "mixBehavior": "interpolate"
                    })),
                    node("frame.fade.0", Some("property.fade"), "5", "key_frame", json!({
                        "frame": 0,
                        "valueType": "number",
                        "value": 0
                    })),
                    node("frame.fade.60", Some("property.fade"), "6", "key_frame", json!({
                        "frame": 60,
                        "valueType": "number",
                        "value": 100
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert_eq!(
            projection.snapshot["linearAnimations"][0]["id"],
            "animation.fade"
        );
        assert_eq!(
            projection.snapshot["linearAnimations"][0]["keyedObjects"][0]["objectKey"],
            "view_shape/title"
        );
    }

    #[test]
    fn projects_supported_machine_and_event_from_shared_semantic_lowering() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("screen::animation_tree", Some("screen"), "2", "animation_tree", json!({ "kind": "animation_tree" })),
                    node("animation.idle", Some("screen::animation_tree"), "3", "linear_animation", json!({ "kind": "linear_animation", "fps": 60, "duration": 1 })),
                    node("animation.active", Some("screen::animation_tree"), "4", "linear_animation", json!({ "kind": "linear_animation", "fps": 60, "duration": 1 })),
                    node("machine.card", Some("screen::animation_tree"), "5", "state_machine", json!({
                        "kind": "state_machine",
                        "events": [{ "id": "event.done", "name": "Done" }],
                        "inputs": [{ "id": "input.activate", "name": "Activate", "type": "trigger" }],
                        "listeners": []
                    })),
                    node("layer.card", Some("machine.card"), "6", "state_machine_layer", json!({ "kind": "state_machine_layer" })),
                    node("state.entry", Some("layer.card"), "7", "layer_state", json!({ "kind": "layer_state", "type": "entry" })),
                    node("state.any", Some("layer.card"), "8", "layer_state", json!({ "kind": "layer_state", "type": "any" })),
                    node("state.exit", Some("layer.card"), "9", "layer_state", json!({ "kind": "layer_state", "type": "exit" })),
                    node("state.idle", Some("layer.card"), "a", "layer_state", json!({ "kind": "layer_state", "type": "animation", "animationId": "animation.idle" })),
                    node("state.active", Some("layer.card"), "b", "layer_state", json!({
                        "kind": "layer_state", "type": "animation", "animationId": "animation.active",
                        "fireActions": [{ "id": "action.done", "type": "fireEvent", "eventId": "event.done" }]
                    })),
                    node("transition.entry", Some("layer.card"), "c", "state_transition", json!({
                        "kind": "state_transition", "fromStateId": "state.entry", "toStateId": "state.idle", "conditions": [], "mix": 0
                    })),
                    node("transition.activate", Some("layer.card"), "d", "state_transition", json!({
                        "kind": "state_transition", "fromStateId": "state.any", "toStateId": "state.active", "mix": 0,
                        "conditions": [{ "kind": "input", "inputId": "input.activate", "comparator": "fired" }]
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert_eq!(projection.snapshot["events"].as_array().unwrap().len(), 1);
        assert_eq!(projection.snapshot["events"][0]["id"], "event.done");
        assert_eq!(projection.snapshot["events"][0]["artboardId"], "screen");
        let machine = &projection.snapshot["stateMachines"][0];
        assert_eq!(machine["id"], "machine.card");
        assert_eq!(machine["artboardId"], "screen");
        assert_eq!(machine["inputs"][0]["type"], "trigger");
        assert_eq!(
            machine["layers"][0]["states"][4]["fireActions"][0]["eventObjectKey"],
            "event/event.done"
        );
    }

    #[test]
    fn publish_order_and_compatibility_event_normalization_match_shared_lowering() {
        let missing_order = ProjectAnimationNodeProjection {
            id: "machine.missing".to_string(),
            parent_id: Some("tree".to_string()),
            order_key: None,
            kind: STATE_MACHINE_NODE_TYPE.to_string(),
            name: None,
            artboard_id: Some("screen".to_string()),
            data: json!({}),
        };
        let explicit_order = ProjectAnimationNodeProjection {
            id: "machine.explicit".to_string(),
            parent_id: Some("tree".to_string()),
            order_key: Some("0".to_string()),
            kind: STATE_MACHINE_NODE_TYPE.to_string(),
            name: None,
            artboard_id: Some("screen".to_string()),
            data: json!({}),
        };
        assert_eq!(
            compare_animation_projection_nodes(&missing_order, &explicit_order),
            std::cmp::Ordering::Less,
            "publish must use the same nullable orderKey semantics as shared/editor lowering"
        );

        let normalized = normalize_semantic_fire_event_reference(json!({
            "id": "action.done",
            "type": "fireEvent",
            "eventId": "event.semantic",
            "eventObjectKey": "event/legacy"
        }));
        assert_eq!(normalized["eventObjectKey"], "event/event.semantic");
        assert!(
            normalized.get("eventId").is_none(),
            "compatibility records cannot leak semantic-only eventId fields"
        );
    }

    /// A transition's exit time in the document is milliseconds unless it
    /// is normalized, whether or not the mode is written. It publishes as
    /// the same milliseconds when its machine takes the shared lowering and
    /// when a deferred descendant sends the machine through the
    /// compatibility lowering.
    #[test]
    fn exit_times_publish_the_same_through_both_machine_lowerings() {
        let machine = |id: &str, order: &str, deferred: bool| {
            let child = |name: &str| format!("{id}.{name}");
            let mut nodes = vec![
                node(
                    id,
                    Some("tree"),
                    &format!("{order}0"),
                    "state_machine",
                    json!({
                        "kind": "state_machine",
                        "events": [{ "id": child("done"), "name": "Done" }]
                    }),
                ),
                node(
                    &child("layer"),
                    Some(id),
                    &format!("{order}1"),
                    "state_machine_layer",
                    json!({ "kind": "state_machine_layer" }),
                ),
                node(
                    &child("entry"),
                    Some(&child("layer")),
                    &format!("{order}2"),
                    "layer_state",
                    json!({ "kind": "layer_state", "type": "entry" }),
                ),
                node(
                    &child("any"),
                    Some(&child("layer")),
                    &format!("{order}3"),
                    "layer_state",
                    json!({ "kind": "layer_state", "type": "any" }),
                ),
                node(
                    &child("exit"),
                    Some(&child("layer")),
                    &format!("{order}4"),
                    "layer_state",
                    json!({ "kind": "layer_state", "type": "exit" }),
                ),
                node(
                    &child("run"),
                    Some(&child("layer")),
                    &format!("{order}5"),
                    "layer_state",
                    json!({
                        "kind": "layer_state", "type": "animation", "animationId": "animation.run"
                    }),
                ),
            ];
            for (n, (exit_time, mode)) in [
                (json!(300), Some("milliseconds")),
                (json!(250), None),
                (json!(0.5), Some("normalized")),
            ]
            .into_iter()
            .enumerate()
            {
                let mut data = json!({
                    "kind": "state_transition",
                    "fromStateId": child("run"),
                    "toStateId": child("exit"),
                    "exitTime": exit_time,
                    "enableExitTime": true
                });
                if let Some(mode) = mode {
                    data["exitTimeMode"] = json!(mode);
                }
                nodes.push(node(
                    &child(&format!("transition.{n}")),
                    Some(&child("layer")),
                    &format!("{order}6{n}"),
                    "state_transition",
                    data,
                ));
            }
            if deferred {
                // A legacy fire action (an event named by its object key)
                // belongs to the compatibility lowering.
                let run = nodes
                    .iter_mut()
                    .find(|node| node["id"] == child("run").as_str())
                    .expect("the run state");
                run["data"]["fireActions"] = json!([{
                    "id": child("action"),
                    "type": "fireEvent",
                    "eventObjectKey": format!("event/{}", child("done"))
                }]);
            }
            nodes
        };
        let mut nodes = vec![
            node("root", None, "0", "root", json!({ "kind": "root" })),
            node(
                "screen",
                Some("root"),
                "1",
                "artboard",
                json!({ "kind": "artboard" }),
            ),
            node(
                "tree",
                Some("screen"),
                "2",
                "animation_tree",
                json!({ "kind": "animation_tree" }),
            ),
            node(
                "animation.run",
                Some("tree"),
                "3",
                "linear_animation",
                json!({
                    "kind": "linear_animation", "fps": 60, "duration": 60
                }),
            ),
        ];
        nodes.extend(machine("shared", "4", false));
        nodes.extend(machine("compatibility", "5", true));
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": { "rootId": "root", "nodes": nodes },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");
        let projection = project_animation_graph_projection(&payload);
        let graph: AnimationGraphSnapshot =
            serde_json::from_value(projection.snapshot).expect("the projected graph should parse");
        let published =
            crate::animation_graph::build_animation_graph_runtime_objects(&graph, &HashMap::new())
                .expect("the projected graph should publish");
        let exit_times = published
            .objects
            .iter()
            .filter(|object| object.type_key == crate::animation_graph::TYPE_STATE_TRANSITION)
            .map(|object| {
                object
                    .properties
                    .iter()
                    .find(|property| {
                        property.key == crate::animation_graph::PROP_STATE_TRANSITION_EXIT_TIME
                    })
                    .map(|property| property.value.clone())
                    .expect("a published exit time")
            })
            .collect::<Vec<_>>();
        use crate::runtime_graph::RuntimeGraphPropertyValueSpec::Uint;
        // Milliseconds as written, and a normalized 0.5 as Rive's percent.
        assert_eq!(
            exit_times,
            vec![
                Uint(300),
                Uint(250),
                Uint(50),
                Uint(300),
                Uint(250),
                Uint(50)
            ]
        );
    }

    #[test]
    fn deferred_machine_descendant_selects_legacy_lowering_for_its_machine() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("tree", Some("screen"), "2", "animation_tree", json!({ "kind": "animation_tree" })),
                    node("machine", Some("tree"), "3", "state_machine", json!({
                        "kind": "state_machine",
                        "events": [{ "id": "event.done", "name": "Done" }]
                    })),
                    node("layer", Some("machine"), "4", "state_machine_layer", json!({ "kind": "state_machine_layer" })),
                    node("entry", Some("layer"), "5", "layer_state", json!({ "kind": "layer_state", "type": "entry" })),
                    node("any", Some("layer"), "6", "layer_state", json!({ "kind": "layer_state", "type": "any" })),
                    node("exit", Some("layer"), "7", "layer_state", json!({ "kind": "layer_state", "type": "exit" })),
                    node("blend", Some("layer"), "8", "layer_state", json!({
                        "kind": "layer_state",
                        "type": "blendDirect",
                        "animations": [],
                        "fireActions": [{
                            "id": "action.done",
                            "type": "fireEvent",
                            "eventId": "event.done"
                        }]
                    })),
                    node("machine.supported", Some("tree"), "9", "state_machine", json!({ "kind": "state_machine" })),
                    node("layer.supported", Some("machine.supported"), "a", "state_machine_layer", json!({ "kind": "state_machine_layer" })),
                    node("entry.supported", Some("layer.supported"), "b", "layer_state", json!({ "kind": "layer_state", "type": "entry" })),
                    node("any.supported", Some("layer.supported"), "c", "layer_state", json!({ "kind": "layer_state", "type": "any" })),
                    node("exit.supported", Some("layer.supported"), "d", "layer_state", json!({ "kind": "layer_state", "type": "exit" }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        assert_eq!(
            containing_deferred_state_machine_ids(&payload, &HashSet::from(["blend".to_string()]),),
            HashSet::from(["machine".to_string()])
        );
        let projection = project_animation_graph_projection(&payload);
        assert_eq!(
            projection.snapshot["stateMachines"]
                .as_array()
                .expect("state machines")
                .iter()
                .map(|machine| machine["id"].as_str().expect("machine id"))
                .collect::<Vec<_>>(),
            vec!["machine", "machine.supported"],
            "mixed shared and compatibility machines must retain ProjectDO order"
        );
        assert_eq!(
            projection.snapshot["stateMachines"][0]["layers"][0]["states"][3]["type"],
            "blendDirect",
            "a deferred descendant must select the existing compatibility lowering for the whole machine"
        );
        assert_eq!(
            projection.snapshot["stateMachines"][0]["layers"][0]["states"][3]["fireActions"][0]
                ["eventObjectKey"],
            "event/event.done",
            "legacy fallback must privately normalize semantic event references"
        );
        assert!(
            projection.snapshot["stateMachines"][0]["layers"][0]["states"][3]["fireActions"][0]
                .get("eventId")
                .is_none()
        );
        assert!(projection
            .diagnostics
            .iter()
            .all(|diagnostic| { diagnostic.code != "animation.layer.invalid_required_state" }));
    }

    #[test]
    fn projects_pressable_pressed_style_as_generated_visual_state() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": {
                "id": "project-1",
                "data": {
                    "designSystem": {
                        "defaultDesignSystemId": "design-system-1"
                    }
                }
            },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("cta", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "cta",
                            "systemId": "Pressable",
                            "props": {
                                "style": {
                                    "width": 220,
                                    "height": 48,
                                    "backgroundColor": "var(--color-primary)",
                                    "opacity": "var(--opacity-muted)"
                                },
                                "pressedStyle": {
                                    "backgroundColor": "#2563eb",
                                    "opacity": 0.5
                                }
                            }
                        }
                    }))
                ]
            },
            "designSystem": {
                "designSystems": [
                    {
                        "id": "design-system-1",
                        "tokens": {
                            "--color-primary": "#111827",
                            "--opacity-muted": 0.95
                        }
                    }
                ]
            }
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        let animations = projection.snapshot["linearAnimations"].as_array().unwrap();
        assert_eq!(animations.len(), 2);
        let base_animation = animations
            .iter()
            .find(|animation| animation["id"] == json!("generated.nuxiePressable.cta.base"))
            .expect("base visual animation should be generated");
        let base_color_property = base_animation["keyedObjects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["objectKey"] == json!("view_color/cta"))
            .and_then(|object| object["keyedProperties"].as_array())
            .and_then(|properties| properties.first())
            .expect("base background color property should be keyed");
        assert_eq!(
            base_color_property["keyFrames"][0]["value"].as_u64(),
            Some(0xff111827)
        );
        let pressed_animation = animations
            .iter()
            .find(|animation| animation["id"] == json!("generated.nuxiePressable.cta.pressed"))
            .expect("pressed visual animation should be generated");
        let pressed_color_property = pressed_animation["keyedObjects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["objectKey"] == json!("view_color/cta"))
            .and_then(|object| object["keyedProperties"].as_array())
            .and_then(|properties| properties.first())
            .expect("background color property should be keyed");
        assert_eq!(pressed_color_property["propertyKey"], json!(37));
        assert_eq!(
            pressed_color_property["keyFrames"][0]["value"].as_u64(),
            Some(0xff2563eb)
        );

        let machine = &projection.snapshot["stateMachines"].as_array().unwrap()[0];
        assert_eq!(machine["artboardId"], json!("screen-1"));
        assert_eq!(machine["inputs"][0]["type"], json!("boolean"));
        assert_eq!(machine["inputs"][0]["defaultValue"], json!(false));
        let listener_types = machine["listeners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|listener| listener["listenerType"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            listener_types,
            vec![json!("down"), json!("up"), json!("exit")]
        );
        assert_eq!(
            machine["layers"][0]["transitions"][1]["conditions"][0]["value"],
            json!(true)
        );
        assert_eq!(
            machine["layers"][0]["transitions"][2]["conditions"][0]["value"],
            json!(false)
        );
    }

    #[test]
    fn attaches_screen_scripts_to_pressable_press_release_listener() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("cta", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "cta",
                            "systemId": "Pressable",
                            "props": {
                                "style": {
                                    "width": 220,
                                    "height": 48,
                                    "backgroundColor": "#111827"
                                },
                                "pressedStyle": {
                                    "backgroundColor": "#2563eb"
                                }
                            }
                        }
                    }))
                ]
            },
            "designSystem": {},
            "screenScripts": [
                {
                    "artboardId": "screen-1",
                    "scriptId": "script_response_set",
                    "scriptAssetId": 12345
                },
                {
                    "artboardId": "screen-other",
                    "scriptId": "script_elsewhere",
                    "scriptAssetId": 999
                }
            ]
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        let machine = &projection.snapshot["stateMachines"].as_array().unwrap()[0];
        let listeners = machine["listeners"].as_array().unwrap();
        let up_listener = listeners
            .iter()
            .find(|listener| listener["listenerType"] == json!("up"))
            .expect("press-release listener should exist");
        let actions = up_listener["actions"].as_array().unwrap();
        // isPressed reset stays first; the scripted action for this screen's
        // bound script follows; the other screen's script must not attach.
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[1]["type"], json!("scriptedAction"));
        assert_eq!(actions[1]["scriptAssetId"], json!(12345));
        assert_eq!(
            actions[1]["id"],
            json!("generated.nuxiePressable.cta.listener.up.script.script_response_set")
        );
        for listener_type in ["down", "exit"] {
            let listener = listeners
                .iter()
                .find(|listener| listener["listenerType"] == json!(listener_type))
                .expect("generated listener");
            assert_eq!(listener["actions"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn reports_projection_list_in_pressable_visual_state_projection() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("products_list", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "products_list",
                            "type": "Projection",
                            "kind": "List",
                            "source": {
                                "kind": "Path",
                                "root": "vm",
                                "segments": [
                                    { "type": "prop", "name": "paywall" },
                                    { "type": "prop", "name": "products" }
                                ]
                            },
                            "alias": "product",
                            "body": {
                                "kind": "Nodes",
                                "nodes": [
                                    {
                                        "id": "inline_cta",
                                        "type": "View",
                                        "systemId": "Pressable",
                                        "props": {
                                            "style": {
                                                "width": 220,
                                                "height": 48,
                                                "backgroundColor": "#111827"
                                            },
                                            "pressedStyle": {
                                                "backgroundColor": "#2563eb"
                                            }
                                        }
                                    }
                                ]
                            }
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert_eq!(projection.diagnostics.len(), 1);
        assert_eq!(
            projection.diagnostics[0].code,
            "projection.list.backend_unsupported"
        );
        assert_eq!(projection.diagnostics[0].severity, "error");
        assert_eq!(
            projection.diagnostics[0].path,
            "$.document.nodes[products_list].data.view"
        );
        let animations = projection.snapshot["linearAnimations"].as_array().unwrap();
        assert!(animations.is_empty());
        let machines = projection.snapshot["stateMachines"].as_array().unwrap();
        assert!(machines.is_empty());
    }

    #[test]
    fn ignores_projection_list_without_pressable_visual_state() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("products_list", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "products_list",
                            "type": "Projection",
                            "kind": "List",
                            "source": {
                                "kind": "Path",
                                "root": "vm",
                                "segments": [
                                    { "type": "prop", "name": "paywall" },
                                    { "type": "prop", "name": "products" }
                                ]
                            },
                            "alias": "product",
                            "body": {
                                "kind": "Nodes",
                                "nodes": [
                                    {
                                        "id": "product_row",
                                        "type": "View",
                                        "systemId": "View",
                                        "props": {
                                            "style": {
                                                "width": 220,
                                                "height": 48
                                            }
                                        },
                                        "children": [
                                            {
                                                "id": "product_name",
                                                "type": "View",
                                                "systemId": "Text",
                                                "props": {
                                                    "text": "Product"
                                                }
                                            }
                                        ]
                                    }
                                ]
                            }
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(projection.diagnostics.is_empty());
        let animations = projection.snapshot["linearAnimations"].as_array().unwrap();
        assert!(animations.is_empty());
        let machines = projection.snapshot["stateMachines"].as_array().unwrap();
        assert!(machines.is_empty());
    }

    #[test]
    fn does_not_lower_pressable_text_color_as_fill_visual_state() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("cta", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "cta",
                            "systemId": "Pressable",
                            "props": {
                                "style": {
                                    "width": 220,
                                    "height": 48,
                                    "backgroundColor": "#111827"
                                },
                                "pressedStyle": {
                                    "color": "#ffffff"
                                }
                            }
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert!(projection.snapshot["linearAnimations"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(projection.snapshot["stateMachines"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn restores_pressable_border_to_fill_color_fallback() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("cta", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "cta",
                            "systemId": "Pressable",
                            "props": {
                                "style": {
                                    "width": 220,
                                    "height": 48,
                                    "backgroundColor": "#334155",
                                    "borderWidth": 2
                                },
                                "pressedStyle": {
                                    "borderColor": "#f97316"
                                }
                            }
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        let animations = projection.snapshot["linearAnimations"].as_array().unwrap();
        let base_animation = animations
            .iter()
            .find(|animation| animation["id"] == json!("generated.nuxiePressable.cta.base"))
            .expect("base visual animation should be generated");
        let base_border_property = base_animation["keyedObjects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["objectKey"] == json!("view_stroke_color/cta"))
            .and_then(|object| object["keyedProperties"].as_array())
            .and_then(|properties| properties.first())
            .expect("base border color property should be keyed");
        assert_eq!(
            base_border_property["keyFrames"][0]["value"].as_u64(),
            Some(0xff334155)
        );
        let pressed_animation = animations
            .iter()
            .find(|animation| animation["id"] == json!("generated.nuxiePressable.cta.pressed"))
            .expect("pressed visual animation should be generated");
        let pressed_border_property = pressed_animation["keyedObjects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["objectKey"] == json!("view_stroke_color/cta"))
            .and_then(|object| object["keyedProperties"].as_array())
            .and_then(|properties| properties.first())
            .expect("pressed border color property should be keyed");
        assert_eq!(
            pressed_border_property["keyFrames"][0]["value"].as_u64(),
            Some(0xfff97316)
        );
    }

    #[test]
    fn skips_pressable_border_visual_state_for_non_uniform_border_widths() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen-1", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("cta", Some("screen-1::view_tree"), "2", "view", json!({
                        "kind": "view",
                        "view": {
                            "id": "cta",
                            "systemId": "Pressable",
                            "props": {
                                "style": {
                                    "width": 220,
                                    "height": 48,
                                    "borderTopWidth": 1,
                                    "borderRightWidth": 2,
                                    "borderBottomWidth": 1,
                                    "borderLeftWidth": 1
                                },
                                "pressedStyle": {
                                    "borderColor": "#f97316"
                                }
                            }
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert!(projection.snapshot["linearAnimations"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(projection.snapshot["stateMachines"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn requires_canonical_project_node_kind() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [{
                    "id": "animation.from-data",
                    "parentId": "root",
                    "orderKey": "1",
                    "data": { "kind": "linear_animation", "fps": 60 }
                }]
            },
            "designSystem": {}
        }))
        .expect("project snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert_eq!(
            projection.snapshot["linearAnimations"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(projection.diagnostics.len(), 1);
        assert_eq!(
            projection.diagnostics[0].code,
            "animation.schema.unknown_primitive"
        );
    }

    #[test]
    fn empty_canonical_kind_uses_the_same_legacy_type_as_shared_document_lowering() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    { "id": "root", "parentId": null, "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } },
                    { "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } },
                    { "id": "tree", "parentId": "screen", "orderKey": "2", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } },
                    {
                        "id": "fade", "parentId": "tree", "orderKey": "3",
                        "kind": "", "type": "linear_animation", "name": "Fade",
                        "data": { "kind": "linear_animation", "fps": 60, "duration": 60 }
                    },
                    {
                        "id": "canonical-view", "parentId": "tree", "orderKey": "4",
                        "kind": "view", "type": "linear_animation",
                        "data": { "kind": "linear_animation", "fps": 60, "duration": 60 }
                    }
                ]
            },
            "designSystem": {}
        }))
        .expect("legacy-type animation snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert_eq!(
            projection.snapshot["linearAnimations"]
                .as_array()
                .expect("linear animation array")
                .len(),
            1
        );
    }

    #[test]
    fn durable_projection_rejects_instead_of_emitting_root_owned_data_binds() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("vm.motion", Some("root"), "1", "view_model", json!({
                        "kind": "view_model",
                        "viewModelPathId": 101,
                        "properties": { "duration": { "type": "number", "propertyId": 7 } }
                    })),
                    node("vmi.motion", Some("vm.motion"), "2", "view_model_instance", json!({
                        "kind": "view_model_instance",
                        "values": { "duration": 0 }
                    })),
                    node("screen", Some("root"), "3", "artboard", json!({ "kind": "artboard" })),
                    node("tree", Some("screen"), "4", "animation_tree", json!({ "kind": "animation_tree" })),
                    node("machine", Some("tree"), "5", "state_machine", json!({ "kind": "state_machine" })),
                    node("layer", Some("machine"), "6", "state_machine_layer", json!({ "kind": "state_machine_layer" })),
                    node("entry", Some("layer"), "7", "layer_state", json!({ "kind": "layer_state", "type": "entry" })),
                    node("any", Some("layer"), "8", "layer_state", json!({ "kind": "layer_state", "type": "any" })),
                    node("exit", Some("layer"), "9", "layer_state", json!({ "kind": "layer_state", "type": "exit" })),
                    node("transition", Some("layer"), "a", "state_transition", json!({
                        "kind": "state_transition",
                        "fromStateId": "entry",
                        "toStateId": "exit",
                        "mix": 0
                    })),
                    node("bind.root-owned", Some("root"), "b", "data_bind", json!({
                        "kind": "data_bind",
                        "source": { "viewModelPathIds": [101], "propertyId": 7 },
                        "target": { "kind": "transitionDuration", "transitionId": "transition" },
                        "direction": "toTarget"
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("root-owned DataBind snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert_eq!(
            projection
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.code.as_str(),
                    diagnostic.path.as_str(),
                    diagnostic.message.as_str(),
                ))
                .collect::<Vec<_>>(),
            vec![(
                "animation.node.invalid_parent",
                "$.document.nodes[bind.root-owned].parentId",
                "Animation row kind 'data_bind' must be parented by animation_tree; found 'root'.",
            )]
        );
        assert!(projection.snapshot["dataBinds"]
            .as_array()
            .expect("DataBind array")
            .is_empty());
    }

    #[test]
    fn compatibility_projection_keeps_root_owned_data_binds_without_durable_authority() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {
                "viewModels": [{
                    "id": "vm.legacy",
                    "name": "Legacy",
                    "viewModelPathId": 101,
                    "properties": {
                        "value": { "type": "number", "propertyId": 7, "defaultValue": 0 }
                    }
                }],
                "viewModelInstances": []
            } },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("bind.root-owned", Some("root"), "1", "data_bind", json!({
                        "kind": "data_bind",
                        "source": { "viewModelPathIds": [101], "propertyId": 7 },
                        "target": { "kind": "keyedProperty", "objectKey": "shape", "propertyKey": 37 },
                        "direction": "toTarget"
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("compatibility root-owned DataBind snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert_eq!(projection.snapshot["dataBinds"][0]["id"], "bind.root-owned");
    }

    #[test]
    fn compatibility_projection_rejects_non_root_owned_data_binds_without_durable_authority() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": { "id": "project-1", "data": {
                "viewModels": [{
                    "id": "vm.legacy",
                    "name": "Legacy",
                    "viewModelPathId": 101,
                    "properties": {
                        "value": { "type": "number", "propertyId": 7, "defaultValue": 0 }
                    }
                }],
                "viewModelInstances": []
            } },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen", Some("root"), "1", "artboard", json!({ "kind": "artboard" })),
                    node("bind.artboard-owned", Some("screen"), "2", "data_bind", json!({
                        "kind": "data_bind",
                        "source": { "viewModelPathIds": [101], "propertyId": 7 },
                        "target": { "kind": "keyedProperty", "objectKey": "shape", "propertyKey": 37 },
                        "direction": "toTarget"
                    })),
                    node("bind.orphaned", Some("missing"), "3", "data_bind", json!({
                        "kind": "data_bind",
                        "source": { "viewModelPathIds": [101], "propertyId": 7 },
                        "target": { "kind": "keyedProperty", "objectKey": "shape", "propertyKey": 37 },
                        "direction": "toTarget"
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("misparented compatibility DataBind snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert_eq!(
            projection
                .diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (
                    "animation.node.invalid_parent",
                    "$.document.nodes[bind.artboard-owned].parentId",
                ),
                (
                    "animation.node.invalid_parent",
                    "$.document.nodes[bind.orphaned].parentId",
                ),
            ]
        );
        assert!(projection.snapshot["dataBinds"]
            .as_array()
            .expect("DataBind array")
            .is_empty());
    }

    #[test]
    fn compatibility_projection_consumes_legacy_project_data_without_durable_authority() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": {
                "id": "project-1",
                "data": {
                    "viewModels": [{
                        "id": "vm.legacy",
                        "name": "Legacy",
                        "viewModelPathId": 101,
                        "properties": {
                            "duration": { "type": "number", "propertyId": 7, "defaultValue": 0 }
                        }
                    }],
                    "viewModelInstances": [{
                        "viewModelId": "vm.legacy",
                        "instanceId": "vmi.legacy",
                        "name": "Legacy instance",
                        "values": { "duration": 1000 }
                    }],
                    "defaultViewModelsByArtboardId": {
                        "screen": { "viewModelId": "vm.legacy", "instanceId": "vmi.legacy" }
                    }
                }
            },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("screen", Some("root"), "1", "artboard", json!({ "kind": "artboard" }))
                ]
            },
            "designSystem": {}
        }))
        .expect("legacy project-data ViewModel snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert!(
            projection.diagnostics.is_empty(),
            "{:?}",
            projection.diagnostics
        );
        assert_eq!(projection.snapshot["viewModels"][0]["id"], "vm.legacy");
        assert_eq!(
            projection.snapshot["viewModelInstances"][0]["instanceId"],
            "vmi.legacy"
        );
        assert_eq!(
            projection.artboard_view_model_defaults,
            vec![ProjectAnimationArtboardViewModelDefault {
                artboard_id: "screen".to_string(),
                view_model_node_id: "vm.legacy".to_string(),
                instance_node_id: Some("vmi.legacy".to_string()),
            }]
        );
    }

    #[test]
    fn durable_authority_inventory_excludes_only_root_owned_compatibility_binds() {
        let payload = |nodes: Vec<Value>| ProjectAnimationSnapshotPayload {
            version: Some(1),
            project: json!({ "id": "project-1", "data": {} }),
            document: ProjectAnimationSnapshotDocumentPayload {
                root_id: "root".to_string(),
                nodes: nodes
                    .into_iter()
                    .map(|node| serde_json::from_value(node).expect("node should decode"))
                    .collect(),
            },
            design_system: json!({}),
            screen_scripts: Vec::new(),
            _extra: Map::new(),
        };
        let root = || node("root", None, "0", "root", json!({ "kind": "root" }));

        assert!(!has_durable_animation_authority(&payload(vec![root()])));
        assert!(has_durable_animation_authority(&payload(vec![
            root(),
            node(
                "vm",
                Some("root"),
                "1",
                "view_model",
                json!({ "kind": "view_model" }),
            ),
        ])));
        assert!(has_durable_animation_authority(&payload(vec![
            root(),
            node(
                "instance",
                Some("root"),
                "1",
                "view_model_instance",
                json!({ "kind": "view_model_instance" }),
            ),
        ])));
        assert!(has_durable_animation_authority(&payload(vec![
            root(),
            node(
                "screen",
                Some("root"),
                "1",
                "artboard",
                json!({ "kind": "artboard", "viewModelDefaults": {} }),
            ),
        ])));
        assert!(has_durable_animation_authority(&payload(vec![
            root(),
            node(
                "tree",
                Some("root"),
                "1",
                "animation_tree",
                json!({ "kind": "animation_tree" }),
            ),
            node(
                "bind",
                Some("tree"),
                "2",
                "data_bind",
                json!({ "kind": "data_bind" }),
            ),
        ])));
        assert!(!has_durable_animation_authority(&payload(vec![
            root(),
            node(
                "bind",
                Some("root"),
                "1",
                "data_bind",
                json!({ "kind": "data_bind" }),
            ),
        ])));
    }

    #[test]
    fn durable_authority_rejects_instead_of_merging_legacy_project_data() {
        let payload: ProjectAnimationSnapshotPayload = serde_json::from_value(json!({
            "version": 1,
            "project": {
                "id": "project-1",
                "data": {
                    "viewModels": [{
                        "id": "vm.legacy",
                        "name": "Legacy",
                        "viewModelPathId": 202,
                        "properties": {}
                    }],
                    "viewModelInstances": [{
                        "viewModelId": "vm.legacy",
                        "instanceId": "vmi.legacy",
                        "values": {}
                    }],
                    "defaultViewModelsByArtboardId": {
                        "screen": { "viewModelId": "vm.legacy", "instanceId": "vmi.legacy" }
                    }
                }
            },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", json!({ "kind": "root" })),
                    node("vm.durable", Some("root"), "1", "view_model", json!({
                        "kind": "view_model", "viewModelPathId": 101, "properties": {}
                    })),
                    node("vmi.durable", Some("vm.durable"), "2", "view_model_instance", json!({
                        "kind": "view_model_instance", "values": {}
                    })),
                    node("screen", Some("root"), "3", "artboard", json!({
                        "kind": "artboard",
                        "viewModelDefaults": {
                            "viewModelId": "vm.durable", "instanceId": "vmi.durable"
                        }
                    }))
                ]
            },
            "designSystem": {}
        }))
        .expect("mixed ViewModel snapshot should decode");

        let projection = project_animation_graph_projection(&payload);

        assert_eq!(
            projection
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "animation.viewmodel.legacy_project_data")
                .count(),
            3
        );
        assert_eq!(projection.snapshot["viewModels"][0]["id"], "vm.durable");
        assert_eq!(
            projection.snapshot["viewModels"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            projection.artboard_view_model_defaults[0].view_model_node_id,
            "vm.durable"
        );
    }
}
