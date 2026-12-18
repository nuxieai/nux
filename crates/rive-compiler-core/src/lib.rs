pub mod page_composition;
pub use nuxie_scene_compiler::easing;
pub use nuxie_scene_compiler::flight_rules;
pub use nuxie_scene_compiler::portable_math;
pub use nuxie_scene_compiler::step_defaults;

pub mod animation_graph;
pub mod compiler;
pub mod coverage;
pub mod decode;
pub mod encoding;
pub mod metadata;
pub mod minimal;
pub mod object_record;
pub mod ordering;
pub mod profile;
pub mod project_animation;
pub mod registry;
pub mod riv_file;
pub mod runtime_graph;
pub mod scripted;

pub use animation_graph::{
    build_animation_graph_runtime_objects, cubic_time_moves_forward, resolve_publish_keyed_object_targets,
    validate_animation_graph_snapshot, validate_authored_animation_graph_snapshot, AnimationGraphPublishReport,
    AnimationGraphRuntimeObjectOutput, AnimationGraphSnapshot, AnimationGraphValidationError,
    BindablePropertyRef, BindableTransitionComparator, BlendAnimation1D, BlendAnimationDirect,
    BlendValueSource, DataBind, DataBindDirection, DataBindFlags, DataBindTarget, ExitTimeMode,
    KeyFrame, KeyFrameElasticEasing, KeyFrameInterpolation, KeyedObject, KeyedProperty, KeyedPropertyMixBehavior,
    KeyedPropertyValueType, LayerState, LinearAnimation, ListenerAction, ListenerBoolToggle,
    ListenerBoolValue, MixTimeMode, ResolvedPublishKeyedObjectTarget, StateMachine,
    StateMachineInput, StateMachineLayer, StateMachineListener, StateMachineListenerType,
    StateTransition, StateTransitionCondition, TransitionComparator,
};
pub use compiler::{
    compile_artboard_bundle, compile_artboard_bundle_verified, ArtboardBundleCompileOutput,
    ArtboardBundleCompileReport, ArtboardBundleCompileSpec, ArtboardCompileError,
    ArtboardCompileSpec,
};
pub use coverage::{
    build_coverage_report, CoverageReport, CoverageSummary, PropertyCoverageEntry,
    TypeCoverageEntry,
};
pub use decode::{
    decode_field_types_from_header_field_types, decode_riv_file, validate_riv_roundtrip,
    DecodeFieldType, DecodedRivFile, DecodedRuntimeHeader, DecodedRuntimeObjectRecord,
    DecodedRuntimeProperty, DecodedRuntimePropertyValue, RivDecodeError,
};
pub use encoding::{
    encode_runtime_header, encode_u32_le, encode_varuint_u32, encode_varuint_u64,
    HeaderEncodeError, HeaderFieldType, RuntimeHeaderInput, RUNTIME_HEADER_FINGERPRINT,
};
pub use metadata::{
    extract_core_registry_metadata, render_rust_metadata_module, CoreRegistryMetadata,
    MetadataExtractError,
};
pub use minimal::{
    build_minimal_artboard_riv, minimal_artboard_object_records, minimal_property_field_types,
    MinimalArtboardSpec, ARTBOARD_TYPE_KEY, BACKBOARD_TYPE_KEY, COMPONENT_NAME_PROPERTY_KEY,
    LAYOUT_HEIGHT_PROPERTY_KEY, LAYOUT_WIDTH_PROPERTY_KEY,
};
pub use object_record::{
    canonicalize_runtime_object_records, encode_runtime_object_record,
    encode_runtime_object_records, ObjectEncodeError, RuntimeObjectRecord, RuntimeProperty,
    RuntimePropertyValue,
};
pub use ordering::{
    order_runtime_objects, DependencyReason, ObjectDependency, ObjectOrderingError,
    OrderableRuntimeObject,
};
pub use profile::{collect_feature_usage, CompileFeatureUsage, COMPILER_VERSION};
pub use project_animation::{
    normalize_semantic_fire_event_reference, project_animation_graph_projection,
    ProjectAnimationArtboardViewModelDefault, ProjectAnimationGraphProjection,
    ProjectAnimationProjectionDiagnostic, ProjectAnimationSnapshotPayload,
};
pub use registry::{
    all_property_registry_entries, all_type_registry_entries,
    derive_decode_fallback_property_field_types, derive_header_property_field_types,
    is_known_property_key, is_known_type_key, is_property_key_allowed_for_type,
    property_field_type_metadata, property_symbol_for_key, type_symbol_for_key, CoreFieldType,
    PropertyFieldTypeMetadata, RegistryPropertyEntry, RegistryTypeEntry,
};
pub use riv_file::{
    encode_riv_file, encode_riv_file_with_ordering, RivEncodeError, PUBLISHED_SCENE_FORMAT_MAJOR,
    PUBLISHED_SCENE_FORMAT_MINOR,
};
pub use runtime_graph::{
    compile_runtime_graph_bundle, compile_runtime_graph_bundle_verified,
    compile_runtime_graph_bundle_with_project_animation,
    compile_runtime_graph_bundle_with_project_animation_verified,
    runtime_graph_artboard_local_object_ids_by_object_key, runtime_graph_object_ids_by_object_key,
    runtime_graph_spec_with_project_animation, RuntimeGraphAnimationNumberDeltas,
    RuntimeGraphAnimationPublishReport, RuntimeGraphAnimationTargetBindingSpec,
    RuntimeGraphCompileError, RuntimeGraphCompileOutput, RuntimeGraphCompileReport,
    RuntimeGraphCompileSpec, RuntimeGraphDependencySpec, RuntimeGraphObjectSpec,
    RuntimeGraphPhysicalAnimationTargetSpec, RuntimeGraphPropertySpec,
    RuntimeGraphPropertyValueSpec,
};
pub use scripted::{
    build_scripted_module_riv, scripted_module_object_records, ScriptedModuleRivSpec,
    FILE_ASSET_CONTENTS_TYPE_KEY, SCRIPT_ASSET_TYPE_KEY,
};
