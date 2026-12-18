use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::animation_graph::build_animation_graph_runtime_objects_with_seed_ids;
use crate::order_runtime_objects;
use crate::{
    collect_feature_usage, derive_decode_fallback_property_field_types,
    derive_header_property_field_types, encode_riv_file, is_known_property_key, is_known_type_key,
    is_property_key_allowed_for_type, project_animation_graph_projection,
    property_field_type_metadata, property_symbol_for_key, type_symbol_for_key,
    validate_riv_roundtrip, AnimationGraphPublishReport, AnimationGraphSnapshot,
    CompileFeatureUsage, CoreFieldType, DecodeFieldType, DependencyReason, KeyedObject,
    KeyedPropertyValueType, ObjectDependency, ObjectOrderingError, OrderableRuntimeObject,
    ProjectAnimationArtboardViewModelDefault, ProjectAnimationProjectionDiagnostic,
    ProjectAnimationSnapshotPayload, RivDecodeError, RivEncodeError, RuntimeHeaderInput,
    RuntimeObjectRecord, RuntimeProperty, RuntimePropertyValue, ARTBOARD_TYPE_KEY,
    BACKBOARD_TYPE_KEY, COMPILER_VERSION,
};

const PROP_COMPONENT_PARENT_ID: u16 = 5;
const PROP_ARTBOARD_VIEW_MODEL_ID: u16 = 583;
const PROP_FILE_ASSET_ASSET_ID: u16 = 204;
const ARTBOARD_LIST_MAP_RULE_TYPE_KEY: u16 = 648;
const PROP_ARTBOARD_LIST_MAP_RULE_VIEW_MODEL_ID: u16 = 935;
const VIEW_MODEL_TYPE_KEY: u16 = 435;
const TEXT_VALUE_RUN_TYPE_KEY: u16 = 135;
const TEXT_STYLE_PAINT_TYPE_KEY: u16 = 137;
const PROP_TEXT_VALUE_RUN_STYLE_ID: u16 = 272;
const LAYOUT_COMPONENT_STYLE_TYPE_KEY: u16 = 420;
const PROP_LAYOUT_COMPONENT_STYLE_ID: u16 = 494;
const PROP_KEYFRAME_INTERPOLATOR_ID: u16 = 69;
const PROP_STATE_MACHINE_LISTENER_EVENT_ID: u16 = 399;
const PROP_LISTENER_FIRE_EVENT_ID: u16 = 389;
const PROP_STATE_MACHINE_FIRE_EVENT_ID: u16 = 392;
const PROP_LISTENER_INPUT_TYPE_EVENT_ID: u16 = 962;
const PROP_PATH_WIDTH: u16 = 20;
const PROP_PATH_HEIGHT: u16 = 21;
const PROP_RECTANGLE_CORNER_RADIUS_TOP_LEFT: u16 = 31;
const PROP_RECTANGLE_CORNER_RADIUS_TOP_RIGHT: u16 = 161;
const PROP_RECTANGLE_CORNER_RADIUS_BOTTOM_LEFT: u16 = 162;
const PROP_RECTANGLE_CORNER_RADIUS_BOTTOM_RIGHT: u16 = 163;

fn default_major_version() -> u32 {
    7
}

fn default_minor_version() -> u32 {
    0
}

fn default_file_id() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphCompileSpec {
    #[serde(default = "default_major_version")]
    pub major_version: u32,
    #[serde(default = "default_minor_version")]
    pub minor_version: u32,
    #[serde(default = "default_file_id")]
    pub file_id: u32,
    pub objects: Vec<RuntimeGraphObjectSpec>,
    /// Typed semantic-to-physical animation fan-out declared by scene lowering.
    /// This metadata is consumed before runtime records are built and is never
    /// serialized into the `.riv` object graph itself.
    #[serde(default)]
    pub animation_target_bindings: Vec<RuntimeGraphAnimationTargetBindingSpec>,
}

impl Default for RuntimeGraphCompileSpec {
    fn default() -> Self {
        Self {
            major_version: default_major_version(),
            minor_version: default_minor_version(),
            file_id: default_file_id(),
            objects: Vec::new(),
            animation_target_bindings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphAnimationNumberDeltas {
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default)]
    pub corner_radius_top_left: f32,
    #[serde(default)]
    pub corner_radius_top_right: f32,
    #[serde(default)]
    pub corner_radius_bottom_right: f32,
    #[serde(default)]
    pub corner_radius_bottom_left: f32,
}

impl RuntimeGraphAnimationNumberDeltas {
    fn is_finite(self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && self.corner_radius_top_left.is_finite()
            && self.corner_radius_top_right.is_finite()
            && self.corner_radius_bottom_right.is_finite()
            && self.corner_radius_bottom_left.is_finite()
    }

    fn for_property(self, property_key: u16) -> Option<f32> {
        match property_key {
            PROP_PATH_WIDTH => Some(self.width),
            PROP_PATH_HEIGHT => Some(self.height),
            PROP_RECTANGLE_CORNER_RADIUS_TOP_LEFT => Some(self.corner_radius_top_left),
            PROP_RECTANGLE_CORNER_RADIUS_TOP_RIGHT => Some(self.corner_radius_top_right),
            PROP_RECTANGLE_CORNER_RADIUS_BOTTOM_RIGHT => Some(self.corner_radius_bottom_right),
            PROP_RECTANGLE_CORNER_RADIUS_BOTTOM_LEFT => Some(self.corner_radius_bottom_left),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphPhysicalAnimationTargetSpec {
    pub object_key: String,
    #[serde(default)]
    pub number_deltas: RuntimeGraphAnimationNumberDeltas,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphAnimationTargetBindingSpec {
    pub semantic_object_key: String,
    pub primary: RuntimeGraphPhysicalAnimationTargetSpec,
    #[serde(default)]
    pub companions: Vec<RuntimeGraphPhysicalAnimationTargetSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphObjectSpec {
    pub object_key: String,
    pub stable_sort_key: String,
    pub type_key: u16,
    #[serde(default)]
    pub properties: Vec<RuntimeGraphPropertySpec>,
    #[serde(default)]
    pub dependencies: Vec<RuntimeGraphDependencySpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphPropertySpec {
    pub key: u16,
    pub value: RuntimeGraphPropertyValueSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum RuntimeGraphPropertyValueSpec {
    Uint(u32),
    String(String),
    Double(f32),
    Color(u32),
    Bool(bool),
    Bytes(Vec<u8>),
}

impl RuntimeGraphPropertyValueSpec {
    fn to_runtime_property_value(&self) -> RuntimePropertyValue {
        match self {
            Self::Uint(value) => RuntimePropertyValue::Uint(*value),
            Self::String(value) => RuntimePropertyValue::String(value.clone()),
            Self::Double(value) => RuntimePropertyValue::Double(*value),
            Self::Color(value) => RuntimePropertyValue::Color(*value),
            Self::Bool(value) => RuntimePropertyValue::Bool(*value),
            Self::Bytes(value) => RuntimePropertyValue::Bytes(value.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphDependencySpec {
    pub target_key: String,
    pub reason: DependencyReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphAnimationPublishReport {
    pub object_ids_by_object_key: BTreeMap<String, u32>,
    pub diagnostics: Vec<ProjectAnimationProjectionDiagnostic>,
    pub publish_report: AnimationGraphPublishReport,
    pub debug_animation_graph: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artboard_view_model_defaults: Vec<ProjectAnimationArtboardViewModelDefault>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphCompileReport {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub compiler_version: String,
    pub object_count: usize,
    pub output_size_bytes: usize,
    pub output_sha256: String,
    pub enabled_feature_ids: Vec<String>,
    pub roundtrip_validated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation_publish_report: Option<RuntimeGraphAnimationPublishReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGraphCompileOutput {
    pub riv_bytes: Vec<u8>,
    pub report: RuntimeGraphCompileReport,
}

#[derive(Debug, Error, PartialEq)]
pub enum RuntimeGraphCompileError {
    #[error("spec must include at least one object")]
    EmptyObjects,
    #[error("object '{object_key}' has unknown type key {type_key}")]
    UnknownTypeKey { object_key: String, type_key: u16 },
    #[error("object '{object_key}' uses unknown property key {property_key}")]
    UnknownPropertyKey {
        object_key: String,
        property_key: u16,
    },
    #[error(
        "object '{object_key}' type key {type_key} cannot encode property key {property_key} per registry metadata"
    )]
    PropertyNotAllowedForType {
        object_key: String,
        type_key: u16,
        property_key: u16,
    },
    #[error("object '{object_key}' property {property_key} has no field type metadata")]
    MissingPropertyFieldTypeMetadata {
        object_key: String,
        property_key: u16,
    },
    #[error(
        "object '{object_key}' property {property_key} value type mismatch (expected={expected}, actual={actual})"
    )]
    PropertyValueTypeMismatch {
        object_key: String,
        property_key: u16,
        expected: String,
        actual: String,
    },
    #[error("object '{object_key}' references event '{event_key}' from a different artboard")]
    CrossArtboardEventReference {
        object_key: String,
        event_key: String,
    },
    #[error(
        "object '{object_key}' references script asset id {script_asset_id} that matches no emitted ScriptAsset"
    )]
    UnresolvedScriptAssetReference {
        object_key: String,
        script_asset_id: u32,
    },
    #[error(
        "object '{object_key}' property {property_key} has no explicit reference to a compatible {expected_asset_type} (authored asset id {authored_asset_id})"
    )]
    UnresolvedFileAssetReference {
        object_key: String,
        property_key: u16,
        authored_asset_id: u32,
        expected_asset_type: String,
    },
    #[error(
        "object '{object_key}' property {property_key} expects {expected_asset_type}, but explicit reference '{target_key}' targets {actual_asset_type}"
    )]
    IncompatibleFileAssetReference {
        object_key: String,
        property_key: u16,
        expected_asset_type: String,
        target_key: String,
        actual_asset_type: String,
    },
    #[error(
        "object '{object_key}' property {property_key} has ambiguous compatible file asset references: {target_keys:?}"
    )]
    AmbiguousFileAssetReference {
        object_key: String,
        property_key: u16,
        target_keys: Vec<String>,
    },
    #[error(transparent)]
    Encode(#[from] RivEncodeError),
    #[error(transparent)]
    Decode(#[from] RivDecodeError),
    #[error(transparent)]
    Ordering(#[from] ObjectOrderingError),
    #[error("animation graph projection failed: {message}")]
    AnimationProjection { message: String },
    #[error("animation graph validation failed at {path}: {code}")]
    AnimationGraphValidation { code: String, path: String },
    #[error("animation target binding repeats semantic object '{semantic_object_key}'")]
    DuplicateAnimationTargetBinding { semantic_object_key: String },
    #[error("animation target binding references missing semantic object '{semantic_object_key}'")]
    MissingSemanticAnimationTarget { semantic_object_key: String },
    #[error(
        "animation target binding for '{semantic_object_key}' references missing physical object '{physical_object_key}'"
    )]
    MissingPhysicalAnimationTarget {
        semantic_object_key: String,
        physical_object_key: String,
    },
    #[error(
        "animation target binding for '{semantic_object_key}' crosses artboards at physical object '{physical_object_key}'"
    )]
    CrossArtboardPhysicalAnimationTarget {
        semantic_object_key: String,
        physical_object_key: String,
    },
    #[error(
        "animation target binding for '{semantic_object_key}' repeats physical object '{physical_object_key}'"
    )]
    DuplicatePhysicalAnimationTarget {
        semantic_object_key: String,
        physical_object_key: String,
    },
    #[error(
        "animation target binding for '{semantic_object_key}' has non-finite deltas for physical object '{physical_object_key}'"
    )]
    NonFinitePhysicalAnimationTargetDeltas {
        semantic_object_key: String,
        physical_object_key: String,
    },
}

pub fn compile_runtime_graph_bundle(
    spec: &RuntimeGraphCompileSpec,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    compile_runtime_graph_bundle_internal(spec, false)
}

pub fn compile_runtime_graph_bundle_verified(
    spec: &RuntimeGraphCompileSpec,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    compile_runtime_graph_bundle_internal(spec, true)
}

fn compile_runtime_graph_bundle_internal(
    spec: &RuntimeGraphCompileSpec,
    validate_roundtrip: bool,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    compile_runtime_graph_bundle_internal_with_animation_report(spec, validate_roundtrip, None)
}

pub fn compile_runtime_graph_bundle_with_project_animation(
    spec: &RuntimeGraphCompileSpec,
    project_snapshot: &ProjectAnimationSnapshotPayload,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    compile_runtime_graph_bundle_with_project_animation_internal(spec, project_snapshot, false)
}

pub fn compile_runtime_graph_bundle_with_project_animation_verified(
    spec: &RuntimeGraphCompileSpec,
    project_snapshot: &ProjectAnimationSnapshotPayload,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    compile_runtime_graph_bundle_with_project_animation_internal(spec, project_snapshot, true)
}

fn compile_runtime_graph_bundle_with_project_animation_internal(
    spec: &RuntimeGraphCompileSpec,
    project_snapshot: &ProjectAnimationSnapshotPayload,
    validate_roundtrip: bool,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    let (merged_spec, animation_publish_report) =
        runtime_graph_spec_with_project_animation(spec, project_snapshot)?;
    compile_runtime_graph_bundle_internal_with_animation_report(
        &merged_spec,
        validate_roundtrip,
        Some(animation_publish_report),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileAssetKind {
    Image,
    Font,
    Audio,
    Script,
    Blob,
    Shader,
}

impl FileAssetKind {
    fn type_symbol(self) -> &'static str {
        match self {
            Self::Image => "ImageAssetBase",
            Self::Font => "FontAssetBase",
            Self::Audio => "AudioAssetBase",
            Self::Script => "ScriptAssetBase",
            Self::Blob => "BlobAssetBase",
            Self::Shader => "ShaderAssetBase",
        }
    }
}

/// Enumerates the concrete asset types that the runtime adds to
/// `BackboardImporter::m_FileAssets`, in contrast to other FileAsset-derived
/// records such as ManifestAsset. FileAssetContents has its own schema type
/// and deliberately does not match this table, so adjacent content records
/// never consume an ordinal.
fn file_asset_kind(type_key: u16) -> Option<FileAssetKind> {
    match type_symbol_for_key(type_key).as_deref() {
        Some("ImageAssetBase") => Some(FileAssetKind::Image),
        Some("FontAssetBase") => Some(FileAssetKind::Font),
        Some("AudioAssetBase") => Some(FileAssetKind::Audio),
        Some("ScriptAssetBase") => Some(FileAssetKind::Script),
        Some("BlobAssetBase") => Some(FileAssetKind::Blob),
        Some("ShaderAssetBase") => Some(FileAssetKind::Shader),
        _ => None,
    }
}

/// Maps the schema's FileAssetReferencer properties to the concrete asset
/// family accepted by the runtime setter for that referencer.
fn referenced_file_asset_kind(property_key: u16) -> Option<FileAssetKind> {
    match property_symbol_for_key(property_key).as_deref() {
        Some("ImageBase::assetIdPropertyKey") => Some(FileAssetKind::Image),
        Some("TextStyleBase::fontAssetIdPropertyKey") => Some(FileAssetKind::Font),
        Some("AudioEventBase::assetIdPropertyKey") => Some(FileAssetKind::Audio),
        Some(
            "ScriptedDrawableBase::scriptAssetIdPropertyKey"
            | "ScriptedDataConverterBase::scriptAssetIdPropertyKey"
            | "ScriptedPathEffectBase::scriptAssetIdPropertyKey"
            | "ScriptedListenerActionBase::scriptAssetIdPropertyKey"
            | "ScriptedTransitionConditionBase::scriptAssetIdPropertyKey"
            | "ScriptedInterpolatorBase::scriptAssetIdPropertyKey",
        ) => Some(FileAssetKind::Script),
        _ => None,
    }
}

fn is_legacy_generated_listener_reference(type_key: u16, property_key: u16) -> bool {
    type_symbol_for_key(type_key).as_deref() == Some("ScriptedListenerActionBase")
        && property_symbol_for_key(property_key).as_deref()
            == Some("ScriptedListenerActionBase::scriptAssetIdPropertyKey")
}

#[derive(Debug)]
struct OrderedFileAsset<'a> {
    object_key: &'a str,
    kind: FileAssetKind,
    ordinal: u32,
    stable_asset_id: Option<u32>,
}

/// `FileAssetReferencer.assetId` resolves at import as a dense ordinal into
/// the runtime's file-asset list, not as FileAsset.assetId and not as a global
/// runtime object id. Resolve semantic object-key dependencies only after the
/// graph reaches final canonical order, then atomically apply the resulting
/// ordinal patches. Legacy generated ScriptedListenerAction graphs do not yet
/// carry an ExplicitReference dependency, so they retain their stable
/// ScriptAsset.assetId lookup as a narrowly-scoped fallback.
fn remap_file_asset_references(
    runtime_objects: &mut [RuntimeObjectRecord],
    orderable_objects: &[OrderableRuntimeObject],
) -> Result<(), RuntimeGraphCompileError> {
    let mut next_ordinal = 0u32;
    let mut assets = Vec::new();
    for object in orderable_objects {
        let Some(kind) = file_asset_kind(object.record.type_key) else {
            continue;
        };
        let stable_asset_id = object
            .record
            .properties
            .iter()
            .find_map(|property| match property {
                RuntimeProperty {
                    key: PROP_FILE_ASSET_ASSET_ID,
                    value: RuntimePropertyValue::Uint(stable_id),
                } => Some(*stable_id),
                _ => None,
            });
        assets.push(OrderedFileAsset {
            object_key: &object.object_key,
            kind,
            ordinal: next_ordinal,
            stable_asset_id,
        });
        next_ordinal += 1;
    }

    let assets_by_object_key = assets
        .iter()
        .map(|asset| (asset.object_key, asset))
        .collect::<HashMap<_, _>>();
    let mut patches = Vec::<(usize, usize, u32)>::new();

    for (object_index, object) in orderable_objects.iter().enumerate() {
        for (property_index, property) in object.record.properties.iter().enumerate() {
            let Some(expected_kind) = referenced_file_asset_kind(property.key) else {
                continue;
            };
            let RuntimePropertyValue::Uint(authored_asset_id) = property.value else {
                continue;
            };

            let explicit_asset_keys = object
                .dependencies
                .iter()
                .filter(|dependency| dependency.reason == DependencyReason::ExplicitReference)
                .filter_map(|dependency| {
                    assets_by_object_key
                        .get(dependency.target_key.as_str())
                        .map(|_| dependency.target_key.as_str())
                })
                .collect::<BTreeSet<_>>();
            let compatible_assets = explicit_asset_keys
                .iter()
                .filter_map(|target_key| assets_by_object_key.get(target_key))
                .filter(|asset| asset.kind == expected_kind)
                .copied()
                .collect::<Vec<_>>();

            let ordinal = match compatible_assets.as_slice() {
                [asset] => asset.ordinal,
                [_, _, ..] => {
                    return Err(RuntimeGraphCompileError::AmbiguousFileAssetReference {
                        object_key: object.object_key.clone(),
                        property_key: property.key,
                        target_keys: compatible_assets
                            .iter()
                            .map(|asset| asset.object_key.to_string())
                            .collect(),
                    });
                }
                [] if !explicit_asset_keys.is_empty() => {
                    let target_key = explicit_asset_keys
                        .first()
                        .expect("nonempty explicit asset keys");
                    let actual_asset = assets_by_object_key
                        .get(target_key)
                        .expect("explicit asset key was derived from asset table");
                    return Err(RuntimeGraphCompileError::IncompatibleFileAssetReference {
                        object_key: object.object_key.clone(),
                        property_key: property.key,
                        expected_asset_type: expected_kind.type_symbol().to_string(),
                        target_key: (*target_key).to_string(),
                        actual_asset_type: actual_asset.kind.type_symbol().to_string(),
                    });
                }
                [] if is_legacy_generated_listener_reference(
                    object.record.type_key,
                    property.key,
                ) =>
                {
                    let compatible_fallbacks = assets
                        .iter()
                        .filter(|asset| {
                            asset.kind == expected_kind
                                && asset.stable_asset_id == Some(authored_asset_id)
                        })
                        .collect::<Vec<_>>();
                    match compatible_fallbacks.as_slice() {
                        [asset] => asset.ordinal,
                        [_, _, ..] => {
                            return Err(RuntimeGraphCompileError::AmbiguousFileAssetReference {
                                object_key: object.object_key.clone(),
                                property_key: property.key,
                                target_keys: compatible_fallbacks
                                    .iter()
                                    .map(|asset| asset.object_key.to_string())
                                    .collect(),
                            });
                        }
                        [] => {
                            if let Some(actual_asset) = assets
                                .iter()
                                .find(|asset| asset.stable_asset_id == Some(authored_asset_id))
                            {
                                return Err(
                                    RuntimeGraphCompileError::IncompatibleFileAssetReference {
                                        object_key: object.object_key.clone(),
                                        property_key: property.key,
                                        expected_asset_type: expected_kind
                                            .type_symbol()
                                            .to_string(),
                                        target_key: actual_asset.object_key.to_string(),
                                        actual_asset_type: actual_asset
                                            .kind
                                            .type_symbol()
                                            .to_string(),
                                    },
                                );
                            }
                            return Err(RuntimeGraphCompileError::UnresolvedScriptAssetReference {
                                object_key: object.object_key.clone(),
                                script_asset_id: authored_asset_id,
                            });
                        }
                    }
                }
                [] => {
                    return Err(RuntimeGraphCompileError::UnresolvedFileAssetReference {
                        object_key: object.object_key.clone(),
                        property_key: property.key,
                        authored_asset_id,
                        expected_asset_type: expected_kind.type_symbol().to_string(),
                    });
                }
            };
            patches.push((object_index, property_index, ordinal));
        }
    }

    for (object_index, property_index, ordinal) in patches {
        if let Some(property) = runtime_objects
            .get_mut(object_index)
            .and_then(|object| object.properties.get_mut(property_index))
        {
            property.value = RuntimePropertyValue::Uint(ordinal);
        }
    }
    Ok(())
}

fn compile_runtime_graph_bundle_internal_with_animation_report(
    spec: &RuntimeGraphCompileSpec,
    validate_roundtrip: bool,
    animation_publish_report: Option<RuntimeGraphAnimationPublishReport>,
) -> Result<RuntimeGraphCompileOutput, RuntimeGraphCompileError> {
    if spec.objects.is_empty() {
        return Err(RuntimeGraphCompileError::EmptyObjects);
    }

    let orderable_objects = ordered_runtime_objects_with_parent_ids(spec)?;
    let mut runtime_objects: Vec<RuntimeObjectRecord> = orderable_objects
        .iter()
        .map(|object| object.record.clone())
        .collect();

    remap_file_asset_references(&mut runtime_objects, &orderable_objects)?;

    let feature_usage = collect_feature_usage(&runtime_objects);

    let header = RuntimeHeaderInput {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        property_field_types: derive_header_property_field_types(&runtime_objects),
    };

    let riv_bytes = encode_riv_file(&header, &runtime_objects)?;

    if validate_roundtrip {
        let fallback_property_types: std::collections::BTreeMap<u16, DecodeFieldType> =
            derive_decode_fallback_property_field_types(&runtime_objects);
        let _ = validate_riv_roundtrip(&riv_bytes, &fallback_property_types)?;
    }

    let report = build_compile_report(
        spec,
        &feature_usage,
        runtime_objects.len(),
        &riv_bytes,
        validate_roundtrip,
        animation_publish_report,
    );

    Ok(RuntimeGraphCompileOutput { riv_bytes, report })
}

pub fn runtime_graph_object_ids_by_object_key(
    spec: &RuntimeGraphCompileSpec,
) -> Result<BTreeMap<String, u32>, RuntimeGraphCompileError> {
    let ordered_objects = ordered_runtime_objects_with_parent_ids(spec)?;
    Ok(file_order_object_ids_by_key(&ordered_objects))
}

/// Resolve object identities in the artboard-local namespace used by Rive
/// component references such as `ClippingShape.sourceId` and animation
/// keyed-object targets. File-asset and ViewModel references must continue to
/// use their family-specific namespaces instead.
pub fn runtime_graph_artboard_local_object_ids_by_object_key(
    spec: &RuntimeGraphCompileSpec,
) -> Result<BTreeMap<String, u32>, RuntimeGraphCompileError> {
    let ordered_objects = ordered_runtime_objects_with_parent_ids(spec)?;
    Ok(artboard_local_object_ids_by_key(&ordered_objects)
        .into_iter()
        .collect())
}

fn validate_animation_target_artboard_scopes(
    snapshot: &AnimationGraphSnapshot,
    artboard_scopes: &HashMap<String, String>,
) -> Result<(), RuntimeGraphCompileError> {
    for (animation_index, animation) in snapshot.linear_animations.iter().enumerate() {
        let Some(artboard_id) = animation.artboard_id.as_deref() else {
            continue;
        };
        let animation_artboard_scope = format!("artboard/{artboard_id}");
        for (keyed_object_index, keyed_object) in animation.keyed_objects.iter().enumerate() {
            let Some(target_artboard_scope) = artboard_scopes.get(&keyed_object.object_key) else {
                // Preserve the animation builder's unresolved-target diagnostic
                // for targets that do not exist in an artboard scope.
                continue;
            };
            if target_artboard_scope != &animation_artboard_scope {
                return Err(RuntimeGraphCompileError::AnimationGraphValidation {
                    code: "animation.keyed_object.cross_artboard_target".to_string(),
                    path: format!(
                        "$.linearAnimations[{animation_index}].keyedObjects[{keyed_object_index}].objectKey"
                    ),
                });
            }
        }
    }
    Ok(())
}

fn collect_snapshot_ids(value: &Value, ids: &mut HashSet<String>) {
    match value {
        Value::Object(object) => {
            if let Some(Value::String(id)) = object.get("id") {
                ids.insert(id.clone());
            }
            for value in object.values() {
                collect_snapshot_ids(value, ids);
            }
        }
        Value::Array(values) => {
            for value in values {
                collect_snapshot_ids(value, ids);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn reserve_physical_animation_id(
    ids: &mut HashSet<String>,
    authored_id: &str,
    physical_object_key: &str,
    kind: &str,
) -> String {
    let base = format!("{authored_id}::nuxie-physical-target::{physical_object_key}::{kind}");
    if ids.insert(base.clone()) {
        return base;
    }
    for collision in 1u64.. {
        let candidate = format!("{base}::{collision}");
        if ids.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("u64 animation id collision space is exhaustive")
}

fn retarget_physical_animation_ids(
    keyed_object: &mut KeyedObject,
    physical_object_key: &str,
    ids: &mut HashSet<String>,
) {
    keyed_object.id =
        reserve_physical_animation_id(ids, &keyed_object.id, physical_object_key, "keyed-object");
    for property in &mut keyed_object.keyed_properties {
        property.id =
            reserve_physical_animation_id(ids, &property.id, physical_object_key, "keyed-property");
        for frame in &mut property.key_frames {
            frame.id =
                reserve_physical_animation_id(ids, &frame.id, physical_object_key, "key-frame");
        }
    }
}

fn apply_physical_animation_deltas(
    keyed_object: &mut KeyedObject,
    deltas: RuntimeGraphAnimationNumberDeltas,
) {
    for property in &mut keyed_object.keyed_properties {
        let Some(delta) = deltas.for_property(property.property_key) else {
            continue;
        };
        if property.value_type != KeyedPropertyValueType::Number {
            continue;
        }
        for frame in &mut property.key_frames {
            let Some(value) = frame.value.as_f64() else {
                continue;
            };
            let value = value as f32;
            if !value.is_finite() {
                continue;
            }
            // The document track describes semantic CSS border-box geometry.
            // Each physical target applies its own inset first and clamps the
            // result second; clamping the semantic value would be incorrect
            // when the inset is larger than a small animated box or radius.
            let adjusted = (value + delta).max(0.0);
            frame.value = Value::from(f64::from(adjusted));
        }
    }
}

fn expand_animation_target_bindings(
    snapshot: &mut AnimationGraphSnapshot,
    bindings: &[RuntimeGraphAnimationTargetBindingSpec],
    artboard_scopes: &HashMap<String, String>,
) -> Result<(), RuntimeGraphCompileError> {
    if bindings.is_empty() {
        return Ok(());
    }

    let mut bindings_by_semantic = BTreeMap::new();
    for binding in bindings {
        let Some(primary_scope) = artboard_scopes.get(&binding.primary.object_key) else {
            return Err(RuntimeGraphCompileError::MissingPhysicalAnimationTarget {
                semantic_object_key: binding.semantic_object_key.clone(),
                physical_object_key: binding.primary.object_key.clone(),
            });
        };
        // Some semantic motion targets intentionally have no runtime object.
        // Text is the canonical example: authors animate the stable View shape
        // key, while the published file contains one native Rive Text object.
        // In that case the primary physical target establishes the artboard
        // scope before the semantic track is rewritten.
        let semantic_scope = artboard_scopes
            .get(&binding.semantic_object_key)
            .unwrap_or(primary_scope);
        if bindings_by_semantic
            .insert(binding.semantic_object_key.clone(), binding)
            .is_some()
        {
            return Err(RuntimeGraphCompileError::DuplicateAnimationTargetBinding {
                semantic_object_key: binding.semantic_object_key.clone(),
            });
        }
        let mut physical_keys = BTreeSet::new();
        for physical in std::iter::once(&binding.primary).chain(&binding.companions) {
            let Some(physical_scope) = artboard_scopes.get(&physical.object_key) else {
                return Err(RuntimeGraphCompileError::MissingPhysicalAnimationTarget {
                    semantic_object_key: binding.semantic_object_key.clone(),
                    physical_object_key: physical.object_key.clone(),
                });
            };
            if physical_scope != semantic_scope {
                return Err(
                    RuntimeGraphCompileError::CrossArtboardPhysicalAnimationTarget {
                        semantic_object_key: binding.semantic_object_key.clone(),
                        physical_object_key: physical.object_key.clone(),
                    },
                );
            }
            if !physical_keys.insert(&physical.object_key) {
                return Err(RuntimeGraphCompileError::DuplicatePhysicalAnimationTarget {
                    semantic_object_key: binding.semantic_object_key.clone(),
                    physical_object_key: physical.object_key.clone(),
                });
            }
            if !physical.number_deltas.is_finite() {
                return Err(
                    RuntimeGraphCompileError::NonFinitePhysicalAnimationTargetDeltas {
                        semantic_object_key: binding.semantic_object_key.clone(),
                        physical_object_key: physical.object_key.clone(),
                    },
                );
            }
        }
    }

    let mut ids = HashSet::new();
    collect_snapshot_ids(
        &serde_json::to_value(&*snapshot)
            .expect("typed animation graph snapshots always serialize"),
        &mut ids,
    );
    for animation in &mut snapshot.linear_animations {
        let authored_keyed_objects = std::mem::take(&mut animation.keyed_objects);
        let mut expanded = Vec::with_capacity(authored_keyed_objects.len());
        for keyed_object in authored_keyed_objects {
            let Some(binding) = bindings_by_semantic.get(&keyed_object.object_key) else {
                expanded.push(keyed_object);
                continue;
            };
            for (physical_index, physical) in std::iter::once(&binding.primary)
                .chain(&binding.companions)
                .enumerate()
            {
                let mut physical_keyed_object = keyed_object.clone();
                physical_keyed_object.object_key = physical.object_key.clone();
                if physical_index != 0 {
                    retarget_physical_animation_ids(
                        &mut physical_keyed_object,
                        &physical.object_key,
                        &mut ids,
                    );
                }
                apply_physical_animation_deltas(&mut physical_keyed_object, physical.number_deltas);
                expanded.push(physical_keyed_object);
            }
        }
        animation.keyed_objects = expanded;
    }
    Ok(())
}

pub fn runtime_graph_spec_with_project_animation(
    spec: &RuntimeGraphCompileSpec,
    project_snapshot: &ProjectAnimationSnapshotPayload,
) -> Result<(RuntimeGraphCompileSpec, RuntimeGraphAnimationPublishReport), RuntimeGraphCompileError>
{
    let projection = project_animation_graph_projection(project_snapshot);
    let blocking_diagnostics = projection
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == "error")
        .map(|diagnostic| {
            format!(
                "{} at {}: {}",
                diagnostic.code, diagnostic.path, diagnostic.message
            )
        })
        .collect::<Vec<_>>();
    if !blocking_diagnostics.is_empty() {
        return Err(RuntimeGraphCompileError::AnimationProjection {
            message: blocking_diagnostics.join("; "),
        });
    }

    let mut snapshot = serde_json::from_value::<AnimationGraphSnapshot>(
        projection.snapshot.clone(),
    )
    .map_err(|error| RuntimeGraphCompileError::AnimationProjection {
        message: format!("Animation graph snapshot could not be decoded: {error}"),
    })?;
    let ordered_objects = ordered_runtime_objects_with_parent_ids(spec)?;
    let artboard_scopes = artboard_scope_by_object_key(&ordered_objects);
    expand_animation_target_bindings(
        &mut snapshot,
        &spec.animation_target_bindings,
        &artboard_scopes,
    )?;
    validate_animation_target_artboard_scopes(&snapshot, &artboard_scopes)?;
    let file_object_ids_by_key = file_order_object_ids_by_key(&ordered_objects);
    let target_object_ids_by_key = artboard_local_object_ids_by_key(&ordered_objects);
    let file_object_ids_by_key_hash = file_object_ids_by_key
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect::<HashMap<_, _>>();
    let target_object_ids_by_key_hash = target_object_ids_by_key
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect::<HashMap<_, _>>();
    let animation_output = build_animation_graph_runtime_objects_with_seed_ids(
        &snapshot,
        &target_object_ids_by_key_hash,
        &file_object_ids_by_key_hash,
    )
    .map_err(|error| RuntimeGraphCompileError::AnimationGraphValidation {
        code: error.code,
        path: error.path,
    })?;

    let view_model_indices = view_model_indices_by_id(&animation_output.objects);
    let mut merged_spec = spec.clone();
    apply_default_view_models_to_artboards(
        &mut merged_spec,
        &projection
            .artboard_view_model_defaults
            .iter()
            .map(|defaults| {
                (
                    defaults.artboard_id.clone(),
                    defaults.view_model_node_id.clone(),
                )
            })
            .collect(),
        &view_model_indices,
    );
    apply_view_models_to_artboard_list_map_rules(&mut merged_spec, &view_model_indices);
    merged_spec.objects.extend(animation_output.objects);
    let report = RuntimeGraphAnimationPublishReport {
        object_ids_by_object_key: animation_output.report.object_ids_by_object_key.clone(),
        diagnostics: projection.diagnostics,
        publish_report: animation_output.report,
        debug_animation_graph: projection.snapshot,
        artboard_view_model_defaults: projection.artboard_view_model_defaults,
    };

    Ok((merged_spec, report))
}

fn view_model_indices_by_id(objects: &[RuntimeGraphObjectSpec]) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    let mut index = 0u32;
    for object in objects {
        if object.type_key != VIEW_MODEL_TYPE_KEY {
            continue;
        }
        if let Some(id) = object.object_key.strip_prefix("viewModel/") {
            out.insert(id.to_string(), index);
            index = index.saturating_add(1);
        }
    }
    out
}

fn apply_default_view_models_to_artboards(
    spec: &mut RuntimeGraphCompileSpec,
    default_view_model_ids_by_artboard_id: &HashMap<String, String>,
    view_model_indices_by_id: &HashMap<String, u32>,
) {
    if default_view_model_ids_by_artboard_id.is_empty() {
        return;
    }

    for object in &mut spec.objects {
        let Some(artboard_id) = object.object_key.strip_prefix("artboard/") else {
            continue;
        };
        let Some(view_model_id) = default_view_model_ids_by_artboard_id.get(artboard_id) else {
            continue;
        };
        let Some(view_model_index) = view_model_indices_by_id.get(view_model_id) else {
            continue;
        };
        object
            .properties
            .retain(|property| property.key != PROP_ARTBOARD_VIEW_MODEL_ID);
        object.properties.push(RuntimeGraphPropertySpec {
            key: PROP_ARTBOARD_VIEW_MODEL_ID,
            value: RuntimeGraphPropertyValueSpec::Uint(*view_model_index),
        });
    }
}

fn decode_hex_utf8(value: &str) -> Option<String> {
    if value.len() % 2 != 0 {
        return None;
    }
    let bytes = value
        .as_bytes()
        .chunks_exact(2)
        .map(|chunk| {
            let high = (chunk[0] as char).to_digit(16)?;
            let low = (chunk[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn artboard_list_map_rule_view_model_id(object_key: &str) -> Option<String> {
    let rest = object_key.strip_prefix("view_list_map_rule/")?;
    let (_, encoded_view_model_id) = rest.rsplit_once("/vm/")?;
    decode_hex_utf8(encoded_view_model_id)
}

fn apply_view_models_to_artboard_list_map_rules(
    spec: &mut RuntimeGraphCompileSpec,
    view_model_indices_by_id: &HashMap<String, u32>,
) {
    if view_model_indices_by_id.is_empty() {
        return;
    }

    for object in &mut spec.objects {
        if object.type_key != ARTBOARD_LIST_MAP_RULE_TYPE_KEY {
            continue;
        }
        let Some(view_model_id) = artboard_list_map_rule_view_model_id(&object.object_key) else {
            continue;
        };
        let Some(view_model_index) = view_model_indices_by_id.get(&view_model_id) else {
            continue;
        };
        object
            .properties
            .retain(|property| property.key != PROP_ARTBOARD_LIST_MAP_RULE_VIEW_MODEL_ID);
        object.properties.push(RuntimeGraphPropertySpec {
            key: PROP_ARTBOARD_LIST_MAP_RULE_VIEW_MODEL_ID,
            value: RuntimeGraphPropertyValueSpec::Uint(*view_model_index),
        });
    }
}

fn scope_artboard_child_sort_keys(objects: &mut [RuntimeGraphObjectSpec]) {
    // Rive import keeps the latest ArtboardImporter active until another
    // artboard is read, so root artboard children must sort before the next
    // sibling artboard starts.
    let type_key_by_object_key = objects
        .iter()
        .map(|object| (object.object_key.clone(), object.type_key))
        .collect::<HashMap<_, _>>();
    let stable_sort_key_by_object_key = objects
        .iter()
        .map(|object| (object.object_key.clone(), object.stable_sort_key.clone()))
        .collect::<HashMap<_, _>>();
    let mut scope_prefix_by_object_key = HashMap::<String, String>::new();

    loop {
        let mut changed = false;
        for object in objects.iter() {
            if scope_prefix_by_object_key.contains_key(&object.object_key) {
                continue;
            }
            let Some(prefix) = object.dependencies.iter().find_map(|dependency| {
                if dependency.reason == DependencyReason::ParentChild
                    && type_key_by_object_key.get(&dependency.target_key)
                        == Some(&ARTBOARD_TYPE_KEY)
                {
                    return stable_sort_key_by_object_key
                        .get(&dependency.target_key)
                        .cloned();
                }
                scope_prefix_by_object_key
                    .get(&dependency.target_key)
                    .cloned()
            }) else {
                continue;
            };
            scope_prefix_by_object_key.insert(object.object_key.clone(), prefix);
            changed = true;
        }
        if !changed {
            break;
        }
    }

    for object in objects {
        let Some(prefix) = scope_prefix_by_object_key.get(&object.object_key) else {
            continue;
        };
        object.stable_sort_key = format!("{prefix}/{}", object.stable_sort_key);
    }
}

fn to_orderable_runtime_objects(
    spec: &RuntimeGraphCompileSpec,
) -> Result<Vec<OrderableRuntimeObject>, RuntimeGraphCompileError> {
    let mut objects = Vec::with_capacity(spec.objects.len());

    for object in &spec.objects {
        if !is_known_type_key(object.type_key) {
            return Err(RuntimeGraphCompileError::UnknownTypeKey {
                object_key: object.object_key.clone(),
                type_key: object.type_key,
            });
        }

        let properties = object
            .properties
            .iter()
            .map(|property| to_runtime_property(&object.object_key, object.type_key, property))
            .collect::<Result<Vec<_>, _>>()?;

        let dependencies = object
            .dependencies
            .iter()
            .map(|dependency| ObjectDependency {
                target_key: dependency.target_key.clone(),
                reason: dependency.reason,
            })
            .collect::<Vec<_>>();

        objects.push(OrderableRuntimeObject {
            object_key: object.object_key.clone(),
            stable_sort_key: object.stable_sort_key.clone(),
            record: RuntimeObjectRecord {
                type_key: object.type_key,
                properties,
            },
            dependencies,
        });
    }

    Ok(objects)
}

fn ordered_runtime_objects_with_parent_ids(
    spec: &RuntimeGraphCompileSpec,
) -> Result<Vec<OrderableRuntimeObject>, RuntimeGraphCompileError> {
    let mut scoped_spec = spec.clone();
    scope_artboard_child_sort_keys(&mut scoped_spec.objects);
    scope_file_level_import_sort_keys(&mut scoped_spec.objects);
    let orderable_objects = to_orderable_runtime_objects(&scoped_spec)?;
    let mut ordered_objects = order_runtime_objects(&orderable_objects)?;
    let artboard_local_ids = artboard_local_object_ids_by_key(&ordered_objects);
    let artboard_scopes = artboard_scope_by_object_key(&ordered_objects);
    let file_order_ids = file_order_object_ids_by_key(&ordered_objects);
    let type_key_by_object_key = ordered_objects
        .iter()
        .map(|object| (object.object_key.clone(), object.record.type_key))
        .collect::<HashMap<_, _>>();

    for object in &mut ordered_objects {
        let Some(parent_dependency) = object
            .dependencies
            .iter()
            .find(|dependency| dependency.reason == DependencyReason::ParentChild)
        else {
            continue;
        };
        if object
            .record
            .properties
            .iter()
            .any(|property| property.key == PROP_COMPONENT_PARENT_ID)
        {
            continue;
        }
        let Some(parent_object_id) = artboard_local_ids.get(&parent_dependency.target_key) else {
            continue;
        };
        if *parent_object_id == 0 {
            continue;
        }
        if !is_property_key_allowed_for_type(object.record.type_key, PROP_COMPONENT_PARENT_ID) {
            continue;
        }
        object.record.properties.push(RuntimeProperty {
            key: PROP_COMPONENT_PARENT_ID,
            value: RuntimePropertyValue::Uint(*parent_object_id),
        });
    }
    for object in &mut ordered_objects {
        if !object
            .record
            .properties
            .iter()
            .any(|property| property.key == PROP_KEYFRAME_INTERPOLATOR_ID)
        {
            continue;
        }
        let Some(interpolator_key) = object
            .dependencies
            .iter()
            .find(|dependency| {
                dependency.reason == DependencyReason::ExplicitReference
                    && type_key_by_object_key
                        .get(&dependency.target_key)
                        .and_then(|type_key| type_symbol_for_key(*type_key))
                        .map(|symbol| symbol.contains("Interpolator"))
                        .unwrap_or(false)
            })
            .map(|dependency| &dependency.target_key)
        else {
            continue;
        };
        let Some(interpolator_id) = file_order_ids.get(interpolator_key).copied() else {
            continue;
        };
        if let Some(interpolator_id_property) = object
            .record
            .properties
            .iter_mut()
            .find(|property| property.key == PROP_KEYFRAME_INTERPOLATOR_ID)
        {
            interpolator_id_property.value = RuntimePropertyValue::Uint(interpolator_id);
        }
    }
    for object in &mut ordered_objects {
        if object.record.type_key != TEXT_VALUE_RUN_TYPE_KEY {
            continue;
        }
        let Some(text_style_key) = object
            .dependencies
            .iter()
            .find(|dependency| {
                dependency.reason == DependencyReason::ExplicitReference
                    && type_key_by_object_key.get(&dependency.target_key).copied()
                        == Some(TEXT_STYLE_PAINT_TYPE_KEY)
            })
            .map(|dependency| &dependency.target_key)
        else {
            continue;
        };
        let Some(text_style_id) = artboard_local_ids.get(text_style_key) else {
            continue;
        };
        if let Some(style_id_property) = object
            .record
            .properties
            .iter_mut()
            .find(|property| property.key == PROP_TEXT_VALUE_RUN_STYLE_ID)
        {
            style_id_property.value = RuntimePropertyValue::Uint(*text_style_id);
        } else {
            object.record.properties.push(RuntimeProperty {
                key: PROP_TEXT_VALUE_RUN_STYLE_ID,
                value: RuntimePropertyValue::Uint(*text_style_id),
            });
        }
    }
    for object in &mut ordered_objects {
        let Some(event_id_property_key) = event_reference_property_key(object.record.type_key)
        else {
            continue;
        };
        if !object
            .record
            .properties
            .iter()
            .any(|property| property.key == event_id_property_key)
        {
            continue;
        }
        let Some(event_key) = object
            .dependencies
            .iter()
            .find(|dependency| {
                dependency.reason == DependencyReason::ExplicitReference
                    && type_key_by_object_key
                        .get(&dependency.target_key)
                        .and_then(|type_key| type_symbol_for_key(*type_key))
                        .map(|symbol| symbol.ends_with("EventBase"))
                        .unwrap_or(false)
            })
            .map(|dependency| &dependency.target_key)
        else {
            continue;
        };
        if let (Some(object_scope), Some(event_scope)) = (
            artboard_scopes.get(&object.object_key),
            artboard_scopes.get(event_key),
        ) {
            if object_scope != event_scope {
                return Err(RuntimeGraphCompileError::CrossArtboardEventReference {
                    object_key: object.object_key.clone(),
                    event_key: event_key.clone(),
                });
            }
        }
        let Some(event_id) = artboard_local_ids.get(event_key) else {
            continue;
        };
        if let Some(property) = object
            .record
            .properties
            .iter_mut()
            .find(|property| property.key == event_id_property_key)
        {
            property.value = RuntimePropertyValue::Uint(*event_id);
        }
    }
    // A LayoutComponentStyle is always the child of the LayoutComponent (or
    // Artboard) it styles; the runtime resolves the link through the parent's
    // styleId property. Patch that id from the style's artboard-local id so
    // specs never have to hand-compute local object ids.
    let mut layout_style_ids_by_parent_key = HashMap::<String, u32>::new();
    for object in &ordered_objects {
        if object.record.type_key != LAYOUT_COMPONENT_STYLE_TYPE_KEY {
            continue;
        }
        let Some(parent_key) = object
            .dependencies
            .iter()
            .find(|dependency| dependency.reason == DependencyReason::ParentChild)
            .map(|dependency| dependency.target_key.clone())
        else {
            continue;
        };
        let Some(style_local_id) = artboard_local_ids.get(&object.object_key).copied() else {
            continue;
        };
        layout_style_ids_by_parent_key.insert(parent_key, style_local_id);
    }
    for object in &mut ordered_objects {
        let Some(style_local_id) = layout_style_ids_by_parent_key.get(&object.object_key) else {
            continue;
        };
        if !is_property_key_allowed_for_type(object.record.type_key, PROP_LAYOUT_COMPONENT_STYLE_ID)
        {
            continue;
        }
        if let Some(style_id_property) = object
            .record
            .properties
            .iter_mut()
            .find(|property| property.key == PROP_LAYOUT_COMPONENT_STYLE_ID)
        {
            style_id_property.value = RuntimePropertyValue::Uint(*style_local_id);
        } else {
            object.record.properties.push(RuntimeProperty {
                key: PROP_LAYOUT_COMPONENT_STYLE_ID,
                value: RuntimePropertyValue::Uint(*style_local_id),
            });
        }
    }

    Ok(ordered_objects)
}

fn event_reference_property_key(type_key: u16) -> Option<u16> {
    match type_symbol_for_key(type_key).as_deref() {
        Some("StateMachineListenerBase" | "StateMachineListenerSingleBase") => {
            Some(PROP_STATE_MACHINE_LISTENER_EVENT_ID)
        }
        Some("ListenerInputTypeEventBase") => Some(PROP_LISTENER_INPUT_TYPE_EVENT_ID),
        Some("ListenerFireEventBase") => Some(PROP_LISTENER_FIRE_EVENT_ID),
        Some("StateMachineFireEventBase") => Some(PROP_STATE_MACHINE_FIRE_EVENT_ID),
        _ => None,
    }
}

fn scope_file_level_import_sort_keys(objects: &mut [RuntimeGraphObjectSpec]) {
    let type_key_by_object_key = objects
        .iter()
        .map(|object| (object.object_key.clone(), object.type_key))
        .collect::<HashMap<_, _>>();
    let parent_key_by_object_key = objects
        .iter()
        .filter_map(|object| {
            object
                .dependencies
                .iter()
                .find(|dependency| dependency.reason == DependencyReason::ParentChild)
                .map(|dependency| (object.object_key.clone(), dependency.target_key.clone()))
        })
        .collect::<HashMap<_, _>>();
    let backboard_object_key = objects
        .iter()
        .find(|object| object.type_key == BACKBOARD_TYPE_KEY)
        .map(|object| object.object_key.clone());

    let mut artboard_scoped_by_object_key = HashMap::<String, bool>::new();
    for object in objects.iter_mut() {
        if is_artboard_scoped_object(
            &object.object_key,
            &type_key_by_object_key,
            &parent_key_by_object_key,
            &mut artboard_scoped_by_object_key,
        ) {
            continue;
        }
        if is_file_asset_import_scope_type(object.type_key) {
            ensure_backboard_import_context_dependency(object, backboard_object_key.as_deref());
            object.stable_sort_key = format!("00000040_file_asset/{}", object.stable_sort_key);
        } else if is_view_model_import_scope_type(object.type_key) {
            ensure_backboard_import_context_dependency(object, backboard_object_key.as_deref());
            object.stable_sort_key = format!("00000050_file_view_model/{}", object.stable_sort_key);
        }
    }
}

fn ensure_backboard_import_context_dependency(
    object: &mut RuntimeGraphObjectSpec,
    backboard_object_key: Option<&str>,
) {
    let Some(backboard_object_key) = backboard_object_key else {
        return;
    };
    if object
        .dependencies
        .iter()
        .any(|dependency| dependency.target_key == backboard_object_key)
    {
        return;
    }
    object.dependencies.push(RuntimeGraphDependencySpec {
        target_key: backboard_object_key.to_string(),
        reason: DependencyReason::ImportContext,
    });
}

fn is_artboard_scoped_object(
    object_key: &str,
    type_key_by_object_key: &HashMap<String, u16>,
    parent_key_by_object_key: &HashMap<String, String>,
    memo: &mut HashMap<String, bool>,
) -> bool {
    let mut current_key = object_key.to_string();
    let mut path = Vec::<String>::new();
    let mut visiting = HashSet::<String>::new();
    let result = loop {
        if let Some(value) = memo.get(&current_key) {
            break *value;
        }
        if !visiting.insert(current_key.clone()) {
            break false;
        }
        path.push(current_key.clone());
        let Some(parent_key) = parent_key_by_object_key.get(&current_key) else {
            break false;
        };
        if type_key_by_object_key.get(parent_key) == Some(&ARTBOARD_TYPE_KEY) {
            break true;
        }
        current_key = parent_key.clone();
    };
    for key in path {
        memo.insert(key, result);
    }
    result
}

fn is_view_model_import_scope_type(type_key: u16) -> bool {
    type_symbol_for_key(type_key)
        .map(|symbol| symbol.starts_with("ViewModel"))
        .unwrap_or(false)
}

fn is_file_asset_import_scope_type(type_key: u16) -> bool {
    is_property_key_allowed_for_type(type_key, PROP_FILE_ASSET_ASSET_ID)
}

fn file_order_object_ids_by_key(objects: &[OrderableRuntimeObject]) -> BTreeMap<String, u32> {
    objects
        .iter()
        .enumerate()
        .map(|(index, object)| (object.object_key.clone(), index as u32))
        .collect()
}

fn artboard_local_object_ids_by_key(objects: &[OrderableRuntimeObject]) -> HashMap<String, u32> {
    let mut parent_key_by_object_key = HashMap::<String, String>::new();
    let mut type_key_by_object_key = HashMap::<String, u16>::new();
    for object in objects {
        type_key_by_object_key.insert(object.object_key.clone(), object.record.type_key);
        if let Some(parent_dependency) = object
            .dependencies
            .iter()
            .find(|dependency| dependency.reason == DependencyReason::ParentChild)
        {
            parent_key_by_object_key.insert(
                object.object_key.clone(),
                parent_dependency.target_key.clone(),
            );
        }
    }

    let mut next_local_id_by_artboard_key = HashMap::<String, u32>::new();
    let mut artboard_scope_by_object_key = HashMap::<String, String>::new();
    let mut local_id_by_object_key = HashMap::<String, u32>::new();

    for object in objects {
        if object.record.type_key == BACKBOARD_TYPE_KEY {
            continue;
        }
        if object.record.type_key == ARTBOARD_TYPE_KEY {
            artboard_scope_by_object_key
                .insert(object.object_key.clone(), object.object_key.clone());
            local_id_by_object_key.insert(object.object_key.clone(), 0);
            next_local_id_by_artboard_key
                .entry(object.object_key.clone())
                .or_insert(1);
            continue;
        }

        let Some(parent_key) = parent_key_by_object_key.get(&object.object_key) else {
            continue;
        };
        if type_key_by_object_key.get(parent_key) == Some(&BACKBOARD_TYPE_KEY) {
            continue;
        }
        let Some(artboard_scope_key) = artboard_scope_by_object_key.get(parent_key).cloned() else {
            continue;
        };
        artboard_scope_by_object_key.insert(object.object_key.clone(), artboard_scope_key.clone());
        if !is_artboard_resolvable_object_type(object.record.type_key) {
            continue;
        }
        let next_local_id = next_local_id_by_artboard_key
            .entry(artboard_scope_key.clone())
            .or_insert(1);
        local_id_by_object_key.insert(object.object_key.clone(), *next_local_id);
        *next_local_id += 1;
    }

    local_id_by_object_key
}

fn artboard_scope_by_object_key(objects: &[OrderableRuntimeObject]) -> HashMap<String, String> {
    let mut parent_key_by_object_key = HashMap::<String, String>::new();
    let mut type_key_by_object_key = HashMap::<String, u16>::new();
    for object in objects {
        type_key_by_object_key.insert(object.object_key.clone(), object.record.type_key);
        if let Some(parent_dependency) = object
            .dependencies
            .iter()
            .find(|dependency| dependency.reason == DependencyReason::ParentChild)
        {
            parent_key_by_object_key.insert(
                object.object_key.clone(),
                parent_dependency.target_key.clone(),
            );
        }
    }

    let mut artboard_scope_by_object_key = HashMap::<String, String>::new();
    for object in objects {
        if object.record.type_key == BACKBOARD_TYPE_KEY {
            continue;
        }
        if object.record.type_key == ARTBOARD_TYPE_KEY {
            artboard_scope_by_object_key
                .insert(object.object_key.clone(), object.object_key.clone());
            continue;
        }

        let Some(parent_key) = parent_key_by_object_key.get(&object.object_key) else {
            continue;
        };
        if type_key_by_object_key.get(parent_key) == Some(&BACKBOARD_TYPE_KEY) {
            continue;
        }
        let Some(artboard_scope_key) = artboard_scope_by_object_key.get(parent_key).cloned() else {
            continue;
        };
        artboard_scope_by_object_key.insert(object.object_key.clone(), artboard_scope_key);
    }

    artboard_scope_by_object_key
}

fn is_artboard_resolvable_object_type(type_key: u16) -> bool {
    if is_property_key_allowed_for_type(type_key, PROP_COMPONENT_PARENT_ID) {
        return true;
    }

    matches!(
        type_symbol_for_key(type_key).as_deref(),
        Some(
            "CubicEaseInterpolatorBase"
                | "CubicValueInterpolatorBase"
                | "ElasticInterpolatorBase"
                | "SpringInterpolatorBase"
        )
    )
}

fn to_runtime_property(
    object_key: &str,
    type_key: u16,
    property: &RuntimeGraphPropertySpec,
) -> Result<RuntimeProperty, RuntimeGraphCompileError> {
    if !is_known_property_key(property.key) {
        return Err(RuntimeGraphCompileError::UnknownPropertyKey {
            object_key: object_key.to_string(),
            property_key: property.key,
        });
    }

    if !is_property_key_allowed_for_type(type_key, property.key) {
        return Err(RuntimeGraphCompileError::PropertyNotAllowedForType {
            object_key: object_key.to_string(),
            type_key,
            property_key: property.key,
        });
    }

    let Some(metadata) = property_field_type_metadata(property.key) else {
        return Err(RuntimeGraphCompileError::MissingPropertyFieldTypeMetadata {
            object_key: object_key.to_string(),
            property_key: property.key,
        });
    };

    let value = property.value.to_runtime_property_value();
    let actual_field_type = CoreFieldType::from_runtime_property_value(&value);
    if actual_field_type != metadata.field_type {
        return Err(RuntimeGraphCompileError::PropertyValueTypeMismatch {
            object_key: object_key.to_string(),
            property_key: property.key,
            expected: metadata.field_type.as_str().to_string(),
            actual: actual_field_type.as_str().to_string(),
        });
    }

    Ok(RuntimeProperty {
        key: property.key,
        value,
    })
}

fn build_compile_report(
    spec: &RuntimeGraphCompileSpec,
    feature_usage: &CompileFeatureUsage,
    object_count: usize,
    riv_bytes: &[u8],
    roundtrip_validated: bool,
    animation_publish_report: Option<RuntimeGraphAnimationPublishReport>,
) -> RuntimeGraphCompileReport {
    let output_sha256 = {
        let mut hasher = Sha256::new();
        hasher.update(riv_bytes);
        let digest = hasher.finalize();
        let mut out = String::with_capacity(digest.len() * 2);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    };

    RuntimeGraphCompileReport {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        compiler_version: COMPILER_VERSION.to_string(),
        object_count,
        output_size_bytes: riv_bytes.len(),
        output_sha256,
        enabled_feature_ids: feature_usage.enabled_feature_ids(),
        roundtrip_validated,
        animation_publish_report,
    }
}

#[cfg(test)]
mod tests {
    use crate::DecodedRuntimePropertyValue;
    use crate::ObjectOrderingError;
    use crate::ProjectAnimationSnapshotPayload;

    use super::*;

    fn animation_publish_report_json(artboard_view_model_defaults: Option<Value>) -> Value {
        let mut report = serde_json::json!({
            "objectIdsByObjectKey": {},
            "diagnostics": [],
            "publishReport": {
                "objectIdsByObjectKey": {},
                "eventCount": 0,
                "customPropertyCount": 0,
                "viewModelCount": 0,
                "viewModelPropertyCount": 0,
                "viewModelInstanceCount": 0,
                "viewModelInstanceValueCount": 0,
                "linearAnimationCount": 0,
                "stateMachineCount": 0,
                "stateMachineInputCount": 0,
                "stateMachineListenerCount": 0,
                "listenerActionCount": 0,
                "stateFireActionCount": 0,
                "stateMachineLayerCount": 0,
                "layerStateCount": 0,
                "blendAnimationCount": 0,
                "stateTransitionCount": 0,
                "transitionConditionCount": 0,
                "keyedObjectCount": 0,
                "keyedPropertyCount": 0,
                "keyFrameCount": 0,
                "cubicInterpolatorCount": 0,
                "bindablePropertyCount": 0,
                "dataBindCount": 0
            },
            "debugAnimationGraph": {}
        });
        if let Some(defaults) = artboard_view_model_defaults {
            report
                .as_object_mut()
                .expect("report fixture should be an object")
                .insert("artboardViewModelDefaults".to_string(), defaults);
        }
        report
    }

    #[test]
    fn animation_publish_report_deserializes_legacy_json_without_view_model_defaults() {
        let report: RuntimeGraphAnimationPublishReport =
            serde_json::from_value(animation_publish_report_json(None))
                .expect("legacy publish report JSON should remain readable");

        assert!(report.artboard_view_model_defaults.is_empty());
        assert!(serde_json::to_value(report)
            .expect("legacy-compatible report should serialize")
            .get("artboardViewModelDefaults")
            .is_none());
    }

    #[test]
    fn animation_publish_report_round_trips_durable_view_model_default_identities() {
        let defaults = serde_json::json!([{
            "artboardId": "main",
            "viewModelNodeId": "vm.motion",
            "instanceNodeId": "vmi.motion.default"
        }]);
        let report: RuntimeGraphAnimationPublishReport =
            serde_json::from_value(animation_publish_report_json(Some(defaults.clone())))
                .expect("current publish report JSON should decode");

        assert_eq!(
            serde_json::to_value(report)
                .expect("current publish report should serialize")
                .get("artboardViewModelDefaults"),
            Some(&defaults)
        );
    }

    fn decoded_uint_property(object: &crate::DecodedRuntimeObjectRecord, key: u16) -> Option<u32> {
        object.properties.iter().find_map(|property| {
            if property.key != key {
                return None;
            }
            match property.value {
                DecodedRuntimePropertyValue::Uint(value) => Some(value),
                _ => None,
            }
        })
    }

    fn decoded_string_property(
        object: &crate::DecodedRuntimeObjectRecord,
        key: u16,
    ) -> Option<String> {
        object.properties.iter().find_map(|property| {
            if property.key != key {
                return None;
            }
            match &property.value {
                DecodedRuntimePropertyValue::String(value) => Some(value.clone()),
                _ => None,
            }
        })
    }

    fn decoded_double_property(
        object: &crate::DecodedRuntimeObjectRecord,
        key: u16,
    ) -> Option<f32> {
        object.properties.iter().find_map(|property| {
            if property.key != key {
                return None;
            }
            match property.value {
                DecodedRuntimePropertyValue::Double(value) => Some(value),
                _ => None,
            }
        })
    }

    fn text_run_style_id(ordered: &[OrderableRuntimeObject], object_key: &str) -> u32 {
        ordered
            .iter()
            .find(|object| object.object_key == object_key)
            .unwrap()
            .record
            .properties
            .iter()
            .find_map(|property| {
                if property.key != PROP_TEXT_VALUE_RUN_STYLE_ID {
                    return None;
                }
                match property.value {
                    RuntimePropertyValue::Uint(value) => Some(value),
                    _ => None,
                }
            })
            .unwrap()
    }

    fn base_spec() -> RuntimeGraphCompileSpec {
        RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Main".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn physical_animation_targets_fan_out_start_mid_end_with_delta_then_clamp() {
        let mut snapshot: AnimationGraphSnapshot = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "kind": "animation_graph",
            "linearAnimations": [{
                "id": "resize",
                "name": "Resize",
                "artboardId": "main",
                "fps": 60.0,
                "duration": 60.0,
                "speed": 1.0,
                "loopValue": 0,
                "enableWorkArea": null,
                "workStart": null,
                "workEnd": null,
                "quantize": null,
                "keyedObjects": [{
                    "id": "resize-rectangle",
                    "objectKey": "view_rectangle/card",
                    "keyedProperties": [
                        {
                            "id": "resize-width",
                            "propertyKey": 20,
                            "valueType": "number",
                            "mixBehavior": "interpolate",
                            "keyFrames": [
                                { "id": "width-start", "frame": 0, "valueType": "number", "value": 4.0, "interpolation": null },
                                { "id": "width-mid", "frame": 30, "valueType": "number", "value": 20.0, "interpolation": null },
                                { "id": "width-end", "frame": 60, "valueType": "number", "value": 40.0, "interpolation": null }
                            ]
                        },
                        {
                            "id": "resize-radius",
                            "propertyKey": 31,
                            "valueType": "number",
                            "mixBehavior": "interpolate",
                            "keyFrames": [
                                { "id": "radius-start", "frame": 0, "valueType": "number", "value": 2.0, "interpolation": null },
                                { "id": "radius-mid", "frame": 30, "valueType": "number", "value": 12.0, "interpolation": null },
                                { "id": "radius-end", "frame": 60, "valueType": "number", "value": 24.0, "interpolation": null }
                            ]
                        }
                    ]
                }]
            }],
            "events": [],
            "stateMachines": [],
            "viewModels": [],
            "viewModelInstances": [],
            "converters": null,
            "dataBinds": []
        }))
        .expect("typed animation graph fixture");
        let target =
            |object_key: &str, width: f32, radius: f32| RuntimeGraphPhysicalAnimationTargetSpec {
                object_key: object_key.to_string(),
                number_deltas: RuntimeGraphAnimationNumberDeltas {
                    width,
                    corner_radius_top_left: radius,
                    ..Default::default()
                },
            };
        let scopes = [
            "view_rectangle/card",
            "view_background_rectangle/card",
            "view_clip_rectangle/card",
        ]
        .into_iter()
        .map(|object_key| (object_key.to_string(), "artboard/main".to_string()))
        .collect();

        expand_animation_target_bindings(
            &mut snapshot,
            &[RuntimeGraphAnimationTargetBindingSpec {
                semantic_object_key: "view_rectangle/card".to_string(),
                primary: target("view_rectangle/card", -10.0, -5.0),
                companions: vec![
                    target("view_background_rectangle/card", 0.0, 0.0),
                    target("view_clip_rectangle/card", -16.0, -8.0),
                ],
            }],
            &scopes,
        )
        .expect("typed target fan-out should validate");

        let keyed_objects = &snapshot.linear_animations[0].keyed_objects;
        assert_eq!(keyed_objects.len(), 3);
        let values = |object_key: &str, property_key: u16| {
            keyed_objects
                .iter()
                .find(|object| object.object_key == object_key)
                .unwrap()
                .keyed_properties
                .iter()
                .find(|property| property.property_key == property_key)
                .unwrap()
                .key_frames
                .iter()
                .map(|frame| frame.value.as_f64().unwrap() as f32)
                .collect::<Vec<_>>()
        };
        assert_eq!(values("view_rectangle/card", 20), vec![0.0, 10.0, 30.0]);
        assert_eq!(
            values("view_background_rectangle/card", 20),
            vec![4.0, 20.0, 40.0]
        );
        assert_eq!(values("view_clip_rectangle/card", 20), vec![0.0, 4.0, 24.0]);
        assert_eq!(values("view_rectangle/card", 31), vec![0.0, 7.0, 19.0]);
        assert_eq!(
            values("view_background_rectangle/card", 31),
            vec![2.0, 12.0, 24.0]
        );
        assert_eq!(values("view_clip_rectangle/card", 31), vec![0.0, 4.0, 16.0]);
        let ids = keyed_objects
            .iter()
            .flat_map(|object| {
                std::iter::once(object.id.as_str()).chain(object.keyed_properties.iter().flat_map(
                    |property| {
                        std::iter::once(property.id.as_str())
                            .chain(property.key_frames.iter().map(|frame| frame.id.as_str()))
                    },
                ))
            })
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), ids.iter().copied().collect::<HashSet<_>>().len());
    }

    #[test]
    fn semantic_animation_alias_can_target_a_physical_object_without_a_semantic_runtime_object() {
        let mut snapshot: AnimationGraphSnapshot = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "kind": "animation_graph",
            "linearAnimations": [{
                "id": "fade",
                "name": "Fade",
                "artboardId": "main",
                "fps": 60.0,
                "duration": 30.0,
                "speed": 1.0,
                "loopValue": 0,
                "enableWorkArea": null,
                "workStart": null,
                "workEnd": null,
                "quantize": null,
                "keyedObjects": [{
                    "id": "fade-headline",
                    "objectKey": "view_shape/headline",
                    "keyedProperties": [{
                        "id": "fade-headline-opacity",
                        "propertyKey": 18,
                        "valueType": "number",
                        "mixBehavior": "interpolate",
                        "keyFrames": [
                            { "id": "opacity-start", "frame": 0, "valueType": "number", "value": 0.0, "interpolation": null },
                            { "id": "opacity-end", "frame": 30, "valueType": "number", "value": 1.0, "interpolation": null }
                        ]
                    }]
                }]
            }],
            "events": [],
            "stateMachines": [],
            "viewModels": [],
            "viewModelInstances": [],
            "converters": null,
            "dataBinds": []
        }))
        .expect("typed animation graph fixture");
        let physical_object_key = "artboard/main/headline/text";
        let scopes = [(physical_object_key.to_string(), "artboard/main".to_string())]
            .into_iter()
            .collect();

        expand_animation_target_bindings(
            &mut snapshot,
            &[RuntimeGraphAnimationTargetBindingSpec {
                semantic_object_key: "view_shape/headline".to_string(),
                primary: RuntimeGraphPhysicalAnimationTargetSpec {
                    object_key: physical_object_key.to_string(),
                    number_deltas: RuntimeGraphAnimationNumberDeltas::default(),
                },
                companions: Vec::new(),
            }],
            &scopes,
        )
        .expect("semantic aliases use their primary physical target's scope");

        assert_eq!(
            snapshot.linear_animations[0].keyed_objects[0].object_key,
            physical_object_key
        );
    }

    fn test_file_asset(
        object_key: &str,
        stable_sort_key: &str,
        type_key: u16,
        stable_asset_id: u32,
    ) -> RuntimeGraphObjectSpec {
        RuntimeGraphObjectSpec {
            object_key: object_key.to_string(),
            stable_sort_key: stable_sort_key.to_string(),
            type_key,
            properties: vec![
                RuntimeGraphPropertySpec {
                    key: 203,
                    value: RuntimeGraphPropertyValueSpec::String(object_key.to_string()),
                },
                RuntimeGraphPropertySpec {
                    key: PROP_FILE_ASSET_ASSET_ID,
                    value: RuntimeGraphPropertyValueSpec::Uint(stable_asset_id),
                },
            ],
            dependencies: vec![],
        }
    }

    fn test_file_asset_referencer(
        object_key: &str,
        stable_sort_key: &str,
        type_key: u16,
        property_key: u16,
        authored_asset_id: u32,
        asset_keys: &[&str],
    ) -> RuntimeGraphObjectSpec {
        let mut dependencies = vec![RuntimeGraphDependencySpec {
            target_key: "artboard/main".to_string(),
            reason: DependencyReason::ParentChild,
        }];
        dependencies.extend(
            asset_keys
                .iter()
                .map(|asset_key| RuntimeGraphDependencySpec {
                    target_key: (*asset_key).to_string(),
                    reason: DependencyReason::ExplicitReference,
                }),
        );
        RuntimeGraphObjectSpec {
            object_key: object_key.to_string(),
            stable_sort_key: stable_sort_key.to_string(),
            type_key,
            properties: vec![RuntimeGraphPropertySpec {
                key: property_key,
                value: RuntimeGraphPropertyValueSpec::Uint(authored_asset_id),
            }],
            dependencies,
        }
    }

    fn test_file_asset_contents(
        object_key: &str,
        stable_sort_key: &str,
        asset_key: &str,
    ) -> RuntimeGraphObjectSpec {
        RuntimeGraphObjectSpec {
            object_key: object_key.to_string(),
            stable_sort_key: stable_sort_key.to_string(),
            type_key: 106,
            properties: vec![RuntimeGraphPropertySpec {
                key: 212,
                value: RuntimeGraphPropertyValueSpec::Bytes(vec![0]),
            }],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: asset_key.to_string(),
                reason: DependencyReason::ImportContext,
            }],
        }
    }

    #[test]
    fn scopes_artboard_children_under_their_artboard_sort_key() {
        let mut objects = vec![
            RuntimeGraphObjectSpec {
                object_key: "backboard".to_string(),
                stable_sort_key: "000_backboard".to_string(),
                type_key: 23,
                properties: vec![],
                dependencies: vec![],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/paywall".to_string(),
                stable_sort_key: "100_artboard_paywall".to_string(),
                type_key: 1,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "backboard".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/upsell".to_string(),
                stable_sort_key: "110_artboard_upsell".to_string(),
                type_key: 1,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "backboard".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "view_shape/paywall_title".to_string(),
                stable_sort_key: "400_view_shape_paywall_title".to_string(),
                type_key: 3,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/paywall".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "view_fill/paywall_title".to_string(),
                stable_sort_key: "420_view_fill_paywall_title".to_string(),
                type_key: 20,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "view_shape/paywall_title".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/paywall/title/text".to_string(),
                stable_sort_key: "430_text_paywall_title".to_string(),
                type_key: 134,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/paywall".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/paywall/title/text-style".to_string(),
                stable_sort_key: "431_text_style_paywall_title".to_string(),
                type_key: TEXT_STYLE_PAINT_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/paywall/title/text".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "view_shape/upsell_title".to_string(),
                stable_sort_key: "401_view_shape_upsell_title".to_string(),
                type_key: 3,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/upsell".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
        ];

        scope_artboard_child_sort_keys(&mut objects);

        let stable_sort_key_by_object_key = objects
            .iter()
            .map(|object| (object.object_key.as_str(), object.stable_sort_key.as_str()))
            .collect::<HashMap<_, _>>();
        assert_eq!(
            stable_sort_key_by_object_key["view_shape/paywall_title"],
            "100_artboard_paywall/400_view_shape_paywall_title"
        );
        assert_eq!(
            stable_sort_key_by_object_key["view_fill/paywall_title"],
            "100_artboard_paywall/420_view_fill_paywall_title"
        );
        assert_eq!(
            stable_sort_key_by_object_key["artboard/paywall/title/text-style"],
            "100_artboard_paywall/431_text_style_paywall_title"
        );
        assert_eq!(
            stable_sort_key_by_object_key["view_shape/upsell_title"],
            "110_artboard_upsell/401_view_shape_upsell_title"
        );
        assert!(
            stable_sort_key_by_object_key["view_fill/paywall_title"]
                < stable_sort_key_by_object_key["artboard/upsell"]
        );
    }

    #[test]
    fn parent_cycles_are_reported_by_ordering_instead_of_prepass_recursion() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: BACKBOARD_TYPE_KEY,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "shape/a".to_string(),
                    stable_sort_key: "100_shape_a".to_string(),
                    type_key: 3,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "shape/b".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "shape/b".to_string(),
                    stable_sort_key: "110_shape_b".to_string(),
                    type_key: 3,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "shape/a".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let error = compile_runtime_graph_bundle(&spec).unwrap_err();
        assert!(matches!(
            error,
            RuntimeGraphCompileError::Ordering(ObjectOrderingError::CycleDetected { .. })
        ));
    }

    #[test]
    fn text_value_run_style_id_is_resolved_to_local_text_style_id() {
        let mut spec = base_spec();
        spec.objects.extend([
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/text".to_string(),
                stable_sort_key: "300_text".to_string(),
                type_key: 134,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/text-run".to_string(),
                stable_sort_key: "310_text_run".to_string(),
                type_key: TEXT_VALUE_RUN_TYPE_KEY,
                properties: vec![RuntimeGraphPropertySpec {
                    key: PROP_TEXT_VALUE_RUN_STYLE_ID,
                    value: RuntimeGraphPropertyValueSpec::Uint(0),
                }],
                dependencies: vec![
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/text".to_string(),
                        reason: DependencyReason::ParentChild,
                    },
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/text-style".to_string(),
                        reason: DependencyReason::ExplicitReference,
                    },
                ],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/text-style".to_string(),
                stable_sort_key: "320_text_style".to_string(),
                type_key: TEXT_STYLE_PAINT_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main/title/text".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
        ]);

        let ordered = ordered_runtime_objects_with_parent_ids(&spec).unwrap();
        let local_ids = artboard_local_object_ids_by_key(&ordered);
        let style_local_id = local_ids["artboard/main/title/text-style"];
        let style_id = text_run_style_id(&ordered, "artboard/main/title/text-run");
        assert_eq!(style_id, style_local_id);
        assert_ne!(style_id, 0);
    }

    #[test]
    fn layout_component_style_id_is_resolved_from_style_child() {
        let mut spec = base_spec();
        spec.objects.extend([
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/style".to_string(),
                stable_sort_key: "200_artboard_style".to_string(),
                type_key: LAYOUT_COMPONENT_STYLE_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/box".to_string(),
                stable_sort_key: "300_box".to_string(),
                type_key: 409,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/box/style".to_string(),
                stable_sort_key: "310_box_style".to_string(),
                type_key: LAYOUT_COMPONENT_STYLE_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main/box".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
        ]);

        let ordered = ordered_runtime_objects_with_parent_ids(&spec).unwrap();
        let local_ids = artboard_local_object_ids_by_key(&ordered);

        let style_id_of = |object_key: &str| -> Option<u32> {
            ordered
                .iter()
                .find(|object| object.object_key == object_key)
                .unwrap()
                .record
                .properties
                .iter()
                .find_map(|property| {
                    if property.key != PROP_LAYOUT_COMPONENT_STYLE_ID {
                        return None;
                    }
                    match property.value {
                        RuntimePropertyValue::Uint(value) => Some(value),
                        _ => None,
                    }
                })
        };

        assert_eq!(
            style_id_of("artboard/main"),
            Some(local_ids["artboard/main/style"])
        );
        assert_eq!(
            style_id_of("artboard/main/box"),
            Some(local_ids["artboard/main/box/style"])
        );
        assert_ne!(
            style_id_of("artboard/main"),
            style_id_of("artboard/main/box")
        );
    }

    #[test]
    fn text_value_run_style_id_uses_each_run_explicit_style_reference() {
        let mut spec = base_spec();
        spec.objects.extend([
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/text".to_string(),
                stable_sort_key: "300_text".to_string(),
                type_key: 134,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/run-a".to_string(),
                stable_sort_key: "310_text_run_a".to_string(),
                type_key: TEXT_VALUE_RUN_TYPE_KEY,
                properties: vec![RuntimeGraphPropertySpec {
                    key: PROP_TEXT_VALUE_RUN_STYLE_ID,
                    value: RuntimeGraphPropertyValueSpec::Uint(0),
                }],
                dependencies: vec![
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/text".to_string(),
                        reason: DependencyReason::ParentChild,
                    },
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/style-a".to_string(),
                        reason: DependencyReason::ExplicitReference,
                    },
                ],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/run-b".to_string(),
                stable_sort_key: "320_text_run_b".to_string(),
                type_key: TEXT_VALUE_RUN_TYPE_KEY,
                properties: vec![RuntimeGraphPropertySpec {
                    key: PROP_TEXT_VALUE_RUN_STYLE_ID,
                    value: RuntimeGraphPropertyValueSpec::Uint(0),
                }],
                dependencies: vec![
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/text".to_string(),
                        reason: DependencyReason::ParentChild,
                    },
                    RuntimeGraphDependencySpec {
                        target_key: "artboard/main/title/style-b".to_string(),
                        reason: DependencyReason::ExplicitReference,
                    },
                ],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/style-a".to_string(),
                stable_sort_key: "330_text_style_a".to_string(),
                type_key: TEXT_STYLE_PAINT_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main/title/text".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "artboard/main/title/style-b".to_string(),
                stable_sort_key: "340_text_style_b".to_string(),
                type_key: TEXT_STYLE_PAINT_TYPE_KEY,
                properties: vec![],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/main/title/text".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
        ]);

        let ordered = ordered_runtime_objects_with_parent_ids(&spec).unwrap();
        let local_ids = artboard_local_object_ids_by_key(&ordered);
        let style_a_id = text_run_style_id(&ordered, "artboard/main/title/run-a");
        let style_b_id = text_run_style_id(&ordered, "artboard/main/title/run-b");

        assert_eq!(style_a_id, local_ids["artboard/main/title/style-a"]);
        assert_eq!(style_b_id, local_ids["artboard/main/title/style-b"]);
        assert_ne!(style_a_id, style_b_id);
    }

    fn assert_fixture_contains_all(label: &str, source: &str, expected: &[&str]) {
        let missing = expected
            .iter()
            .copied()
            .filter(|needle| !source.contains(needle))
            .collect::<Vec<_>>();
        assert!(
            missing.is_empty(),
            "{label} is missing Phase 11 fixture coverage for: {missing:?}"
        );
    }

    #[test]
    fn phase_11_runtime_parity_fixture_matrix_is_guarded() {
        let linear_fixture =
            include_str!("../tests/fixtures/linear-animation-behavior-compile-spec.mjs");
        let state_machine_fixture =
            include_str!("../tests/fixtures/state-machine-behavior-compile-spec.mjs");
        let blend_fixture = include_str!("../tests/fixtures/blend-state-behavior-compile-spec.mjs");
        let data_bind_fixture = include_str!("../tests/fixtures/databind-behavior-compile-spec.mjs");

        assert_fixture_contains_all(
            "linear animation behavior fixture",
            linear_fixture,
            &[
                "timing_one_shot_work_area",
                "timing_loop_work_area",
                "timing_ping_pong",
                "timing_negative_speed",
                "timing_quantize",
                "property_mixing_all_types",
                "force_full_mix_width",
                "valueType: \"number\"",
                "valueType: \"color\"",
                "valueType: \"boolean\"",
                "valueType: \"uint\"",
                "valueType: \"id\"",
                "valueType: \"string\"",
            ],
        );
        assert_fixture_contains_all(
            "state-machine behavior fixture",
            state_machine_fixture,
            &[
                "priority_any_before_current",
                "priority_current_fallback",
                "weighted_random_transition",
                "transition_mixing",
                "transition_fixed_mix_from",
                "transition_retarget_early_exit",
                "exit_time_normalized_one_shot",
                "exit_time_seconds_one_shot",
                "exit_time_loop_rebase",
                "exit_time_ping_pong",
                "exit_time_pause_on_exit",
                "trigger_lifecycle_layers",
                "listener_write_state_fire_ordering",
                "transition_fire_events",
            ],
        );
        assert_fixture_contains_all(
            "blend-state behavior fixture",
            blend_fixture,
            &[
                "blend_1d_active_pair",
                "direct_clamp_literal_${label}",
                "[-25, 0, 50, 100, 125]",
                "direct_clamp_input",
                "direct_clamp_bindable_${label}",
                "blend_state_mix_times_child_mix",
                "blend_child_one_shot_stops",
                "transition_out_of_blend_source",
            ],
        );
        assert_fixture_contains_all(
            "DataBind behavior fixture",
            data_bind_fixture,
            &[
                "toTarget",
                "toSource",
                "twoWayTargetFirst",
                "twoWaySourceFirst",
                "onceToTarget",
                "liveToTarget",
            ],
        );
    }

    #[test]
    fn compile_runtime_graph_is_deterministic() {
        let spec_a = base_spec();
        let mut spec_b = base_spec();
        spec_b.objects.reverse();

        let output_a = compile_runtime_graph_bundle(&spec_a).expect("compile a should succeed");
        let output_b = compile_runtime_graph_bundle(&spec_b).expect("compile b should succeed");

        assert_eq!(output_a.riv_bytes, output_b.riv_bytes);
        assert_eq!(output_a.report.output_sha256, output_b.report.output_sha256);
    }

    #[test]
    fn compile_runtime_graph_validates_with_roundtrip_for_bool_and_bytes() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![RuntimeGraphObjectSpec {
                object_key: "nested_artboard".to_string(),
                stable_sort_key: "000_nested_artboard".to_string(),
                type_key: 92,
                properties: vec![
                    RuntimeGraphPropertySpec {
                        key: 582,
                        value: RuntimeGraphPropertyValueSpec::Bytes(vec![0x10, 0x20, 0x30]),
                    },
                    RuntimeGraphPropertySpec {
                        key: 895,
                        value: RuntimeGraphPropertyValueSpec::Bool(true),
                    },
                    RuntimeGraphPropertySpec {
                        key: 907,
                        value: RuntimeGraphPropertyValueSpec::Double(1.0),
                    },
                    RuntimeGraphPropertySpec {
                        key: 908,
                        value: RuntimeGraphPropertyValueSpec::Double(0.5),
                    },
                ],
                dependencies: vec![],
            }],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("verified compile should pass");
        assert!(output.report.roundtrip_validated);
        assert_eq!(output.report.object_count, 1);
    }

    #[test]
    fn compile_runtime_graph_rejects_empty_objects() {
        let err = compile_runtime_graph_bundle(&RuntimeGraphCompileSpec::default())
            .expect_err("empty objects should fail");
        assert_eq!(err, RuntimeGraphCompileError::EmptyObjects);
    }

    #[test]
    fn compile_runtime_graph_rejects_unknown_type_key() {
        let mut spec = base_spec();
        spec.objects[0].type_key = 9999;

        let err =
            compile_runtime_graph_bundle(&spec).expect_err("unknown type key should be rejected");
        assert_eq!(
            err,
            RuntimeGraphCompileError::UnknownTypeKey {
                object_key: "backboard".to_string(),
                type_key: 9999,
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_unknown_property_key() {
        let mut spec = base_spec();
        spec.objects[1].properties.push(RuntimeGraphPropertySpec {
            key: 9999,
            value: RuntimeGraphPropertyValueSpec::Uint(1),
        });

        let err = compile_runtime_graph_bundle(&spec)
            .expect_err("unknown property key should be rejected");
        assert_eq!(
            err,
            RuntimeGraphCompileError::UnknownPropertyKey {
                object_key: "artboard/main".to_string(),
                property_key: 9999,
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_property_not_allowed_for_type() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![RuntimeGraphObjectSpec {
                object_key: "backboard".to_string(),
                stable_sort_key: "000_backboard".to_string(),
                type_key: 23,
                properties: vec![RuntimeGraphPropertySpec {
                    key: 4,
                    value: RuntimeGraphPropertyValueSpec::String("invalid".to_string()),
                }],
                dependencies: vec![],
            }],
            ..Default::default()
        };

        let err =
            compile_runtime_graph_bundle(&spec).expect_err("invalid type/property should fail");
        assert_eq!(
            err,
            RuntimeGraphCompileError::PropertyNotAllowedForType {
                object_key: "backboard".to_string(),
                type_key: 23,
                property_key: 4,
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_property_value_type_mismatch() {
        let mut spec = base_spec();
        spec.objects[1].properties[0].value = RuntimeGraphPropertyValueSpec::Uint(123);

        let err = compile_runtime_graph_bundle(&spec)
            .expect_err("mismatched value type should be rejected");
        assert_eq!(
            err,
            RuntimeGraphCompileError::PropertyValueTypeMismatch {
                object_key: "artboard/main".to_string(),
                property_key: 4,
                expected: "string".to_string(),
                actual: "uint".to_string(),
            }
        );
    }

    #[test]
    fn compile_runtime_graph_uses_ordering_engine_diagnostics() {
        let mut spec = base_spec();
        spec.objects[0]
            .dependencies
            .push(RuntimeGraphDependencySpec {
                target_key: "artboard/main".to_string(),
                reason: DependencyReason::ExplicitReference,
            });

        let err = compile_runtime_graph_bundle(&spec).expect_err("cycle should be rejected");
        assert_eq!(
            err,
            RuntimeGraphCompileError::Ordering(ObjectOrderingError::CycleDetected {
                object_keys: vec!["artboard/main".to_string(), "backboard".to_string()],
            })
        );
    }

    #[test]
    fn compile_runtime_graph_serializes_parent_child_dependencies_as_parent_ids() {
        let mut spec = base_spec();
        spec.objects.push(RuntimeGraphObjectSpec {
            object_key: "node/root".to_string(),
            stable_sort_key: "200_node_root".to_string(),
            type_key: 2,
            properties: vec![RuntimeGraphPropertySpec {
                key: 4,
                value: RuntimeGraphPropertyValueSpec::String("Root".to_string()),
            }],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: "artboard/main".to_string(),
                reason: DependencyReason::ParentChild,
            }],
        });
        spec.objects.push(RuntimeGraphObjectSpec {
            object_key: "shape/child".to_string(),
            stable_sort_key: "300_shape_child".to_string(),
            type_key: 3,
            properties: vec![RuntimeGraphPropertySpec {
                key: 4,
                value: RuntimeGraphPropertyValueSpec::String("Child".to_string()),
            }],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: "node/root".to_string(),
                reason: DependencyReason::ParentChild,
            }],
        });

        let output = compile_runtime_graph_bundle_verified(&spec).expect("compile should succeed");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");
        assert_eq!(decoded.objects[0].type_key, 23);
        assert_eq!(decoded.objects[1].type_key, 1);
        assert_eq!(decoded.objects[2].type_key, 2);
        assert_eq!(decoded.objects[3].type_key, 3);

        let root_parent_id = decoded.objects[2]
            .properties
            .iter()
            .find(|property| property.key == PROP_COMPONENT_PARENT_ID);
        assert_eq!(root_parent_id, None);

        let shape_parent_id = decoded.objects[3]
            .properties
            .iter()
            .find(|property| property.key == PROP_COMPONENT_PARENT_ID)
            .map(|property| &property.value);
        assert_eq!(shape_parent_id, Some(&DecodedRuntimePropertyValue::Uint(1)));
    }

    #[test]
    fn compile_runtime_graph_orders_file_assets_after_backboard_before_artboards() {
        let mut spec = base_spec();
        spec.objects.push(RuntimeGraphObjectSpec {
            object_key: "font_asset/inter".to_string(),
            stable_sort_key: "00000751_font_asset_inter".to_string(),
            type_key: 141,
            properties: vec![
                RuntimeGraphPropertySpec {
                    key: 203,
                    value: RuntimeGraphPropertyValueSpec::String("Inter".to_string()),
                },
                RuntimeGraphPropertySpec {
                    key: 204,
                    value: RuntimeGraphPropertyValueSpec::Uint(42),
                },
            ],
            dependencies: vec![],
        });

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("file asset graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");

        assert_eq!(decoded.objects[0].type_key, 23);
        assert_eq!(decoded.objects[1].type_key, 141);
        assert_eq!(decoded.objects[2].type_key, 1);
    }

    #[test]
    fn compile_runtime_graph_orders_shader_assets_after_backboard_before_artboards() {
        let mut spec = base_spec();
        spec.objects.push(RuntimeGraphObjectSpec {
            object_key: "shader_asset/highlight".to_string(),
            stable_sort_key: "00000751_shader_asset_highlight".to_string(),
            type_key: 970,
            properties: vec![
                RuntimeGraphPropertySpec {
                    key: 203,
                    value: RuntimeGraphPropertyValueSpec::String("Highlight".to_string()),
                },
                RuntimeGraphPropertySpec {
                    key: PROP_FILE_ASSET_ASSET_ID,
                    value: RuntimeGraphPropertyValueSpec::Uint(42),
                },
            ],
            dependencies: vec![],
        });

        let output = compile_runtime_graph_bundle_verified(&spec)
            .expect("shader asset graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");

        assert_eq!(decoded.objects[0].type_key, 23);
        assert_eq!(decoded.objects[1].type_key, 970);
        assert_eq!(decoded.objects[2].type_key, 1);
    }

    #[test]
    fn compile_runtime_graph_remaps_every_file_asset_referencer_to_dense_final_asset_ordinals() {
        let mut spec = base_spec();
        // Deliberately scramble authored order. Canonical sort order is:
        // image(0), font(1), audio(2), blob(3), legacy script(4), semantic
        // script(5), shader(6). FileAssetContents records are adjacent in the
        // object stream but must never consume an asset ordinal.
        spec.objects.extend([
            test_file_asset("asset/shader", "070_shader", 970, 700),
            test_file_asset_contents(
                "asset/semantic-script/contents",
                "00000040_file_asset/061_semantic_script_contents",
                "asset/semantic-script",
            ),
            test_file_asset("asset/font", "020_font", 141, 200),
            test_file_asset("asset/legacy-script", "050_legacy_script", 529, 500),
            test_file_asset_contents(
                "asset/image/contents",
                "00000040_file_asset/011_image_contents",
                "asset/image",
            ),
            test_file_asset("asset/blob", "040_blob", 649, 400),
            test_file_asset("asset/semantic-script", "060_semantic_script", 529, 600),
            test_file_asset("asset/audio", "030_audio", 406, 300),
            test_file_asset_contents(
                "asset/shader/contents",
                "00000040_file_asset/071_shader_contents",
                "asset/shader",
            ),
            test_file_asset("asset/image", "010_image", 105, 100),
            test_file_asset_referencer("image", "200_image", 100, 206, 999, &["asset/image"]),
            test_file_asset_referencer(
                "text-style",
                "210_text_style",
                137,
                279,
                999,
                &["asset/font"],
            ),
            test_file_asset_referencer(
                "audio-event",
                "220_audio_event",
                407,
                408,
                999,
                &["asset/audio"],
            ),
            test_file_asset_referencer(
                "scripted-drawable",
                "230_scripted_drawable",
                603,
                848,
                500,
                &["asset/semantic-script", "asset/shader"],
            ),
            test_file_asset_referencer(
                "scripted-data-converter",
                "240_scripted_data_converter",
                629,
                892,
                500,
                &["asset/semantic-script"],
            ),
            test_file_asset_referencer(
                "scripted-path-effect",
                "250_scripted_path_effect",
                640,
                912,
                500,
                &["asset/semantic-script"],
            ),
            // Generated listener graphs predate semantic asset dependencies,
            // so this one intentionally exercises stable assetId fallback.
            test_file_asset_referencer(
                "scripted-listener-action",
                "260_scripted_listener_action",
                646,
                930,
                500,
                &[],
            ),
            test_file_asset_referencer(
                "scripted-transition-condition",
                "270_scripted_transition_condition",
                647,
                931,
                500,
                &["asset/semantic-script"],
            ),
            test_file_asset_referencer(
                "scripted-interpolator",
                "280_scripted_interpolator",
                972,
                1015,
                500,
                &["asset/semantic-script"],
            ),
        ]);

        let output = compile_runtime_graph_bundle_verified(&spec)
            .expect("all FileAssetReferencer families should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");

        let stream_type_keys = decoded
            .objects
            .iter()
            .map(|object| object.type_key)
            .collect::<Vec<_>>();
        assert_eq!(
            &stream_type_keys[..11],
            &[23, 105, 106, 141, 406, 649, 529, 529, 106, 970, 106]
        );

        let remapped = decoded
            .objects
            .iter()
            .filter_map(|object| {
                [206, 279, 408, 848, 892, 912, 930, 931, 1015]
                    .into_iter()
                    .find_map(|key| decoded_uint_property(object, key).map(|value| (key, value)))
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            remapped,
            BTreeMap::from([
                (206, 0),
                (279, 1),
                (408, 2),
                (848, 5),
                (892, 5),
                (912, 5),
                (930, 4),
                (931, 5),
                (1015, 5),
            ])
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_incompatible_explicit_file_asset_reference() {
        let mut spec = base_spec();
        spec.objects.extend([
            test_file_asset("asset/font", "010_font", 141, 100),
            test_file_asset_referencer("image", "200_image", 100, 206, 100, &["asset/font"]),
        ]);

        assert_eq!(
            compile_runtime_graph_bundle(&spec).unwrap_err(),
            RuntimeGraphCompileError::IncompatibleFileAssetReference {
                object_key: "image".to_string(),
                property_key: 206,
                expected_asset_type: "ImageAssetBase".to_string(),
                target_key: "asset/font".to_string(),
                actual_asset_type: "FontAssetBase".to_string(),
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_ambiguous_compatible_file_asset_references() {
        let mut spec = base_spec();
        spec.objects.extend([
            test_file_asset("asset/image-a", "010_image_a", 105, 100),
            test_file_asset("asset/image-b", "020_image_b", 105, 200),
            test_file_asset_referencer(
                "image",
                "200_image",
                100,
                206,
                100,
                &["asset/image-b", "asset/image-a"],
            ),
        ]);

        assert_eq!(
            compile_runtime_graph_bundle(&spec).unwrap_err(),
            RuntimeGraphCompileError::AmbiguousFileAssetReference {
                object_key: "image".to_string(),
                property_key: 206,
                target_keys: vec!["asset/image-a".to_string(), "asset/image-b".to_string()],
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_dangling_semantic_file_asset_reference() {
        let mut spec = base_spec();
        spec.objects.extend([
            test_file_asset("asset/image", "010_image", 105, 100),
            // Stable FileAsset.assetId equality is intentionally insufficient
            // for semantic graphs: only the legacy generated listener path
            // retains that compatibility lookup.
            test_file_asset_referencer("image", "200_image", 100, 206, 100, &[]),
        ]);

        assert_eq!(
            compile_runtime_graph_bundle(&spec).unwrap_err(),
            RuntimeGraphCompileError::UnresolvedFileAssetReference {
                object_key: "image".to_string(),
                property_key: 206,
                authored_asset_id: 100,
                expected_asset_type: "ImageAssetBase".to_string(),
            }
        );
    }

    #[test]
    fn compile_runtime_graph_rejects_missing_explicit_file_asset_dependency_target() {
        let mut spec = base_spec();
        spec.objects.push(test_file_asset_referencer(
            "image",
            "200_image",
            100,
            206,
            100,
            &["asset/missing"],
        ));

        assert_eq!(
            compile_runtime_graph_bundle(&spec).unwrap_err(),
            RuntimeGraphCompileError::Ordering(ObjectOrderingError::MissingDependency {
                object_key: "image".to_string(),
                dependency_key: "asset/missing".to_string(),
                reason: DependencyReason::ExplicitReference,
            })
        );
    }

    #[test]
    fn compile_runtime_graph_orders_file_view_models_after_backboard() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model/root".to_string(),
                    stable_sort_key: "00000000_view_model_root".to_string(),
                    type_key: 435,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 557,
                        value: RuntimeGraphPropertyValueSpec::String("Root ViewModel".to_string()),
                    }],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model_instance/default".to_string(),
                    stable_sort_key: "00000001_view_model_instance_default".to_string(),
                    type_key: 437,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("default".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 566,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "view_model/root".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("view model graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");

        assert_eq!(decoded.objects[0].type_key, 23);
        assert_eq!(decoded.objects[1].type_key, 435);
        assert_eq!(decoded.objects[2].type_key, 437);
    }

    #[test]
    fn compile_runtime_graph_prod_accepts_extended_keys_without_gating() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![RuntimeGraphObjectSpec {
                object_key: "nested_artboard".to_string(),
                stable_sort_key: "000_nested_artboard".to_string(),
                type_key: 92,
                properties: vec![RuntimeGraphPropertySpec {
                    key: 907,
                    value: RuntimeGraphPropertyValueSpec::Double(1.0),
                }],
                dependencies: vec![],
            }],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle(&spec).expect("compile should succeed for extended keys");
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.907".to_string()));
    }

    #[test]
    fn compile_runtime_graph_preview_accepts_artboard_view_model_id_property() {
        let mut spec = base_spec();
        spec.objects[1].properties.push(RuntimeGraphPropertySpec {
            key: 583,
            value: RuntimeGraphPropertyValueSpec::Uint(42),
        });

        let output =
            compile_runtime_graph_bundle(&spec).expect("compile should allow property key 583");
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.583".to_string()));
    }

    #[test]
    fn compile_runtime_graph_prod_accepts_artboard_view_model_id_property() {
        let mut spec = base_spec();
        spec.objects[1].properties.push(RuntimeGraphPropertySpec {
            key: 583,
            value: RuntimeGraphPropertyValueSpec::Uint(42),
        });

        let output =
            compile_runtime_graph_bundle(&spec).expect("compile should allow property key 583");
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.583".to_string()));
    }

    #[test]
    fn compile_runtime_graph_supports_zero_durable_artboard_component_list_data_bind() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Main".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(390.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(844.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/nuxie_list_item_products".to_string(),
                    stable_sort_key: "180_artboard_list_item".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Product Item".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(180.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(44.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_list/products".to_string(),
                    stable_sort_key: "400_view_list_products".to_string(),
                    type_key: 559,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Products List".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 13,
                            value: RuntimeGraphPropertyValueSpec::Double(24.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 14,
                            value: RuntimeGraphPropertyValueSpec::Double(96.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_list_map_rule/products/vm/766d2e70726f64756374".to_string(),
                    stable_sort_key: "401_view_list_products_map_rule".to_string(),
                    type_key: 648,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Products List Map Rule".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 934,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                        RuntimeGraphPropertySpec {
                            key: 935,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "view_list/products".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "artboard/nuxie_list_item_products".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
            ],
            ..Default::default()
        };
        let project_snapshot: ProjectAnimationSnapshotPayload =
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "project": {
                    "id": "project-1",
                    "data": {
                        "defaultViewModelsByArtboardId": {
                            "main": { "viewModelId": "vm.root" },
                            "nuxie_list_item_products": { "viewModelId": "vm.product" }
                        },
                        "viewModels": [
                            {
                                "id": "vm.root",
                                "name": "Root",
                                "viewModelPathId": 100,
                                "properties": {
                                    "products": {
                                        "type": "list",
                                        "propertyId": 11,
                                        "itemType": {
                                            "type": "viewModel",
                                            "viewModelId": "vm.product"
                                        }
                                    }
                                }
                            },
                            {
                                "id": "vm.product",
                                "name": "Product",
                                "viewModelPathId": 200,
                                "properties": {
                                    "name": {
                                        "type": "string",
                                        "propertyId": 21,
                                        "defaultValue": "Pro"
                                    }
                                }
                            }
                        ],
                        "viewModelInstances": [],
                        "converters": {}
                    }
                },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root",
                            "projectId": "project-1",
                            "parentId": null,
                            "orderKey": "0",
                            "kind": "root",
                            "type": "root",
                            "data": { "kind": "root" }
                        },
                        {
                            "id": "generated:bind.products",
                            "projectId": "project-1",
                            "parentId": "root",
                            "orderKey": "1",
                            "kind": "data_bind",
                            "type": "data_bind",
                            "data": {
                                "kind": "data_bind",
                                "id": "bind.products",
                                "source": {
                                    "viewModelPathIds": [100],
                                    "propertyId": 11
                                },
                                "target": {
                                    "kind": "keyedProperty",
                                    "objectKey": "view_list/products",
                                    "propertyKey": 800
                                },
                                "direction": "toTarget"
                            }
                        }
                    ]
                },
                "designSystem": {}
            }))
            .expect("project snapshot should decode");

        let (merged_spec, _) = runtime_graph_spec_with_project_animation(&spec, &project_snapshot)
            .expect("runtime graph spec should merge compatibility animation");
        let map_rule = merged_spec
            .objects
            .iter()
            .find(|object| {
                object.object_key == "view_list_map_rule/products/vm/766d2e70726f64756374"
            })
            .expect("list map rule should survive merge");
        assert!(map_rule.properties.contains(&RuntimeGraphPropertySpec {
            key: 935,
            value: RuntimeGraphPropertyValueSpec::Uint(1),
        }));

        let output =
            compile_runtime_graph_bundle_with_project_animation_verified(&spec, &project_snapshot)
                .expect("zero-durable compatibility list graph should compile");

        assert!(output.report.roundtrip_validated);
        let animation_report = output
            .report
            .animation_publish_report
            .expect("animation publish report should be present");
        assert!(animation_report.diagnostics.is_empty());
        assert_eq!(animation_report.publish_report.data_bind_count, 1);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.559".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.648".to_string()));
    }

    #[test]
    fn compile_runtime_graph_preview_supports_explicit_state_machine_input_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Input Probe Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/main".to_string(),
                    stable_sort_key: "200_state_machine_main".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String(
                            "Interactive State Machine".to_string(),
                        ),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine_input/speed".to_string(),
                    stable_sort_key: "210_state_machine_input_speed".to_string(),
                    type_key: 56,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 138,
                            value: RuntimeGraphPropertyValueSpec::String("speed".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 140,
                            value: RuntimeGraphPropertyValueSpec::Double(0.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("preview graph should compile");
        assert_eq!(output.report.object_count, 4);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.53".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.56".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.55".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.138".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.140".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_preview_supports_state_machine_listener_event_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Listener Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "event/tapped".to_string(),
                    stable_sort_key: "150_event_tapped".to_string(),
                    type_key: 128,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 4,
                        value: RuntimeGraphPropertyValueSpec::String("Tapped Event".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/main".to_string(),
                    stable_sort_key: "200_state_machine_main".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String(
                            "Interactive State Machine".to_string(),
                        ),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener/click".to_string(),
                    stable_sort_key: "210_listener_click".to_string(),
                    type_key: 114,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 138,
                            value: RuntimeGraphPropertyValueSpec::String("On Click".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 224,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 225,
                            value: RuntimeGraphPropertyValueSpec::Uint(6),
                        },
                        RuntimeGraphPropertySpec {
                            key: 399,
                            value: RuntimeGraphPropertyValueSpec::Uint(2),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener_action/fire_event".to_string(),
                    stable_sort_key: "220_listener_action_fire_event".to_string(),
                    type_key: 168,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 389,
                        value: RuntimeGraphPropertyValueSpec::Uint(2),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "listener/click".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("preview graph should compile");
        assert_eq!(output.report.object_count, 6);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.114".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.128".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.168".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.225".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.399".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.389".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_resolves_event_references_to_artboard_local_ids() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Main".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(390.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(844.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "shape/button".to_string(),
                    stable_sort_key: "110_shape_button".to_string(),
                    type_key: 3,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Button".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 13,
                            value: RuntimeGraphPropertyValueSpec::Double(195.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 14,
                            value: RuntimeGraphPropertyValueSpec::Double(422.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "event/tapped".to_string(),
                    stable_sort_key: "120_event_tapped".to_string(),
                    type_key: 128,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 4,
                        value: RuntimeGraphPropertyValueSpec::String("Tapped".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "event/tapped/property/nuxie_trigger".to_string(),
                    stable_sort_key: "121_event_tapped_property".to_string(),
                    type_key: 130,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "nuxieTrigger".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 246,
                            value: RuntimeGraphPropertyValueSpec::String("press".to_string()),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "event/tapped".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/secondary".to_string(),
                    stable_sort_key: "130_artboard_secondary".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Secondary".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(390.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(844.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/main".to_string(),
                    stable_sort_key: "200_state_machine_main".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String("Interactions".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener/click".to_string(),
                    stable_sort_key: "210_listener_click".to_string(),
                    type_key: 114,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 224,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                        RuntimeGraphPropertySpec {
                            key: 225,
                            value: RuntimeGraphPropertyValueSpec::Uint(6),
                        },
                        RuntimeGraphPropertySpec {
                            key: PROP_STATE_MACHINE_LISTENER_EVENT_ID,
                            value: RuntimeGraphPropertyValueSpec::Uint(999),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "state_machine/main".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "event/tapped".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener/multi".to_string(),
                    stable_sort_key: "211_listener_multi".to_string(),
                    type_key: 654,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 224,
                        value: RuntimeGraphPropertyValueSpec::Uint(1),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener/multi/input/event".to_string(),
                    stable_sort_key: "212_listener_multi_input_event".to_string(),
                    type_key: 659,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 965,
                            value: RuntimeGraphPropertyValueSpec::Uint(5),
                        },
                        RuntimeGraphPropertySpec {
                            key: PROP_LISTENER_INPUT_TYPE_EVENT_ID,
                            value: RuntimeGraphPropertyValueSpec::Uint(999),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "listener/multi".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "event/tapped".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener_action/fire_event".to_string(),
                    stable_sort_key: "220_listener_action_fire_event".to_string(),
                    type_key: 168,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 389,
                        value: RuntimeGraphPropertyValueSpec::Uint(999),
                    }],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "listener/click".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "event/tapped".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("event graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled event graph should decode");
        let custom_property_parent_id = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 130)
            .and_then(|object| decoded_uint_property(object, 5));
        let fire_event_id = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 168)
            .and_then(|object| decoded_uint_property(object, 389));
        let listener_event_id = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 114)
            .and_then(|object| decoded_uint_property(object, PROP_STATE_MACHINE_LISTENER_EVENT_ID));
        let listener_input_event_id = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 659)
            .and_then(|object| decoded_uint_property(object, PROP_LISTENER_INPUT_TYPE_EVENT_ID));

        assert_eq!(custom_property_parent_id, Some(2));
        assert_eq!(listener_event_id, Some(2));
        assert_eq!(listener_input_event_id, Some(2));
        assert_eq!(fire_event_id, Some(2));
    }

    #[test]
    fn compile_runtime_graph_rejects_cross_artboard_event_references() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Main".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(390.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(844.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "event/tapped".to_string(),
                    stable_sort_key: "110_event_tapped".to_string(),
                    type_key: 128,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 4,
                        value: RuntimeGraphPropertyValueSpec::String("Tapped".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/secondary".to_string(),
                    stable_sort_key: "200_artboard_secondary".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("Secondary".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(390.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(844.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/secondary".to_string(),
                    stable_sort_key: "210_state_machine_secondary".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String("Secondary".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/secondary".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "listener_action/fire_event".to_string(),
                    stable_sort_key: "220_listener_action_fire_event".to_string(),
                    type_key: 168,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 389,
                        value: RuntimeGraphPropertyValueSpec::Uint(999),
                    }],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "state_machine/secondary".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "event/tapped".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
            ],
            ..Default::default()
        };

        let error =
            compile_runtime_graph_bundle(&spec).expect_err("compile should reject reference");
        assert_eq!(
            error,
            RuntimeGraphCompileError::CrossArtboardEventReference {
                object_key: "listener_action/fire_event".to_string(),
                event_key: "event/tapped".to_string(),
            }
        );
    }

    #[test]
    fn compile_runtime_graph_preview_supports_state_machine_layer_transition_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Layer Probe Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/main".to_string(),
                    stable_sort_key: "200_state_machine_main".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String(
                            "Layered State Machine".to_string(),
                        ),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "layer/main".to_string(),
                    stable_sort_key: "210_layer_main".to_string(),
                    type_key: 57,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 138,
                        value: RuntimeGraphPropertyValueSpec::String("Main Layer".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/any".to_string(),
                    stable_sort_key: "220_state_any".to_string(),
                    type_key: 62,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/entry".to_string(),
                    stable_sort_key: "230_state_entry".to_string(),
                    type_key: 63,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/exit".to_string(),
                    stable_sort_key: "240_state_exit".to_string(),
                    type_key: 64,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/animation".to_string(),
                    stable_sort_key: "250_state_animation".to_string(),
                    type_key: 61,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 292,
                            value: RuntimeGraphPropertyValueSpec::Double(1.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 536,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "transition/entry_to_animation".to_string(),
                    stable_sort_key: "235_transition_entry_to_animation".to_string(),
                    type_key: 65,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 151,
                            value: RuntimeGraphPropertyValueSpec::Uint(3),
                        },
                        RuntimeGraphPropertySpec {
                            key: 152,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 158,
                            value: RuntimeGraphPropertyValueSpec::Uint(250),
                        },
                        RuntimeGraphPropertySpec {
                            key: 160,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 537,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state/entry".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "transition/animation_to_exit".to_string(),
                    stable_sort_key: "270_transition_animation_to_exit".to_string(),
                    type_key: 65,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 151,
                            value: RuntimeGraphPropertyValueSpec::Uint(2),
                        },
                        RuntimeGraphPropertySpec {
                            key: 152,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 158,
                            value: RuntimeGraphPropertyValueSpec::Uint(180),
                        },
                        RuntimeGraphPropertySpec {
                            key: 160,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 537,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state/animation".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("preview graph should compile");
        assert_eq!(output.report.object_count, 10);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.57".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.61".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.62".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.63".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.64".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.65".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.151".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.158".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.292".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.536".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_derives_animation_graph_from_project_snapshot() {
        let spec = base_spec();
        let project_snapshot: ProjectAnimationSnapshotPayload = serde_json::from_str(
            r#"{
                "version": 1,
                "project": { "id": "project-1", "data": {} },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root",
                            "projectId": "project-1",
                            "parentId": null,
                            "orderKey": "0",
                            "kind": "root",
                            "type": "root",
                            "data": { "kind": "root" }
                        },
                        {
                            "id": "root::animation_tree",
                            "projectId": "project-1",
                            "parentId": "root",
                            "orderKey": "1",
                            "kind": "animation_tree",
                            "type": "animation_tree",
                            "data": { "kind": "animation_tree" }
                        },
                        {
                            "id": "animation.move",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "2",
                            "kind": "linear_animation",
                            "type": "linear_animation",
                            "data": {
                                "kind": "linear_animation",
                                "fps": 60,
                                "duration": 60,
                                "speed": 1,
                                "loopValue": 0
                            }
                        },
                        {
                            "id": "keyed.object.move",
                            "projectId": "project-1",
                            "parentId": "animation.move",
                            "orderKey": "3",
                            "kind": "keyed_object",
                            "type": "keyed_object",
                            "data": {
                                "kind": "keyed_object",
                                "objectKey": "artboard/main"
                            }
                        },
                        {
                            "id": "keyed.property.move.x",
                            "projectId": "project-1",
                            "parentId": "keyed.object.move",
                            "orderKey": "4",
                            "kind": "keyed_property",
                            "type": "keyed_property",
                            "data": {
                                "kind": "keyed_property",
                                "propertyKey": 11,
                                "valueType": "number",
                                "mixBehavior": "interpolate"
                            }
                        },
                        {
                            "id": "keyframe.move.0",
                            "projectId": "project-1",
                            "parentId": "keyed.property.move.x",
                            "orderKey": "5",
                            "kind": "key_frame",
                            "type": "key_frame",
                            "data": {
                                "kind": "key_frame",
                                "frame": 0,
                                "valueType": "number",
                                "value": 0
                            }
                        },
                        {
                            "id": "keyframe.move.60",
                            "projectId": "project-1",
                            "parentId": "keyed.property.move.x",
                            "orderKey": "6",
                            "kind": "key_frame",
                            "type": "key_frame",
                            "data": {
                                "kind": "key_frame",
                                "frame": 60,
                                "valueType": "number",
                                "value": 100
                            }
                        }
                    ]
                },
                "designSystem": {}
            }"#,
        )
        .expect("project snapshot should decode");

        let (merged, animation_report) =
            runtime_graph_spec_with_project_animation(&spec, &project_snapshot)
                .expect("project animation should merge");

        assert!(animation_report.diagnostics.is_empty());
        assert_eq!(
            animation_report.debug_animation_graph["linearAnimations"][0]["id"],
            "animation.move"
        );
        assert!(animation_report
            .object_ids_by_object_key
            .contains_key("animation/animation.move/linear"));
        assert!(merged
            .objects
            .iter()
            .any(|object| object.object_key == "animation/animation.move/linear"));

        let output =
            compile_runtime_graph_bundle_with_project_animation_verified(&spec, &project_snapshot)
                .expect("project animation graph should compile");
        assert!(output.report.roundtrip_validated);
        assert!(output.report.animation_publish_report.is_some());
    }

    #[test]
    fn project_animation_rejects_shared_lowering_diagnostics_before_record_emission() {
        let project_snapshot: ProjectAnimationSnapshotPayload = serde_json::from_value(
            serde_json::json!({
                "version": 1,
                "project": { "id": "project-1", "data": {} },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root", "parentId": null, "orderKey": "0",
                            "kind": "root", "type": "root", "data": { "kind": "root" }
                        },
                        {
                            "id": "main", "parentId": "root", "orderKey": "1",
                            "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" }
                        },
                        {
                            "id": "main::animation_tree", "parentId": "main", "orderKey": "2",
                            "kind": "animation_tree", "type": "animation_tree",
                            "data": { "kind": "animation_tree" }
                        },
                        {
                            "id": "animation.bad", "parentId": "main::animation_tree", "orderKey": "3",
                            "kind": "linear_animation", "type": "linear_animation",
                            "data": { "kind": "linear_animation", "fps": 60, "duration": 60 }
                        },
                        {
                            "id": "track.bad", "parentId": "animation.bad", "orderKey": "4",
                            "kind": "keyed_object", "type": "keyed_object",
                            "data": { "kind": "keyed_object", "objectKey": 42 }
                        },
                        {
                            "id": "property.bad", "parentId": "track.bad", "orderKey": "5",
                            "kind": "keyed_property", "type": "keyed_property",
                            "data": { "kind": "keyed_property", "propertyKey": "18" }
                        }
                    ]
                },
                "designSystem": {}
            }),
        )
        .expect("malformed animation snapshot still decodes at the document envelope");

        let error = runtime_graph_spec_with_project_animation(&base_spec(), &project_snapshot)
            .expect_err("shared animation diagnostics must block graph-to-record emission");

        let RuntimeGraphCompileError::AnimationProjection { message } = error else {
            panic!("expected animation projection error, got {error:?}");
        };
        assert!(message
            .contains("animation.target.invalid at $.document.nodes[track.bad].data.objectKey"));
        assert!(message.contains(
            "animation.property.invalid at $.document.nodes[property.bad].data.propertyKey"
        ));
    }

    #[test]
    fn project_animation_semantic_state_machine_compiles_exact_runtime_record_family() {
        let node = |id: &str, parent_id: Option<&str>, order_key: &str, kind: &str, data: Value| {
            serde_json::json!({
                "id": id,
                "projectId": "project-1",
                "parentId": parent_id,
                "orderKey": order_key,
                "kind": kind,
                "type": kind,
                "data": data
            })
        };
        let project_snapshot_value = serde_json::json!({
            "version": 1,
            "project": { "id": "project-1", "data": {} },
            "document": {
                "rootId": "root",
                "nodes": [
                    node("root", None, "0", "root", serde_json::json!({ "kind": "root" })),
                    node("main", Some("root"), "1", "artboard", serde_json::json!({ "kind": "artboard" })),
                    node("main::animation_tree", Some("main"), "2", "animation_tree", serde_json::json!({ "kind": "animation_tree" })),
                    node("animation.idle", Some("main::animation_tree"), "3", "linear_animation", serde_json::json!({
                        "kind": "linear_animation", "fps": 60, "duration": 1
                    })),
                    node("animation.active", Some("main::animation_tree"), "4", "linear_animation", serde_json::json!({
                        "kind": "linear_animation", "fps": 60, "duration": 1
                    })),
                    node("machine.card", Some("main::animation_tree"), "5", "state_machine", serde_json::json!({
                        "kind": "state_machine",
                        "events": [{ "id": "event.done", "name": "Done" }],
                        "inputs": [{ "id": "input.activate", "name": "Activate", "type": "trigger" }],
                        "listeners": []
                    })),
                    node("layer.card", Some("machine.card"), "6", "state_machine_layer", serde_json::json!({
                        "kind": "state_machine_layer"
                    })),
                    node("state.entry", Some("layer.card"), "7", "layer_state", serde_json::json!({
                        "kind": "layer_state", "type": "entry"
                    })),
                    node("state.any", Some("layer.card"), "8", "layer_state", serde_json::json!({
                        "kind": "layer_state", "type": "any"
                    })),
                    node("state.exit", Some("layer.card"), "9", "layer_state", serde_json::json!({
                        "kind": "layer_state", "type": "exit"
                    })),
                    node("state.idle", Some("layer.card"), "a", "layer_state", serde_json::json!({
                        "kind": "layer_state", "type": "animation", "animationId": "animation.idle"
                    })),
                    node("state.active", Some("layer.card"), "b", "layer_state", serde_json::json!({
                        "kind": "layer_state", "type": "animation", "animationId": "animation.active",
                        "fireActions": [{
                            "id": "action.done", "type": "fireEvent", "eventId": "event.done", "occurs": "atStart"
                        }]
                    })),
                    node("transition.entry", Some("layer.card"), "c", "state_transition", serde_json::json!({
                        "kind": "state_transition", "fromStateId": "state.entry", "toStateId": "state.idle",
                        "conditions": [], "mix": 0
                    })),
                    node("transition.activate", Some("layer.card"), "d", "state_transition", serde_json::json!({
                        "kind": "state_transition", "fromStateId": "state.any", "toStateId": "state.active", "mix": 0,
                        "conditions": [{ "kind": "input", "inputId": "input.activate", "comparator": "fired" }]
                    }))
                ]
            },
            "designSystem": {}
        });
        assert!(
            !project_snapshot_value
                .to_string()
                .contains("eventObjectKey"),
            "ProjectDO input must use semantic eventId rather than compiler object keys"
        );
        let project_snapshot: ProjectAnimationSnapshotPayload =
            serde_json::from_value(project_snapshot_value)
                .expect("semantic state-machine snapshot should decode");

        let output = compile_runtime_graph_bundle_with_project_animation_verified(
            &base_spec(),
            &project_snapshot,
        )
        .expect("semantic state-machine graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled semantic state-machine graph should decode");

        let state_machine_family = decoded
            .objects
            .iter()
            .map(|object| object.type_key)
            .filter(|type_key| {
                matches!(
                    type_key,
                    53 | 57 | 58 | 61 | 62 | 63 | 64 | 65 | 68 | 128 | 169
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            state_machine_family,
            vec![128, 53, 58, 57, 63, 65, 62, 65, 68, 64, 61, 61, 169]
        );
        let authored_execution_families = decoded
            .objects
            .iter()
            .map(|object| object.type_key)
            .filter(|type_key| {
                matches!(
                    type_key,
                    31 | 53 | 57 | 58 | 61 | 62 | 63 | 64 | 65 | 68 | 128 | 169
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            authored_execution_families,
            vec![128, 31, 31, 53, 58, 57, 63, 65, 62, 65, 68, 64, 61, 61, 169],
            "publish must match typed Scene construction order: events, timelines, machines",
        );

        let transition_target_state_ordinals = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 65)
            .map(|object| decoded_uint_property(object, 151).expect("transition target ordinal"))
            .collect::<Vec<_>>();
        assert_eq!(transition_target_state_ordinals, vec![3, 4]);
        for transition in decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 65)
        {
            assert_eq!(decoded_uint_property(transition, 152), Some(0));
            assert_eq!(decoded_uint_property(transition, 158), Some(0));
            assert_eq!(decoded_uint_property(transition, 160), Some(0));
            assert_eq!(decoded_uint_property(transition, 537), Some(1));
        }
        let animation_ordinals = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 61)
            .map(|object| decoded_uint_property(object, 149).expect("animation ordinal"))
            .collect::<Vec<_>>();
        assert_eq!(animation_ordinals, vec![0, 1]);
        for animation_state in decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 61)
        {
            let speed = animation_state
                .properties
                .iter()
                .find_map(|property| (property.key == 292).then_some(&property.value))
                .expect("animation state speed");
            assert_eq!(speed, &DecodedRuntimePropertyValue::Double(1.0));
        }
        let trigger_condition = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 68)
            .expect("trigger condition record");
        assert_eq!(decoded_uint_property(trigger_condition, 155), Some(0));
        let fire_event = decoded
            .objects
            .iter()
            .find(|object| object.type_key == 169)
            .expect("fire-event record");
        assert_eq!(
            decoded_uint_property(fire_event, PROP_STATE_MACHINE_FIRE_EVENT_ID),
            Some(1),
            "fire-event reference must use the event's artboard-local id"
        );
        assert_eq!(decoded_uint_property(fire_event, 393), Some(0));
    }

    #[test]
    fn durable_root_number_view_model_is_an_exact_runtime_record_fixpoint() {
        let node = |id: &str, parent_id: Option<&str>, order_key: &str, kind: &str, data: Value| {
            serde_json::json!({
                "id": id,
                "projectId": "project-1",
                "parentId": parent_id,
                "orderKey": order_key,
                "kind": kind,
                "type": kind,
                "data": data
            })
        };
        let project_snapshot: ProjectAnimationSnapshotPayload = serde_json::from_value(
            serde_json::json!({
                "version": 1,
                "project": { "id": "project-1", "data": {} },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        node("root", None, "0", "root", serde_json::json!({ "kind": "root" })),
                        node("vm.motion", Some("root"), "1", "view_model", serde_json::json!({
                            "kind": "view_model",
                            "viewModelPathId": 101,
                            "properties": {
                                "duration": { "type": "number", "propertyId": 7 }
                            }
                        })),
                        node("vmi.motion", Some("vm.motion"), "2", "view_model_instance", serde_json::json!({
                            "kind": "view_model_instance",
                            "viewModelId": "ignored-model-id",
                            "instanceId": "ignored-instance-id",
                            "values": { "duration": 0 }
                        })),
                        node("main", Some("root"), "3", "artboard", serde_json::json!({
                            "kind": "artboard",
                            "viewModelDefaults": {
                                "viewModelId": "vm.motion",
                                "instanceId": "vmi.motion"
                            }
                        })),
                        node("tree", Some("main"), "4", "animation_tree", serde_json::json!({ "kind": "animation_tree" })),
                        node("machine", Some("tree"), "5", "state_machine", serde_json::json!({ "kind": "state_machine" })),
                        node("layer", Some("machine"), "6", "state_machine_layer", serde_json::json!({ "kind": "state_machine_layer" })),
                        node("entry", Some("layer"), "7", "layer_state", serde_json::json!({ "kind": "layer_state", "type": "entry" })),
                        node("any", Some("layer"), "8", "layer_state", serde_json::json!({ "kind": "layer_state", "type": "any" })),
                        node("exit", Some("layer"), "9", "layer_state", serde_json::json!({ "kind": "layer_state", "type": "exit" })),
                        node("transition", Some("layer"), "a", "state_transition", serde_json::json!({
                            "kind": "state_transition", "fromStateId": "entry", "toStateId": "exit", "mix": 0
                        })),
                        node("bind.duration", Some("tree"), "b", "data_bind", serde_json::json!({
                            "kind": "data_bind",
                            "source": { "viewModelPathIds": [101], "propertyId": 7 },
                            "target": { "kind": "transitionDuration", "transitionId": "transition" },
                            "direction": "toTarget"
                        }))
                    ]
                },
                "designSystem": {}
            }),
        )
        .expect("durable ViewModel snapshot should decode");

        let projection = project_animation_graph_projection(&project_snapshot);
        assert!(projection.diagnostics.is_empty());
        assert_eq!(projection.snapshot["viewModels"][0]["id"], "vm.motion");
        assert_eq!(
            projection.snapshot["viewModelInstances"][0]["instanceId"],
            "vmi.motion"
        );
        assert_eq!(projection.snapshot["dataBinds"][0]["id"], "bind.duration");
        assert_eq!(
            projection.artboard_view_model_defaults,
            vec![ProjectAnimationArtboardViewModelDefault {
                artboard_id: "main".to_string(),
                view_model_node_id: "vm.motion".to_string(),
                instance_node_id: Some("vmi.motion".to_string()),
            }]
        );

        let output = compile_runtime_graph_bundle_with_project_animation_verified(
            &base_spec(),
            &project_snapshot,
        )
        .expect("durable ViewModel graph should compile and round-trip");
        assert!(output.report.roundtrip_validated);
        let publish_report = output
            .report
            .animation_publish_report
            .as_ref()
            .expect("animation publish report");
        assert_eq!(
            publish_report.artboard_view_model_defaults,
            projection.artboard_view_model_defaults
        );

        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled durable ViewModel graph should decode");
        let expected_records: Vec<crate::DecodedRuntimeObjectRecord> = serde_json::from_str(
            include_str!("../tests/fixtures/e5-durable-root-number-view-model-records.oracle.json"),
        )
        .expect("committed durable ViewModel record oracle should decode");
        assert_eq!(
            decoded.objects, expected_records,
            "the complete VM/property/instance/value/artboard/machine/transition/bind record stream must remain an exact compiler oracle fixpoint",
        );
    }

    #[test]
    fn durable_view_model_records_use_canonical_per_model_grouping() {
        let node = |id: &str, parent_id: Option<&str>, order_key: &str, kind: &str, data: Value| {
            serde_json::json!({
                "id": id,
                "projectId": "project-1",
                "parentId": parent_id,
                "orderKey": order_key,
                "kind": kind,
                "type": kind,
                "data": data
            })
        };
        let project_snapshot: ProjectAnimationSnapshotPayload = serde_json::from_value(
            serde_json::json!({
                "version": 1,
                "project": { "id": "project-1", "data": {} },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        node("root", None, "0", "root", serde_json::json!({ "kind": "root" })),
                        node("vm.alpha", Some("root"), "1", "view_model", serde_json::json!({
                            "kind": "view_model",
                            "name": "Alpha",
                            "viewModelPathId": 101,
                            "properties": {
                                "alphaValue": { "type": "number", "propertyId": 7 }
                            }
                        })),
                        node("vmi.alpha", Some("vm.alpha"), "2", "view_model_instance", serde_json::json!({
                            "kind": "view_model_instance",
                            "name": "Alpha default",
                            "values": { "alphaValue": 1.25 }
                        })),
                        node("vm.beta", Some("root"), "3", "view_model", serde_json::json!({
                            "kind": "view_model",
                            "name": "Beta",
                            "viewModelPathId": 102,
                            "properties": {
                                "betaValue": { "type": "number", "propertyId": 9 }
                            }
                        })),
                        node("vmi.beta", Some("vm.beta"), "4", "view_model_instance", serde_json::json!({
                            "kind": "view_model_instance",
                            "name": "Beta default",
                            "values": { "betaValue": 2.5 }
                        }))
                    ]
                },
                "designSystem": {}
            }),
        )
        .expect("two-model durable snapshot should decode");

        let output = compile_runtime_graph_bundle_with_project_animation_verified(
            &base_spec(),
            &project_snapshot,
        )
        .expect("two-model durable graph should compile and round-trip");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("two-model durable graph should decode");
        let canonical = decoded
            .objects
            .iter()
            .filter(|record| matches!(record.type_key, 431 | 435 | 437 | 442))
            .map(|record| {
                (
                    record.type_key,
                    decoded_string_property(record, 557)
                        .or_else(|| decoded_string_property(record, 4)),
                    decoded_uint_property(record, 566)
                        .or_else(|| decoded_uint_property(record, 554)),
                    decoded_double_property(record, 575),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(
            canonical,
            vec![
                (435, Some("Alpha".to_string()), None, None),
                (431, Some("alphaValue".to_string()), None, None),
                (437, Some("Alpha default".to_string()), Some(0), None),
                (442, None, Some(0), Some(1.25)),
                (435, Some("Beta".to_string()), None, None),
                (431, Some("betaValue".to_string()), None, None),
                (437, Some("Beta default".to_string()), Some(1), None),
                (442, None, Some(0), Some(2.5)),
            ],
            "compiler records must group each model, its properties, its instances, and their values before the next model",
        );
    }

    #[test]
    fn project_animation_rejects_cross_artboard_targets_without_masking_missing_targets() {
        let mut spec = base_spec();
        spec.objects.extend([
            RuntimeGraphObjectSpec {
                object_key: "artboard/secondary".to_string(),
                stable_sort_key: "110_artboard_secondary".to_string(),
                type_key: ARTBOARD_TYPE_KEY,
                properties: vec![RuntimeGraphPropertySpec {
                    key: 4,
                    value: RuntimeGraphPropertyValueSpec::String("Secondary".to_string()),
                }],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "backboard".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
            RuntimeGraphObjectSpec {
                object_key: "shape/secondary".to_string(),
                stable_sort_key: "200_shape_secondary".to_string(),
                type_key: 3,
                properties: vec![RuntimeGraphPropertySpec {
                    key: 4,
                    value: RuntimeGraphPropertyValueSpec::String("Secondary Target".to_string()),
                }],
                dependencies: vec![RuntimeGraphDependencySpec {
                    target_key: "artboard/secondary".to_string(),
                    reason: DependencyReason::ParentChild,
                }],
            },
        ]);
        let snapshot = |object_key: &str| -> ProjectAnimationSnapshotPayload {
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "project": { "id": "project-1", "data": {} },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root", "parentId": null, "orderKey": "0",
                            "kind": "root", "type": "root", "data": { "kind": "root" }
                        },
                        {
                            "id": "main", "parentId": "root", "orderKey": "1",
                            "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" }
                        },
                        {
                            "id": "main::animation_tree", "parentId": "main", "orderKey": "2",
                            "kind": "animation_tree", "type": "animation_tree",
                            "data": { "kind": "animation_tree" }
                        },
                        {
                            "id": "animation.fade", "parentId": "main::animation_tree", "orderKey": "3",
                            "kind": "linear_animation", "type": "linear_animation",
                            "data": {
                                "kind": "linear_animation", "fps": 60, "duration": 60,
                                "keyedObjects": [{
                                    "id": "track.fade", "objectKey": object_key,
                                    "keyedProperties": [{
                                        "id": "property.fade", "propertyKey": 18,
                                        "valueType": "number", "mixBehavior": "interpolate",
                                        "keyFrames": [{
                                            "id": "frame.fade", "frame": 0,
                                            "valueType": "number", "value": 1
                                        }]
                                    }]
                                }]
                            }
                        }
                    ]
                },
                "designSystem": {}
            }))
            .expect("animation snapshot should decode")
        };

        let cross_artboard_error =
            runtime_graph_spec_with_project_animation(&spec, &snapshot("shape/secondary"))
                .expect_err("a scoped animation must not target another artboard");
        assert_eq!(
            cross_artboard_error,
            RuntimeGraphCompileError::AnimationGraphValidation {
                code: "animation.keyed_object.cross_artboard_target".to_string(),
                path: "$.linearAnimations[0].keyedObjects[0].objectKey".to_string(),
            }
        );

        let missing_target_error =
            runtime_graph_spec_with_project_animation(&spec, &snapshot("shape/missing"))
                .expect_err("a missing target keeps the animation builder diagnostic");
        assert_eq!(
            missing_target_error,
            RuntimeGraphCompileError::AnimationGraphValidation {
                code: "animation.keyed_object.unresolved_publish_object_id".to_string(),
                path: "$.linearAnimations[0].keyedObjects[0].objectKey".to_string(),
            }
        );
    }

    #[test]
    fn zero_durable_project_animation_targets_artboard_local_object_ids_with_view_models() {
        let mut spec = base_spec();
        spec.objects.push(RuntimeGraphObjectSpec {
            object_key: "shape/target".to_string(),
            stable_sort_key: "200_shape_target".to_string(),
            type_key: 3,
            properties: vec![
                RuntimeGraphPropertySpec {
                    key: 4,
                    value: RuntimeGraphPropertyValueSpec::String("Target".to_string()),
                },
                RuntimeGraphPropertySpec {
                    key: 13,
                    value: RuntimeGraphPropertyValueSpec::Double(24.0),
                },
                RuntimeGraphPropertySpec {
                    key: 14,
                    value: RuntimeGraphPropertyValueSpec::Double(24.0),
                },
            ],
            dependencies: vec![RuntimeGraphDependencySpec {
                target_key: "artboard/main".to_string(),
                reason: DependencyReason::ParentChild,
            }],
        });
        let project_snapshot: ProjectAnimationSnapshotPayload = serde_json::from_str(
            r#"{
                "version": 1,
                "project": {
                    "id": "project-1",
                    "data": {
                        "viewModels": [
                            {
                                "id": "vm.runtime",
                                "viewModelPathId": 100,
                                "properties": {
                                    "submit": {
                                        "type": "trigger",
                                        "propertyId": 40
                                    }
                                }
                            }
                        ],
                        "viewModelInstances": [],
                        "converters": {}
                    }
                },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root",
                            "projectId": "project-1",
                            "parentId": null,
                            "orderKey": "0",
                            "kind": "root",
                            "type": "root",
                            "data": { "kind": "root" }
                        },
                        {
                            "id": "main",
                            "projectId": "project-1",
                            "parentId": "root",
                            "orderKey": "1",
                            "kind": "artboard",
                            "type": "artboard",
                            "data": { "kind": "artboard" }
                        },
                        {
                            "id": "main::animation_tree",
                            "projectId": "project-1",
                            "parentId": "main",
                            "orderKey": "2",
                            "kind": "animation_tree",
                            "type": "animation_tree",
                            "data": { "kind": "animation_tree" }
                        },
                        {
                            "id": "animation.move",
                            "projectId": "project-1",
                            "parentId": "main::animation_tree",
                            "orderKey": "3",
                            "kind": "linear_animation",
                            "type": "linear_animation",
                            "data": {
                                "kind": "linear_animation",
                                "fps": 60,
                                "duration": 60,
                                "speed": 1,
                                "loopValue": 0,
                                "keyedObjects": [
                                    {
                                        "id": "keyed.target",
                                        "objectKey": "shape/target",
                                        "keyedProperties": [
                                            {
                                                "id": "keyed.target.x",
                                                "propertyKey": 13,
                                                "valueType": "number",
                                                "mixBehavior": "interpolate",
                                                "keyFrames": [
                                                    {
                                                        "id": "keyframe.target.x",
                                                        "frame": 0,
                                                        "valueType": "number",
                                                        "value": 72,
                                                        "interpolation": {
                                                            "type": "cubic",
                                                            "x1": 0.1,
                                                            "y1": 0.2,
                                                            "x2": 0.3,
                                                            "y2": 0.4
                                                        }
                                                    }
                                                ]
                                            }
                                        ]
                                    }
                                ]
                            }
                        },
                        {
                            "id": "machine.main",
                            "projectId": "project-1",
                            "parentId": "main::animation_tree",
                            "orderKey": "4",
                            "kind": "state_machine",
                            "type": "state_machine",
                            "data": {
                                "kind": "state_machine",
                                "inputs": [{ "id": "input.submit", "name": "Submit", "type": "trigger" }],
                                "listeners": [
                                    {
                                        "id": "listener.submit",
                                        "targetObjectKey": "shape/target",
                                        "listenerType": "viewModel",
                                        "source": { "viewModelPathIds": [100], "propertyId": 40 },
                                        "actions": [
                                            {
                                                "id": "action.submit",
                                                "type": "triggerChange",
                                                "inputId": "input.submit"
                                            }
                                        ]
                                    }
                                ],
                                "layers": [
                                    {
                                        "id": "layer.main",
                                        "states": [
                                            { "id": "state.entry", "type": "entry" },
                                            { "id": "state.any", "type": "any" },
                                            { "id": "state.exit", "type": "exit" },
                                            {
                                                "id": "state.animation",
                                                "type": "animation",
                                                "animationId": "animation.move"
                                            }
                                        ],
                                        "transitions": [
                                            {
                                                "id": "transition.entry",
                                                "fromStateId": "state.entry",
                                                "toStateId": "state.animation"
                                            }
                                        ]
                                    }
                                ]
                            }
                        }
                    ]
                },
                "designSystem": {}
            }"#,
        )
        .expect("project snapshot should decode");

        let output =
            compile_runtime_graph_bundle_with_project_animation_verified(&spec, &project_snapshot)
                .expect("zero-durable compatibility animation graph should compile");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("compiled riv should decode");
        let keyed_object_target_ids = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 25)
            .filter_map(|object| decoded_uint_property(object, 51))
            .collect::<Vec<_>>();
        let listener_target_ids = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 114)
            .filter_map(|object| decoded_uint_property(object, 224))
            .collect::<Vec<_>>();

        assert_eq!(keyed_object_target_ids, vec![1]);
        assert_eq!(listener_target_ids, vec![1]);

        let interpolator_index = decoded
            .objects
            .iter()
            .position(|object| object.type_key == 28)
            .expect("cubic interpolator should be emitted") as u32;
        let key_frame_interpolator_ids = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == 30)
            .filter_map(|object| decoded_uint_property(object, 69))
            .collect::<Vec<_>>();
        assert_eq!(key_frame_interpolator_ids, vec![interpolator_index]);
    }

    #[test]
    fn project_snapshot_rejects_legacy_view_model_blend_and_data_bind_graph() {
        let spec = base_spec();
        let project_snapshot: ProjectAnimationSnapshotPayload =
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "project": {
                    "id": "project-1",
                    "data": {
                        "viewModels": [
                            {
                                "id": "vm.runtime",
                                "viewModelPathId": 1,
                                "properties": {
                                    "progress": {
                                        "type": "number",
                                        "propertyId": 2,
                                        "defaultValue": 35
                                    }
                                }
                            }
                        ],
                        "viewModelInstances": [],
                        "converters": {}
                    }
                },
                "document": {
                    "rootId": "root",
                    "nodes": [
                        {
                            "id": "root",
                            "projectId": "project-1",
                            "parentId": null,
                            "orderKey": "0",
                            "kind": "root",
                            "type": "root",
                            "data": { "kind": "root" }
                        },
                        {
                            "id": "root::animation_tree",
                            "projectId": "project-1",
                            "parentId": "root",
                            "orderKey": "1",
                            "kind": "animation_tree",
                            "type": "animation_tree",
                            "data": { "kind": "animation_tree" }
                        },
                        {
                            "id": "animation.move",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "2",
                            "kind": "linear_animation",
                            "type": "linear_animation",
                            "data": {
                                "kind": "linear_animation",
                                "fps": 60,
                                "duration": 60,
                                "speed": 1,
                                "loopValue": 0
                            }
                        },
                        {
                            "id": "keyed.object.move",
                            "projectId": "project-1",
                            "parentId": "animation.move",
                            "orderKey": "3",
                            "kind": "keyed_object",
                            "type": "keyed_object",
                            "data": {
                                "kind": "keyed_object",
                                "objectKey": "artboard/main"
                            }
                        },
                        {
                            "id": "keyed.property.move.x",
                            "projectId": "project-1",
                            "parentId": "keyed.object.move",
                            "orderKey": "4",
                            "kind": "keyed_property",
                            "type": "keyed_property",
                            "data": {
                                "kind": "keyed_property",
                                "propertyKey": 11,
                                "valueType": "number",
                                "mixBehavior": "interpolate"
                            }
                        },
                        {
                            "id": "keyframe.move.0",
                            "projectId": "project-1",
                            "parentId": "keyed.property.move.x",
                            "orderKey": "5",
                            "kind": "key_frame",
                            "type": "key_frame",
                            "data": {
                                "kind": "key_frame",
                                "frame": 0,
                                "valueType": "number",
                                "value": 0
                            }
                        },
                        {
                            "id": "keyframe.move.60",
                            "projectId": "project-1",
                            "parentId": "keyed.property.move.x",
                            "orderKey": "6",
                            "kind": "key_frame",
                            "type": "key_frame",
                            "data": {
                                "kind": "key_frame",
                                "frame": 60,
                                "valueType": "number",
                                "value": 100
                            }
                        },
                        {
                            "id": "machine.main",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "7",
                            "kind": "state_machine",
                            "type": "state_machine",
                            "name": "Main Machine",
                            "data": {
                                "kind": "state_machine",
                                "inputs": [
                                    {
                                        "id": "input.mix",
                                        "name": "Mix",
                                        "type": "number",
                                        "defaultValue": 50
                                    }
                                ],
                                "listeners": []
                            }
                        },
                        {
                            "id": "layer.main",
                            "projectId": "project-1",
                            "parentId": "machine.main",
                            "orderKey": "8",
                            "kind": "state_machine_layer",
                            "type": "state_machine_layer",
                            "name": "Layer",
                            "data": { "kind": "state_machine_layer" }
                        },
                        {
                            "id": "state.entry",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "9",
                            "kind": "layer_state",
                            "type": "layer_state",
                            "data": {
                                "kind": "layer_state",
                                "type": "entry"
                            }
                        },
                        {
                            "id": "state.any",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "10",
                            "kind": "layer_state",
                            "type": "layer_state",
                            "data": {
                                "kind": "layer_state",
                                "type": "any"
                            }
                        },
                        {
                            "id": "state.exit",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "11",
                            "kind": "layer_state",
                            "type": "layer_state",
                            "data": {
                                "kind": "layer_state",
                                "type": "exit"
                            }
                        },
                        {
                            "id": "state.blend",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "12",
                            "kind": "layer_state",
                            "type": "layer_state",
                            "data": {
                                "kind": "layer_state",
                                "type": "blend1D",
                                "value": {
                                    "kind": "stateMachineInput",
                                    "inputId": "input.mix"
                                }
                            }
                        },
                        {
                            "id": "blend.1d.move",
                            "projectId": "project-1",
                            "parentId": "state.blend",
                            "orderKey": "13",
                            "kind": "blend_animation",
                            "type": "blend_animation",
                            "data": {
                                "kind": "blend_animation",
                                "animationId": "animation.move",
                                "value": 0
                            }
                        },
                        {
                            "id": "state.direct",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "14",
                            "kind": "layer_state",
                            "type": "layer_state",
                            "data": {
                                "kind": "layer_state",
                                "type": "blendDirect"
                            }
                        },
                        {
                            "id": "blend.direct.move",
                            "projectId": "project-1",
                            "parentId": "state.direct",
                            "orderKey": "15",
                            "kind": "blend_animation",
                            "type": "blend_animation",
                            "data": {
                                "kind": "blend_animation",
                                "animationId": "animation.move",
                                "mix": {
                                    "kind": "literal",
                                    "value": 25
                                }
                            }
                        },
                        {
                            "id": "transition.entry.to.blend",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "16",
                            "kind": "state_transition",
                            "type": "state_transition",
                            "data": {
                                "kind": "state_transition",
                                "fromStateId": "state.entry",
                                "toStateId": "state.blend",
                                "mix": 100,
                                "mixTimeMode": "milliseconds",
                                "conditions": []
                            }
                        },
                        {
                            "id": "transition.blend.to.direct",
                            "projectId": "project-1",
                            "parentId": "layer.main",
                            "orderKey": "17",
                            "kind": "state_transition",
                            "type": "state_transition",
                            "data": {
                                "kind": "state_transition",
                                "fromStateId": "state.blend",
                                "toStateId": "state.direct",
                                "mix": 0.5,
                                "mixTimeMode": "normalized",
                                "conditions": [
                                    {
                                        "kind": "input",
                                        "inputId": "input.mix",
                                        "comparator": "gt",
                                        "value": 0.25
                                    }
                                ]
                            }
                        },
                        {
                            "id": "bind.blend.value",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "18",
                            "kind": "data_bind",
                            "type": "data_bind",
                            "data": {
                                "kind": "data_bind",
                                "source": {
                                    "viewModelPathIds": [1],
                                    "propertyId": 2
                                },
                                "target": {
                                    "kind": "blendValue",
                                    "stateId": "state.blend"
                                },
                                "direction": "toTarget"
                            }
                        },
                        {
                            "id": "bind.direct.mix",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "19",
                            "kind": "data_bind",
                            "type": "data_bind",
                            "data": {
                                "kind": "data_bind",
                                "source": {
                                    "viewModelPathIds": [1],
                                    "propertyId": 2
                                },
                                "target": {
                                    "kind": "directBlendMix",
                                    "blendAnimationId": "blend.direct.move"
                                },
                                "direction": "toTarget",
                                "flags": {
                                    "once": true,
                                    "sourceToTargetRunsFirst": true
                                }
                            }
                        },
                        {
                            "id": "bind.transition.duration",
                            "projectId": "project-1",
                            "parentId": "root::animation_tree",
                            "orderKey": "20",
                            "kind": "data_bind",
                            "type": "data_bind",
                            "data": {
                                "kind": "data_bind",
                                "source": {
                                    "viewModelPathIds": [1],
                                    "propertyId": 2
                                },
                                "target": {
                                    "kind": "transitionDuration",
                                    "transitionId": "transition.entry.to.blend"
                                },
                                "direction": "toTarget"
                            }
                        }
                    ]
                },
                "designSystem": {}
            }))
            .expect("project snapshot should decode");

        let error =
            compile_runtime_graph_bundle_with_project_animation_verified(&spec, &project_snapshot)
                .expect_err("legacy project-data ViewModels must fail before record emission");
        let RuntimeGraphCompileError::AnimationProjection { message } = error else {
            panic!("unexpected legacy ViewModel rejection: {error:?}");
        };
        assert!(message
            .contains("animation.viewmodel.legacy_project_data at $.project.data.viewModels"));
    }

    #[test]
    fn compile_runtime_graph_preview_supports_transition_condition_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Transition Condition Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state_machine/main".to_string(),
                    stable_sort_key: "200_state_machine_main".to_string(),
                    type_key: 53,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 55,
                        value: RuntimeGraphPropertyValueSpec::String(
                            "Conditioned State Machine".to_string(),
                        ),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "input/speed".to_string(),
                    stable_sort_key: "201_input_speed".to_string(),
                    type_key: 56,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 138,
                            value: RuntimeGraphPropertyValueSpec::String("speed".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 140,
                            value: RuntimeGraphPropertyValueSpec::Double(0.75),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "input/is_enabled".to_string(),
                    stable_sort_key: "202_input_enabled".to_string(),
                    type_key: 59,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 138,
                            value: RuntimeGraphPropertyValueSpec::String("is_enabled".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 141,
                            value: RuntimeGraphPropertyValueSpec::Bool(true),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "input/go".to_string(),
                    stable_sort_key: "203_input_go".to_string(),
                    type_key: 58,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 138,
                        value: RuntimeGraphPropertyValueSpec::String("go".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "layer/main".to_string(),
                    stable_sort_key: "210_layer_main".to_string(),
                    type_key: 57,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 138,
                        value: RuntimeGraphPropertyValueSpec::String("Main Layer".to_string()),
                    }],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state_machine/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/any".to_string(),
                    stable_sort_key: "220_state_any".to_string(),
                    type_key: 62,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/entry".to_string(),
                    stable_sort_key: "230_state_entry".to_string(),
                    type_key: 63,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "transition/entry_to_animation".to_string(),
                    stable_sort_key: "235_transition_entry_to_animation".to_string(),
                    type_key: 65,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 151,
                            value: RuntimeGraphPropertyValueSpec::Uint(3),
                        },
                        RuntimeGraphPropertySpec {
                            key: 152,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 158,
                            value: RuntimeGraphPropertyValueSpec::Uint(120),
                        },
                        RuntimeGraphPropertySpec {
                            key: 160,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 537,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state/entry".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "condition/entry_trigger".to_string(),
                    stable_sort_key: "236_condition_entry_trigger".to_string(),
                    type_key: 68,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 155,
                        value: RuntimeGraphPropertyValueSpec::Uint(2),
                    }],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "transition/entry_to_animation".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "input/go".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/exit".to_string(),
                    stable_sort_key: "240_state_exit".to_string(),
                    type_key: 64,
                    properties: vec![],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "state/animation".to_string(),
                    stable_sort_key: "250_state_animation".to_string(),
                    type_key: 61,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 292,
                            value: RuntimeGraphPropertyValueSpec::Double(1.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 536,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "layer/main".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "transition/animation_to_exit".to_string(),
                    stable_sort_key: "270_transition_animation_to_exit".to_string(),
                    type_key: 65,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 151,
                            value: RuntimeGraphPropertyValueSpec::Uint(2),
                        },
                        RuntimeGraphPropertySpec {
                            key: 152,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 158,
                            value: RuntimeGraphPropertyValueSpec::Uint(180),
                        },
                        RuntimeGraphPropertySpec {
                            key: 160,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 537,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "state/animation".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "condition/animation_number".to_string(),
                    stable_sort_key: "271_condition_animation_number".to_string(),
                    type_key: 70,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 155,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 156,
                            value: RuntimeGraphPropertyValueSpec::Uint(5),
                        },
                        RuntimeGraphPropertySpec {
                            key: 157,
                            value: RuntimeGraphPropertyValueSpec::Double(0.5),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "transition/animation_to_exit".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "input/speed".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
                RuntimeGraphObjectSpec {
                    object_key: "condition/animation_bool".to_string(),
                    stable_sort_key: "272_condition_animation_bool".to_string(),
                    type_key: 71,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 155,
                            value: RuntimeGraphPropertyValueSpec::Uint(1),
                        },
                        RuntimeGraphPropertySpec {
                            key: 156,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "transition/animation_to_exit".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "input/is_enabled".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("preview graph should compile");
        assert_eq!(output.report.object_count, 16);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.56".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.58".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.59".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.68".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.70".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.71".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.140".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.141".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.155".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.156".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.157".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_preview_supports_view_model_and_data_bind_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/main".to_string(),
                    stable_sort_key: "100_artboard_main".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "ViewModel DataBind Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 583,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "data_bind/artboard_width".to_string(),
                    stable_sort_key: "110_data_bind_artboard_width".to_string(),
                    type_key: 447,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 586,
                            value: RuntimeGraphPropertyValueSpec::Uint(7),
                        },
                        RuntimeGraphPropertySpec {
                            key: 587,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 588,
                            value: RuntimeGraphPropertyValueSpec::Bytes(vec![0]),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "artboard/main".to_string(),
                        reason: DependencyReason::DataBindTarget,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model/root".to_string(),
                    stable_sort_key: "200_view_model_root".to_string(),
                    type_key: 435,
                    properties: vec![RuntimeGraphPropertySpec {
                        key: 557,
                        value: RuntimeGraphPropertyValueSpec::String("Root ViewModel".to_string()),
                    }],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model_property/score".to_string(),
                    stable_sort_key: "210_view_model_property_score".to_string(),
                    type_key: 431,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 557,
                            value: RuntimeGraphPropertyValueSpec::String("score".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 875,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "view_model/root".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model_instance/default".to_string(),
                    stable_sort_key: "220_view_model_instance_default".to_string(),
                    type_key: 437,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String("default".to_string()),
                        },
                        RuntimeGraphPropertySpec {
                            key: 566,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "view_model/root".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "view_model_instance_value/score".to_string(),
                    stable_sort_key: "230_view_model_instance_value_score".to_string(),
                    type_key: 442,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 554,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 575,
                            value: RuntimeGraphPropertyValueSpec::Double(12.5),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "view_model_instance/default".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
            ],
            ..Default::default()
        };

        let output =
            compile_runtime_graph_bundle_verified(&spec).expect("preview graph should compile");
        assert_eq!(output.report.object_count, 7);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.447".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.435".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.431".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.437".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.442".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.586".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.587".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.588".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.575".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_preview_supports_nested_artboard_reference_graph() {
        let spec = RuntimeGraphCompileSpec {
            objects: vec![
                RuntimeGraphObjectSpec {
                    object_key: "backboard".to_string(),
                    stable_sort_key: "000_backboard".to_string(),
                    type_key: 23,
                    properties: vec![],
                    dependencies: vec![],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/host".to_string(),
                    stable_sort_key: "100_artboard_host".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Host Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(1920.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(1080.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "artboard/component".to_string(),
                    stable_sort_key: "110_artboard_component".to_string(),
                    type_key: 1,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Component Artboard".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 7,
                            value: RuntimeGraphPropertyValueSpec::Double(800.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 8,
                            value: RuntimeGraphPropertyValueSpec::Double(600.0),
                        },
                    ],
                    dependencies: vec![RuntimeGraphDependencySpec {
                        target_key: "backboard".to_string(),
                        reason: DependencyReason::ParentChild,
                    }],
                },
                RuntimeGraphObjectSpec {
                    object_key: "nested_artboard/child".to_string(),
                    stable_sort_key: "120_nested_artboard_child".to_string(),
                    type_key: 92,
                    properties: vec![
                        RuntimeGraphPropertySpec {
                            key: 4,
                            value: RuntimeGraphPropertyValueSpec::String(
                                "Nested Component".to_string(),
                            ),
                        },
                        RuntimeGraphPropertySpec {
                            key: 13,
                            value: RuntimeGraphPropertyValueSpec::Double(24.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 14,
                            value: RuntimeGraphPropertyValueSpec::Double(36.0),
                        },
                        RuntimeGraphPropertySpec {
                            key: 197,
                            value: RuntimeGraphPropertyValueSpec::Uint(0),
                        },
                    ],
                    dependencies: vec![
                        RuntimeGraphDependencySpec {
                            target_key: "artboard/component".to_string(),
                            reason: DependencyReason::ParentChild,
                        },
                        RuntimeGraphDependencySpec {
                            target_key: "artboard/host".to_string(),
                            reason: DependencyReason::ExplicitReference,
                        },
                    ],
                },
            ],
            ..Default::default()
        };

        let output = compile_runtime_graph_bundle_verified(&spec)
            .expect("preview nested artboard graph should compile");
        assert_eq!(output.report.object_count, 4);
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.type_key.92".to_string()));
        assert!(output
            .report
            .enabled_feature_ids
            .contains(&"rive.property_key.197".to_string()));
        assert!(output.report.roundtrip_validated);
    }

    #[test]
    fn compile_runtime_graph_header_contains_header_compatible_used_properties() {
        let output = compile_runtime_graph_bundle_verified(&base_spec())
            .expect("verified compile should succeed");
        let decoded = crate::decode_riv_file(&output.riv_bytes, &Default::default())
            .expect("decode should work");

        assert_eq!(
            decoded.header.property_field_types.get(&4),
            Some(&DecodeFieldType::String)
        );
        assert_eq!(
            decoded.header.property_field_types.get(&7),
            Some(&DecodeFieldType::Double)
        );
        assert_eq!(
            decoded.header.property_field_types.get(&8),
            Some(&DecodeFieldType::Double)
        );
    }
}
