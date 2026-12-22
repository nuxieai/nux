pub mod error;
pub use error::{Context, Error, Result};
mod artboard_list_map_rule;
mod binary_data_reader;
mod binary_writer;
mod runtime_file_writer;
mod runtime_metadata;

pub use runtime_file_writer::encode_runtime_file;
pub use runtime_metadata::{
    DecodedRuntimeMetadata, read_runtime_metadata, validate_manifest_payload_budget,
};

#[cfg(feature = "test-support")]
pub mod focus_input_fixtures;
#[cfg(feature = "test-support")]
mod legacy_test_support;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use legacy_test_support::*;

pub use binary_data_reader::BinaryDataReader;
pub use binary_writer::{BinaryStream, BinaryWriter};
#[cfg(any(test, feature = "test-support"))]
use nux_schema::UintStorage;
use nux_schema::{
    BitmaskPassthrough, CoreRegistryFieldKind, Definition, FieldKind, Property,
    StoredFieldInitializer, core_registry_field_kind_by_property_key, definition_by_name,
    definition_by_type_key, object_supports_property,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fmt,
    ops::{BitOr, BitOrAssign},
};

mod assets;

pub use assets::{RuntimeFileAssetContents, RuntimeManifest};
use assets::{cpp_file_assets_contains, validate_cpp_manifest_assets_with_budget};
#[cfg(test)]
use assets::{
    cpp_manifest_key, cpp_manifest_resolver_key, validate_cpp_manifest_asset_with_budget,
};

mod core;

mod viewmodel;
pub use viewmodel::RuntimeViewModelPropertyDirection;

use core::{
    binary_reader::BinaryReader,
    field_types::{
        read_field_value, read_known_int_field, read_known_uint_field, read_string_or_bytes_value,
    },
};

pub const SUPPORTED_MAJOR_VERSION: u64 = 7;
pub const SUPPORTED_MINOR_VERSION: u64 = 5;
pub const VIEW_MODEL_SYMBOL_ITEM_INDEX: u8 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[repr(u32)]
pub enum RuntimeDataType {
    None = 0,
    String = 1,
    Number = 2,
    Boolean = 3,
    Color = 4,
    List = 5,
    EnumType = 6,
    Trigger = 7,
    ViewModel = 8,
    Integer = 9,
    SymbolListIndex = 10,
    AssetImage = 11,
    Artboard = 12,
    AssetFont = 13,
    AssetBlob = 14,
    Input = 99,
    Any = 100,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeDataBindUpdateQueue {
    Persisting,
    DirtyToSource,
    DirtyToTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct RuntimeComponentDirt(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindCollapseEffect {
    pub is_collapsed: bool,
    pub changed: bool,
    pub requests_dirty_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindAddDirtEffect {
    pub dirt: RuntimeComponentDirt,
    pub target_origin: bool,
    pub changed: bool,
    pub invalidates_context_value: bool,
    pub requests_dirty_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindAddEffect {
    pub queues_pending_addition: bool,
    pub appends_to_data_binds: bool,
    pub appends_to_persisting_list: bool,
    pub sets_persisting_list_flag: bool,
    pub sets_container: bool,
    pub binds_from_data_context: bool,
    pub runs_initial_update: bool,
    pub initial_update_applies_target_to_source: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindSourceEffect {
    pub adds_source_dependent: bool,
    pub sets_source: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindClearSourceEffect {
    pub removes_source_dependent: bool,
    pub clears_source: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindBindEffect {
    pub clears_existing_context_value: bool,
    pub context_value_type: Option<RuntimeDataType>,
    pub resets_converter: bool,
    pub removes_existing_target_observer: bool,
    pub adds_target_observer: bool,
    pub observing_after: bool,
    pub add_dirt_effect: RuntimeDataBindAddDirtEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindTargetEffect {
    pub unchanged: bool,
    pub removes_existing_target_observer: bool,
    pub sets_target: bool,
    pub adds_target_observer: bool,
    pub observing_after: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindUnbindEffect {
    pub clear_source_effect: RuntimeDataBindClearSourceEffect,
    pub removes_target_observer: bool,
    pub observing_after: bool,
    pub unbinds_converter: bool,
    pub clears_context_value: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindInitializeEffect {
    pub target_is_component: bool,
    pub adds_component_collapsable: bool,
    pub runs_collapse: bool,
    pub collapse_effect: Option<RuntimeDataBindCollapseEffect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindRelinkEffect {
    pub calls_container_rebuild: bool,
    pub rebuild_binds_from_context: bool,
    pub rebuild_has_data_context: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeDataBindContextBindBranch {
    NoDataContext,
    BindSource,
    UnbindMissingSource,
    AddDirtExistingSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContextBindEffect {
    pub branch: RuntimeDataBindContextBindBranch,
    pub resolves_path: bool,
    pub marks_path_resolved: bool,
    pub updates_source_path_ids: bool,
    pub uses_relative_view_model_property_lookup: bool,
    pub uses_view_model_property_lookup: bool,
    pub clear_source_effect: Option<RuntimeDataBindClearSourceEffect>,
    pub source_effect: Option<RuntimeDataBindSourceEffect>,
    pub bind_effect: Option<RuntimeDataBindBindEffect>,
    pub unbind_effect: Option<RuntimeDataBindUnbindEffect>,
    pub add_dirt_effect: Option<RuntimeDataBindAddDirtEffect>,
    pub binds_converter_from_context: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindUpdateEffect {
    pub calls_update_dependents: bool,
    pub updates_converter_dependents: bool,
    pub applies_target_to_source_before_update: bool,
    pub clears_dirt: bool,
    pub applies_source_to_target: bool,
    pub source_to_target_is_main_direction: bool,
    pub suppresses_dirt_while_applying_source_to_target: bool,
    pub applies_target_to_source_after_update: bool,
    pub target_to_source_is_main_direction: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindRemoveEffect {
    pub queues_pending_removal: bool,
    pub removes_from_data_binds: bool,
    pub scans_persisting_list: bool,
    pub clears_persisting_list_flag: bool,
    pub scans_dirty_lists: bool,
    pub clears_dirty_list_flag: bool,
    pub clears_container: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerBindContextEffect {
    pub bind_from_context_data_bind_ids: Vec<usize>,
    pub stores_data_context: bool,
    pub clears_data_context: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerUnbindEffect {
    pub unbinds_data_bind_ids: Vec<usize>,
    pub clears_data_context: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerAdvanceEffect {
    /// Upstream d58a8df9b: `mayAdvanceDataBinds()`, whether some bind's
    /// converter may advance. When none can, advanceDataBinds returns false
    /// before walking the binds.
    pub may_advance_data_binds: bool,
    pub advances_data_bind_ids: Vec<usize>,
    pub did_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeDataBindContainerUpdateReturnReason {
    AlreadyProcessing,
    NoActiveQueues,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerUpdateStep {
    pub data_bind_id: usize,
    pub queue: RuntimeDataBindUpdateQueue,
    pub apply_target_to_source: bool,
    pub clears_dirty_list_flag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerUpdateEffect {
    pub return_reason: Option<RuntimeDataBindContainerUpdateReturnReason>,
    pub enters_processing: bool,
    pub update_steps: Vec<RuntimeDataBindContainerUpdateStep>,
    pub skipped_persisting_data_bind_ids: Vec<usize>,
    pub clears_dirty_to_source_queue: bool,
    pub clears_dirty_to_target_queue: bool,
    pub clears_dirty_list_flag_data_bind_ids: Vec<usize>,
    pub next_dirty_to_source_data_bind_ids: Vec<usize>,
    pub next_dirty_to_target_data_bind_ids: Vec<usize>,
    pub flushes_pending_addition_ids: Vec<usize>,
    pub flushes_pending_removal_ids: Vec<usize>,
    pub exits_processing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataBindContainerAddDirtyEffect {
    pub skips_persisting_to_source: bool,
    pub skips_already_dirty: bool,
    pub queue: Option<RuntimeDataBindUpdateQueue>,
    pub queues_pending: bool,
    pub sets_dirty_list_flag: bool,
}

/// What a DataConverterOperationViewModel or DataConverterFormula holds in
/// `m_source` when `bindFromContext` runs, compared with the value the bind
/// now resolves (upstream 832825dbf). Other converters hold no source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeDataConverterHeldSource {
    /// `m_source` is null.
    None,
    /// `m_source` is the value the bind resolves to.
    Resolved,
    /// `m_source` is some other value.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterBindContextEffect {
    pub stores_parent_data_bind: bool,
    pub owned_data_bind_context_effect: RuntimeDataBindContainerBindContextEffect,
    pub group_child_bind_from_context_converter_ids: Vec<usize>,
    pub operation_view_model_uses_source_path_lookup: bool,
    pub operation_view_model_keeps_source: bool,
    pub operation_view_model_removes_previous_source_dependent: bool,
    pub operation_view_model_sets_number_source: bool,
    pub operation_view_model_clears_source: bool,
    pub operation_view_model_adds_converter_dependent: bool,
    pub formula_checks_parent_data_bind_source: bool,
    pub formula_keeps_source: bool,
    pub formula_removes_previous_source_dependent: bool,
    pub formula_sets_source_from_parent: bool,
    pub formula_clears_source: bool,
    pub formula_adds_source_dependent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterUnbindEffect {
    pub owned_data_bind_unbind_effect: Option<RuntimeDataBindContainerUnbindEffect>,
    pub group_child_unbind_converter_ids: Vec<usize>,
    pub operation_view_model_removes_source_dependent: bool,
    pub operation_view_model_clears_source: bool,
    pub formula_removes_source_dependent: bool,
    pub formula_clears_source: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterUpdateEffect {
    pub owned_data_bind_update_effect: Option<RuntimeDataBindContainerUpdateEffect>,
    pub group_child_update_converter_ids: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterResetEffect {
    pub group_child_reset_converter_ids: Vec<usize>,
    pub resets_interpolator_advance_count: bool,
    pub disposes_interpolator_advancer_values: bool,
    pub clears_interpolator_smoothing_animation: bool,
    pub clears_interpolator_initialized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterMarkDirtyEffect {
    pub parent_add_dirt_effect: Option<RuntimeDataBindAddDirtEffect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterPropertyChangeEffect {
    pub clears_number_to_list_items: bool,
    pub mark_converter_dirty_effect: RuntimeDataConverterMarkDirtyEffect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterAddDirtyDataBindEffect {
    pub mark_converter_dirty_effect: RuntimeDataConverterMarkDirtyEffect,
    pub container_add_dirty_effect: RuntimeDataBindContainerAddDirtyEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDataConverterFormulaAddDirtEffect {
    pub clears_randoms: bool,
}

impl RuntimeComponentDirt {
    pub const NONE: Self = Self(0);
    pub const COLLAPSED: Self = Self(1 << 0);
    pub const DEPENDENTS: Self = Self(1 << 1);
    pub const COMPONENTS: Self = Self(1 << 2);
    pub const DRAW_ORDER: Self = Self(1 << 3);
    pub const PATH: Self = Self(1 << 4);
    pub const TEXT_SHAPE: Self = Self(1 << 4);
    pub const SKIN: Self = Self(1 << 4);
    pub const VERTICES: Self = Self(1 << 5);
    pub const TEXT_COVERAGE: Self = Self(1 << 5);
    pub const TRANSFORM: Self = Self(1 << 6);
    pub const WORLD_TRANSFORM: Self = Self(1 << 7);
    pub const RENDER_OPACITY: Self = Self(1 << 8);
    pub const PAINT: Self = Self(1 << 9);
    pub const STOPS: Self = Self(1 << 10);
    pub const LAYOUT_STYLE: Self = Self(1 << 11);
    pub const BINDINGS: Self = Self(1 << 12);
    pub const NSLICER: Self = Self(1 << 13);
    pub const BINDINGS_TARGET: Self = Self(1 << 13);
    pub const SCRIPT_UPDATE: Self = Self(1 << 14);
    pub const CLIPPING: Self = Self(1 << 15);
    pub const FILTHY: Self = Self(0xFFFE);

    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for RuntimeComponentDirt {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for RuntimeComponentDirt {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl RuntimeDataType {
    pub fn as_cpp_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone, Copy)]
enum RuntimeStateMachineLayerComponentOwner {
    State {
        state_machine_index: usize,
        layer_index: usize,
        state_index: usize,
    },
    Transition {
        state_machine_index: usize,
        layer_index: usize,
        state_index: usize,
        transition_index: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct RuntimeStateMachineScriptedObjectOwner {
    state_machine_index: usize,
    scripted_object_index: usize,
}

#[derive(Debug, Clone, Copy)]
struct RuntimeStateMachineListenerOwner {
    state_machine_index: usize,
    listener_index: usize,
}

#[derive(Debug, Clone, Copy)]
struct RuntimeStateMachineListenerInputTypeOwner {
    state_machine_index: usize,
    listener_index: usize,
    input_type_index: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeFile {
    pub header: RuntimeHeader,
    pub objects: Vec<Option<RuntimeObject>>,
    pub import_statuses: Vec<RuntimeImportStatus>,
    /// Dense C++ `Backboard::fileAssets` order resolved once at import.
    ///
    /// This is public only because `RuntimeFile` historically allowed public
    /// struct construction. Runtime consumers should use [`Self::file_asset`]
    /// and [`Self::file_assets`] rather than reading the imported object ids.
    #[doc(hidden)]
    #[serde(skip)]
    pub file_asset_object_ids: Vec<usize>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FixtureRecord {
    pub type_key: u16,
    pub properties: Vec<FixtureProperty>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FixtureProperty {
    pub key: u16,
    pub value: FixtureValue,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum FixtureValue {
    Bool(bool),
    Bytes(Vec<u8>),
    Color(u32),
    Double(f32),
    Int(i32),
    String(String),
    Uint(u64),
}

impl RuntimeFile {
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_fixture_records(records: Vec<FixtureRecord>) -> Result<Self> {
        let mut property_field_ids = BTreeMap::new();
        let objects = records
            .into_iter()
            .enumerate()
            .map(|(id, record)| {
                fixture_record_to_runtime_object(id, record, &mut property_field_ids).map(Some)
            })
            .collect::<Result<Vec<_>>>()?;

        // Fixtures can deliberately construct the scripting-enabled record
        // vocabulary even when the external C++ conformance reader was built
        // without WITH_RIVE_SCRIPTING. Keep byte-file import on the conformance
        // profile while giving authored ScriptAsset/ShaderAsset contents their
        // real FileAsset importer context.
        let file = finalize_runtime_file_with_script_assets(
            RuntimeHeader {
                major_version: SUPPORTED_MAJOR_VERSION,
                minor_version: SUPPORTED_MINOR_VERSION,
                file_id: 0,
                property_field_ids,
            },
            objects,
            true,
        )?;
        validate_fixture_import_statuses(&file)?;
        validate_fixture_artboard_local_objects(&file)?;
        Ok(file)
    }

    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    pub fn known_object_count(&self) -> usize {
        self.objects
            .iter()
            .filter(|object| object.is_some())
            .count()
    }

    pub fn object(&self, id: usize) -> Option<&RuntimeObject> {
        self.objects.get(id).and_then(|object| object.as_ref())
    }

    pub fn import_status(&self, id: usize) -> Option<RuntimeImportStatus> {
        self.import_statuses.get(id).copied()
    }

    pub fn imported_object_count(&self) -> usize {
        self.import_statuses
            .iter()
            .filter(|status| matches!(status, RuntimeImportStatus::Imported))
            .count()
    }

    pub fn artboards(&self) -> Vec<&RuntimeObject> {
        self.cpp_artboards().collect()
    }

    pub fn artboard(&self, index: usize) -> Option<&RuntimeObject> {
        self.cpp_artboards().nth(index)
    }

    pub fn artboard_local_object(
        &self,
        artboard_index: usize,
        local_index: usize,
    ) -> Option<&RuntimeObject> {
        self.artboard_local_object_slots(artboard_index)?
            .get(local_index)
            .copied()
            .flatten()
    }

    /// Returns the validated C++ artboard-local object table in one pass.
    ///
    /// The vector index is the C++ artboard-local id. `None` entries are
    /// significant: C++ keeps null slots for abstract, unknown, dropped, or
    /// invalid local objects, so callers must not compact the result.
    pub fn artboard_local_object_slots(
        &self,
        artboard_index: usize,
    ) -> Option<Vec<Option<&RuntimeObject>>> {
        let range = self.cpp_artboard_range(artboard_index)?;
        let mut slots = runtime_artboard_local_slots(&self.objects, &self.import_statuses, range);
        validate_cpp_artboard_local_slots(&mut slots, &self.objects);
        Some(
            slots
                .into_iter()
                .map(|file_index| file_index.and_then(|file_index| self.object(file_index)))
                .collect(),
        )
    }

    pub fn default_artboard(&self) -> Option<&RuntimeObject> {
        self.artboard(0)
    }

    pub fn artboard_named(&self, name: &str) -> Option<&RuntimeObject> {
        self.artboard_named_bytes(name.as_bytes())
    }

    pub fn artboard_named_bytes(&self, name: &[u8]) -> Option<&RuntimeObject> {
        self.cpp_artboards()
            .find(|artboard| artboard.string_property_bytes("name").unwrap_or_default() == name)
    }

    pub fn resolved_view_model_for_artboard(
        &self,
        artboard_index: usize,
    ) -> Option<RuntimeViewModelReference<'_>> {
        let artboard = self.artboard(artboard_index)?;
        self.resolved_view_model_for_artboard_object(artboard)
    }

    pub fn resolved_view_model_for_artboard_object(
        &self,
        artboard: &RuntimeObject,
    ) -> Option<RuntimeViewModelReference<'_>> {
        if artboard.type_name != "Artboard" {
            return None;
        }

        let artboard_id = usize::try_from(artboard.id).ok()?;
        if self.import_status(artboard_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let view_model_index = usize::try_from(artboard.uint_property("viewModelId")?).ok()?;
        let view_model = self.view_model(view_model_index)?;
        Some(RuntimeViewModelReference {
            view_model_index,
            object: view_model.object,
        })
    }

    pub fn resolved_handle_source_for_joystick(
        &self,
        joystick_id: usize,
    ) -> Option<&RuntimeObject> {
        let joystick = self.object(joystick_id)?;
        self.resolved_handle_source_for_joystick_object(joystick)
    }

    pub fn resolved_handle_source_for_joystick_object(
        &self,
        joystick: &RuntimeObject,
    ) -> Option<&RuntimeObject> {
        if joystick.type_name != "Joystick" {
            return None;
        }

        let joystick_id = usize::try_from(joystick.id).ok()?;
        if self.import_status(joystick_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let handle_source_id = joystick.uint_property("handleSourceId")?;
        if handle_source_id == u64::from(u32::MAX) {
            return None;
        }

        let (_, _, slots, _) = self.cpp_artboard_local_context_for_object(joystick)?;
        let handle_source = local_object_reference(&slots, &self.objects, Some(handle_source_id))?;
        runtime_object_is_cpp_transform_component(handle_source).then_some(handle_source)
    }

    pub fn resolved_x_animation_for_joystick(&self, joystick_id: usize) -> Option<&RuntimeObject> {
        let joystick = self.object(joystick_id)?;
        self.resolved_x_animation_for_joystick_object(joystick)
    }

    pub fn resolved_x_animation_for_joystick_object(
        &self,
        joystick: &RuntimeObject,
    ) -> Option<&RuntimeObject> {
        self.resolved_axis_animation_for_joystick_object(joystick, "xId")
    }

    pub fn resolved_y_animation_for_joystick(&self, joystick_id: usize) -> Option<&RuntimeObject> {
        let joystick = self.object(joystick_id)?;
        self.resolved_y_animation_for_joystick_object(joystick)
    }

    pub fn resolved_y_animation_for_joystick_object(
        &self,
        joystick: &RuntimeObject,
    ) -> Option<&RuntimeObject> {
        self.resolved_axis_animation_for_joystick_object(joystick, "yId")
    }

    pub fn resolved_artboard_for_artboard_component_list_item(
        &self,
        list_id: usize,
        list_item_id: usize,
    ) -> Option<RuntimeArtboardListItemArtboard<'_>> {
        let list = self.object(list_id)?;
        let list_item = self.object(list_item_id)?;
        self.resolved_artboard_for_artboard_component_list_item_objects(list, list_item)
    }

    pub fn resolved_artboard_for_artboard_component_list_item_objects(
        &self,
        list: &RuntimeObject,
        list_item: &RuntimeObject,
    ) -> Option<RuntimeArtboardListItemArtboard<'_>> {
        if list.type_name != "ArtboardComponentList" {
            return None;
        }

        let list_id = usize::try_from(list.id).ok()?;
        if self.import_status(list_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let referenced_instance =
            self.referenced_view_model_instance_for_list_item_object(list_item)?;
        let view_model_id = referenced_instance.object.uint_property("viewModelId")?;

        if let Some(rule) = self
            .registered_artboard_component_list_map_rules_for_object(list)
            .into_iter()
            .find(|rule| rule.view_model_id == view_model_id)
            && let Ok(artboard_index) = usize::try_from(rule.artboard_id)
            && let Some(object) = self.artboard(artboard_index)
        {
            return Some(RuntimeArtboardListItemArtboard {
                view_model_index: referenced_instance.view_model_index,
                instance_index: referenced_instance.instance_index,
                artboard_index,
                object,
            });
        }

        self.cpp_artboards()
            .enumerate()
            .find(|(_, artboard)| artboard.uint_property("viewModelId") == Some(view_model_id))
            .map(|(artboard_index, object)| RuntimeArtboardListItemArtboard {
                view_model_index: referenced_instance.view_model_index,
                instance_index: referenced_instance.instance_index,
                artboard_index,
                object,
            })
    }

    pub fn artboard_animations(&self, artboard_index: usize) -> Vec<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "LinearAnimation")
    }

    pub fn artboard_animation(
        &self,
        artboard_index: usize,
        animation_index: usize,
    ) -> Option<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "LinearAnimation")
            .into_iter()
            .nth(animation_index)
    }

    pub fn artboard_animation_named(
        &self,
        artboard_index: usize,
        name: &str,
    ) -> Option<&RuntimeObject> {
        self.artboard_animation_named_bytes(artboard_index, name.as_bytes())
    }

    pub fn artboard_animation_named_bytes(
        &self,
        artboard_index: usize,
        name: &[u8],
    ) -> Option<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "LinearAnimation")
            .into_iter()
            .find(|animation| animation.string_property_bytes("name").unwrap_or_default() == name)
    }

    pub fn artboard_linear_animations(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeLinearAnimation<'_>> {
        self.cpp_artboard_linear_animations(artboard_index)
    }

    pub fn artboard_linear_animation(
        &self,
        artboard_index: usize,
        animation_index: usize,
    ) -> Option<RuntimeLinearAnimation<'_>> {
        self.cpp_artboard_linear_animations(artboard_index)
            .into_iter()
            .nth(animation_index)
    }

    pub fn artboard_state_machines(&self, artboard_index: usize) -> Vec<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "StateMachine")
    }

    pub fn artboard_state_machine(
        &self,
        artboard_index: usize,
        state_machine_index: usize,
    ) -> Option<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "StateMachine")
            .into_iter()
            .nth(state_machine_index)
    }

    pub fn artboard_state_machine_named(
        &self,
        artboard_index: usize,
        name: &str,
    ) -> Option<&RuntimeObject> {
        self.artboard_state_machine_named_bytes(artboard_index, name.as_bytes())
    }

    pub fn artboard_state_machine_named_bytes(
        &self,
        artboard_index: usize,
        name: &[u8],
    ) -> Option<&RuntimeObject> {
        self.cpp_artboard_objects_named(artboard_index, "StateMachine")
            .into_iter()
            .find(|state_machine| {
                state_machine
                    .string_property_bytes("name")
                    .unwrap_or_default()
                    == name
            })
    }

    pub fn artboard_state_machine_graphs(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeStateMachine<'_>> {
        self.cpp_artboard_state_machine_graphs(artboard_index)
    }

    pub fn artboard_state_machine_graph(
        &self,
        artboard_index: usize,
        state_machine_index: usize,
    ) -> Option<RuntimeStateMachine<'_>> {
        self.cpp_artboard_state_machine_graphs(artboard_index)
            .into_iter()
            .nth(state_machine_index)
    }

    pub fn artboard_data_binds(&self, artboard_index: usize) -> Vec<RuntimeDataBind<'_>> {
        self.cpp_artboard_data_binds(artboard_index)
    }

    pub fn artboard_data_bind(
        &self,
        artboard_index: usize,
        data_bind_index: usize,
    ) -> Option<RuntimeDataBind<'_>> {
        self.cpp_artboard_data_binds(artboard_index)
            .into_iter()
            .nth(data_bind_index)
    }

    pub fn data_bind_target_for_object<'a>(
        &'a self,
        data_bind: &RuntimeObject,
    ) -> Option<&'a RuntimeObject> {
        self.validate_data_bind(data_bind)?;
        self.cpp_data_bind_target_for_object(data_bind)
    }

    pub fn latest_bindable_property_for_object<'a>(
        &'a self,
        object: &RuntimeObject,
    ) -> Option<&'a RuntimeObject> {
        self.cpp_latest_bindable_property_for_object(object)
    }

    pub fn transition_view_model_condition_comparators<'a>(
        &'a self,
        condition: &RuntimeObject,
    ) -> Option<RuntimeTransitionViewModelConditionComparators<'a>> {
        self.validate_transition_view_model_condition(condition)?;
        Some(self.cpp_transition_view_model_condition_comparators(condition))
    }

    pub fn artboard_skins(&self, artboard_index: usize) -> Vec<RuntimeSkin<'_>> {
        self.cpp_artboard_skins(artboard_index)
    }

    pub fn artboard_skin(
        &self,
        artboard_index: usize,
        skin_index: usize,
    ) -> Option<RuntimeSkin<'_>> {
        self.cpp_artboard_skins(artboard_index)
            .into_iter()
            .nth(skin_index)
    }

    pub fn artboard_meshes(&self, artboard_index: usize) -> Vec<RuntimeMesh<'_>> {
        self.cpp_artboard_meshes(artboard_index)
    }

    pub fn artboard_geometry(&self, artboard_index: usize) -> Option<RuntimeArtboardGeometry<'_>> {
        let index = self.cpp_artboard_index(artboard_index)?;
        Some(RuntimeArtboardGeometry {
            meshes: index.meshes(),
            paths: index.paths(),
            shapes: index.shapes(),
            shape_paint_containers: index.shape_paint_containers(),
            n_slicer_details: index.n_slicer_details(),
        })
    }

    pub fn artboard_mesh(
        &self,
        artboard_index: usize,
        mesh_index: usize,
    ) -> Option<RuntimeMesh<'_>> {
        self.cpp_artboard_meshes(artboard_index)
            .into_iter()
            .nth(mesh_index)
    }

    pub fn artboard_paths(&self, artboard_index: usize) -> Vec<RuntimePath<'_>> {
        self.cpp_artboard_paths(artboard_index)
    }

    pub fn artboard_path(
        &self,
        artboard_index: usize,
        path_index: usize,
    ) -> Option<RuntimePath<'_>> {
        self.cpp_artboard_paths(artboard_index)
            .into_iter()
            .nth(path_index)
    }

    pub fn artboard_shapes(&self, artboard_index: usize) -> Vec<RuntimeShape<'_>> {
        self.cpp_artboard_shapes(artboard_index)
    }

    pub fn artboard_shape(
        &self,
        artboard_index: usize,
        shape_index: usize,
    ) -> Option<RuntimeShape<'_>> {
        self.cpp_artboard_shapes(artboard_index)
            .into_iter()
            .nth(shape_index)
    }

    pub fn artboard_shape_paint_containers(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeShapePaintContainer<'_>> {
        self.cpp_artboard_shape_paint_containers(artboard_index)
    }

    pub fn artboard_shape_paint_container(
        &self,
        artboard_index: usize,
        container_index: usize,
    ) -> Option<RuntimeShapePaintContainer<'_>> {
        self.cpp_artboard_shape_paint_containers(artboard_index)
            .into_iter()
            .nth(container_index)
    }

    pub fn artboard_n_slicer_details(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeNSlicerDetails<'_>> {
        self.cpp_artboard_n_slicer_details(artboard_index)
    }

    pub fn artboard_n_slicer_detail(
        &self,
        artboard_index: usize,
        details_index: usize,
    ) -> Option<RuntimeNSlicerDetails<'_>> {
        self.cpp_artboard_n_slicer_details(artboard_index)
            .into_iter()
            .nth(details_index)
    }

    pub fn data_bind_path_for_referencer(
        &self,
        object_id: usize,
    ) -> Option<RuntimeDataBindPath<'_>> {
        let referencer = self.object(object_id)?;
        self.data_bind_path_for_referencer_object(referencer)
    }

    pub fn data_bind_path_for_referencer_object(
        &self,
        referencer: &RuntimeObject,
    ) -> Option<RuntimeDataBindPath<'_>> {
        let referencer_id = usize::try_from(referencer.id).ok()?;
        if self.import_status(referencer_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        if !cpp_is_data_bind_path_referencer(referencer) {
            return None;
        }

        if let Some(path_object) = self.cpp_claimed_data_bind_path_for(referencer_id) {
            let path_ids = path_object.data_bind_path_ids().unwrap_or_default();
            let resolved_path_ids = self.cpp_resolved_data_bind_path_ids(path_object, &path_ids);
            return Some(RuntimeDataBindPath {
                object: Some(path_object),
                property_name: "path",
                is_relative: path_object.bool_property("isRelative").unwrap_or(false),
                path_ids,
                resolved_path_ids,
            });
        }

        let property_name = cpp_inline_data_bind_path_property(referencer)?;
        let path_ids = referencer.data_bind_path_ids_property(property_name)?;
        Some(RuntimeDataBindPath {
            object: None,
            property_name,
            is_relative: false,
            resolved_path_ids: path_ids.clone(),
            path_ids,
        })
    }

    pub fn resolved_data_bind_path_ids_for_referencer(&self, object_id: usize) -> Option<Vec<u32>> {
        let referencer = self.object(object_id)?;
        self.resolved_data_bind_path_ids_for_referencer_object(referencer)
    }

    pub fn resolved_data_bind_path_ids_for_referencer_object(
        &self,
        referencer: &RuntimeObject,
    ) -> Option<Vec<u32>> {
        self.data_bind_path_for_referencer_object(referencer)
            .map(|path| path.resolved_path_ids)
    }

    pub fn listener_input_type_view_model_path_ids_buffer(
        &self,
        input_type_id: usize,
    ) -> Option<Vec<u32>> {
        let input_type = self.object(input_type_id)?;
        self.listener_input_type_view_model_path_ids_buffer_for_object(input_type)
    }

    pub fn listener_input_type_view_model_path_ids_buffer_for_object(
        &self,
        input_type: &RuntimeObject,
    ) -> Option<Vec<u32>> {
        if input_type.type_name != "ListenerInputTypeViewModel" {
            return None;
        }

        let input_type_id = usize::try_from(input_type.id).ok()?;
        if self.import_status(input_type_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        input_type.id_list_property("viewModelPathIds")
    }

    pub fn data_bind_context_source_path_ids(&self, data_bind_id: usize) -> Option<Vec<u32>> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_context_source_path_ids_for_object(data_bind)
    }

    pub fn data_bind_context_source_path_ids_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<Vec<u32>> {
        if data_bind.type_name != "DataBindContext" {
            return None;
        }

        let data_bind_id = usize::try_from(data_bind.id).ok()?;
        if self.import_status(data_bind_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        Some(
            data_bind
                .id_list_property("sourcePathIds")
                .unwrap_or_default(),
        )
    }

    pub fn data_bind_context_resolved_source_path_ids(
        &self,
        data_bind_id: usize,
    ) -> Option<Vec<u32>> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_context_resolved_source_path_ids_for_object(data_bind)
    }

    pub fn data_bind_context_resolved_source_path_ids_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<Vec<u32>> {
        let source_path_ids = self.data_bind_context_source_path_ids_for_object(data_bind)?;
        if !cpp_data_bind_is_name_based(data_bind) {
            return Some(source_path_ids);
        }

        let Some(path_id) = source_path_ids.first().copied() else {
            return Some(source_path_ids);
        };

        if let Some(resolved_path) = self.manifest().and_then(|manifest| {
            manifest
                .resolve_path(path_id)
                .filter(|resolved_path| !resolved_path.is_empty())
                .map(<[u32]>::to_vec)
        }) {
            return Some(resolved_path);
        }

        Some(source_path_ids)
    }

    pub fn data_enums(&self) -> Vec<RuntimeDataEnum<'_>> {
        self.cpp_data_enums()
    }

    pub fn data_enum(&self, index: usize) -> Option<RuntimeDataEnum<'_>> {
        self.cpp_data_enums().into_iter().nth(index)
    }

    pub fn data_enum_value_for_key_bytes(
        &self,
        data_enum_index: usize,
        key: &[u8],
    ) -> Option<&[u8]> {
        let data_enum = self.data_enum(data_enum_index)?;
        let value = data_enum
            .values
            .into_iter()
            .find(|value| value.string_property_bytes("key").unwrap_or_default() == key)?;
        Some(cpp_data_enum_resolved_value_bytes(value))
    }

    pub fn data_enum_value_for_key(&self, data_enum_index: usize, key: &str) -> Option<&str> {
        std::str::from_utf8(self.data_enum_value_for_key_bytes(data_enum_index, key.as_bytes())?)
            .ok()
    }

    pub fn data_enum_value_for_index(
        &self,
        data_enum_index: usize,
        value_index: usize,
    ) -> Option<&[u8]> {
        let data_enum = self.data_enum(data_enum_index)?;
        let value = data_enum.values.get(value_index)?;
        Some(cpp_data_enum_resolved_value_bytes(value))
    }

    pub fn data_enum_value_index_for_index(
        &self,
        data_enum_index: usize,
        value_index: usize,
    ) -> Option<usize> {
        let data_enum = self.data_enum(data_enum_index)?;
        (value_index < data_enum.values.len()).then_some(value_index)
    }

    pub fn data_enum_value_index_for_key_bytes(
        &self,
        data_enum_index: usize,
        key: &[u8],
    ) -> Option<usize> {
        let data_enum = self.data_enum(data_enum_index)?;
        data_enum
            .values
            .into_iter()
            .position(|value| value.string_property_bytes("key").unwrap_or_default() == key)
    }

    pub fn data_enum_value_index_for_key(
        &self,
        data_enum_index: usize,
        key: &str,
    ) -> Option<usize> {
        self.data_enum_value_index_for_key_bytes(data_enum_index, key.as_bytes())
    }

    pub fn data_converters(&self) -> Vec<&RuntimeObject> {
        self.cpp_data_converters().collect()
    }

    pub fn data_converter(&self, index: usize) -> Option<&RuntimeObject> {
        self.cpp_data_converters().nth(index)
    }

    pub fn data_converter_output_type(
        &self,
        data_converter_index: usize,
    ) -> Option<RuntimeDataType> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_output_type_for_object(data_converter)
    }

    pub fn data_converter_output_type_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Option<RuntimeDataType> {
        self.validate_data_converter(data_converter)?;

        self.cpp_data_converter_output_type(data_converter, &mut Vec::new())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_bind_context_effect(
        &self,
        data_converter_index: usize,
        owned_data_bind_ids: &[usize],
        has_data_context: bool,
        has_parent_data_bind: bool,
        parent_has_source: bool,
        operation_view_model_lookup_type: Option<RuntimeDataType>,
        held_source: RuntimeDataConverterHeldSource,
    ) -> Option<RuntimeDataConverterBindContextEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_bind_context_effect_for_object(
            data_converter,
            owned_data_bind_ids,
            has_data_context,
            has_parent_data_bind,
            parent_has_source,
            operation_view_model_lookup_type,
            held_source,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_bind_context_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        owned_data_bind_ids: &[usize],
        has_data_context: bool,
        has_parent_data_bind: bool,
        parent_has_source: bool,
        operation_view_model_lookup_type: Option<RuntimeDataType>,
        held_source: RuntimeDataConverterHeldSource,
    ) -> Option<RuntimeDataConverterBindContextEffect> {
        self.validate_data_converter(data_converter)?;

        let mut owned_data_bind_context_ids = Vec::new();
        for data_bind_id in owned_data_bind_ids {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
            let definition = definition_by_type_key(data_bind.type_key)?;
            if definition.is_a("DataBindContext") {
                owned_data_bind_context_ids.push(*data_bind_id);
            }
        }

        cpp_data_converter_bind_context_effect(
            data_converter,
            &owned_data_bind_context_ids,
            has_data_context,
            has_parent_data_bind,
            parent_has_source,
            operation_view_model_lookup_type,
            held_source,
            self.cpp_data_converter_group_child_converter_ids(data_converter),
        )
    }

    pub fn data_converter_unbind_effect(
        &self,
        data_converter_index: usize,
        owned_data_bind_ids: &[usize],
        has_held_source: bool,
    ) -> Option<RuntimeDataConverterUnbindEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_unbind_effect_for_object(
            data_converter,
            owned_data_bind_ids,
            has_held_source,
        )
    }

    pub fn data_converter_unbind_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        owned_data_bind_ids: &[usize],
        has_held_source: bool,
    ) -> Option<RuntimeDataConverterUnbindEffect> {
        self.validate_data_converter(data_converter)?;
        // Every DataConverter::unbind reaches the base unbindDataBinds; the
        // Group, Formula and (upstream 832825dbf) OperationViewModel
        // overrides call it last since upstream 6951a4b3d.
        let owned_data_bind_unbind_effect =
            Some(self.data_bind_container_unbind_effect(owned_data_bind_ids)?);

        cpp_data_converter_unbind_effect(
            data_converter,
            owned_data_bind_unbind_effect,
            self.cpp_data_converter_group_child_converter_ids(data_converter),
            has_held_source,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_update_effect(
        &self,
        data_converter_index: usize,
        persisting_data_bind_ids: &[usize],
        persisting_can_skip: &[bool],
        dirty_to_source_data_bind_ids: &[usize],
        dirty_to_target_data_bind_ids: &[usize],
        pending_dirty_to_source_data_bind_ids: &[usize],
        pending_dirty_to_target_data_bind_ids: &[usize],
        pending_addition_ids: &[usize],
        pending_removal_ids: &[usize],
        is_processing: bool,
    ) -> Option<RuntimeDataConverterUpdateEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_update_effect_for_object(
            data_converter,
            persisting_data_bind_ids,
            persisting_can_skip,
            dirty_to_source_data_bind_ids,
            dirty_to_target_data_bind_ids,
            pending_dirty_to_source_data_bind_ids,
            pending_dirty_to_target_data_bind_ids,
            pending_addition_ids,
            pending_removal_ids,
            is_processing,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_update_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        persisting_data_bind_ids: &[usize],
        persisting_can_skip: &[bool],
        dirty_to_source_data_bind_ids: &[usize],
        dirty_to_target_data_bind_ids: &[usize],
        pending_dirty_to_source_data_bind_ids: &[usize],
        pending_dirty_to_target_data_bind_ids: &[usize],
        pending_addition_ids: &[usize],
        pending_removal_ids: &[usize],
        is_processing: bool,
    ) -> Option<RuntimeDataConverterUpdateEffect> {
        self.validate_data_converter(data_converter)?;
        let owned_data_bind_update_effect =
            if cpp_data_converter_updates_owned_data_binds(data_converter) {
                Some(self.data_bind_container_update_effect(
                    persisting_data_bind_ids,
                    persisting_can_skip,
                    dirty_to_source_data_bind_ids,
                    dirty_to_target_data_bind_ids,
                    pending_dirty_to_source_data_bind_ids,
                    pending_dirty_to_target_data_bind_ids,
                    pending_addition_ids,
                    pending_removal_ids,
                    is_processing,
                    false,
                )?)
            } else {
                None
            };

        Some(cpp_data_converter_update_effect(
            data_converter,
            owned_data_bind_update_effect,
            self.cpp_data_converter_group_child_converter_ids(data_converter),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_mark_dirty_effect(
        &self,
        data_converter_index: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterMarkDirtyEffect> {
        self.data_converter_mark_dirty_effect_with_origin(
            data_converter_index,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_mark_dirty_effect_with_origin(
        &self,
        data_converter_index: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterMarkDirtyEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_mark_dirty_effect_for_object_with_origin(
            data_converter,
            parent_data_bind_id,
            parent_current_dirt,
            parent_target_origin,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_mark_dirty_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterMarkDirtyEffect> {
        self.data_converter_mark_dirty_effect_for_object_with_origin(
            data_converter,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_mark_dirty_effect_for_object_with_origin(
        &self,
        data_converter: &RuntimeObject,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterMarkDirtyEffect> {
        self.validate_data_converter(data_converter)?;
        let parent_add_dirt_effect = match parent_data_bind_id {
            Some(parent_data_bind_id) => Some(self.data_bind_add_dirt_effect_with_origin(
                parent_data_bind_id,
                parent_current_dirt,
                parent_target_origin,
                RuntimeComponentDirt::DEPENDENTS
                    | if parent_target_origin {
                        RuntimeComponentDirt::BINDINGS_TARGET
                    } else {
                        RuntimeComponentDirt::BINDINGS
                    },
                parent_suppress_dirt,
                parent_is_collapsed,
                parent_has_context_value,
                parent_has_container,
            )?),
            None => None,
        };

        Some(cpp_data_converter_mark_dirty_effect(parent_add_dirt_effect))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_property_change_effect(
        &self,
        data_converter_index: usize,
        property_name: &str,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterPropertyChangeEffect> {
        self.data_converter_property_change_effect_with_origin(
            data_converter_index,
            property_name,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_property_change_effect_with_origin(
        &self,
        data_converter_index: usize,
        property_name: &str,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterPropertyChangeEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_property_change_effect_for_object_with_origin(
            data_converter,
            property_name,
            parent_data_bind_id,
            parent_current_dirt,
            parent_target_origin,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_property_change_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        property_name: &str,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterPropertyChangeEffect> {
        self.data_converter_property_change_effect_for_object_with_origin(
            data_converter,
            property_name,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_property_change_effect_for_object_with_origin(
        &self,
        data_converter: &RuntimeObject,
        property_name: &str,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
    ) -> Option<RuntimeDataConverterPropertyChangeEffect> {
        self.validate_data_converter(data_converter)?;
        if !cpp_data_converter_property_change_marks_dirty(data_converter, property_name) {
            return None;
        }

        Some(cpp_data_converter_property_change_effect(
            data_converter,
            property_name,
            self.data_converter_mark_dirty_effect_for_object_with_origin(
                data_converter,
                parent_data_bind_id,
                parent_current_dirt,
                parent_target_origin,
                parent_suppress_dirt,
                parent_is_collapsed,
                parent_has_context_value,
                parent_has_container,
            )?,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_add_dirty_data_bind_effect(
        &self,
        data_converter_index: usize,
        data_bind_id: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
        data_bind_in_persisting_list: bool,
        data_bind_in_dirty_list: bool,
        is_processing: bool,
    ) -> Option<RuntimeDataConverterAddDirtyDataBindEffect> {
        self.data_converter_add_dirty_data_bind_effect_with_origin(
            data_converter_index,
            data_bind_id,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
            data_bind_in_persisting_list,
            data_bind_in_dirty_list,
            is_processing,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_add_dirty_data_bind_effect_with_origin(
        &self,
        data_converter_index: usize,
        data_bind_id: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
        data_bind_in_persisting_list: bool,
        data_bind_in_dirty_list: bool,
        is_processing: bool,
    ) -> Option<RuntimeDataConverterAddDirtyDataBindEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_add_dirty_data_bind_effect_for_object_with_origin(
            data_converter,
            data_bind_id,
            parent_data_bind_id,
            parent_current_dirt,
            parent_target_origin,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
            data_bind_in_persisting_list,
            data_bind_in_dirty_list,
            is_processing,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_add_dirty_data_bind_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
        data_bind_id: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
        data_bind_in_persisting_list: bool,
        data_bind_in_dirty_list: bool,
        is_processing: bool,
    ) -> Option<RuntimeDataConverterAddDirtyDataBindEffect> {
        self.data_converter_add_dirty_data_bind_effect_for_object_with_origin(
            data_converter,
            data_bind_id,
            parent_data_bind_id,
            parent_current_dirt,
            false,
            parent_suppress_dirt,
            parent_is_collapsed,
            parent_has_context_value,
            parent_has_container,
            data_bind_in_persisting_list,
            data_bind_in_dirty_list,
            is_processing,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_converter_add_dirty_data_bind_effect_for_object_with_origin(
        &self,
        data_converter: &RuntimeObject,
        data_bind_id: usize,
        parent_data_bind_id: Option<usize>,
        parent_current_dirt: RuntimeComponentDirt,
        parent_target_origin: bool,
        parent_suppress_dirt: bool,
        parent_is_collapsed: bool,
        parent_has_context_value: bool,
        parent_has_container: bool,
        data_bind_in_persisting_list: bool,
        data_bind_in_dirty_list: bool,
        is_processing: bool,
    ) -> Option<RuntimeDataConverterAddDirtyDataBindEffect> {
        let mark_converter_dirty_effect = self
            .data_converter_mark_dirty_effect_for_object_with_origin(
                data_converter,
                parent_data_bind_id,
                parent_current_dirt,
                parent_target_origin,
                parent_suppress_dirt,
                parent_is_collapsed,
                parent_has_context_value,
                parent_has_container,
            )?;
        let container_add_dirty_effect = self.data_bind_container_add_dirty_effect(
            data_bind_id,
            data_bind_in_persisting_list,
            data_bind_in_dirty_list,
            is_processing,
        )?;

        Some(cpp_data_converter_add_dirty_data_bind_effect(
            mark_converter_dirty_effect,
            container_add_dirty_effect,
        ))
    }

    pub fn data_converter_formula_add_dirt_effect(
        &self,
        data_converter_index: usize,
    ) -> Option<RuntimeDataConverterFormulaAddDirtEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_formula_add_dirt_effect_for_object(data_converter)
    }

    pub fn data_converter_formula_add_dirt_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Option<RuntimeDataConverterFormulaAddDirtEffect> {
        self.validate_data_converter(data_converter)?;
        (data_converter.type_name == "DataConverterFormula").then_some(
            cpp_data_converter_formula_add_dirt_effect(
                data_converter.uint_property("randomModeValue").unwrap_or(0),
            ),
        )
    }

    pub fn data_converter_reset_effect(
        &self,
        data_converter_index: usize,
    ) -> Option<RuntimeDataConverterResetEffect> {
        let data_converter = self.data_converter(data_converter_index)?;
        self.data_converter_reset_effect_for_object(data_converter)
    }

    pub fn data_converter_reset_effect_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Option<RuntimeDataConverterResetEffect> {
        self.validate_data_converter(data_converter)?;
        Some(cpp_data_converter_reset_effect(
            data_converter,
            self.cpp_data_converter_group_child_converter_ids(data_converter),
        ))
    }

    pub fn data_converter_interpolators(&self) -> Vec<&RuntimeObject> {
        self.cpp_data_converter_interpolators()
    }

    pub fn data_converter_interpolator(&self, index: usize) -> Option<&RuntimeObject> {
        self.cpp_data_converter_interpolators()
            .into_iter()
            .nth(index)
    }

    pub fn data_converter_formula_tokens(
        &self,
        data_converter_index: usize,
    ) -> Vec<&RuntimeObject> {
        self.cpp_data_converter_formula_tokens(data_converter_index)
    }

    pub fn data_converter_formula_output_tokens(
        &self,
        data_converter_index: usize,
    ) -> Vec<RuntimeFormulaOutputToken<'_>> {
        self.cpp_data_converter_formula_output_tokens(data_converter_index)
    }

    pub fn data_converter_formula_tokens_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Vec<&RuntimeObject> {
        let Some(index) = self
            .data_converters()
            .into_iter()
            .position(|candidate| candidate.id == data_converter.id)
        else {
            return Vec::new();
        };

        self.cpp_data_converter_formula_tokens(index)
    }

    /// Every authored FormulaToken occurrence owned by this concrete formula,
    /// before C++'s shunting-yard pass removes parentheses/separators from the
    /// output queue. This is the collection used by FormulaToken DataBind
    /// ownership and clone retargeting.
    pub fn data_converter_formula_authored_tokens_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Vec<&RuntimeObject> {
        let Some(index) = self
            .data_converters()
            .into_iter()
            .position(|candidate| candidate.id == data_converter.id)
        else {
            return Vec::new();
        };

        self.cpp_data_converter_formula_authored_tokens(index)
    }

    pub fn data_converter_formula_output_tokens_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Vec<RuntimeFormulaOutputToken<'_>> {
        let Some(index) = self
            .data_converters()
            .into_iter()
            .position(|candidate| candidate.id == data_converter.id)
        else {
            return Vec::new();
        };

        self.cpp_data_converter_formula_output_tokens(index)
    }

    pub fn resolved_view_model_for_number_to_list_converter(
        &self,
        data_converter_id: usize,
    ) -> Option<RuntimeViewModel<'_>> {
        let data_converter = self.object(data_converter_id)?;
        self.resolved_view_model_for_number_to_list_converter_object(data_converter)
    }

    pub fn resolved_view_model_for_number_to_list_converter_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Option<RuntimeViewModel<'_>> {
        let object_id = usize::try_from(data_converter.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }
        if data_converter.type_name != "DataConverterNumberToList" {
            return None;
        }

        let view_model_index =
            usize::try_from(data_converter.uint_property("viewModelId")?).ok()?;
        self.view_model(view_model_index)
    }

    pub fn data_bind_source_output_type(&self, data_bind_id: usize) -> Option<RuntimeDataType> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_source_output_type_for_object(data_bind)
    }

    pub fn data_bind_source_output_type_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<RuntimeDataType> {
        let object_id = usize::try_from(data_bind.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let definition = definition_by_type_key(data_bind.type_key)?;
        if !definition.is_a("DataBind") {
            return None;
        }

        Some(RuntimeDataType::None)
    }

    pub fn data_bind_output_type(&self, data_bind_id: usize) -> Option<RuntimeDataType> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_output_type_for_object(data_bind)
    }

    pub fn data_bind_output_type_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<RuntimeDataType> {
        let object_id = usize::try_from(data_bind.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let definition = definition_by_type_key(data_bind.type_key)?;
        if !definition.is_a("DataBind") {
            return None;
        }

        if let Some(converter) = self.resolved_data_converter_for_data_bind_object(data_bind) {
            let converter_output_type = self.data_converter_output_type_for_object(converter)?;
            if converter_output_type != RuntimeDataType::Input
                && converter_output_type != RuntimeDataType::None
            {
                return Some(converter_output_type);
            }
        }

        self.data_bind_source_output_type_for_object(data_bind)
    }

    pub fn data_bind_to_source(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_to_source_for_object(data_bind)
    }

    pub fn data_bind_to_source_for_object(&self, data_bind: &RuntimeObject) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_to_source(data_bind))
    }

    pub fn data_bind_to_target(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_to_target_for_object(data_bind)
    }

    pub fn data_bind_to_target_for_object(&self, data_bind: &RuntimeObject) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_to_target(data_bind))
    }

    pub fn data_bind_binds_once(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_binds_once_for_object(data_bind)
    }

    pub fn data_bind_binds_once_for_object(&self, data_bind: &RuntimeObject) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_binds_once(data_bind))
    }

    pub fn data_bind_is_main_to_source(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_is_main_to_source_for_object(data_bind)
    }

    pub fn data_bind_is_main_to_source_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_is_main_to_source(data_bind))
    }

    pub fn data_bind_source_to_target_runs_first(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_source_to_target_runs_first_for_object(data_bind)
    }

    pub fn data_bind_source_to_target_runs_first_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_source_to_target_runs_first(data_bind))
    }

    pub fn data_bind_reconcile_dirt(&self, data_bind_id: usize) -> Option<RuntimeComponentDirt> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_reconcile_dirt_for_object(data_bind)
    }

    pub fn data_bind_reconcile_dirt_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<RuntimeComponentDirt> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_reconcile_dirt(data_bind))
    }

    pub fn data_bind_is_name_based(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_is_name_based_for_object(data_bind)
    }

    pub fn data_bind_is_name_based_for_object(&self, data_bind: &RuntimeObject) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_is_name_based(data_bind))
    }

    pub fn data_bind_target_supports_push(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_target_supports_push_for_object(data_bind)
    }

    pub fn data_bind_target_supports_push_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        let target = self.cpp_data_bind_target_for_object(data_bind);
        Some(cpp_data_bind_target_supports_push(data_bind, target))
    }

    pub fn data_bind_uses_persisting_list(&self, data_bind_id: usize) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_uses_persisting_list_for_object(data_bind)
    }

    pub fn data_bind_uses_persisting_list_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        Some(
            cpp_data_bind_to_source(data_bind)
                && !self.data_bind_target_supports_push_for_object(data_bind)?,
        )
    }

    pub fn data_bind_can_skip(
        &self,
        data_bind_id: usize,
        target_is_collapsed: bool,
    ) -> Option<bool> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_can_skip_for_object(data_bind, target_is_collapsed)
    }

    pub fn data_bind_can_skip_for_object(
        &self,
        data_bind: &RuntimeObject,
        target_is_collapsed: bool,
    ) -> Option<bool> {
        self.validate_data_bind(data_bind)?;
        let target = self.cpp_data_bind_target_for_object(data_bind);
        Some(cpp_data_bind_can_skip(
            data_bind,
            target,
            target_is_collapsed,
        ))
    }

    pub fn data_bind_collapse_effect(
        &self,
        data_bind_id: usize,
        is_collapsed: bool,
        requested_is_collapsed: bool,
        has_dirt: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindCollapseEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_collapse_effect_for_object(
            data_bind,
            is_collapsed,
            requested_is_collapsed,
            has_dirt,
            has_container,
        )
    }

    pub fn data_bind_collapse_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        is_collapsed: bool,
        requested_is_collapsed: bool,
        has_dirt: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindCollapseEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_collapse_effect(
            data_bind,
            self.data_bind_target_supports_push_for_object(data_bind)?,
            is_collapsed,
            requested_is_collapsed,
            has_dirt,
            has_container,
        ))
    }

    pub fn data_bind_add_dirt_effect(
        &self,
        data_bind_id: usize,
        current_dirt: RuntimeComponentDirt,
        added_dirt: RuntimeComponentDirt,
        suppress_dirt: bool,
        is_collapsed: bool,
        has_context_value: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindAddDirtEffect> {
        self.data_bind_add_dirt_effect_with_origin(
            data_bind_id,
            current_dirt,
            false,
            added_dirt,
            suppress_dirt,
            is_collapsed,
            has_context_value,
            has_container,
        )
    }

    pub fn data_bind_add_dirt_effect_with_origin(
        &self,
        data_bind_id: usize,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        added_dirt: RuntimeComponentDirt,
        suppress_dirt: bool,
        is_collapsed: bool,
        has_context_value: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindAddDirtEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_add_dirt_effect_for_object_with_origin(
            data_bind,
            current_dirt,
            current_target_origin,
            added_dirt,
            suppress_dirt,
            is_collapsed,
            has_context_value,
            has_container,
        )
    }

    pub fn data_bind_add_dirt_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        current_dirt: RuntimeComponentDirt,
        added_dirt: RuntimeComponentDirt,
        suppress_dirt: bool,
        is_collapsed: bool,
        has_context_value: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindAddDirtEffect> {
        self.data_bind_add_dirt_effect_for_object_with_origin(
            data_bind,
            current_dirt,
            false,
            added_dirt,
            suppress_dirt,
            is_collapsed,
            has_context_value,
            has_container,
        )
    }

    pub fn data_bind_add_dirt_effect_for_object_with_origin(
        &self,
        data_bind: &RuntimeObject,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        added_dirt: RuntimeComponentDirt,
        suppress_dirt: bool,
        is_collapsed: bool,
        has_context_value: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindAddDirtEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_add_dirt_effect(
            current_dirt,
            current_target_origin,
            added_dirt,
            cpp_data_bind_source_to_target_runs_first(data_bind),
            suppress_dirt,
            is_collapsed,
            has_context_value,
            has_container,
        ))
    }

    pub fn data_bind_add_effect(
        &self,
        data_bind_id: usize,
        is_processing: bool,
        has_data_context: bool,
    ) -> Option<RuntimeDataBindAddEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_add_effect_for_object(data_bind, is_processing, has_data_context)
    }

    pub fn data_bind_add_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        is_processing: bool,
        has_data_context: bool,
    ) -> Option<RuntimeDataBindAddEffect> {
        self.validate_data_bind(data_bind)?;
        let data_bind_definition = definition_by_type_key(data_bind.type_key)?;
        Some(cpp_data_bind_add_effect(
            data_bind,
            self.data_bind_target_supports_push_for_object(data_bind)?,
            data_bind_definition.is_a("DataBindContext"),
            is_processing,
            has_data_context,
        ))
    }

    pub fn data_bind_source_effect(
        &self,
        data_bind_id: usize,
    ) -> Option<RuntimeDataBindSourceEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_source_effect_for_object(data_bind)
    }

    pub fn data_bind_source_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<RuntimeDataBindSourceEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_source_effect(data_bind))
    }

    pub fn data_bind_clear_source_effect(
        &self,
        data_bind_id: usize,
        has_source: bool,
    ) -> Option<RuntimeDataBindClearSourceEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_clear_source_effect_for_object(data_bind, has_source)
    }

    pub fn data_bind_clear_source_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        has_source: bool,
    ) -> Option<RuntimeDataBindClearSourceEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_clear_source_effect(data_bind, has_source))
    }

    pub fn data_bind_bind_effect(
        &self,
        data_bind_id: usize,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindBindEffect> {
        self.data_bind_bind_effect_with_origin(
            data_bind_id,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            false,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_bind_effect_with_origin(
        &self,
        data_bind_id: usize,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindBindEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_bind_effect_for_object_with_origin(
            data_bind,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            current_target_origin,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_bind_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindBindEffect> {
        self.data_bind_bind_effect_for_object_with_origin(
            data_bind,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            false,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_bind_effect_for_object_with_origin(
        &self,
        data_bind: &RuntimeObject,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindBindEffect> {
        self.validate_data_bind(data_bind)?;
        let converter = self.resolved_data_converter_for_data_bind_object(data_bind);
        let converter_output_type = match converter {
            Some(converter) => Some(self.data_converter_output_type_for_object(converter)?),
            None => None,
        };
        let target_supports_push =
            has_target && self.data_bind_target_supports_push_for_object(data_bind)?;
        Some(cpp_data_bind_bind_effect(
            data_bind,
            converter.is_some(),
            converter_output_type,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            current_target_origin,
            is_collapsed,
            has_container,
            target_supports_push,
        ))
    }

    pub fn data_bind_target_effect(
        &self,
        data_bind_id: usize,
        new_target_id: Option<usize>,
        current_target_is_same: bool,
        has_current_target: bool,
        is_observing: bool,
    ) -> Option<RuntimeDataBindTargetEffect> {
        let data_bind = self.object(data_bind_id)?;
        let new_target = match new_target_id {
            Some(new_target_id) => {
                if self.import_status(new_target_id) != Some(RuntimeImportStatus::Imported) {
                    return None;
                }
                Some(self.object(new_target_id)?)
            }
            None => None,
        };
        self.data_bind_target_effect_for_object(
            data_bind,
            new_target,
            current_target_is_same,
            has_current_target,
            is_observing,
        )
    }

    pub fn data_bind_target_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        new_target: Option<&RuntimeObject>,
        current_target_is_same: bool,
        has_current_target: bool,
        is_observing: bool,
    ) -> Option<RuntimeDataBindTargetEffect> {
        self.validate_data_bind(data_bind)?;
        if let Some(new_target) = new_target {
            let new_target_id = usize::try_from(new_target.id).ok()?;
            if self.import_status(new_target_id) != Some(RuntimeImportStatus::Imported) {
                return None;
            }
        }
        let new_target_supports_push = cpp_data_bind_target_supports_push(data_bind, new_target);
        Some(cpp_data_bind_target_effect(
            data_bind,
            current_target_is_same,
            has_current_target,
            new_target.is_some(),
            is_observing,
            new_target_supports_push,
        ))
    }

    pub fn data_bind_unbind_effect(
        &self,
        data_bind_id: usize,
        has_source: bool,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
    ) -> Option<RuntimeDataBindUnbindEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_unbind_effect_for_object(
            data_bind,
            has_source,
            has_target,
            is_observing,
            has_context_value,
        )
    }

    pub fn data_bind_unbind_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        has_source: bool,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
    ) -> Option<RuntimeDataBindUnbindEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_unbind_effect(
            data_bind,
            self.resolved_data_converter_for_data_bind_object(data_bind)
                .is_some(),
            has_source,
            has_target,
            is_observing,
            has_context_value,
        ))
    }

    pub fn data_bind_initialize_effect(
        &self,
        data_bind_id: usize,
        already_collapsable: bool,
        is_collapsed: bool,
        target_is_collapsed: bool,
        has_dirt: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindInitializeEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_initialize_effect_for_object(
            data_bind,
            already_collapsable,
            is_collapsed,
            target_is_collapsed,
            has_dirt,
            has_container,
        )
    }

    pub fn data_bind_initialize_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        already_collapsable: bool,
        is_collapsed: bool,
        target_is_collapsed: bool,
        has_dirt: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindInitializeEffect> {
        self.validate_data_bind(data_bind)?;
        let target = self.cpp_data_bind_target_for_object(data_bind);
        Some(cpp_data_bind_initialize_effect(
            data_bind,
            target,
            self.data_bind_target_supports_push_for_object(data_bind)?,
            already_collapsable,
            is_collapsed,
            target_is_collapsed,
            has_dirt,
            has_container,
        ))
    }

    pub fn data_bind_relink_effect(
        &self,
        data_bind_id: usize,
        has_container: bool,
        has_data_context: bool,
    ) -> Option<RuntimeDataBindRelinkEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_relink_effect_for_object(data_bind, has_container, has_data_context)
    }

    pub fn data_bind_relink_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        has_container: bool,
        has_data_context: bool,
    ) -> Option<RuntimeDataBindRelinkEffect> {
        self.validate_data_bind(data_bind)?;
        let definition = definition_by_type_key(data_bind.type_key)?;
        Some(cpp_data_bind_relink_effect(
            definition.is_a("DataBindContext"),
            has_container,
            has_data_context,
        ))
    }

    pub fn data_bind_context_bind_effect(
        &self,
        data_bind_id: usize,
        source_path_is_resolved: bool,
        has_data_context: bool,
        lookup_has_source: bool,
        source_matches_lookup: bool,
        has_source: bool,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindContextBindEffect> {
        self.data_bind_context_bind_effect_with_origin(
            data_bind_id,
            source_path_is_resolved,
            has_data_context,
            lookup_has_source,
            source_matches_lookup,
            has_source,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            false,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_context_bind_effect_with_origin(
        &self,
        data_bind_id: usize,
        source_path_is_resolved: bool,
        has_data_context: bool,
        lookup_has_source: bool,
        source_matches_lookup: bool,
        has_source: bool,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindContextBindEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_context_bind_effect_for_object_with_origin(
            data_bind,
            source_path_is_resolved,
            has_data_context,
            lookup_has_source,
            source_matches_lookup,
            has_source,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            current_target_origin,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_context_bind_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        source_path_is_resolved: bool,
        has_data_context: bool,
        lookup_has_source: bool,
        source_matches_lookup: bool,
        has_source: bool,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindContextBindEffect> {
        self.data_bind_context_bind_effect_for_object_with_origin(
            data_bind,
            source_path_is_resolved,
            has_data_context,
            lookup_has_source,
            source_matches_lookup,
            has_source,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            false,
            is_collapsed,
            has_container,
        )
    }

    pub fn data_bind_context_bind_effect_for_object_with_origin(
        &self,
        data_bind: &RuntimeObject,
        source_path_is_resolved: bool,
        has_data_context: bool,
        lookup_has_source: bool,
        source_matches_lookup: bool,
        has_source: bool,
        source_data_type: RuntimeDataType,
        has_target: bool,
        is_observing: bool,
        has_context_value: bool,
        current_dirt: RuntimeComponentDirt,
        current_target_origin: bool,
        is_collapsed: bool,
        has_container: bool,
    ) -> Option<RuntimeDataBindContextBindEffect> {
        self.validate_data_bind(data_bind)?;
        if data_bind.type_name != "DataBindContext" {
            return None;
        }

        let source_path_ids = self.data_bind_context_source_path_ids_for_object(data_bind)?;
        let resolved_source_path_ids =
            self.data_bind_context_resolved_source_path_ids_for_object(data_bind)?;
        let converter = self.resolved_data_converter_for_data_bind_object(data_bind);
        let converter_output_type = match converter {
            Some(converter) => Some(self.data_converter_output_type_for_object(converter)?),
            None => None,
        };
        let target_supports_push =
            has_target && self.data_bind_target_supports_push_for_object(data_bind)?;

        Some(cpp_data_bind_context_bind_effect(
            data_bind,
            converter.is_some(),
            converter_output_type,
            &source_path_ids,
            &resolved_source_path_ids,
            source_path_is_resolved,
            has_data_context,
            lookup_has_source,
            source_matches_lookup,
            has_source,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            current_target_origin,
            is_collapsed,
            has_container,
            target_supports_push,
        ))
    }

    pub fn data_bind_update_effect(
        &self,
        data_bind_id: usize,
        dirt: RuntimeComponentDirt,
        apply_target_to_source: bool,
        has_source: bool,
        has_context_value: bool,
        has_target: bool,
    ) -> Option<RuntimeDataBindUpdateEffect> {
        let data_bind = self.object(data_bind_id)?;
        let in_persisting_list = self.data_bind_uses_persisting_list_for_object(data_bind)?;
        self.data_bind_update_effect_for_object_with_persisting_state(
            data_bind,
            dirt,
            apply_target_to_source,
            in_persisting_list,
            has_source,
            has_context_value,
            has_target,
        )
    }

    pub fn data_bind_update_effect_with_persisting_state(
        &self,
        data_bind_id: usize,
        dirt: RuntimeComponentDirt,
        apply_target_to_source: bool,
        in_persisting_list: bool,
        has_source: bool,
        has_context_value: bool,
        has_target: bool,
    ) -> Option<RuntimeDataBindUpdateEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_update_effect_for_object_with_persisting_state(
            data_bind,
            dirt,
            apply_target_to_source,
            in_persisting_list,
            has_source,
            has_context_value,
            has_target,
        )
    }

    pub fn data_bind_update_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        dirt: RuntimeComponentDirt,
        apply_target_to_source: bool,
        has_source: bool,
        has_context_value: bool,
        has_target: bool,
    ) -> Option<RuntimeDataBindUpdateEffect> {
        let in_persisting_list = self.data_bind_uses_persisting_list_for_object(data_bind)?;
        self.data_bind_update_effect_for_object_with_persisting_state(
            data_bind,
            dirt,
            apply_target_to_source,
            in_persisting_list,
            has_source,
            has_context_value,
            has_target,
        )
    }

    pub fn data_bind_update_effect_for_object_with_persisting_state(
        &self,
        data_bind: &RuntimeObject,
        dirt: RuntimeComponentDirt,
        apply_target_to_source: bool,
        in_persisting_list: bool,
        has_source: bool,
        has_context_value: bool,
        has_target: bool,
    ) -> Option<RuntimeDataBindUpdateEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_update_effect(
            data_bind,
            self.resolved_data_converter_for_data_bind_object(data_bind)
                .is_some(),
            dirt,
            apply_target_to_source,
            in_persisting_list,
            has_source,
            has_context_value,
            has_target,
        ))
    }

    pub fn data_bind_remove_effect(
        &self,
        data_bind_id: usize,
        is_processing: bool,
        in_persisting_list: bool,
        in_dirty_list: bool,
    ) -> Option<RuntimeDataBindRemoveEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_remove_effect_for_object(
            data_bind,
            is_processing,
            in_persisting_list,
            in_dirty_list,
        )
    }

    pub fn data_bind_remove_effect_for_object(
        &self,
        data_bind: &RuntimeObject,
        is_processing: bool,
        in_persisting_list: bool,
        in_dirty_list: bool,
    ) -> Option<RuntimeDataBindRemoveEffect> {
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_remove_effect(
            is_processing,
            in_persisting_list,
            in_dirty_list,
        ))
    }

    pub fn data_bind_container_bind_context_effect(
        &self,
        data_bind_ids: &[usize],
        has_data_context: bool,
    ) -> Option<RuntimeDataBindContainerBindContextEffect> {
        let mut data_bind_context_ids = Vec::new();
        for data_bind_id in data_bind_ids {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
            let definition = definition_by_type_key(data_bind.type_key)?;
            if definition.is_a("DataBindContext") {
                data_bind_context_ids.push(*data_bind_id);
            }
        }
        Some(cpp_data_bind_container_bind_context_effect(
            &data_bind_context_ids,
            has_data_context,
        ))
    }

    pub fn data_bind_container_unbind_effect(
        &self,
        data_bind_ids: &[usize],
    ) -> Option<RuntimeDataBindContainerUnbindEffect> {
        for data_bind_id in data_bind_ids {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
        }
        Some(cpp_data_bind_container_unbind_effect(data_bind_ids))
    }

    /// `converter_may_advance[i]` is whether bind `i` has a converter whose
    /// `mayAdvance()` holds; `advance_results[i]` is what its `advance` returns
    /// if the walk runs.
    pub fn data_bind_container_advance_effect(
        &self,
        data_bind_ids: &[usize],
        converter_may_advance: &[bool],
        advance_results: &[bool],
    ) -> Option<RuntimeDataBindContainerAdvanceEffect> {
        if data_bind_ids.len() != advance_results.len()
            || data_bind_ids.len() != converter_may_advance.len()
        {
            return None;
        }
        // A bind whose converter may not advance never reports an advance:
        // every converter advance override (interpolator, scripted, group)
        // also answers mayAdvance, and the base advance is advanceDataBinds,
        // which upstream d58a8df9b gates on the same answer.
        if converter_may_advance
            .iter()
            .zip(advance_results)
            .any(|(may_advance, did_update)| !*may_advance && *did_update)
        {
            return None;
        }
        for data_bind_id in data_bind_ids {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
        }
        Some(cpp_data_bind_container_advance_effect(
            data_bind_ids,
            converter_may_advance,
            advance_results,
        ))
    }

    pub fn data_bind_container_add_dirty_effect(
        &self,
        data_bind_id: usize,
        in_persisting_list: bool,
        in_dirty_list: bool,
        is_processing: bool,
    ) -> Option<RuntimeDataBindContainerAddDirtyEffect> {
        let data_bind = self.object(data_bind_id)?;
        self.validate_data_bind(data_bind)?;
        Some(cpp_data_bind_container_add_dirty_effect(
            data_bind,
            in_persisting_list,
            in_dirty_list,
            is_processing,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn data_bind_container_update_effect(
        &self,
        persisting_data_bind_ids: &[usize],
        persisting_can_skip: &[bool],
        dirty_to_source_data_bind_ids: &[usize],
        dirty_to_target_data_bind_ids: &[usize],
        pending_dirty_to_source_data_bind_ids: &[usize],
        pending_dirty_to_target_data_bind_ids: &[usize],
        pending_addition_ids: &[usize],
        pending_removal_ids: &[usize],
        is_processing: bool,
        apply_target_to_source: bool,
    ) -> Option<RuntimeDataBindContainerUpdateEffect> {
        if persisting_data_bind_ids.len() != persisting_can_skip.len() {
            return None;
        }
        for data_bind_id in persisting_data_bind_ids
            .iter()
            .chain(dirty_to_source_data_bind_ids)
            .chain(dirty_to_target_data_bind_ids)
            .chain(pending_dirty_to_source_data_bind_ids)
            .chain(pending_dirty_to_target_data_bind_ids)
            .chain(pending_addition_ids)
            .chain(pending_removal_ids)
        {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
        }
        Some(cpp_data_bind_container_update_effect(
            persisting_data_bind_ids,
            persisting_can_skip,
            dirty_to_source_data_bind_ids,
            dirty_to_target_data_bind_ids,
            pending_dirty_to_source_data_bind_ids,
            pending_dirty_to_target_data_bind_ids,
            pending_addition_ids,
            pending_removal_ids,
            is_processing,
            apply_target_to_source,
        ))
    }

    pub fn data_bind_update_queue(
        &self,
        data_bind_id: usize,
    ) -> Option<RuntimeDataBindUpdateQueue> {
        let data_bind = self.object(data_bind_id)?;
        self.data_bind_update_queue_for_object(data_bind)
    }

    pub fn data_bind_update_queue_for_object(
        &self,
        data_bind: &RuntimeObject,
    ) -> Option<RuntimeDataBindUpdateQueue> {
        self.validate_data_bind(data_bind)?;
        if self.data_bind_uses_persisting_list_for_object(data_bind)? {
            return Some(RuntimeDataBindUpdateQueue::Persisting);
        }
        if cpp_data_bind_to_source(data_bind) {
            return Some(RuntimeDataBindUpdateQueue::DirtyToSource);
        }
        Some(RuntimeDataBindUpdateQueue::DirtyToTarget)
    }

    pub fn sorted_data_bind_ids(&self, data_bind_ids: &[usize]) -> Option<Vec<usize>> {
        for data_bind_id in data_bind_ids {
            let data_bind = self.object(*data_bind_id)?;
            self.validate_data_bind(data_bind)?;
        }
        Some(cpp_sort_data_bind_ids(data_bind_ids, |data_bind_id| {
            let data_bind = self
                .object(*data_bind_id)
                .expect("sorted DataBind ids were validated before sorting");
            cpp_data_bind_to_source(data_bind)
        }))
    }

    pub fn data_converter_group_items(
        &self,
        data_converter_index: usize,
    ) -> Vec<RuntimeDataConverterGroupItem<'_>> {
        self.cpp_data_converter_group_items(data_converter_index)
    }

    pub fn data_converter_group_items_for_object(
        &self,
        data_converter: &RuntimeObject,
    ) -> Vec<RuntimeDataConverterGroupItem<'_>> {
        let Some(index) = self
            .data_converters()
            .into_iter()
            .position(|candidate| candidate.id == data_converter.id)
        else {
            return Vec::new();
        };

        self.cpp_data_converter_group_items(index)
    }

    pub fn data_converter_group_item(
        &self,
        data_converter_index: usize,
        item_index: usize,
    ) -> Option<RuntimeDataConverterGroupItem<'_>> {
        self.cpp_data_converter_group_items(data_converter_index)
            .into_iter()
            .nth(item_index)
    }

    pub fn view_models(&self) -> Vec<RuntimeViewModel<'_>> {
        self.cpp_view_models()
    }

    pub fn view_model(&self, index: usize) -> Option<RuntimeViewModel<'_>> {
        self.cpp_view_models().into_iter().nth(index)
    }

    pub fn view_model_named(&self, name: &str) -> Option<RuntimeViewModel<'_>> {
        self.view_model_named_bytes(name.as_bytes())
    }

    pub fn view_model_named_bytes(&self, name: &[u8]) -> Option<RuntimeViewModel<'_>> {
        self.cpp_view_models().into_iter().find(|view_model| {
            view_model
                .object
                .string_property_bytes("name")
                .unwrap_or_default()
                == name
        })
    }

    pub fn view_model_property_named(
        &self,
        view_model_index: usize,
        name: &str,
    ) -> Option<&RuntimeObject> {
        self.view_model_property_named_bytes(view_model_index, name.as_bytes())
    }

    pub fn view_model_property_named_bytes(
        &self,
        view_model_index: usize,
        name: &[u8],
    ) -> Option<&RuntimeObject> {
        let view_model = self.view_model(view_model_index)?;
        view_model
            .properties
            .into_iter()
            .find(|property| property.string_property_bytes("name").unwrap_or_default() == name)
    }

    pub fn view_model_property_for_symbol(
        &self,
        view_model_index: usize,
        symbol_type: u8,
    ) -> Option<&RuntimeObject> {
        let view_model = self.view_model(view_model_index)?;
        view_model.properties.into_iter().find(|property| {
            property.uint_property("symbolTypeValue").unwrap_or(0) == u64::from(symbol_type)
        })
    }

    pub fn data_enum_for_view_model_property(
        &self,
        property_id: usize,
    ) -> Option<RuntimeDataEnum<'_>> {
        let property = self.object(property_id)?;
        self.data_enum_for_view_model_property_object(property)
    }

    pub fn data_enum_for_view_model_property_object(
        &self,
        property: &RuntimeObject,
    ) -> Option<RuntimeDataEnum<'_>> {
        if property.type_name != "ViewModelPropertyEnumCustom" {
            return None;
        }

        let property_id = usize::try_from(property.id).ok()?;
        if self.import_status(property_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let data_enum_index = usize::try_from(property.uint_property("enumId")?).ok()?;
        let data_enum = self.data_enum(data_enum_index)?;
        (data_enum.object.id < property.id).then_some(data_enum)
    }

    fn cpp_view_model_property_enum_data(
        &self,
        property: &RuntimeObject,
    ) -> Option<RuntimeViewModelPropertyEnumData<'_>> {
        let property_id = usize::try_from(property.id).ok()?;
        if self.import_status(property_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        match property.type_name {
            "ViewModelPropertyEnumCustom" => {
                let data_enum = self.data_enum_for_view_model_property_object(property)?;
                Some(RuntimeViewModelPropertyEnumData {
                    name: data_enum
                        .object
                        .string_property_bytes("name")
                        .unwrap_or_default(),
                    values: data_enum.values,
                })
            }
            "ViewModelPropertyEnumSystem" => Some(RuntimeViewModelPropertyEnumData {
                name: b"",
                values: Vec::new(),
            }),
            _ => None,
        }
    }

    pub fn view_model_property_enum_value_for_key_bytes(
        &self,
        property_id: usize,
        key: &[u8],
    ) -> Option<&[u8]> {
        let property = self.object(property_id)?;
        self.view_model_property_enum_value_for_key_bytes_object(property, key)
    }

    pub fn view_model_property_enum_value_for_key(
        &self,
        property_id: usize,
        key: &str,
    ) -> Option<&str> {
        std::str::from_utf8(
            self.view_model_property_enum_value_for_key_bytes(property_id, key.as_bytes())?,
        )
        .ok()
    }

    pub fn view_model_property_enum_value_for_key_bytes_object(
        &self,
        property: &RuntimeObject,
        key: &[u8],
    ) -> Option<&[u8]> {
        let enum_data = self.cpp_view_model_property_enum_data(property)?;
        let value = enum_data
            .values
            .into_iter()
            .find(|value| value.string_property_bytes("key").unwrap_or_default() == key)?;
        Some(cpp_data_enum_resolved_value_bytes(value))
    }

    pub fn view_model_property_enum_value_for_key_object(
        &self,
        property: &RuntimeObject,
        key: &str,
    ) -> Option<&str> {
        std::str::from_utf8(
            self.view_model_property_enum_value_for_key_bytes_object(property, key.as_bytes())?,
        )
        .ok()
    }

    pub fn view_model_property_enum_value_for_index(
        &self,
        property_id: usize,
        value_index: usize,
    ) -> Option<&[u8]> {
        let property = self.object(property_id)?;
        self.view_model_property_enum_value_for_index_object(property, value_index)
    }

    pub fn view_model_property_enum_value_for_index_object(
        &self,
        property: &RuntimeObject,
        value_index: usize,
    ) -> Option<&[u8]> {
        let enum_data = self.cpp_view_model_property_enum_data(property)?;
        let value = enum_data.values.get(value_index)?;
        Some(cpp_data_enum_resolved_value_bytes(value))
    }

    pub fn view_model_property_enum_value_key_for_index_object(
        &self,
        property: &RuntimeObject,
        value_index: usize,
    ) -> Option<&[u8]> {
        let enum_data = self.cpp_view_model_property_enum_data(property)?;
        enum_data
            .values
            .get(value_index)?
            .string_property_bytes("key")
    }

    pub fn view_model_property_enum_value_index_for_key_bytes(
        &self,
        property_id: usize,
        key: &[u8],
    ) -> Option<usize> {
        let property = self.object(property_id)?;
        self.view_model_property_enum_value_index_for_key_bytes_object(property, key)
    }

    pub fn view_model_property_enum_value_index_for_key(
        &self,
        property_id: usize,
        key: &str,
    ) -> Option<usize> {
        self.view_model_property_enum_value_index_for_key_bytes(property_id, key.as_bytes())
    }

    pub fn view_model_property_enum_value_index_for_key_bytes_object(
        &self,
        property: &RuntimeObject,
        key: &[u8],
    ) -> Option<usize> {
        let enum_data = self.cpp_view_model_property_enum_data(property)?;
        enum_data
            .values
            .into_iter()
            .position(|value| value.string_property_bytes("key").unwrap_or_default() == key)
    }

    pub fn view_model_property_enum_value_index_for_index(
        &self,
        property_id: usize,
        value_index: usize,
    ) -> Option<usize> {
        let property = self.object(property_id)?;
        self.view_model_property_enum_value_index_for_index_object(property, value_index)
    }

    pub fn view_model_property_enum_value_index_for_index_object(
        &self,
        property: &RuntimeObject,
        value_index: usize,
    ) -> Option<usize> {
        let enum_data = self.cpp_view_model_property_enum_data(property)?;
        (value_index < enum_data.values.len()).then_some(value_index)
    }

    pub fn view_model_instance_named(
        &self,
        view_model_index: usize,
        name: &str,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        self.view_model_instance_named_bytes(view_model_index, name.as_bytes())
    }

    pub fn view_model_instance_named_bytes(
        &self,
        view_model_index: usize,
        name: &[u8],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let view_model = self.view_model(view_model_index)?;
        view_model
            .instances
            .into_iter()
            .enumerate()
            .find_map(|(instance_index, instance)| {
                (instance
                    .object
                    .string_property_bytes("name")
                    .unwrap_or_default()
                    == name)
                    .then_some(RuntimeViewModelInstanceReference {
                        view_model_index,
                        instance_index,
                        object: instance.object,
                    })
            })
    }

    pub fn view_model_default_instance(
        &self,
        view_model_index: usize,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let view_model = self.view_model(view_model_index)?;
        let instance = view_model.instances.into_iter().next()?;
        Some(RuntimeViewModelInstanceReference {
            view_model_index,
            instance_index: 0,
            object: instance.object,
        })
    }

    pub fn data_context_view_model_property(
        &self,
        view_model_instance_id: usize,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        let view_model_instance = self.object(view_model_instance_id)?;
        self.data_context_view_model_property_for_instance(view_model_instance, path)
    }

    pub fn data_context_view_model_property_for_instance(
        &self,
        view_model_instance: &RuntimeObject,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        self.data_context_view_model_property_for_instance_chain(&[view_model_instance], path)
    }

    pub fn data_context_view_model_property_for_instance_chain(
        &self,
        view_model_instances: &[&RuntimeObject],
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        let view_models = self.cpp_view_models();
        cpp_data_context_view_model_property(self, &view_models, view_model_instances, path)
    }

    pub fn data_context_relative_view_model_property(
        &self,
        view_model_instance_id: usize,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        let view_model_instance = self.object(view_model_instance_id)?;
        self.data_context_relative_view_model_property_for_instance(view_model_instance, path)
    }

    pub fn data_context_relative_view_model_property_for_instance(
        &self,
        view_model_instance: &RuntimeObject,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        self.data_context_relative_view_model_property_for_instance_chain(
            &[view_model_instance],
            path,
        )
    }

    pub fn data_context_relative_view_model_property_for_instance_chain(
        &self,
        view_model_instances: &[&RuntimeObject],
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        let manifest = self.manifest()?;
        let view_models = self.cpp_view_models();
        cpp_data_context_relative_view_model_property(
            self,
            &view_models,
            &manifest,
            view_model_instances,
            path,
        )
    }

    pub fn data_context_view_model_instance(
        &self,
        view_model_instance_id: usize,
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let view_model_instance = self.object(view_model_instance_id)?;
        self.data_context_view_model_instance_for_instance(view_model_instance, path)
    }

    pub fn data_context_view_model_instance_for_instance(
        &self,
        view_model_instance: &RuntimeObject,
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        self.data_context_view_model_instance_for_instance_chain(&[view_model_instance], path)
    }

    pub fn data_context_view_model_instance_for_instance_chain(
        &self,
        view_model_instances: &[&RuntimeObject],
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let view_models = self.cpp_view_models();
        cpp_data_context_view_model_instance(self, &view_models, view_model_instances, path)
    }

    pub fn data_context_relative_view_model_instance(
        &self,
        view_model_instance_id: usize,
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let view_model_instance = self.object(view_model_instance_id)?;
        self.data_context_relative_view_model_instance_for_instance(view_model_instance, path)
    }

    pub fn data_context_relative_view_model_instance_for_instance(
        &self,
        view_model_instance: &RuntimeObject,
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        self.data_context_relative_view_model_instance_for_instance_chain(
            &[view_model_instance],
            path,
        )
    }

    pub fn data_context_relative_view_model_instance_for_instance_chain(
        &self,
        view_model_instances: &[&RuntimeObject],
        path: &[u32],
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let manifest = self.manifest()?;
        let view_models = self.cpp_view_models();
        cpp_data_context_relative_view_model_instance(
            self,
            &view_models,
            &manifest,
            view_model_instances,
            path,
        )
    }

    pub fn referenced_view_model_instance_for_value(
        &self,
        value_id: usize,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let value = self.object(value_id)?;
        self.referenced_view_model_instance_for_value_object(value)
    }

    pub fn referenced_view_model_instance_for_value_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        if value.type_name != "ViewModelInstanceViewModel" {
            return None;
        }

        let value_id = usize::try_from(value.id).ok()?;
        if self.import_status(value_id) != Some(RuntimeImportStatus::Imported)
            || !self.cpp_has_latest_artboard_importer_before(value_id)
        {
            return None;
        }

        let view_models = self.cpp_view_models();
        let (owner_view_model_index, _) =
            cpp_owner_view_model_instance_indices(&view_models, value)?;
        let owner_view_model = view_models.get(owner_view_model_index)?;
        let property_index = usize::try_from(value.uint_property("viewModelPropertyId")?).ok()?;
        let property = owner_view_model.properties.get(property_index)?;
        if property.type_name != "ViewModelPropertyViewModel" {
            return None;
        }

        let referenced_view_model_index =
            usize::try_from(property.uint_property("viewModelReferenceId")?).ok()?;
        let referenced_view_model = view_models.get(referenced_view_model_index)?;
        let referenced_instance_index =
            usize::try_from(value.uint_property("propertyValue")?).ok()?;
        let referenced_instance = referenced_view_model
            .instances
            .get(referenced_instance_index)?;

        Some(RuntimeViewModelInstanceReference {
            view_model_index: referenced_view_model_index,
            instance_index: referenced_instance_index,
            object: referenced_instance.object,
        })
    }

    pub fn referenced_view_model_instance_for_list_item(
        &self,
        list_item_id: usize,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        let list_item = self.object(list_item_id)?;
        self.referenced_view_model_instance_for_list_item_object(list_item)
    }

    pub fn referenced_view_model_instance_for_list_item_object(
        &self,
        list_item: &RuntimeObject,
    ) -> Option<RuntimeViewModelInstanceReference<'_>> {
        if list_item.type_name != "ViewModelInstanceListItem" {
            return None;
        }

        let list_item_id = usize::try_from(list_item.id).ok()?;
        if self.import_status(list_item_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let view_models = self.cpp_view_models();
        let referenced_view_model_index =
            usize::try_from(list_item.uint_property("viewModelId")?).ok()?;
        let referenced_view_model = view_models.get(referenced_view_model_index)?;
        let referenced_instance_index =
            usize::try_from(list_item.uint_property("viewModelInstanceId")?).ok()?;
        let referenced_instance = referenced_view_model
            .instances
            .get(referenced_instance_index)?;

        Some(RuntimeViewModelInstanceReference {
            view_model_index: referenced_view_model_index,
            instance_index: referenced_instance_index,
            object: referenced_instance.object,
        })
    }

    pub fn view_model_instance_property_from_path(
        &self,
        instance_id: usize,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        let instance = self.object(instance_id)?;
        self.view_model_instance_property_from_path_for_object(instance, path)
    }

    pub fn view_model_instance_property_from_path_for_object(
        &self,
        instance: &RuntimeObject,
        path: &[u32],
    ) -> Option<&RuntimeObject> {
        if path.is_empty() {
            return None;
        }

        let view_models = self.cpp_view_models();
        let mut instance = cpp_view_model_instance_by_object(&view_models, instance)?;
        for (index, property_id) in path.iter().enumerate() {
            let value = cpp_view_model_instance_value_by_property_id(instance, *property_id)?;
            if index == path.len() - 1 {
                return Some(value);
            }
            if value.type_name != "ViewModelInstanceViewModel" {
                return None;
            }

            let reference = self.referenced_view_model_instance_for_value_object(value)?;
            instance = cpp_view_model_instance_by_object(&view_models, reference.object)?;
        }

        None
    }

    pub fn view_model_instance_value_named(
        &self,
        instance_id: usize,
        name: &str,
    ) -> Option<&RuntimeObject> {
        let instance = self.object(instance_id)?;
        self.view_model_instance_value_named_for_object(instance, name)
    }

    pub fn view_model_instance_value_named_for_object(
        &self,
        instance: &RuntimeObject,
        name: &str,
    ) -> Option<&RuntimeObject> {
        self.view_model_instance_value_named_bytes_for_object(instance, name.as_bytes())
    }

    pub fn view_model_instance_value_named_bytes_for_object(
        &self,
        instance: &RuntimeObject,
        name: &[u8],
    ) -> Option<&RuntimeObject> {
        let view_models = self.cpp_view_models();
        let instance = cpp_view_model_instance_by_object(&view_models, instance)?;
        let owner_view_model_index =
            usize::try_from(instance.object.uint_property("viewModelId")?).ok()?;
        let owner_view_model = view_models.get(owner_view_model_index)?;

        instance.values.iter().find_map(|value| {
            let property_index =
                usize::try_from(value.object.uint_property("viewModelPropertyId")?).ok()?;
            let property = owner_view_model.properties.get(property_index)?;
            (property.string_property_bytes("name").unwrap_or_default() == name)
                .then_some(value.object)
        })
    }

    pub fn view_model_instance_value_for_property_id(
        &self,
        instance_id: usize,
        property_id: u32,
    ) -> Option<&RuntimeObject> {
        let instance = self.object(instance_id)?;
        self.view_model_instance_value_for_property_id_object(instance, property_id)
    }

    pub fn view_model_instance_value_for_property_id_object(
        &self,
        instance: &RuntimeObject,
        property_id: u32,
    ) -> Option<&RuntimeObject> {
        let view_models = self.cpp_view_models();
        let instance = cpp_view_model_instance_by_object(&view_models, instance)?;
        cpp_view_model_instance_value_by_property_id(instance, property_id)
    }

    pub fn view_model_instance_value_for_symbol(
        &self,
        instance_id: usize,
        symbol_type: u8,
    ) -> Option<&RuntimeObject> {
        let instance = self.object(instance_id)?;
        self.view_model_instance_value_for_symbol_object(instance, symbol_type)
    }

    pub fn view_model_instance_value_for_symbol_object(
        &self,
        instance: &RuntimeObject,
        symbol_type: u8,
    ) -> Option<&RuntimeObject> {
        let view_models = self.cpp_view_models();
        let instance = cpp_view_model_instance_by_object(&view_models, instance)?;
        let owner_view_model_index =
            usize::try_from(instance.object.uint_property("viewModelId")?).ok()?;
        let owner_view_model = view_models.get(owner_view_model_index)?;

        let mut result = None;
        for value in &instance.values {
            let Some(symbol) = cpp_view_model_instance_value_symbol(owner_view_model, value.object)
            else {
                continue;
            };
            if symbol == symbol_type {
                result = Some(value.object);
            }
        }

        result
    }

    pub fn view_model_property_for_instance_value(
        &self,
        value_id: usize,
    ) -> Option<&RuntimeObject> {
        let value = self.object(value_id)?;
        self.view_model_property_for_instance_value_object(value)
    }

    pub fn view_model_property_for_instance_value_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<&RuntimeObject> {
        let definition = definition_by_type_key(value.type_key)?;
        if !definition.is_a("ViewModelInstanceValue") {
            return None;
        }

        let value_id = usize::try_from(value.id).ok()?;
        if self.import_status(value_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        let view_models = self.cpp_view_models();
        let (owner_view_model_index, _) =
            cpp_owner_view_model_instance_indices(&view_models, value)?;
        let owner_view_model = view_models.get(owner_view_model_index)?;
        let property_index = usize::try_from(value.uint_property("viewModelPropertyId")?).ok()?;
        owner_view_model.properties.get(property_index).copied()
    }

    pub fn view_model_instance_value_name(&self, value_id: usize) -> Option<&str> {
        let value = self.object(value_id)?;
        self.view_model_instance_value_name_for_object(value)
    }

    pub fn view_model_instance_value_name_for_object(&self, value: &RuntimeObject) -> Option<&str> {
        self.view_model_property_for_instance_value_object(value)?
            .view_model_property_const_name()
    }

    pub fn view_model_instance_value_data_type(&self, value_id: usize) -> Option<RuntimeDataType> {
        let value = self.object(value_id)?;
        self.view_model_instance_value_data_type_for_object(value)
    }

    pub fn view_model_instance_value_data_type_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<RuntimeDataType> {
        let definition = definition_by_type_key(value.type_key)?;
        if !definition.is_a("ViewModelInstanceValue") {
            return None;
        }

        let value_id = usize::try_from(value.id).ok()?;
        if self.import_status(value_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }

        Some(cpp_view_model_instance_value_data_type(value.type_name))
    }

    pub fn view_model_instance_number_value(&self, value_id: usize) -> Option<f32> {
        let value = self.object(value_id)?;
        self.view_model_instance_number_value_for_object(value)
    }

    pub fn view_model_instance_number_value_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<f32> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::Number)
        {
            return None;
        }

        value.double_property("propertyValue")
    }

    pub fn view_model_instance_string_value(&self, value_id: usize) -> Option<&str> {
        let value = self.object(value_id)?;
        self.view_model_instance_string_value_for_object(value)
    }

    pub fn view_model_instance_string_value_for_object<'a>(
        &self,
        value: &'a RuntimeObject,
    ) -> Option<&'a str> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::String)
        {
            return None;
        }

        value.string_property("propertyValue")
    }

    pub fn view_model_instance_string_value_bytes(&self, value_id: usize) -> Option<&[u8]> {
        let value = self.object(value_id)?;
        self.view_model_instance_string_value_bytes_for_object(value)
    }

    pub fn view_model_instance_string_value_bytes_for_object<'a>(
        &self,
        value: &'a RuntimeObject,
    ) -> Option<&'a [u8]> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::String)
        {
            return None;
        }

        value.string_property_bytes("propertyValue")
    }

    pub fn view_model_instance_boolean_value(&self, value_id: usize) -> Option<bool> {
        let value = self.object(value_id)?;
        self.view_model_instance_boolean_value_for_object(value)
    }

    pub fn view_model_instance_boolean_value_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<bool> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::Boolean)
        {
            return None;
        }

        value.bool_property("propertyValue")
    }

    pub fn view_model_instance_color_value(&self, value_id: usize) -> Option<u32> {
        let value = self.object(value_id)?;
        self.view_model_instance_color_value_for_object(value)
    }

    pub fn view_model_instance_color_value_for_object(&self, value: &RuntimeObject) -> Option<u32> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::Color)
        {
            return None;
        }

        value.color_property("propertyValue")
    }

    pub fn view_model_instance_list_size(&self, value_id: usize) -> Option<usize> {
        let value = self.object(value_id)?;
        self.view_model_instance_list_size_for_object(value)
    }

    pub fn view_model_instance_list_size_for_object(&self, value: &RuntimeObject) -> Option<usize> {
        if self.view_model_instance_value_data_type_for_object(value) != Some(RuntimeDataType::List)
        {
            return None;
        }

        let view_models = self.cpp_view_models();
        for view_model in &view_models {
            for instance in &view_model.instances {
                for instance_value in &instance.values {
                    if instance_value.object.id == value.id {
                        return Some(instance_value.list_items.len());
                    }
                }
            }
        }

        None
    }

    pub fn view_model_instance_trigger_count(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_trigger_count_for_object(value)
    }

    pub fn view_model_instance_trigger_count_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::Trigger)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_view_model_index(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_view_model_index_for_object(value)
    }

    pub fn view_model_instance_view_model_index_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::ViewModel)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_symbol_list_index_value(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_symbol_list_index_value_for_object(value)
    }

    pub fn view_model_instance_symbol_list_index_value_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::SymbolListIndex)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_asset_index(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_asset_index_for_object(value)
    }

    pub fn view_model_instance_asset_index_for_object(&self, value: &RuntimeObject) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::AssetImage)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_font_asset_index(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_font_asset_index_for_object(value)
    }

    pub fn view_model_instance_font_asset_index_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::AssetFont)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_blob_asset_index(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_blob_asset_index_for_object(value)
    }

    pub fn view_model_instance_blob_asset_index_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::AssetBlob)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_artboard_index(&self, value_id: usize) -> Option<u64> {
        let value = self.object(value_id)?;
        self.view_model_instance_artboard_index_for_object(value)
    }

    pub fn view_model_instance_artboard_index_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<u64> {
        if self.view_model_instance_value_data_type_for_object(value)
            != Some(RuntimeDataType::Artboard)
        {
            return None;
        }

        value.uint_property("propertyValue")
    }

    pub fn view_model_instance_source_data_value(
        &self,
        value_id: usize,
    ) -> Option<RuntimeDataValue<'_>> {
        let value = self.object(value_id)?;
        self.view_model_instance_source_data_value_for_object(value)
    }

    pub fn view_model_instance_source_data_value_for_object<'a>(
        &'a self,
        value: &'a RuntimeObject,
    ) -> Option<RuntimeDataValue<'a>> {
        match self.view_model_instance_value_data_type_for_object(value)? {
            RuntimeDataType::Number => Some(RuntimeDataValue::Number(
                value.double_property("propertyValue")?,
            )),
            RuntimeDataType::String => Some(RuntimeDataValue::String(
                value.string_property_bytes("propertyValue")?,
            )),
            RuntimeDataType::Boolean => Some(RuntimeDataValue::Boolean(
                value.bool_property("propertyValue")?,
            )),
            RuntimeDataType::Color => Some(RuntimeDataValue::Color(
                value.color_property("propertyValue")?,
            )),
            RuntimeDataType::EnumType => Some(RuntimeDataValue::Enum {
                value: value.uint_property("propertyValue")?,
                data_enum: self.data_enum_for_view_model_instance_enum_value_object(value),
            }),
            RuntimeDataType::Trigger => Some(RuntimeDataValue::Trigger(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::List => {
                let mut list_items = Vec::new();
                let view_models = self.cpp_view_models();
                for view_model in &view_models {
                    for instance in &view_model.instances {
                        for instance_value in &instance.values {
                            if instance_value.object.id == value.id {
                                list_items = instance_value.list_items.clone();
                            }
                        }
                    }
                }
                Some(RuntimeDataValue::List(list_items))
            }
            RuntimeDataType::SymbolListIndex => Some(RuntimeDataValue::SymbolListIndex(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::AssetImage => Some(RuntimeDataValue::AssetImage(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::AssetFont => Some(RuntimeDataValue::AssetFont(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::AssetBlob => Some(RuntimeDataValue::AssetBlob(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::Artboard => Some(RuntimeDataValue::Artboard(
                value.uint_property("propertyValue")?,
            )),
            RuntimeDataType::ViewModel => Some(RuntimeDataValue::ViewModel(
                self.referenced_view_model_instance_for_value_object(value),
            )),
            RuntimeDataType::None
            | RuntimeDataType::Integer
            | RuntimeDataType::Input
            | RuntimeDataType::Any => Some(RuntimeDataValue::None),
        }
    }

    pub fn data_enum_for_view_model_instance_enum_value(
        &self,
        value_id: usize,
    ) -> Option<RuntimeDataEnum<'_>> {
        let value = self.object(value_id)?;
        self.data_enum_for_view_model_instance_enum_value_object(value)
    }

    pub fn data_enum_for_view_model_instance_enum_value_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<RuntimeDataEnum<'_>> {
        if value.type_name != "ViewModelInstanceEnum" {
            return None;
        }

        let property = self.view_model_property_for_instance_value_object(value)?;
        self.data_enum_for_view_model_property_object(property)
    }

    fn cpp_view_model_instance_enum_data(
        &self,
        value: &RuntimeObject,
    ) -> Option<RuntimeViewModelPropertyEnumData<'_>> {
        if value.type_name != "ViewModelInstanceEnum" {
            return None;
        }

        let property = self.view_model_property_for_instance_value_object(value)?;
        self.cpp_view_model_property_enum_data(property)
    }

    pub fn view_model_instance_enum_value_key(&self, value_id: usize) -> Option<&[u8]> {
        let value = self.object(value_id)?;
        self.view_model_instance_enum_value_key_for_object(value)
    }

    pub fn view_model_instance_enum_value_key_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<&[u8]> {
        let enum_data = self.cpp_view_model_instance_enum_data(value)?;
        let value_index = usize::try_from(value.uint_property("propertyValue")?).ok()?;
        Some(
            enum_data
                .values
                .get(value_index)
                .map(|enum_value| enum_value.string_property_bytes("key").unwrap_or_default())
                .unwrap_or_default(),
        )
    }

    pub fn view_model_instance_enum_value_key_string(&self, value_id: usize) -> Option<&str> {
        let value = self.object(value_id)?;
        self.view_model_instance_enum_value_key_string_for_object(value)
    }

    pub fn view_model_instance_enum_value_key_string_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<&str> {
        std::str::from_utf8(self.view_model_instance_enum_value_key_for_object(value)?).ok()
    }

    pub fn view_model_instance_enum_value_index(&self, value_id: usize) -> Option<usize> {
        let value = self.object(value_id)?;
        self.view_model_instance_enum_value_index_for_object(value)
    }

    pub fn view_model_instance_enum_value_index_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<usize> {
        let enum_data = self.cpp_view_model_instance_enum_data(value)?;
        let value_index = usize::try_from(value.uint_property("propertyValue")?).ok()?;
        Some(
            (value_index < enum_data.values.len())
                .then_some(value_index)
                .unwrap_or(0),
        )
    }

    pub fn view_model_instance_enum_value_keys(&self, value_id: usize) -> Option<Vec<&[u8]>> {
        let value = self.object(value_id)?;
        self.view_model_instance_enum_value_keys_for_object(value)
    }

    pub fn view_model_instance_enum_value_keys_for_object(
        &self,
        value: &RuntimeObject,
    ) -> Option<Vec<&[u8]>> {
        let enum_data = self.cpp_view_model_instance_enum_data(value)?;
        Some(
            enum_data
                .values
                .into_iter()
                .map(|enum_value| enum_value.string_property_bytes("key").unwrap_or_default())
                .collect(),
        )
    }

    pub fn view_model_instance_enum_type(&self, value_id: usize) -> Option<&[u8]> {
        let value = self.object(value_id)?;
        self.view_model_instance_enum_type_for_object(value)
    }

    pub fn view_model_instance_enum_type_for_object(&self, value: &RuntimeObject) -> Option<&[u8]> {
        let enum_data = self.cpp_view_model_instance_enum_data(value)?;
        Some(enum_data.name)
    }

    fn cpp_artboard_data_binds(&self, artboard_index: usize) -> Vec<RuntimeDataBind<'_>> {
        if self.artboard(artboard_index).is_none() {
            return Vec::new();
        }

        let data_bind_targets = self.cpp_data_bind_targets();
        let artboard_indices = self.cpp_artboard_indices_by_file_index();
        let artboard_local_owners = self.cpp_artboard_local_owners();
        let mut latest_artboard_index = None;
        let mut data_binds = Vec::new();

        for (file_index, object) in self.objects.iter().enumerate() {
            if let Some(index) = artboard_indices[file_index] {
                latest_artboard_index = Some(index);
            }

            if self.import_status(file_index) != Some(RuntimeImportStatus::Imported) {
                continue;
            }

            let Some(object) = object.as_ref() else {
                continue;
            };
            let Some(definition) = definition_by_type_key(object.type_key) else {
                continue;
            };
            if !definition.is_a("DataBind") {
                continue;
            }

            let target = data_bind_targets[file_index];
            let owner =
                cpp_data_bind_artboard_owner(target, latest_artboard_index, &artboard_local_owners);
            if owner != Some(artboard_index) {
                continue;
            }

            let target_local_id = target
                .and_then(|target| artboard_local_owners[target.file_index])
                .and_then(|(owner, local_id)| (owner == artboard_index).then_some(local_id));

            data_binds.push(RuntimeDataBind {
                object,
                converter: self.resolved_data_converter_for_data_bind_object(object),
                target: target.map(|target| target.object),
                target_local_id,
            });
        }

        data_binds
    }

    fn cpp_artboard_skins(&self, artboard_index: usize) -> Vec<RuntimeSkin<'_>> {
        let Some(range) = self.cpp_artboard_range(artboard_index) else {
            return Vec::new();
        };
        let mut local_slots =
            runtime_artboard_local_slots(&self.objects, &self.import_statuses, range);
        validate_cpp_artboard_local_slots(&mut local_slots, &self.objects);

        local_slots
            .iter()
            .enumerate()
            .filter_map(|(local_id, slot)| {
                let object = slot.and_then(|file_index| self.objects[file_index].as_ref())?;
                if object.type_name != "Skin" {
                    return None;
                }

                let (skinnable_local_id, skinnable) = local_object_reference_with_local_index(
                    &local_slots,
                    &self.objects,
                    object.uint_property("parentId"),
                )
                .filter(|(_, parent)| runtime_object_is_cpp_skinnable(parent))
                .map(|(local, parent)| (Some(local), Some(parent)))
                .unwrap_or((None, None));

                Some(RuntimeSkin {
                    local_id,
                    object,
                    skinnable_local_id,
                    skinnable,
                    tendons: cpp_skin_tendons(local_id, &local_slots, &self.objects),
                })
            })
            .collect()
    }

    fn cpp_artboard_meshes(&self, artboard_index: usize) -> Vec<RuntimeMesh<'_>> {
        self.cpp_artboard_index(artboard_index)
            .map(|index| index.meshes())
            .unwrap_or_default()
    }

    fn cpp_artboard_paths(&self, artboard_index: usize) -> Vec<RuntimePath<'_>> {
        self.cpp_artboard_index(artboard_index)
            .map(|index| index.paths())
            .unwrap_or_default()
    }

    fn cpp_artboard_shapes(&self, artboard_index: usize) -> Vec<RuntimeShape<'_>> {
        self.cpp_artboard_index(artboard_index)
            .map(|index| index.shapes())
            .unwrap_or_default()
    }

    fn cpp_artboard_shape_paint_containers(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeShapePaintContainer<'_>> {
        self.cpp_artboard_index(artboard_index)
            .map(|index| index.shape_paint_containers())
            .unwrap_or_default()
    }

    fn cpp_artboard_n_slicer_details(
        &self,
        artboard_index: usize,
    ) -> Vec<RuntimeNSlicerDetails<'_>> {
        self.cpp_artboard_index(artboard_index)
            .map(|index| index.n_slicer_details())
            .unwrap_or_default()
    }

    fn cpp_data_bind_targets(&self) -> Vec<Option<CppDataBindTarget<'_>>> {
        let mut targets = vec![None; self.objects.len()];
        let mut last_bindable_object = None;

        for (file_index, object) in self.objects.iter().enumerate() {
            let Some(object) = object.as_ref() else {
                continue;
            };
            let Some(definition) = definition_by_type_key(object.type_key) else {
                continue;
            };

            if definition.is_a("DataBind") {
                targets[file_index] = last_bindable_object;
                continue;
            }

            last_bindable_object = Some(CppDataBindTarget { file_index, object });
            if self.import_status(file_index) != Some(RuntimeImportStatus::Imported) {
                last_bindable_object = None;
            }
        }

        targets
    }

    fn cpp_artboard_indices_by_file_index(&self) -> Vec<Option<usize>> {
        runtime_artboard_indices_by_file_index(&self.objects, &self.import_statuses)
    }

    fn cpp_artboard_local_owners(&self) -> Vec<Option<(usize, usize)>> {
        let mut owners = vec![None; self.objects.len()];
        for artboard_index in 0..self.artboards().len() {
            let Some(range) = self.cpp_artboard_range(artboard_index) else {
                continue;
            };
            let mut local_slots =
                runtime_artboard_local_slots(&self.objects, &self.import_statuses, range);
            validate_cpp_artboard_local_slots(&mut local_slots, &self.objects);
            for (local_id, file_index) in local_slots.into_iter().enumerate() {
                let Some(file_index) = file_index else {
                    continue;
                };
                if let Some(owner) = owners.get_mut(file_index) {
                    *owner = Some((artboard_index, local_id));
                }
            }
        }
        owners
    }

    fn validate_data_converter<'a>(
        &'a self,
        data_converter: &'a RuntimeObject,
    ) -> Option<&'a RuntimeObject> {
        let object_id = usize::try_from(data_converter.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }
        let definition = definition_by_type_key(data_converter.type_key)?;
        definition.is_a("DataConverter").then_some(data_converter)
    }

    fn validate_data_bind<'a>(&'a self, data_bind: &'a RuntimeObject) -> Option<&'a RuntimeObject> {
        let object_id = usize::try_from(data_bind.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }
        let definition = definition_by_type_key(data_bind.type_key)?;
        definition.is_a("DataBind").then_some(data_bind)
    }

    fn validate_transition_view_model_condition<'a>(
        &'a self,
        condition: &'a RuntimeObject,
    ) -> Option<&'a RuntimeObject> {
        let object_id = usize::try_from(condition.id).ok()?;
        if self.import_status(object_id) != Some(RuntimeImportStatus::Imported) {
            return None;
        }
        let definition = definition_by_type_key(condition.type_key)?;
        definition
            .is_a("TransitionViewModelCondition")
            .then_some(condition)
    }

    fn cpp_data_bind_target_for_object<'a>(
        &'a self,
        data_bind: &RuntimeObject,
    ) -> Option<&'a RuntimeObject> {
        let object_id = usize::try_from(data_bind.id).ok()?;
        self.cpp_data_bind_targets()
            .get(object_id)
            .and_then(|target| target.map(|target| target.object))
    }

    fn cpp_transition_view_model_condition_comparators<'a>(
        &'a self,
        condition: &RuntimeObject,
    ) -> RuntimeTransitionViewModelConditionComparators<'a> {
        importers::transition_viewmodel_condition_importer::comparators_for_condition(
            &self.objects,
            &self.import_statuses,
            condition,
        )
    }

    fn cpp_data_converter_output_type(
        &self,
        data_converter: &RuntimeObject,
        visiting: &mut Vec<u32>,
    ) -> Option<RuntimeDataType> {
        if visiting.contains(&data_converter.id) {
            return None;
        }
        visiting.push(data_converter.id);

        let output_type = if data_converter.type_name == "DataConverterGroup" {
            let Some(data_converter_index) = self
                .data_converters()
                .into_iter()
                .position(|candidate| candidate.id == data_converter.id)
            else {
                let _ = visiting.pop();
                return None;
            };

            let mut output_type = RuntimeDataType::None;
            for item in self
                .cpp_data_converter_group_items(data_converter_index)
                .into_iter()
                .rev()
            {
                let Some(converter) = item.converter else {
                    let _ = visiting.pop();
                    return None;
                };
                let Some(child_output_type) = self.cpp_data_converter_output_type(converter, visiting)
                else {
                    let _ = visiting.pop();
                    return None;
                };
                if child_output_type != RuntimeDataType::Input {
                    output_type = child_output_type;
                    break;
                }
            }
            output_type
        } else {
            let Some(direct) = cpp_data_converter_direct_output_type(data_converter) else {
                let _ = visiting.pop();
                return None;
            };
            direct
        };

        let _ = visiting.pop();
        Some(output_type)
    }
}

fn cpp_bindable_property_transfer_reached(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> bool {
    let has_bindable_importer = context.latest(ImportStackKey::BindableProperty);
    match definition.name {
        // Both owners transfer from BindableProperty before delegating to the
        // ListenerAction/TransitionComparator superclass that may reject a
        // missing parent (`listener_viewmodel_change.cpp:20-36`;
        // `transition_property_viewmodel_comparator.cpp:31-48`).
        "ListenerViewModelChange" | "TransitionPropertyViewModelComparator" => {
            has_bindable_importer
        }
        // These owners first require StateMachine, then transfer the property,
        // and only afterward delegate to their layer/blend superclass
        // (`blend_state_1d_viewmodel.cpp:18-36`;
        // `blend_animation_direct.cpp:24-65`).
        "BlendState1DViewModel" => {
            context.latest(ImportStackKey::StateMachine) && has_bindable_importer
        }
        "BlendAnimationDirect" if object.uint_property("blendSource") == Some(2) => {
            context.latest(ImportStackKey::StateMachine) && has_bindable_importer
        }
        _ => false,
    }
}

fn resolve_runtime_state_machine_transition_targets(
    state_machines: &mut [RuntimeStateMachine<'_>],
    layer_importer_resolve_boundaries: &[Vec<usize>],
) {
    for (state_machine_index, state_machine) in state_machines.iter_mut().enumerate() {
        for (layer_index, layer) in state_machine.layers.iter_mut().enumerate() {
            let importer_resolve_boundary = layer_importer_resolve_boundaries
                .get(state_machine_index)
                .and_then(|boundaries| boundaries.get(layer_index))
                .copied()
                .unwrap_or(0);
            let state_objects = layer
                .states
                .iter()
                .map(|state| state.object)
                .collect::<Vec<_>>();

            for state in &mut layer.states {
                for transition in &mut state.transitions {
                    // StateMachineLayerImporter resolves only the transitions
                    // present when it is replaced (or at EOF). A transition
                    // attached later through a stale LayerState importer is
                    // retained but never gets a second target-resolution pass.
                    let state_to_index = ((transition.object.id as usize)
                        < importer_resolve_boundary)
                        .then(|| {
                            usize::try_from(
                                transition
                                    .object
                                    .uint_property("stateToId")
                                    .unwrap_or(u64::MAX),
                            )
                            .ok()
                            .filter(|index| *index < state_objects.len())
                        })
                        .flatten();
                    transition.state_to_index = state_to_index;
                    transition.state_to = state_to_index.and_then(|index| state_objects[index]);
                }
            }
        }
    }
}

fn cpp_runtime_listener_action<'a>(
    object: &'a RuntimeObject,
    artboard_local_slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
    bindable_property: Option<&'a RuntimeObject>,
) -> RuntimeListenerAction<'a> {
    let (event_local_index, event) =
        cpp_resolved_action_event(object, artboard_local_slots, objects);
    RuntimeListenerAction {
        object,
        event_local_index,
        event,
        bindable_property,
    }
}

fn cpp_resolved_action_event<'a>(
    action: &RuntimeObject,
    artboard_local_slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
) -> (Option<usize>, Option<&'a RuntimeObject>) {
    if !matches!(
        action.type_name,
        "StateMachineFireEvent" | "ListenerFireEvent"
    ) {
        return (None, None);
    }

    let Some((local_index, event)) = local_object_reference_with_local_index(
        artboard_local_slots,
        objects,
        action.uint_property("eventId"),
    ) else {
        return (None, None);
    };

    let is_event =
        definition_by_type_key(event.type_key).is_some_and(|definition| definition.is_a("Event"));
    if is_event {
        (Some(local_index), Some(event))
    } else {
        (None, None)
    }
}

fn cpp_data_context_view_model_property<'a>(
    runtime_file: &'a RuntimeFile,
    view_models: &[RuntimeViewModel<'a>],
    view_model_instances: &[&RuntimeObject],
    path: &[u32],
) -> Option<&'a RuntimeObject> {
    if path.is_empty() {
        return None;
    }

    for view_model_instance in view_model_instances {
        let Some(mut instance) =
            cpp_view_model_instance_by_object(view_models, view_model_instance)
        else {
            continue;
        };
        if instance.object.uint_property("viewModelId") != Some(u64::from(path[0])) {
            continue;
        }
        if path.len() == 1 {
            return None;
        }

        let mut should_try_parent = false;
        for property_id in &path[1..path.len() - 1] {
            let Some(value) = cpp_view_model_instance_value_by_property_id(instance, *property_id)
            else {
                should_try_parent = true;
                break;
            };
            let Some(reference) =
                runtime_file.referenced_view_model_instance_for_value_object(value)
            else {
                should_try_parent = true;
                break;
            };
            let Some(referenced_instance) =
                cpp_view_model_instance_by_object(view_models, reference.object)
            else {
                should_try_parent = true;
                break;
            };
            instance = referenced_instance;
        }
        if should_try_parent {
            continue;
        }

        return cpp_view_model_instance_value_by_property_id(instance, *path.last()?);
    }

    None
}

fn cpp_data_context_relative_view_model_property<'a>(
    runtime_file: &'a RuntimeFile,
    view_models: &[RuntimeViewModel<'a>],
    manifest: &RuntimeManifest,
    view_model_instances: &[&RuntimeObject],
    path: &[u32],
) -> Option<&'a RuntimeObject> {
    if path.is_empty() {
        return None;
    }

    for view_model_instance in view_model_instances {
        let Some(mut instance) =
            cpp_view_model_instance_by_object(view_models, view_model_instance)
        else {
            continue;
        };

        if path.len() == 1 {
            if let Some(value) = cpp_view_model_instance_value_by_manifest_name(
                view_models,
                manifest,
                instance,
                path[0],
            ) {
                return Some(value);
            }
            continue;
        }

        let mut should_try_parent = false;
        for name_id in &path[..path.len() - 1] {
            let Some(value) = cpp_view_model_instance_value_by_manifest_name(
                view_models,
                manifest,
                instance,
                *name_id,
            ) else {
                should_try_parent = true;
                break;
            };
            let Some(reference) =
                runtime_file.referenced_view_model_instance_for_value_object(value)
            else {
                should_try_parent = true;
                break;
            };
            let Some(referenced_instance) =
                cpp_view_model_instance_by_object(view_models, reference.object)
            else {
                should_try_parent = true;
                break;
            };
            instance = referenced_instance;
        }
        if should_try_parent {
            continue;
        }

        if let Some(value) = cpp_view_model_instance_value_by_manifest_name(
            view_models,
            manifest,
            instance,
            *path.last()?,
        ) {
            return Some(value);
        }
    }

    None
}

fn cpp_data_context_view_model_instance<'a>(
    runtime_file: &'a RuntimeFile,
    view_models: &[RuntimeViewModel<'a>],
    view_model_instances: &[&RuntimeObject],
    path: &[u32],
) -> Option<RuntimeViewModelInstanceReference<'a>> {
    if path.is_empty() {
        return None;
    }

    for view_model_instance in view_model_instances {
        let Some(mut instance) =
            cpp_view_model_instance_by_object(view_models, view_model_instance)
        else {
            continue;
        };
        if instance.object.uint_property("viewModelId") != Some(u64::from(path[0])) {
            continue;
        }

        let mut should_try_parent = false;
        for property_id in &path[1..] {
            let Some(value) = cpp_view_model_instance_value_by_property_id(instance, *property_id)
            else {
                should_try_parent = true;
                break;
            };
            let Some(reference) =
                runtime_file.referenced_view_model_instance_for_value_object(value)
            else {
                should_try_parent = true;
                break;
            };
            let Some(referenced_instance) =
                cpp_view_model_instance_by_object(view_models, reference.object)
            else {
                should_try_parent = true;
                break;
            };
            instance = referenced_instance;
        }
        if should_try_parent {
            continue;
        }

        return cpp_view_model_instance_reference_by_object(view_models, instance.object);
    }

    None
}

fn cpp_data_context_relative_view_model_instance<'a>(
    runtime_file: &'a RuntimeFile,
    view_models: &[RuntimeViewModel<'a>],
    manifest: &RuntimeManifest,
    view_model_instances: &[&RuntimeObject],
    path: &[u32],
) -> Option<RuntimeViewModelInstanceReference<'a>> {
    if path.is_empty() {
        return None;
    }

    for view_model_instance in view_model_instances {
        let Some(mut instance) =
            cpp_view_model_instance_by_object(view_models, view_model_instance)
        else {
            continue;
        };

        let mut should_try_parent = false;
        for name_id in path {
            let Some(value) = cpp_view_model_instance_value_by_manifest_name(
                view_models,
                manifest,
                instance,
                *name_id,
            ) else {
                should_try_parent = true;
                break;
            };
            let Some(reference) =
                runtime_file.referenced_view_model_instance_for_value_object(value)
            else {
                should_try_parent = true;
                break;
            };
            let Some(referenced_instance) =
                cpp_view_model_instance_by_object(view_models, reference.object)
            else {
                should_try_parent = true;
                break;
            };
            instance = referenced_instance;
        }
        if should_try_parent {
            continue;
        }

        return cpp_view_model_instance_reference_by_object(view_models, instance.object);
    }

    None
}

fn cpp_view_model_instance_reference_by_object<'a>(
    view_models: &[RuntimeViewModel<'a>],
    object: &RuntimeObject,
) -> Option<RuntimeViewModelInstanceReference<'a>> {
    view_models
        .iter()
        .enumerate()
        .flat_map(|(view_model_index, view_model)| {
            view_model
                .instances
                .iter()
                .enumerate()
                .map(move |(instance_index, instance)| (view_model_index, instance_index, instance))
        })
        .find_map(|(view_model_index, instance_index, instance)| {
            (instance.object.id == object.id).then_some(RuntimeViewModelInstanceReference {
                view_model_index,
                instance_index,
                object: instance.object,
            })
        })
}

fn cpp_data_enum_resolved_value_bytes(value: &RuntimeObject) -> &[u8] {
    let resolved_value = value.string_property_bytes("value").unwrap_or_default();
    if resolved_value.is_empty() {
        return value.string_property_bytes("key").unwrap_or_default();
    }
    resolved_value
}

fn cpp_view_model_instance_by_object<'models, 'file>(
    view_models: &'models [RuntimeViewModel<'file>],
    object: &RuntimeObject,
) -> Option<&'models RuntimeViewModelInstance<'file>> {
    view_models
        .iter()
        .flat_map(|view_model| &view_model.instances)
        .find(|instance| instance.object.id == object.id)
}

fn cpp_view_model_instance_value_by_property_id<'models, 'file>(
    instance: &'models RuntimeViewModelInstance<'file>,
    property_id: u32,
) -> Option<&'file RuntimeObject> {
    instance
        .values
        .iter()
        .find(|value| {
            value.object.uint_property("viewModelPropertyId") == Some(u64::from(property_id))
        })
        .map(|value| value.object)
}

fn cpp_view_model_instance_value_by_manifest_name<'models, 'file>(
    view_models: &[RuntimeViewModel<'file>],
    manifest: &RuntimeManifest,
    instance: &'models RuntimeViewModelInstance<'file>,
    name_id: u32,
) -> Option<&'file RuntimeObject> {
    let name = manifest.resolve_name_bytes(name_id).unwrap_or_default();
    cpp_view_model_instance_value_by_name(view_models, instance, name)
}

fn cpp_view_model_instance_value_by_name<'models, 'file>(
    view_models: &[RuntimeViewModel<'file>],
    instance: &'models RuntimeViewModelInstance<'file>,
    name: &[u8],
) -> Option<&'file RuntimeObject> {
    let view_model_index = usize::try_from(instance.object.uint_property("viewModelId")?).ok()?;
    let view_model = view_models.get(view_model_index)?;
    instance
        .values
        .iter()
        .find(|value| {
            let Some(property_index) = value
                .object
                .uint_property("viewModelPropertyId")
                .and_then(|index| usize::try_from(index).ok())
            else {
                return false;
            };
            view_model
                .properties
                .get(property_index)
                .and_then(|property| property.string_property_bytes("name"))
                .unwrap_or_default()
                == name
        })
        .map(|value| value.object)
}

fn cpp_view_model_instance_value_symbol(
    view_model: &RuntimeViewModel<'_>,
    value: &RuntimeObject,
) -> Option<u8> {
    let property_index = value
        .uint_property("viewModelPropertyId")
        .and_then(|index| usize::try_from(index).ok())?;
    let property = view_model.properties.get(property_index)?;
    if property.type_name == "ViewModelPropertySymbolListIndex" {
        return Some(VIEW_MODEL_SYMBOL_ITEM_INDEX);
    }

    // `symbolTypeValue` is a ViewModel data-type discriminant whose domain is
    // the small RuntimeDataType enum (0..=13, plus 99/100) -- always <= 255. A
    // value that does not fit in u8 can only come from a malformed file, so we
    // treat it as "no symbol" (0) via u8::try_from rather than silently
    // truncating with `as u8`. For every in-domain value try_from is identical
    // to the old cast, so valid files are unaffected.
    let symbol = property
        .uint_property("symbolTypeValue")
        .and_then(|value| u8::try_from(value).ok())
        .unwrap_or(0);
    (symbol != 0).then_some(symbol)
}

fn cpp_owner_view_model_instance_indices(
    view_models: &[RuntimeViewModel<'_>],
    value: &RuntimeObject,
) -> Option<(usize, usize)> {
    view_models
        .iter()
        .enumerate()
        .flat_map(|(view_model_index, view_model)| {
            view_model
                .instances
                .iter()
                .enumerate()
                .map(move |(instance_index, instance)| (view_model_index, instance_index, instance))
        })
        .find_map(|(view_model_index, instance_index, instance)| {
            instance
                .values
                .iter()
                .any(|item| item.object.id == value.id)
                .then_some((view_model_index, instance_index))
        })
}

#[derive(Debug, Clone)]
pub struct RuntimeDataEnum<'a> {
    pub object: &'a RuntimeObject,
    pub values: Vec<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub enum RuntimeDataValue<'a> {
    None,
    Number(f32),
    String(&'a [u8]),
    Boolean(bool),
    Color(u32),
    Enum {
        value: u64,
        data_enum: Option<RuntimeDataEnum<'a>>,
    },
    Trigger(u64),
    List(Vec<&'a RuntimeObject>),
    SymbolListIndex(u64),
    AssetImage(u64),
    AssetFont(u64),
    AssetBlob(u64),
    Artboard(u64),
    ViewModel(Option<RuntimeViewModelInstanceReference<'a>>),
}

impl RuntimeDataValue<'_> {
    pub fn data_type(&self) -> RuntimeDataType {
        match self {
            Self::None => RuntimeDataType::None,
            Self::Number(_) => RuntimeDataType::Number,
            Self::String(_) => RuntimeDataType::String,
            Self::Boolean(_) => RuntimeDataType::Boolean,
            Self::Color(_) => RuntimeDataType::Color,
            Self::Enum { .. } => RuntimeDataType::EnumType,
            Self::Trigger(_) => RuntimeDataType::Trigger,
            Self::List(_) => RuntimeDataType::List,
            Self::SymbolListIndex(_) => RuntimeDataType::SymbolListIndex,
            Self::AssetImage(_) => RuntimeDataType::AssetImage,
            Self::AssetFont(_) => RuntimeDataType::AssetFont,
            Self::AssetBlob(_) => RuntimeDataType::AssetBlob,
            Self::Artboard(_) => RuntimeDataType::Artboard,
            Self::ViewModel(_) => RuntimeDataType::ViewModel,
        }
    }
}

#[derive(Debug, Clone)]
struct RuntimeViewModelPropertyEnumData<'a> {
    name: &'a [u8],
    values: Vec<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeViewModel<'a> {
    pub object: &'a RuntimeObject,
    pub properties: Vec<&'a RuntimeObject>,
    pub instances: Vec<RuntimeViewModelInstance<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeViewModelReference<'a> {
    pub view_model_index: usize,
    pub object: &'a RuntimeObject,
}

#[derive(Debug, Clone)]
pub struct RuntimeViewModelInstance<'a> {
    pub object: &'a RuntimeObject,
    pub values: Vec<RuntimeViewModelInstanceValue<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeViewModelInstanceValue<'a> {
    pub object: &'a RuntimeObject,
    pub list_items: Vec<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeViewModelInstanceReference<'a> {
    pub view_model_index: usize,
    pub instance_index: usize,
    pub object: &'a RuntimeObject,
}

#[derive(Debug, Clone)]
pub struct RuntimeArtboardListMapRule<'a> {
    pub object: &'a RuntimeObject,
    pub view_model_id: u64,
    pub artboard_id: u64,
}

#[derive(Debug, Clone)]
pub struct RuntimeArtboardListItemArtboard<'a> {
    pub view_model_index: usize,
    pub instance_index: usize,
    pub artboard_index: usize,
    pub object: &'a RuntimeObject,
}

#[derive(Debug, Clone)]
pub struct RuntimeLinearAnimation<'a> {
    pub object: &'a RuntimeObject,
    pub keyed_objects: Vec<RuntimeKeyedObject<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeStateMachine<'a> {
    pub object: &'a RuntimeObject,
    pub layers: Vec<RuntimeStateMachineLayer<'a>>,
    pub inputs: Vec<Option<&'a RuntimeObject>>,
    pub listeners: Vec<RuntimeStateMachineListener<'a>>,
    pub data_binds: Vec<&'a RuntimeObject>,
    pub scripted_objects: Vec<RuntimeScriptedObject<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeScriptedObject<'a> {
    pub object: &'a RuntimeObject,
    pub inputs: Vec<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeStateMachineLayer<'a> {
    pub object: &'a RuntimeObject,
    /// Whether the owning Artboard reached this layer during its one-time
    /// StateMachine dirty/clean lifecycle.
    pub lifecycle_applied: bool,
    pub state_count: usize,
    pub states: Vec<RuntimeLayerState<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeLayerState<'a> {
    pub object: Option<&'a RuntimeObject>,
    pub animation: Option<&'a RuntimeObject>,
    pub blend_animations: Vec<RuntimeBlendAnimation<'a>>,
    pub fire_actions: Vec<RuntimeStateMachineFireAction<'a>>,
    pub listener_actions: Vec<RuntimeListenerAction<'a>>,
    pub transitions: Vec<RuntimeStateTransition<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeStateMachineFireAction<'a> {
    pub object: &'a RuntimeObject,
    pub event_local_index: Option<usize>,
    pub event: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeListenerAction<'a> {
    pub object: &'a RuntimeObject,
    pub event_local_index: Option<usize>,
    pub event: Option<&'a RuntimeObject>,
    pub bindable_property: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeBlendAnimation<'a> {
    pub object: &'a RuntimeObject,
    pub animation_index: Option<usize>,
    pub animation: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeStateTransition<'a> {
    pub object: &'a RuntimeObject,
    pub state_to_index: Option<usize>,
    pub state_to: Option<&'a RuntimeObject>,
    pub interpolator: Option<&'a RuntimeObject>,
    pub exit_blend_animation_index: Option<usize>,
    pub exit_blend_animation: Option<&'a RuntimeObject>,
    pub exit_animation_index: Option<usize>,
    pub exit_animation: Option<&'a RuntimeObject>,
    pub fire_actions: Vec<RuntimeStateMachineFireAction<'a>>,
    pub listener_actions: Vec<RuntimeListenerAction<'a>>,
    pub conditions: Vec<&'a RuntimeObject>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RuntimeTransitionViewModelConditionComparators<'a> {
    pub left: Option<&'a RuntimeObject>,
    pub right: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeStateMachineListener<'a> {
    pub object: &'a RuntimeObject,
    pub actions: Vec<RuntimeListenerAction<'a>>,
    pub listener_input_types: Vec<&'a RuntimeObject>,
    /// Concrete KeyboardInput/GamepadInput/SemanticInput records retained by
    /// the corresponding C++ ListenerInputType importer. The outer vector is
    /// index-aligned with `listener_input_types`; each inner vector preserves
    /// file order.
    pub listener_input_type_inputs: Vec<Vec<&'a RuntimeObject>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeDataBind<'a> {
    pub object: &'a RuntimeObject,
    pub converter: Option<&'a RuntimeObject>,
    pub target: Option<&'a RuntimeObject>,
    pub target_local_id: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct RuntimeSkin<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub skinnable_local_id: Option<usize>,
    pub skinnable: Option<&'a RuntimeObject>,
    pub tendons: Vec<RuntimeTendon<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeTendon<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub bone_local_id: Option<usize>,
    pub bone: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeShape<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub paths: Vec<RuntimePath<'a>>,
    pub paints: Vec<RuntimeShapePaint<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeArtboardGeometry<'a> {
    pub meshes: Vec<RuntimeMesh<'a>>,
    pub paths: Vec<RuntimePath<'a>>,
    pub shapes: Vec<RuntimeShape<'a>>,
    pub shape_paint_containers: Vec<RuntimeShapePaintContainer<'a>>,
    pub n_slicer_details: Vec<RuntimeNSlicerDetails<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeShapePaintContainer<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub paints: Vec<RuntimeShapePaint<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeShapePaint<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub mutator_local_id: Option<usize>,
    pub mutator: Option<&'a RuntimeObject>,
    pub gradient_stops: Vec<RuntimeGradientStop<'a>>,
    pub feather_local_id: Option<usize>,
    pub feather: Option<&'a RuntimeObject>,
    pub effects: Vec<RuntimeStrokeEffect<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeGradientStop<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
}

#[derive(Debug, Clone)]
pub struct RuntimeStrokeEffect<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub target_group_effect_local_id: Option<usize>,
    pub target_group_effect: Option<&'a RuntimeObject>,
    pub group_effects: Vec<RuntimeStrokeEffect<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeNSlicerDetails<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub x_axes: Vec<RuntimeNSlicerAxis<'a>>,
    pub y_axes: Vec<RuntimeNSlicerAxis<'a>>,
    pub tile_modes: Vec<RuntimeNSlicerTileMode<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeNSlicerAxis<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
}

#[derive(Debug, Clone)]
pub struct RuntimeNSlicerTileMode<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub patch_index: u64,
    pub style: u64,
}

#[derive(Debug, Clone)]
pub struct RuntimeMesh<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub vertices: Vec<RuntimeMeshVertex<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeMeshVertex<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub weight_local_id: Option<usize>,
    pub weight: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimePath<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub vertices: Vec<RuntimePathVertex<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimePathVertex<'a> {
    pub local_id: usize,
    pub object: &'a RuntimeObject,
    pub weight_local_id: Option<usize>,
    pub weight: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone)]
pub struct RuntimeDataBindPath<'a> {
    pub object: Option<&'a RuntimeObject>,
    pub property_name: &'static str,
    pub is_relative: bool,
    pub path_ids: Vec<u32>,
    pub resolved_path_ids: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct RuntimeDataConverterGroupItem<'a> {
    pub object: &'a RuntimeObject,
    pub converter: Option<&'a RuntimeObject>,
}

#[derive(Debug, Clone, Copy)]
pub struct RuntimeFormulaOutputToken<'a> {
    pub object: &'a RuntimeObject,
    pub arguments_count: usize,
}

impl<'a> RuntimeFormulaOutputToken<'a> {
    fn new(object: &'a RuntimeObject, arguments_count: &BTreeMap<u32, usize>) -> Self {
        Self {
            object,
            arguments_count: arguments_count.get(&object.id).copied().unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeKeyedObject<'a> {
    pub object: &'a RuntimeObject,
    pub keyed_properties: Vec<RuntimeKeyedProperty<'a>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeKeyedProperty<'a> {
    pub object: &'a RuntimeObject,
    pub first_key_frame: Option<&'a RuntimeObject>,
    pub key_frames: Vec<RuntimeImportedKeyFrame<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct RuntimeImportedKeyFrame<'a> {
    pub object: &'a RuntimeObject,
    pub seconds: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RuntimeImportStatus {
    NullObject,
    Imported,
    Dropped { reason: RuntimeImportDropReason },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeImportDropReason {
    MissingObject,
    InvalidObject,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeHeader {
    pub major_version: u64,
    pub minor_version: u64,
    pub file_id: u64,
    pub property_field_ids: BTreeMap<u32, HeaderFieldKind>,
}

impl RuntimeHeader {
    fn read(
        reader: &mut BinaryReader<'_>,
        property_budget: &mut RuntimePropertyBudget,
    ) -> Result<Self> {
        let fingerprint = reader.read_bytes_exact(4)?;
        if fingerprint != b"RIVE" {
            bail!("bad Rive fingerprint");
        }

        let major_version = read_cpp_int_var_uint(reader, "major version")?;
        let minor_version = read_cpp_int_var_uint(reader, "minor version")?;
        let file_id = reader.read_var_uint()?;

        let mut property_keys = Vec::new();
        loop {
            let property_key = read_cpp_int_var_uint(reader, "property key")?;
            if property_key == 0 {
                break;
            }
            property_budget.reserve(1, "header property table entries")?;
            property_keys.push(property_key as u32);
        }

        let mut property_field_ids = BTreeMap::new();
        let mut current_int = 0;
        let mut current_bit = 8;

        for property_key in property_keys {
            if current_bit == 8 {
                current_int = reader.read_u32()?;
                current_bit = 0;
            }

            let field_id = ((current_int >> current_bit) & 3) as u8;
            property_field_ids.insert(property_key, HeaderFieldKind::from_header_id(field_id));
            current_bit += 2;
        }

        Ok(Self {
            major_version,
            minor_version,
            file_id,
            property_field_ids,
        })
    }

    fn field_for_property(&self, key: u16) -> Option<HeaderFieldKind> {
        self.property_field_ids.get(&u32::from(key)).copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HeaderFieldKind {
    Uint,
    StringOrBytes,
    Double,
    Color,
}

impl HeaderFieldKind {
    fn from_header_id(id: u8) -> Self {
        match id {
            0 => Self::Uint,
            1 => Self::StringOrBytes,
            2 => Self::Double,
            3 => Self::Color,
            _ => unreachable!("header field ids are packed into two bits"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeObject {
    pub id: u32,
    pub type_key: u16,
    pub type_name: &'static str,
    pub rust_variant: &'static str,
    pub properties: Vec<RuntimeProperty>,
    pub skipped_properties: Vec<SkippedProperty>,
}

impl RuntimeObject {
    pub fn property(&self, name: &str) -> Option<&RuntimeProperty> {
        self.properties
            .iter()
            .rev()
            .find(|property| property.name == name)
    }

    pub fn skipped_property(&self, name: &str) -> Option<&SkippedProperty> {
        self.skipped_properties
            .iter()
            .find(|property| property.name == Some(name))
    }

    pub fn string_property(&self, name: &str) -> Option<&str> {
        if let Some(property) = self.property(name) {
            return property.value.as_string();
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn string_property_bytes(&self, name: &str) -> Option<&[u8]> {
        if let Some(property) = self.property(name) {
            return property.value.as_string_bytes();
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::String(value) => Some(value.as_bytes()),
            _ => None,
        }
    }

    pub fn bytes_property(&self, name: &str) -> Option<&[u8]> {
        self.property(name)
            .and_then(|property| property.value.as_bytes())
    }

    pub fn id_list_property(&self, name: &str) -> Option<Vec<u32>> {
        let definition = definition_by_type_key(self.type_key)?;
        let property = property_by_name_in_hierarchy(definition, name)?;
        if property.declared_type != "List<Id>"
            || property.runtime_type != FieldKind::Bytes
            || !property.encoded
        {
            return None;
        }

        self.bytes_property(name).map(decode_cpp_u32_id_list)
    }

    pub fn data_bind_path_ids(&self) -> Option<Vec<u32>> {
        if self.type_name == "DataBindPath" {
            return self.data_bind_path_ids_property("path");
        }

        None
    }

    pub fn data_bind_path_ids_property(&self, name: &str) -> Option<Vec<u32>> {
        self.id_list_property(name)
    }

    pub fn mesh_triangle_indices(&self) -> Option<Vec<u16>> {
        if self.type_name != "Mesh" {
            return None;
        }

        self.bytes_property("triangleIndexBytes")
            .map(decode_cpp_mesh_triangle_indices)
    }

    pub fn uint_property(&self, name: &str) -> Option<u64> {
        if let Some(property) = self.property(name) {
            return property.value.as_uint();
        }

        if let Some(value) = self.bitmask_passthrough_value(name) {
            return Some(value);
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::Uint(value) => Some(value),
            _ => None,
        }
    }

    pub fn int_property(&self, name: &str) -> Option<i32> {
        if let Some(property) = self.property(name) {
            return property.value.as_int();
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::Int(value) => Some(value),
            _ => None,
        }
    }

    pub fn bool_property(&self, name: &str) -> Option<bool> {
        if let Some(property) = self.property(name) {
            return property.value.as_bool();
        }

        if let Some(value) = self.bitmask_passthrough_value(name) {
            return Some(value != 0);
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::Bool(value) => Some(value),
            _ => None,
        }
    }

    pub fn color_property(&self, name: &str) -> Option<u32> {
        if let Some(property) = self.property(name) {
            return property.value.as_color();
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::Color(value) => Some(value),
            _ => None,
        }
    }

    pub fn double_property(&self, name: &str) -> Option<f32> {
        if let Some(property) = self.property(name) {
            return property.value.as_double();
        }

        match self.stored_field_initializer(name)? {
            StoredFieldInitializer::Double(value) => Some(value),
            _ => None,
        }
    }

    fn stored_field_initializer(&self, name: &str) -> Option<StoredFieldInitializer> {
        // C++ Artboard::Artboard overrides the inherited LayoutComponent
        // default so artboards clip to their bounds unless serialized otherwise.
        if self.type_name == "Artboard" && name == "clip" {
            return Some(StoredFieldInitializer::Bool(true));
        }

        let definition = definition_by_type_key(self.type_key)?;
        let property = property_by_name_in_hierarchy(definition, name)?;
        (*property).stored_field_initializer()
    }

    fn bitmask_passthrough_value(&self, name: &str) -> Option<u64> {
        let definition = definition_by_type_key(self.type_key)?;
        let property = property_by_name_in_hierarchy(definition, name)?;
        let passthrough = property.bitmask_passthrough?;
        let target = self.uint_property(passthrough.target)?;
        let mask = 1u64
            .wrapping_shl(u32::from(passthrough.width))
            .wrapping_sub(1);
        Some(target.wrapping_shr(u32::from(passthrough.bit)) & mask)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeProperty {
    pub key: u16,
    pub name: &'static str,
    pub owner: &'static str,
    pub value: FieldValue,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkippedProperty {
    pub key: u16,
    pub name: Option<&'static str>,
    pub owner: Option<&'static str>,
    pub reason: SkipReason,
    pub field: Option<&'static str>,
    pub value: Option<FieldValue>,
    pub bitmask_passthrough: Option<SkippedBitmaskPassthrough>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SkippedBitmaskPassthrough {
    pub target: &'static str,
    pub bit: u8,
    pub width: u8,
}

impl From<BitmaskPassthrough> for SkippedBitmaskPassthrough {
    fn from(value: BitmaskPassthrough) -> Self {
        Self {
            target: value.target,
            bit: value.bit,
            width: value.width,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    UnknownObject,
    UnknownProperty,
    NonStoredProperty,
    PassthroughProperty,
    BitmaskPassthroughProperty,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum FieldValue {
    Bool(bool),
    Bytes(BytesValue),
    Callback,
    Color(u32),
    Double(f32),
    Int(i32),
    String(StringValue),
    Uint(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BytesValue {
    pub len: usize,
    pub preview_hex: String,
    pub raw: Vec<u8>,
}

impl BytesValue {
    pub fn new(raw: Vec<u8>) -> Self {
        Self {
            len: raw.len(),
            preview_hex: preview_hex(&raw),
            raw,
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.raw
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StringValue {
    pub value: Option<String>,
    pub raw: Vec<u8>,
}

impl StringValue {
    pub fn as_str(&self) -> Option<&str> {
        self.value.as_deref()
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.raw
    }
}

impl FieldValue {
    pub fn as_string(&self) -> Option<&str> {
        match self {
            Self::String(value) => value.as_str(),
            _ => None,
        }
    }

    pub fn as_string_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::String(value) => Some(value.as_bytes()),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(value) => Some(value.as_bytes()),
            _ => None,
        }
    }

    pub fn as_uint(&self) -> Option<u64> {
        match self {
            Self::Uint(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_color(&self) -> Option<u32> {
        match self {
            Self::Color(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_double(&self) -> Option<f32> {
        match self {
            Self::Double(value) => Some(*value),
            _ => None,
        }
    }
}

pub fn read_runtime_file(bytes: &[u8]) -> Result<RuntimeFile> {
    read_runtime_file_with_error_kind(bytes).map_err(Error::new)
}

/// Reads a runtime file with the FileAsset importers provided by a
/// scripting-enabled Rive build.
///
/// [`read_runtime_file`] deliberately remains the non-scripting C++
/// conformance profile. Callers that will execute scripts must opt into this
/// profile so adjacent `FileAssetContents` records are retained for
/// `ScriptAsset` and `ShaderAsset` records.
pub fn read_runtime_file_with_scripting(bytes: &[u8]) -> Result<RuntimeFile> {
    read_runtime_file_with_profile(bytes, true).map_err(Error::new)
}

/// Reads a runtime file with scripting-enabled FileAsset importers while
/// applying optional parser allocation limits.
///
/// The object limit is checked before decoding the first byte of object N+1.
/// The aggregate property limit is checked before decoding each serialized
/// property value and includes header property-table entries plus manifest
/// name, path-entry, and path-component declarations. It counts skipped,
/// unknown, duplicate, and ultimately-null object properties as decode work,
/// rather than counting only the properties retained in the final graph.
/// Passing `None` explicitly opts that dimension out of parser enforcement.
pub fn read_runtime_file_with_scripting_with_limits(
    bytes: &[u8],
    max_runtime_objects: Option<usize>,
    max_runtime_properties: Option<usize>,
) -> Result<RuntimeFile> {
    read_runtime_file_with_profile_and_limits(
        bytes,
        true,
        max_runtime_objects,
        max_runtime_properties,
    )
    .map_err(Error::new)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeReadErrorKind {
    UnsupportedVersion,
    Malformed,
}

#[derive(Debug, Clone)]
pub struct RuntimeReadError {
    kind: RuntimeReadErrorKind,
    message: String,
}

impl RuntimeReadError {
    pub fn kind(&self) -> RuntimeReadErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    fn unsupported_version(message: String) -> Self {
        Self {
            kind: RuntimeReadErrorKind::UnsupportedVersion,
            message,
        }
    }

    fn malformed(error: Error) -> Self {
        Self {
            kind: RuntimeReadErrorKind::Malformed,
            // Preserve the causal chain so parser-limit failures nested under
            // an object id remain diagnosable at the facade boundary.
            message: error.to_string(),
        }
    }
}

impl fmt::Display for RuntimeReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RuntimeReadError {}

pub fn read_runtime_file_with_error_kind(
    bytes: &[u8],
) -> std::result::Result<RuntimeFile, RuntimeReadError> {
    read_runtime_file_with_profile(bytes, false)
}

fn read_runtime_file_with_profile(
    bytes: &[u8],
    script_assets_create_importers: bool,
) -> std::result::Result<RuntimeFile, RuntimeReadError> {
    read_runtime_file_with_profile_and_limits(bytes, script_assets_create_importers, None, None)
}

#[derive(Debug, Default)]
struct RuntimePropertyBudget {
    maximum: Option<usize>,
    consumed: usize,
}

impl RuntimePropertyBudget {
    fn new(maximum: Option<usize>) -> Self {
        Self {
            maximum,
            consumed: 0,
        }
    }

    fn reserve(&mut self, additional: usize, label: &str) -> Result<()> {
        let consumed = self
            .consumed
            .checked_add(additional)
            .context("Rive runtime property budget arithmetic overflow")?;
        if let Some(maximum) = self.maximum
            && consumed > maximum
        {
            bail!(
                "Rive file contains more than {maximum} aggregate runtime properties and file-level entries while reading {label}"
            );
        }
        self.consumed = consumed;
        Ok(())
    }

    fn reserve_declared(&mut self, additional: u64, label: &str) -> Result<usize> {
        let additional = usize::try_from(additional)
            .with_context(|| format!("declared {label} count does not fit in usize"))?;
        self.reserve(additional, label)?;
        Ok(additional)
    }
}

fn read_runtime_file_with_profile_and_limits(
    bytes: &[u8],
    script_assets_create_importers: bool,
    max_runtime_objects: Option<usize>,
    max_runtime_properties: Option<usize>,
) -> std::result::Result<RuntimeFile, RuntimeReadError> {
    let mut reader = BinaryReader::new(bytes);
    let mut property_budget = RuntimePropertyBudget::new(max_runtime_properties);
    let header = RuntimeHeader::read(&mut reader, &mut property_budget)
        .map_err(RuntimeReadError::malformed)?;

    if header.major_version != SUPPORTED_MAJOR_VERSION {
        return Err(RuntimeReadError::unsupported_version(format!(
            "unsupported major version {}.{}; expected {}.{}",
            header.major_version,
            header.minor_version,
            SUPPORTED_MAJOR_VERSION,
            SUPPORTED_MINOR_VERSION
        )));
    }

    let mut objects = Vec::new();
    while !reader.reached_end() {
        if let Some(maximum) = max_runtime_objects
            && objects.len() >= maximum
        {
            return Err(RuntimeReadError::malformed(Error::msg(format!(
                "Rive file contains more than {maximum} runtime objects"
            ))));
        }
        let id = u32::try_from(objects.len())
            .context("runtime object id does not fit in u32")
            .map_err(RuntimeReadError::malformed)?;
        let object = read_runtime_object(&mut reader, &header, id, &mut property_budget)
            .with_context(|| format!("reading object {id}"))
            .map_err(RuntimeReadError::malformed)?;
        objects.push(object);
    }

    let file =
        finalize_runtime_file_with_script_assets(header, objects, script_assets_create_importers)
            .map_err(RuntimeReadError::malformed)?;
    validate_cpp_manifest_assets_with_budget(
        &file,
        script_assets_create_importers,
        &mut property_budget,
    )
    .map_err(RuntimeReadError::malformed)?;
    Ok(file)
}

#[cfg(any(test, feature = "test-support"))]
fn fixture_record_to_runtime_object(
    id: usize,
    record: FixtureRecord,
    property_field_ids: &mut BTreeMap<u32, HeaderFieldKind>,
) -> Result<RuntimeObject> {
    let definition = definition_by_type_key(record.type_key)
        .with_context(|| format!("unknown fixture object type key {}", record.type_key))?;
    if definition.abstract_ {
        bail!(
            "fixture object type key {} ({}) is abstract",
            record.type_key,
            definition.name
        );
    }

    let object_id = u32::try_from(id).context("fixture object id does not fit in u32")?;
    #[cfg(any(test, feature = "test-support"))]
    let mut seen_property_keys = std::collections::BTreeSet::new();
    let mut properties = Vec::with_capacity(record.properties.len());
    let mut authored_properties = record.properties;
    authored_properties.sort_by_key(|property| property.key);
    for authored_property in authored_properties {
        if !seen_property_keys.insert(authored_property.key) {
            bail!(
                "duplicate fixture property key {} on object {} ({})",
                authored_property.key,
                object_id,
                definition.name
            );
        }

        let (owner, property) =
            property_by_primary_key_in_hierarchy(definition, authored_property.key).with_context(
                || {
                    format!(
                        "fixture property key {} is not allowed on object {} ({})",
                        authored_property.key, object_id, definition.name
                    )
                },
            )?;
        if !property.deserializes {
            bail!(
                "fixture property key {} on object {} ({}) is not deserializable",
                authored_property.key,
                object_id,
                definition.name
            );
        }
        if !authored_property
            .value
            .matches_field_kind(property.runtime_type)
        {
            bail!(
                "fixture property key {} on object {} ({}) expects {:?}, got {}",
                authored_property.key,
                object_id,
                definition.name,
                property.runtime_type,
                authored_property.value.kind_name()
            );
        }
        if let FixtureValue::Uint(value) = &authored_property.value
            && u32::try_from(*value).is_err()
        {
            bail!(
                "fixture property key {} on object {} ({}) uint value {} does not fit in C++ unsigned int",
                authored_property.key,
                object_id,
                definition.name,
                value
            );
        }

        if let Some(header_kind) = header_field_kind_for_property(authored_property.key, property)?
        {
            let property_key = u32::from(authored_property.key);
            if let Some(existing) = property_field_ids.insert(property_key, header_kind)
                && existing != header_kind
            {
                bail!(
                    "fixture property key {} has conflicting runtime field kinds",
                    authored_property.key
                );
            }
        }

        let mut value = authored_property.value.into_field_value();
        if let FieldValue::Uint(uint) = &mut value {
            match property.uint_storage() {
                Some(UintStorage::Uint8) => *uint = u64::from(*uint as u8),
                Some(UintStorage::Uint16) => *uint = u64::from(*uint as u16),
                _ => {}
            }
        }

        properties.push(RuntimeProperty {
            key: authored_property.key,
            name: property.name,
            owner,
            value,
        });
    }

    Ok(RuntimeObject {
        id: object_id,
        type_key: record.type_key,
        type_name: definition.name,
        rust_variant: definition.rust_variant,
        properties,
        skipped_properties: Vec::new(),
    })
}

#[cfg(any(test, feature = "test-support"))]
impl FixtureValue {
    fn matches_field_kind(&self, kind: FieldKind) -> bool {
        matches!(
            (self, kind),
            (Self::Bool(_), FieldKind::Bool)
                | (Self::Bytes(_), FieldKind::Bytes)
                | (Self::Color(_), FieldKind::Color)
                | (Self::Double(_), FieldKind::Double)
                | (Self::Int(_), FieldKind::Int)
                | (Self::String(_), FieldKind::String)
                | (Self::Uint(_), FieldKind::Uint)
        )
    }

    fn kind_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Bytes(_) => "bytes",
            Self::Color(_) => "color",
            Self::Double(_) => "double",
            Self::Int(_) => "int",
            Self::String(_) => "string",
            Self::Uint(_) => "uint",
        }
    }

    fn into_field_value(self) -> FieldValue {
        match self {
            Self::Bool(value) => FieldValue::Bool(value),
            Self::Bytes(value) => FieldValue::Bytes(BytesValue::new(value)),
            Self::Color(value) => FieldValue::Color(value),
            Self::Double(value) => FieldValue::Double(value),
            Self::Int(value) => FieldValue::Int(value),
            Self::String(value) => {
                let raw = value.as_bytes().to_vec();
                FieldValue::String(StringValue {
                    value: Some(value),
                    raw,
                })
            }
            Self::Uint(value) => FieldValue::Uint(value),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn header_field_kind_for_property(
    key: u16,
    property: &Property,
) -> Result<Option<HeaderFieldKind>> {
    let Some(core_kind) = core_registry_field_kind_by_property_key(key) else {
        return Ok(None);
    };

    let header_kind = match (property.runtime_type, core_kind) {
        (FieldKind::Uint, CoreRegistryFieldKind::Uint) => Some(HeaderFieldKind::Uint),
        (FieldKind::Int, CoreRegistryFieldKind::Int) => Some(HeaderFieldKind::Uint),
        (FieldKind::String, CoreRegistryFieldKind::StringOrBytes) => {
            Some(HeaderFieldKind::StringOrBytes)
        }
        (FieldKind::Double, CoreRegistryFieldKind::Double) => Some(HeaderFieldKind::Double),
        (FieldKind::Color, CoreRegistryFieldKind::Color) => Some(HeaderFieldKind::Color),
        (FieldKind::Bytes, CoreRegistryFieldKind::StringOrBytes)
        | (FieldKind::Bool, CoreRegistryFieldKind::Bool) => None,
        (runtime_kind, registry_kind) => {
            bail!(
                "fixture property key {key} has conflicting schema field kind {runtime_kind:?} and core-registry field kind {registry_kind:?}"
            )
        }
    };
    Ok(header_kind)
}

fn finalize_runtime_file_with_script_assets(
    header: RuntimeHeader,
    mut objects: Vec<Option<RuntimeObject>>,
    script_assets_create_importers: bool,
) -> Result<RuntimeFile> {
    let import_statuses = compute_import_statuses(&objects, script_assets_create_importers);
    validate_cpp_import_resolution(&objects, &import_statuses)?;
    apply_cpp_import_mutations(&mut objects, &import_statuses);
    let file_asset_object_ids = imported_file_asset_object_ids(&objects, &import_statuses);

    Ok(RuntimeFile {
        header,
        objects,
        import_statuses,
        file_asset_object_ids,
    })
}

fn imported_file_asset_object_ids(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) -> Vec<usize> {
    objects
        .iter()
        .enumerate()
        .filter_map(|(index, object)| {
            (import_statuses.get(index) == Some(&RuntimeImportStatus::Imported))
                .then(|| object.as_ref())
                .flatten()
                .filter(|object| cpp_file_assets_contains(object))
                .map(|_| index)
        })
        .collect()
}

#[cfg(any(test, feature = "test-support"))]
fn validate_fixture_import_statuses(file: &RuntimeFile) -> Result<()> {
    for (id, (object, status)) in file
        .objects
        .iter()
        .zip(file.import_statuses.iter())
        .enumerate()
    {
        match status {
            RuntimeImportStatus::Imported => {}
            RuntimeImportStatus::NullObject => {
                bail!("fixture object {id} would import as a null object")
            }
            RuntimeImportStatus::Dropped { reason } => {
                let type_name = object
                    .as_ref()
                    .map(|object| object.type_name)
                    .unwrap_or("unknown");
                bail!(
                    "fixture object {id} ({type_name}) would be dropped during import: {reason:?}"
                );
            }
        }
    }

    if file.objects.len() != file.import_statuses.len() {
        bail!("fixture object/import-status counts do not match");
    }

    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn validate_fixture_artboard_local_objects(file: &RuntimeFile) -> Result<()> {
    for range in runtime_artboard_ranges(&file.objects, &file.import_statuses) {
        let original_slots =
            runtime_artboard_local_slots(&file.objects, &file.import_statuses, range);
        let mut validated_slots = original_slots.clone();
        validate_cpp_artboard_local_slots(&mut validated_slots, &file.objects);

        for (local_id, (original, validated)) in original_slots
            .iter()
            .zip(validated_slots.iter())
            .enumerate()
        {
            let Some(file_id) = *original else {
                continue;
            };
            if validated.is_some() {
                continue;
            }

            let type_name = file
                .object(file_id)
                .map(|object| object.type_name)
                .unwrap_or("unknown");
            bail!(
                "fixture object {file_id} ({type_name}) is an invalid artboard-local object at local id {local_id}"
            );
        }
    }

    Ok(())
}

fn file_asset_creates_importer(type_name: &str, script_assets_create_importers: bool) -> bool {
    matches!(
        type_name,
        "VideoAsset"
            | "Model3dAsset"
            | "ImageAsset"
            | "FontAsset"
            | "AudioAsset"
            | "BlobAsset"
            | "ManifestAsset"
    ) || (script_assets_create_importers
        && matches!(
            type_name,
            "ScriptAsset" | "ShaderAsset" | "ScriptModuleAsset"
        ))
}

mod importers;

use importers::artboard_importer::validate_cpp_import_resolution;
use importers::{
    CppDataBindTarget, ImportContext, ImportStackKey, NullObjectConsumer, StateMachineInputKind,
    compute_import_statuses, replay_import_stack_make_latest,
};

fn cpp_data_bind_is_name_based(object: &RuntimeObject) -> bool {
    const DATA_BIND_NAME_BASED_FLAG: u64 = 1 << 4;

    object
        .uint_property("flags")
        .is_some_and(|flags| flags & DATA_BIND_NAME_BASED_FLAG != 0)
}

fn cpp_data_bind_binds_once(object: &RuntimeObject) -> bool {
    const DATA_BIND_ONCE_FLAG: u64 = 1 << 2;

    object
        .uint_property("flags")
        .is_some_and(|flags| flags & DATA_BIND_ONCE_FLAG != 0)
}

fn cpp_data_bind_is_main_to_source(object: &RuntimeObject) -> bool {
    const DATA_BIND_TO_SOURCE_FLAG: u64 = 1 << 0;

    object
        .uint_property("flags")
        .is_some_and(|flags| flags & DATA_BIND_TO_SOURCE_FLAG != 0)
}

fn cpp_data_bind_source_to_target_runs_first(object: &RuntimeObject) -> bool {
    const DATA_BIND_SOURCE_TO_TARGET_RUNS_FIRST_FLAG: u64 = 1 << 3;

    object
        .uint_property("flags")
        .is_some_and(|flags| flags & DATA_BIND_SOURCE_TO_TARGET_RUNS_FIRST_FLAG != 0)
}

fn cpp_data_bind_reconcile_dirt(data_bind: &RuntimeObject) -> RuntimeComponentDirt {
    let mut dirt = RuntimeComponentDirt::NONE;
    if cpp_data_bind_to_target(data_bind) {
        dirt |= RuntimeComponentDirt::BINDINGS;
    }
    if cpp_data_bind_to_source(data_bind) {
        dirt |= RuntimeComponentDirt::BINDINGS_TARGET;
    }
    dirt
}

fn cpp_data_bind_to_source(object: &RuntimeObject) -> bool {
    const DATA_BIND_TO_SOURCE_FLAG: u64 = 1 << 0;
    const DATA_BIND_TWO_WAY_FLAG: u64 = 1 << 1;

    object.uint_property("flags").unwrap_or(0) & (DATA_BIND_TO_SOURCE_FLAG | DATA_BIND_TWO_WAY_FLAG)
        != 0
}

fn cpp_data_bind_to_target(object: &RuntimeObject) -> bool {
    const DATA_BIND_TO_SOURCE_FLAG: u64 = 1 << 0;
    const DATA_BIND_TWO_WAY_FLAG: u64 = 1 << 1;

    let flags = object.uint_property("flags").unwrap_or(0);
    flags & DATA_BIND_TWO_WAY_FLAG != 0 || flags & DATA_BIND_TO_SOURCE_FLAG == 0
}

fn cpp_data_bind_can_skip(
    data_bind: &RuntimeObject,
    target: Option<&RuntimeObject>,
    target_is_collapsed: bool,
) -> bool {
    let Some(target) = target else {
        return false;
    };
    let Some(target_definition) = definition_by_type_key(target.type_key) else {
        return false;
    };
    let display_value_property_key = cpp_property_key("LayoutComponentStyle", "displayValue");

    target_definition.is_a("Component")
        && target_is_collapsed
        && data_bind.uint_property("propertyKey").unwrap_or(0) != display_value_property_key
}

fn cpp_data_bind_collapse_effect(
    data_bind: &RuntimeObject,
    target_supports_push: bool,
    is_collapsed: bool,
    requested_is_collapsed: bool,
    has_dirt: bool,
    has_container: bool,
) -> RuntimeDataBindCollapseEffect {
    let display_value_property_key = cpp_property_key("LayoutComponentStyle", "displayValue");
    if is_collapsed == requested_is_collapsed
        || data_bind.uint_property("propertyKey").unwrap_or(0) == display_value_property_key
        || !target_supports_push
    {
        return RuntimeDataBindCollapseEffect {
            is_collapsed,
            changed: false,
            requests_dirty_update: false,
        };
    }

    RuntimeDataBindCollapseEffect {
        is_collapsed: requested_is_collapsed,
        changed: true,
        requests_dirty_update: !requested_is_collapsed && has_dirt && has_container,
    }
}

fn cpp_data_bind_add_dirt_effect(
    current_dirt: RuntimeComponentDirt,
    current_target_origin: bool,
    added_dirt: RuntimeComponentDirt,
    source_to_target_runs_first: bool,
    suppress_dirt: bool,
    is_collapsed: bool,
    has_context_value: bool,
    has_container: bool,
) -> RuntimeDataBindAddDirtEffect {
    if suppress_dirt || current_dirt.contains(added_dirt) {
        return RuntimeDataBindAddDirtEffect {
            dirt: current_dirt,
            target_origin: current_target_origin,
            changed: false,
            invalidates_context_value: false,
            requests_dirty_update: false,
        };
    }

    let added_source_dirt = added_dirt.contains(RuntimeComponentDirt::BINDINGS);
    let added_target_dirt = added_dirt.contains(RuntimeComponentDirt::BINDINGS_TARGET);
    let target_origin = match (added_source_dirt, added_target_dirt) {
        (true, true) => !source_to_target_runs_first,
        (false, true) => true,
        (true, false) => false,
        (false, false) => current_target_origin,
    };
    let dirt = current_dirt | added_dirt;
    RuntimeDataBindAddDirtEffect {
        dirt,
        target_origin,
        changed: true,
        invalidates_context_value: dirt.contains(RuntimeComponentDirt::DEPENDENTS)
            && has_context_value,
        requests_dirty_update: has_container && !is_collapsed,
    }
}

fn cpp_data_bind_add_effect(
    data_bind: &RuntimeObject,
    target_supports_push: bool,
    is_data_bind_context: bool,
    is_processing: bool,
    has_data_context: bool,
) -> RuntimeDataBindAddEffect {
    if is_processing {
        return RuntimeDataBindAddEffect {
            queues_pending_addition: true,
            appends_to_data_binds: false,
            appends_to_persisting_list: false,
            sets_persisting_list_flag: false,
            sets_container: false,
            binds_from_data_context: false,
            runs_initial_update: false,
            initial_update_applies_target_to_source: false,
        };
    }

    let uses_persisting_list = cpp_data_bind_to_source(data_bind) && !target_supports_push;
    let binds_from_data_context = has_data_context && is_data_bind_context;
    RuntimeDataBindAddEffect {
        queues_pending_addition: false,
        appends_to_data_binds: true,
        appends_to_persisting_list: uses_persisting_list,
        sets_persisting_list_flag: uses_persisting_list,
        sets_container: true,
        binds_from_data_context,
        runs_initial_update: binds_from_data_context,
        initial_update_applies_target_to_source: binds_from_data_context,
    }
}

fn cpp_data_bind_source_effect(data_bind: &RuntimeObject) -> RuntimeDataBindSourceEffect {
    RuntimeDataBindSourceEffect {
        adds_source_dependent: !cpp_data_bind_binds_once(data_bind),
        sets_source: true,
    }
}

fn cpp_data_bind_clear_source_effect(
    data_bind: &RuntimeObject,
    has_source: bool,
) -> RuntimeDataBindClearSourceEffect {
    RuntimeDataBindClearSourceEffect {
        removes_source_dependent: has_source && !cpp_data_bind_binds_once(data_bind),
        clears_source: has_source,
    }
}

fn cpp_data_bind_effective_output_type(
    converter_output_type: Option<RuntimeDataType>,
    source_data_type: RuntimeDataType,
) -> RuntimeDataType {
    if let Some(converter_output_type) = converter_output_type {
        if converter_output_type != RuntimeDataType::Input
            && converter_output_type != RuntimeDataType::None
        {
            return converter_output_type;
        }
    }
    source_data_type
}

fn cpp_data_bind_context_value_type(output_type: RuntimeDataType) -> Option<RuntimeDataType> {
    match output_type {
        RuntimeDataType::Number
        | RuntimeDataType::String
        | RuntimeDataType::Boolean
        | RuntimeDataType::Color
        | RuntimeDataType::EnumType
        | RuntimeDataType::List
        | RuntimeDataType::Trigger
        | RuntimeDataType::SymbolListIndex
        | RuntimeDataType::AssetImage
        | RuntimeDataType::AssetFont
        | RuntimeDataType::AssetBlob
        | RuntimeDataType::Artboard
        | RuntimeDataType::ViewModel
        | RuntimeDataType::Any => Some(output_type),
        RuntimeDataType::None | RuntimeDataType::Integer | RuntimeDataType::Input => None,
    }
}

fn cpp_data_bind_bind_effect(
    data_bind: &RuntimeObject,
    has_converter: bool,
    converter_output_type: Option<RuntimeDataType>,
    source_data_type: RuntimeDataType,
    has_target: bool,
    is_observing: bool,
    has_context_value: bool,
    current_dirt: RuntimeComponentDirt,
    current_target_origin: bool,
    is_collapsed: bool,
    has_container: bool,
    target_supports_push: bool,
) -> RuntimeDataBindBindEffect {
    let context_value_type = cpp_data_bind_context_value_type(cpp_data_bind_effective_output_type(
        converter_output_type,
        source_data_type,
    ));
    let removes_existing_target_observer = is_observing && has_target;
    let adds_target_observer =
        cpp_data_bind_to_source(data_bind) && has_target && target_supports_push;
    RuntimeDataBindBindEffect {
        clears_existing_context_value: has_context_value,
        context_value_type,
        resets_converter: has_converter,
        removes_existing_target_observer,
        adds_target_observer,
        observing_after: if adds_target_observer {
            true
        } else if removes_existing_target_observer {
            false
        } else {
            is_observing
        },
        add_dirt_effect: cpp_data_bind_add_dirt_effect(
            current_dirt,
            current_target_origin,
            cpp_data_bind_reconcile_dirt(data_bind),
            cpp_data_bind_source_to_target_runs_first(data_bind),
            false,
            is_collapsed,
            context_value_type.is_some(),
            has_container,
        ),
    }
}

fn cpp_data_bind_target_effect(
    data_bind: &RuntimeObject,
    current_target_is_same: bool,
    has_current_target: bool,
    has_new_target: bool,
    is_observing: bool,
    new_target_supports_push: bool,
) -> RuntimeDataBindTargetEffect {
    if current_target_is_same {
        return RuntimeDataBindTargetEffect {
            unchanged: true,
            removes_existing_target_observer: false,
            sets_target: false,
            adds_target_observer: false,
            observing_after: is_observing,
        };
    }

    let removes_existing_target_observer = is_observing && has_current_target;
    let adds_target_observer =
        cpp_data_bind_to_source(data_bind) && has_new_target && new_target_supports_push;
    RuntimeDataBindTargetEffect {
        unchanged: false,
        removes_existing_target_observer,
        sets_target: true,
        adds_target_observer,
        observing_after: if adds_target_observer {
            true
        } else if removes_existing_target_observer {
            false
        } else {
            is_observing
        },
    }
}

fn cpp_data_bind_unbind_effect(
    data_bind: &RuntimeObject,
    has_converter: bool,
    has_source: bool,
    has_target: bool,
    is_observing: bool,
    has_context_value: bool,
) -> RuntimeDataBindUnbindEffect {
    let removes_target_observer = is_observing && has_target;
    RuntimeDataBindUnbindEffect {
        clear_source_effect: cpp_data_bind_clear_source_effect(data_bind, has_source),
        removes_target_observer,
        observing_after: if removes_target_observer {
            false
        } else {
            is_observing
        },
        unbinds_converter: has_converter,
        clears_context_value: has_context_value,
    }
}

fn cpp_data_bind_initialize_effect(
    data_bind: &RuntimeObject,
    target: Option<&RuntimeObject>,
    target_supports_push: bool,
    already_collapsable: bool,
    is_collapsed: bool,
    target_is_collapsed: bool,
    has_dirt: bool,
    has_container: bool,
) -> RuntimeDataBindInitializeEffect {
    let target_is_component = target.is_some_and(|target| {
        definition_by_type_key(target.type_key)
            .is_some_and(|definition| definition.is_a("Component"))
    });
    let adds_component_collapsable = target_is_component && !already_collapsable;
    RuntimeDataBindInitializeEffect {
        target_is_component,
        adds_component_collapsable,
        runs_collapse: adds_component_collapsable,
        collapse_effect: adds_component_collapsable.then(|| {
            cpp_data_bind_collapse_effect(
                data_bind,
                target_supports_push,
                is_collapsed,
                target_is_collapsed,
                has_dirt,
                has_container,
            )
        }),
    }
}

fn cpp_data_bind_relink_effect(
    is_data_bind_context: bool,
    has_container: bool,
    has_data_context: bool,
) -> RuntimeDataBindRelinkEffect {
    RuntimeDataBindRelinkEffect {
        calls_container_rebuild: has_container,
        rebuild_binds_from_context: has_container && is_data_bind_context,
        rebuild_has_data_context: has_container && is_data_bind_context && has_data_context,
    }
}

#[allow(clippy::too_many_arguments)]
fn cpp_data_bind_context_bind_effect(
    data_bind: &RuntimeObject,
    has_converter: bool,
    converter_output_type: Option<RuntimeDataType>,
    source_path_ids: &[u32],
    resolved_source_path_ids: &[u32],
    source_path_is_resolved: bool,
    has_data_context: bool,
    lookup_has_source: bool,
    source_matches_lookup: bool,
    has_source: bool,
    source_data_type: RuntimeDataType,
    has_target: bool,
    is_observing: bool,
    has_context_value: bool,
    current_dirt: RuntimeComponentDirt,
    current_target_origin: bool,
    is_collapsed: bool,
    has_container: bool,
    target_supports_push: bool,
) -> RuntimeDataBindContextBindEffect {
    let is_name_based = cpp_data_bind_is_name_based(data_bind);
    let resolves_path = has_data_context && is_name_based && !source_path_is_resolved;
    let uses_relative_view_model_property_lookup = has_data_context && is_name_based;
    let uses_view_model_property_lookup = has_data_context && !is_name_based;

    let mut effect = RuntimeDataBindContextBindEffect {
        branch: RuntimeDataBindContextBindBranch::NoDataContext,
        resolves_path,
        marks_path_resolved: resolves_path,
        updates_source_path_ids: resolves_path && source_path_ids != resolved_source_path_ids,
        uses_relative_view_model_property_lookup,
        uses_view_model_property_lookup,
        clear_source_effect: None,
        source_effect: None,
        bind_effect: None,
        unbind_effect: None,
        add_dirt_effect: None,
        binds_converter_from_context: has_data_context && has_converter,
    };

    if !has_data_context {
        return effect;
    }

    let source_is_unchanged = has_source && lookup_has_source && source_matches_lookup;
    if source_is_unchanged {
        effect.branch = RuntimeDataBindContextBindBranch::AddDirtExistingSource;
        effect.add_dirt_effect = Some(cpp_data_bind_add_dirt_effect(
            current_dirt,
            current_target_origin,
            cpp_data_bind_reconcile_dirt(data_bind),
            cpp_data_bind_source_to_target_runs_first(data_bind),
            false,
            is_collapsed,
            has_context_value,
            has_container,
        ));
        return effect;
    }

    if lookup_has_source {
        effect.branch = RuntimeDataBindContextBindBranch::BindSource;
        effect.clear_source_effect = Some(cpp_data_bind_clear_source_effect(data_bind, has_source));
        effect.source_effect = Some(cpp_data_bind_source_effect(data_bind));
        effect.bind_effect = Some(cpp_data_bind_bind_effect(
            data_bind,
            has_converter,
            converter_output_type,
            source_data_type,
            has_target,
            is_observing,
            has_context_value,
            current_dirt,
            current_target_origin,
            is_collapsed,
            has_container,
            target_supports_push,
        ));
    } else {
        effect.branch = RuntimeDataBindContextBindBranch::UnbindMissingSource;
        effect.unbind_effect = Some(cpp_data_bind_unbind_effect(
            data_bind,
            has_converter,
            has_source,
            has_target,
            is_observing,
            has_context_value,
        ));
    }

    effect
}

fn cpp_data_bind_update_effect(
    data_bind: &RuntimeObject,
    has_converter: bool,
    dirt: RuntimeComponentDirt,
    apply_target_to_source: bool,
    in_persisting_list: bool,
    has_source: bool,
    has_context_value: bool,
    has_target: bool,
) -> RuntimeDataBindUpdateEffect {
    let calls_update_dependents = dirt.contains(RuntimeComponentDirt::DEPENDENTS);
    let wants_target_to_source = apply_target_to_source
        && (in_persisting_list || dirt.contains(RuntimeComponentDirt::BINDINGS_TARGET));
    let can_apply_target_to_source = wants_target_to_source
        && cpp_data_bind_to_source(data_bind)
        && has_target
        && has_context_value;
    let applies_target_to_source_before_update =
        can_apply_target_to_source && !cpp_data_bind_source_to_target_runs_first(data_bind);
    let applies_target_to_source_after_update =
        can_apply_target_to_source && cpp_data_bind_source_to_target_runs_first(data_bind);
    let clears_dirt = !dirt.is_empty();
    let applies_source_to_target = clears_dirt
        && dirt.contains(RuntimeComponentDirt::BINDINGS)
        && has_source
        && has_context_value
        && cpp_data_bind_to_target(data_bind);

    RuntimeDataBindUpdateEffect {
        calls_update_dependents,
        updates_converter_dependents: calls_update_dependents && has_converter,
        applies_target_to_source_before_update,
        clears_dirt,
        applies_source_to_target,
        source_to_target_is_main_direction: applies_source_to_target
            && !cpp_data_bind_is_main_to_source(data_bind),
        suppresses_dirt_while_applying_source_to_target: applies_source_to_target,
        applies_target_to_source_after_update,
        target_to_source_is_main_direction: (applies_target_to_source_before_update
            || applies_target_to_source_after_update)
            && cpp_data_bind_is_main_to_source(data_bind),
    }
}

fn cpp_data_bind_remove_effect(
    is_processing: bool,
    in_persisting_list: bool,
    in_dirty_list: bool,
) -> RuntimeDataBindRemoveEffect {
    if is_processing {
        return RuntimeDataBindRemoveEffect {
            queues_pending_removal: true,
            removes_from_data_binds: false,
            scans_persisting_list: false,
            clears_persisting_list_flag: false,
            scans_dirty_lists: false,
            clears_dirty_list_flag: false,
            clears_container: false,
        };
    }

    RuntimeDataBindRemoveEffect {
        queues_pending_removal: false,
        removes_from_data_binds: true,
        scans_persisting_list: in_persisting_list,
        clears_persisting_list_flag: in_persisting_list,
        scans_dirty_lists: in_dirty_list,
        clears_dirty_list_flag: in_dirty_list,
        clears_container: true,
    }
}

fn cpp_data_bind_container_bind_context_effect(
    data_bind_context_ids: &[usize],
    has_data_context: bool,
) -> RuntimeDataBindContainerBindContextEffect {
    RuntimeDataBindContainerBindContextEffect {
        bind_from_context_data_bind_ids: data_bind_context_ids.to_vec(),
        stores_data_context: has_data_context,
        clears_data_context: !has_data_context,
    }
}

fn cpp_data_bind_container_unbind_effect(
    data_bind_ids: &[usize],
) -> RuntimeDataBindContainerUnbindEffect {
    RuntimeDataBindContainerUnbindEffect {
        unbinds_data_bind_ids: data_bind_ids.to_vec(),
        clears_data_context: true,
    }
}

fn cpp_data_bind_container_advance_effect(
    data_bind_ids: &[usize],
    converter_may_advance: &[bool],
    advance_results: &[bool],
) -> RuntimeDataBindContainerAdvanceEffect {
    // Upstream d58a8df9b: mayAdvanceDataBinds asks whether some bind's
    // converter may advance. An empty container has none, so this also
    // covers the size()==0 exit it replaced.
    let may_advance_data_binds = converter_may_advance.iter().any(|may_advance| *may_advance);
    if !may_advance_data_binds {
        return RuntimeDataBindContainerAdvanceEffect {
            may_advance_data_binds,
            advances_data_bind_ids: Vec::new(),
            did_update: false,
        };
    }
    RuntimeDataBindContainerAdvanceEffect {
        may_advance_data_binds,
        advances_data_bind_ids: data_bind_ids.to_vec(),
        did_update: advance_results.iter().any(|did_update| *did_update),
    }
}

fn cpp_data_bind_container_add_dirty_effect(
    data_bind: &RuntimeObject,
    in_persisting_list: bool,
    in_dirty_list: bool,
    is_processing: bool,
) -> RuntimeDataBindContainerAddDirtyEffect {
    if cpp_data_bind_to_source(data_bind) && in_persisting_list {
        return RuntimeDataBindContainerAddDirtyEffect {
            skips_persisting_to_source: true,
            skips_already_dirty: false,
            queue: None,
            queues_pending: false,
            sets_dirty_list_flag: false,
        };
    }

    if in_dirty_list {
        return RuntimeDataBindContainerAddDirtyEffect {
            skips_persisting_to_source: false,
            skips_already_dirty: true,
            queue: None,
            queues_pending: false,
            sets_dirty_list_flag: false,
        };
    }

    RuntimeDataBindContainerAddDirtyEffect {
        skips_persisting_to_source: false,
        skips_already_dirty: false,
        queue: Some(if cpp_data_bind_to_source(data_bind) {
            RuntimeDataBindUpdateQueue::DirtyToSource
        } else {
            RuntimeDataBindUpdateQueue::DirtyToTarget
        }),
        queues_pending: is_processing,
        sets_dirty_list_flag: true,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct CppDataConverterSourceRebind {
    keeps: bool,
    removes_previous: bool,
    sets: bool,
    clears: bool,
}

/// The source swap DataConverterOperationViewModel and DataConverterFormula
/// run in bindFromContext since upstream 832825dbf: return early when the
/// held value is the one the bind resolves; otherwise leave the held value,
/// then hold the resolved one (or null) and subscribe the converter to it.
fn cpp_data_converter_source_rebind(
    held_source: RuntimeDataConverterHeldSource,
    resolves_source: bool,
) -> Option<CppDataConverterSourceRebind> {
    use RuntimeDataConverterHeldSource as Held;
    let keeps = match (held_source, resolves_source) {
        // Nothing resolved, so the held value can't be the resolved one.
        (Held::Resolved, false) => return None,
        (Held::Resolved, true) | (Held::None, false) => true,
        (Held::None, true) | (Held::Other, _) => false,
    };
    Some(CppDataConverterSourceRebind {
        keeps,
        removes_previous: !keeps && held_source == Held::Other,
        sets: !keeps && resolves_source,
        clears: !keeps && !resolves_source,
    })
}

#[allow(clippy::too_many_arguments)]
fn cpp_data_converter_bind_context_effect(
    data_converter: &RuntimeObject,
    owned_data_bind_context_ids: &[usize],
    has_data_context: bool,
    has_parent_data_bind: bool,
    parent_has_source: bool,
    operation_view_model_lookup_type: Option<RuntimeDataType>,
    held_source: RuntimeDataConverterHeldSource,
    group_child_converter_ids: Vec<usize>,
) -> Option<RuntimeDataConverterBindContextEffect> {
    let is_operation_view_model = data_converter.type_name == "DataConverterOperationViewModel";
    let formula_checks_parent_data_bind_source = data_converter.type_name == "DataConverterFormula";
    if !is_operation_view_model
        && !formula_checks_parent_data_bind_source
        && held_source != RuntimeDataConverterHeldSource::None
    {
        return None;
    }
    // A null context resolves no operand: the converter leaves the one it
    // held (upstream 832825dbf).
    let operation_view_model_uses_source_path_lookup = has_data_context && is_operation_view_model;
    let operation_view_model = if is_operation_view_model {
        cpp_data_converter_source_rebind(
            held_source,
            operation_view_model_uses_source_path_lookup
                && operation_view_model_lookup_type == Some(RuntimeDataType::Number),
        )?
    } else {
        CppDataConverterSourceRebind::default()
    };
    let formula = if formula_checks_parent_data_bind_source {
        cpp_data_converter_source_rebind(held_source, has_parent_data_bind && parent_has_source)?
    } else {
        CppDataConverterSourceRebind::default()
    };

    Some(RuntimeDataConverterBindContextEffect {
        stores_parent_data_bind: true,
        owned_data_bind_context_effect: cpp_data_bind_container_bind_context_effect(
            owned_data_bind_context_ids,
            has_data_context,
        ),
        group_child_bind_from_context_converter_ids: group_child_converter_ids,
        operation_view_model_uses_source_path_lookup,
        operation_view_model_keeps_source: operation_view_model.keeps,
        operation_view_model_removes_previous_source_dependent: operation_view_model
            .removes_previous,
        operation_view_model_sets_number_source: operation_view_model.sets,
        operation_view_model_clears_source: operation_view_model.clears,
        // Upstream 832825dbf subscribes the converter, not the bind; its
        // addDirt forwards to the parent bind.
        operation_view_model_adds_converter_dependent: operation_view_model.sets,
        formula_checks_parent_data_bind_source,
        formula_keeps_source: formula.keeps,
        formula_removes_previous_source_dependent: formula.removes_previous,
        formula_sets_source_from_parent: formula.sets,
        formula_clears_source: formula.clears,
        formula_adds_source_dependent: formula.sets,
    })
}

fn cpp_data_converter_unbind_effect(
    data_converter: &RuntimeObject,
    owned_data_bind_unbind_effect: Option<RuntimeDataBindContainerUnbindEffect>,
    group_child_converter_ids: Vec<usize>,
    has_held_source: bool,
) -> Option<RuntimeDataConverterUnbindEffect> {
    let is_operation_view_model = data_converter.type_name == "DataConverterOperationViewModel";
    let is_formula = data_converter.type_name == "DataConverterFormula";
    if has_held_source && !is_operation_view_model && !is_formula {
        return None;
    }
    // Both leave their held source before the base unbind; the
    // OperationViewModel override is upstream 832825dbf.
    let operation_view_model_clears_source = is_operation_view_model && has_held_source;
    let formula_clears_source = is_formula && has_held_source;
    Some(RuntimeDataConverterUnbindEffect {
        owned_data_bind_unbind_effect,
        group_child_unbind_converter_ids: group_child_converter_ids,
        operation_view_model_removes_source_dependent: operation_view_model_clears_source,
        operation_view_model_clears_source,
        formula_removes_source_dependent: formula_clears_source,
        formula_clears_source,
    })
}

fn cpp_data_converter_update_effect(
    data_converter: &RuntimeObject,
    owned_data_bind_update_effect: Option<RuntimeDataBindContainerUpdateEffect>,
    group_child_converter_ids: Vec<usize>,
) -> RuntimeDataConverterUpdateEffect {
    RuntimeDataConverterUpdateEffect {
        owned_data_bind_update_effect,
        group_child_update_converter_ids: if data_converter.type_name == "DataConverterGroup" {
            group_child_converter_ids
        } else {
            Vec::new()
        },
    }
}

fn cpp_data_converter_mark_dirty_effect(
    parent_add_dirt_effect: Option<RuntimeDataBindAddDirtEffect>,
) -> RuntimeDataConverterMarkDirtyEffect {
    RuntimeDataConverterMarkDirtyEffect {
        parent_add_dirt_effect,
    }
}

fn cpp_data_converter_property_change_effect(
    data_converter: &RuntimeObject,
    property_name: &str,
    mark_converter_dirty_effect: RuntimeDataConverterMarkDirtyEffect,
) -> RuntimeDataConverterPropertyChangeEffect {
    RuntimeDataConverterPropertyChangeEffect {
        clears_number_to_list_items: data_converter.type_name == "DataConverterNumberToList"
            && property_name == "viewModelId",
        mark_converter_dirty_effect,
    }
}

fn cpp_data_converter_add_dirty_data_bind_effect(
    mark_converter_dirty_effect: RuntimeDataConverterMarkDirtyEffect,
    container_add_dirty_effect: RuntimeDataBindContainerAddDirtyEffect,
) -> RuntimeDataConverterAddDirtyDataBindEffect {
    RuntimeDataConverterAddDirtyDataBindEffect {
        mark_converter_dirty_effect,
        container_add_dirty_effect,
    }
}

fn cpp_data_converter_formula_add_dirt_effect(
    random_mode_value: u64,
) -> RuntimeDataConverterFormulaAddDirtEffect {
    RuntimeDataConverterFormulaAddDirtEffect {
        clears_randoms: random_mode_value == 2,
    }
}

fn cpp_data_converter_reset_effect(
    data_converter: &RuntimeObject,
    group_child_converter_ids: Vec<usize>,
) -> RuntimeDataConverterResetEffect {
    let resets_interpolator = data_converter.type_name == "DataConverterInterpolator";
    RuntimeDataConverterResetEffect {
        group_child_reset_converter_ids: if data_converter.type_name == "DataConverterGroup" {
            group_child_converter_ids
        } else {
            Vec::new()
        },
        resets_interpolator_advance_count: resets_interpolator,
        disposes_interpolator_advancer_values: resets_interpolator,
        clears_interpolator_smoothing_animation: resets_interpolator,
        clears_interpolator_initialized: resets_interpolator,
    }
}

fn cpp_data_converter_updates_owned_data_binds(data_converter: &RuntimeObject) -> bool {
    data_converter.type_name != "DataConverterGroup"
}

fn cpp_data_converter_property_change_marks_dirty(
    data_converter: &RuntimeObject,
    property_name: &str,
) -> bool {
    matches!(
        (data_converter.type_name, property_name),
        (
            "DataConverterRangeMapper",
            "minInput" | "maxInput" | "minOutput" | "maxOutput"
        ) | ("DataConverterStringPad", "length" | "padType" | "text")
            | ("DataConverterStringTrim", "trimType")
            | ("DataConverterToString", "decimals" | "colorFormat")
            | ("DataConverterNumberToList", "viewModelId")
            | ("DataConverterOperationValue", "operationValue")
            | ("DataConverterInterpolator", "duration")
    )
}

#[allow(clippy::too_many_arguments)]
fn cpp_data_bind_container_update_effect(
    persisting_data_bind_ids: &[usize],
    persisting_can_skip: &[bool],
    dirty_to_source_data_bind_ids: &[usize],
    dirty_to_target_data_bind_ids: &[usize],
    pending_dirty_to_source_data_bind_ids: &[usize],
    pending_dirty_to_target_data_bind_ids: &[usize],
    pending_addition_ids: &[usize],
    pending_removal_ids: &[usize],
    is_processing: bool,
    apply_target_to_source: bool,
) -> RuntimeDataBindContainerUpdateEffect {
    let early = |return_reason| RuntimeDataBindContainerUpdateEffect {
        return_reason: Some(return_reason),
        enters_processing: false,
        update_steps: Vec::new(),
        skipped_persisting_data_bind_ids: Vec::new(),
        clears_dirty_to_source_queue: false,
        clears_dirty_to_target_queue: false,
        clears_dirty_list_flag_data_bind_ids: Vec::new(),
        next_dirty_to_source_data_bind_ids: Vec::new(),
        next_dirty_to_target_data_bind_ids: Vec::new(),
        flushes_pending_addition_ids: Vec::new(),
        flushes_pending_removal_ids: Vec::new(),
        exits_processing: false,
    };

    if is_processing {
        return early(RuntimeDataBindContainerUpdateReturnReason::AlreadyProcessing);
    }
    if persisting_data_bind_ids.is_empty()
        && dirty_to_source_data_bind_ids.is_empty()
        && dirty_to_target_data_bind_ids.is_empty()
    {
        return early(RuntimeDataBindContainerUpdateReturnReason::NoActiveQueues);
    }

    let mut update_steps = Vec::new();
    let mut skipped_persisting_data_bind_ids = Vec::new();
    for (data_bind_id, can_skip) in persisting_data_bind_ids
        .iter()
        .copied()
        .zip(persisting_can_skip.iter().copied())
    {
        if can_skip {
            skipped_persisting_data_bind_ids.push(data_bind_id);
        } else {
            update_steps.push(RuntimeDataBindContainerUpdateStep {
                data_bind_id,
                queue: RuntimeDataBindUpdateQueue::Persisting,
                apply_target_to_source,
                clears_dirty_list_flag: false,
            });
        }
    }
    for data_bind_id in dirty_to_source_data_bind_ids {
        update_steps.push(RuntimeDataBindContainerUpdateStep {
            data_bind_id: *data_bind_id,
            queue: RuntimeDataBindUpdateQueue::DirtyToSource,
            apply_target_to_source,
            clears_dirty_list_flag: true,
        });
    }
    for data_bind_id in dirty_to_target_data_bind_ids {
        update_steps.push(RuntimeDataBindContainerUpdateStep {
            data_bind_id: *data_bind_id,
            queue: RuntimeDataBindUpdateQueue::DirtyToTarget,
            apply_target_to_source,
            clears_dirty_list_flag: true,
        });
    }

    RuntimeDataBindContainerUpdateEffect {
        return_reason: None,
        enters_processing: true,
        update_steps,
        skipped_persisting_data_bind_ids,
        clears_dirty_to_source_queue: true,
        clears_dirty_to_target_queue: true,
        clears_dirty_list_flag_data_bind_ids: dirty_to_source_data_bind_ids
            .iter()
            .chain(dirty_to_target_data_bind_ids)
            .copied()
            .collect(),
        next_dirty_to_source_data_bind_ids: pending_dirty_to_source_data_bind_ids.to_vec(),
        next_dirty_to_target_data_bind_ids: pending_dirty_to_target_data_bind_ids.to_vec(),
        flushes_pending_addition_ids: pending_addition_ids.to_vec(),
        flushes_pending_removal_ids: pending_removal_ids.to_vec(),
        exits_processing: true,
    }
}

fn cpp_sort_data_bind_ids(
    data_bind_ids: &[usize],
    mut to_source: impl FnMut(&usize) -> bool,
) -> Vec<usize> {
    let mut data_bind_ids = data_bind_ids.to_vec();
    let mut current_to_source_index = 0usize;
    for i in 0..data_bind_ids.len() {
        if to_source(&data_bind_ids[i]) {
            if i != current_to_source_index {
                data_bind_ids.swap(current_to_source_index, i);
            }
            current_to_source_index += 1;
        }
    }
    data_bind_ids
}

fn cpp_data_bind_target_supports_push(
    data_bind: &RuntimeObject,
    target: Option<&RuntimeObject>,
) -> bool {
    let Some(target) = target else {
        return false;
    };
    let property_key = data_bind.uint_property("propertyKey").unwrap_or(0);
    if cpp_data_bind_polling_property_keys().contains(&property_key) {
        return false;
    }

    !matches!(
        target.type_name,
        "BindablePropertyAsset" | "BindablePropertyViewModel" | "ViewModelInstanceViewModel"
    )
}

fn cpp_data_bind_polling_property_keys() -> [u64; 18] {
    [
        cpp_property_key("Solo", "activeComponentId"),
        cpp_property_key("Node", "computedLocalX"),
        cpp_property_key("Node", "computedLocalY"),
        cpp_property_key("Node", "computedWorldX"),
        cpp_property_key("Node", "computedWorldY"),
        cpp_property_key("Node", "computedRootX"),
        cpp_property_key("Node", "computedRootY"),
        cpp_property_key("Node", "computedWidth"),
        cpp_property_key("Node", "computedHeight"),
        cpp_property_key("Shape", "length"),
        cpp_property_key("ScrollConstraint", "scrollIndex"),
        cpp_property_key("ScrollConstraint", "scrollPercentX"),
        cpp_property_key("ScrollConstraint", "scrollPercentY"),
        cpp_property_key("ScrollConstraint", "velocityX"),
        cpp_property_key("ScrollConstraint", "velocityY"),
        cpp_property_key("ScrollConstraint", "scrollActive"),
        cpp_property_key("ScrollConstraint", "computedContentWidth"),
        cpp_property_key("ScrollConstraint", "computedContentHeight"),
    ]
}

#[cfg(test)]
mod computed_scroll_polling_tests {
    use super::{cpp_data_bind_polling_property_keys, cpp_property_key};

    #[test]
    fn computed_scroll_extents_are_polled_data_bind_targets() {
        let polling = cpp_data_bind_polling_property_keys();
        assert!(polling.contains(&cpp_property_key(
            "ScrollConstraint",
            "computedContentWidth"
        )));
        assert!(polling.contains(&cpp_property_key(
            "ScrollConstraint",
            "computedContentHeight"
        )));
    }
}

fn cpp_property_key(definition_name: &str, property_name: &str) -> u64 {
    // C++ property-key constants live on whichever generated base class
    // declares the property, so the lookup must walk the ancestor chain.
    definition_by_name(definition_name)
        .and_then(|definition| {
            std::iter::once(definition.name)
                .chain(definition.ancestors.iter().copied())
                .filter_map(definition_by_name)
                .flat_map(|definition| definition.properties.iter())
                .find(|property| property.name == property_name)
        })
        .map(|property| u64::from(property.key.int))
        .unwrap_or(0)
}

fn cpp_data_converter_direct_output_type(
    data_converter: &RuntimeObject,
) -> Option<RuntimeDataType> {
    let definition = definition_by_type_key(data_converter.type_key)?;
    if !definition.is_a("DataConverter") {
        return None;
    }

    if definition.is_a("DataConverterOperation") {
        return Some(RuntimeDataType::Number);
    }

    Some(match data_converter.type_name {
        "DataConverterBooleanNegate" => data_converter_boolean_negate_output_type(),
        "DataConverterFormula" => RuntimeDataType::Number,
        "DataConverterInterpolator" => RuntimeDataType::Input,
        "DataConverterListToLength" => data_converter_list_to_length_output_type(),
        "DataConverterNumberToList" => RuntimeDataType::List,
        "DataConverterRangeMapper" => RuntimeDataType::Number,
        "DataConverterRounder" => data_converter_rounder_output_type(),
        "DataConverterStringPad" => RuntimeDataType::String,
        "DataConverterStringRemoveZeros" => RuntimeDataType::String,
        "DataConverterStringTrim" => RuntimeDataType::String,
        "DataConverterStringTemplate" => RuntimeDataType::String,
        "ScriptedDataConverter" => RuntimeDataType::Any,
        "DataConverterToNumber" => data_converter_to_number_output_type(),
        "DataConverterToString" => RuntimeDataType::String,
        "DataConverterTrigger" => RuntimeDataType::Trigger,
        _ => RuntimeDataType::None,
    })
}

/// Pinned primary-header `DataConverterToNumber::outputType()` inline.
pub fn data_converter_to_number_output_type() -> RuntimeDataType {
    RuntimeDataType::Number
}

/// Pinned primary-header `DataConverterBooleanNegate::outputType()` inline.
pub fn data_converter_boolean_negate_output_type() -> RuntimeDataType {
    RuntimeDataType::Boolean
}

/// Pinned primary-header `DataConverterListToLength::outputType()` inline.
pub fn data_converter_list_to_length_output_type() -> RuntimeDataType {
    RuntimeDataType::Number
}

/// Pinned primary-header `DataConverterRounder::outputType()` inline.
pub fn data_converter_rounder_output_type() -> RuntimeDataType {
    RuntimeDataType::Number
}

fn cpp_view_model_instance_value_data_type(type_name: &str) -> RuntimeDataType {
    match type_name {
        "ViewModelInstanceNumber" => RuntimeDataType::Number,
        "ViewModelInstanceString" => RuntimeDataType::String,
        "ViewModelInstanceBoolean" => RuntimeDataType::Boolean,
        "ViewModelInstanceColor" => RuntimeDataType::Color,
        "ViewModelInstanceList" => RuntimeDataType::List,
        "ViewModelInstanceEnum" => RuntimeDataType::EnumType,
        "ViewModelInstanceTrigger" => RuntimeDataType::Trigger,
        "ViewModelInstanceViewModel" => RuntimeDataType::ViewModel,
        "ViewModelInstanceSymbolListIndex" => RuntimeDataType::SymbolListIndex,
        "ViewModelInstanceAssetImage" => RuntimeDataType::AssetImage,
        "ViewModelInstanceAssetFont" => RuntimeDataType::AssetFont,
        "ViewModelInstanceAssetBlob" => RuntimeDataType::AssetBlob,
        "ViewModelInstanceArtboard" => RuntimeDataType::Artboard,
        _ => RuntimeDataType::None,
    }
}

fn cpp_view_model_property_instance_type_key(type_name: &str) -> Option<u16> {
    let instance_type_name = match type_name {
        "ViewModelPropertyNumber" => "ViewModelInstanceNumber",
        "ViewModelPropertyString" => "ViewModelInstanceString",
        "ViewModelPropertyBoolean" => "ViewModelInstanceBoolean",
        "ViewModelPropertyColor" => "ViewModelInstanceColor",
        "ViewModelPropertyList" => "ViewModelInstanceList",
        "ViewModelPropertyEnum" | "ViewModelPropertyEnumCustom" | "ViewModelPropertyEnumSystem" => {
            "ViewModelInstanceEnum"
        }
        "ViewModelPropertyTrigger" => "ViewModelInstanceTrigger",
        "ViewModelPropertyViewModel" => "ViewModelInstanceViewModel",
        "ViewModelPropertySymbolListIndex" => "ViewModelInstanceSymbolListIndex",
        "ViewModelPropertyAssetImage" => "ViewModelInstanceAssetImage",
        "ViewModelPropertyAssetFont" => "ViewModelInstanceAssetFont",
        "ViewModelPropertyAssetBlob" => "ViewModelInstanceAssetBlob",
        "ViewModelPropertyArtboard" => "ViewModelInstanceArtboard",
        _ => return None,
    };

    definition_by_name(instance_type_name).map(|definition| definition.type_key.int)
}

fn cpp_is_data_bind_path_referencer(object: &RuntimeObject) -> bool {
    let Some(definition) = definition_by_type_key(object.type_key) else {
        return false;
    };

    definition.is_a("NestedArtboard")
        || matches!(
            definition.name,
            "StateMachineListenerSingle"
                | "StateMachineFireTrigger"
                | "ListenerInputTypeViewModel"
                | "ScriptInputViewModelProperty"
        )
}

fn cpp_claims_latest_data_bind_path(object: &RuntimeObject) -> bool {
    let Some(definition) = definition_by_type_key(object.type_key) else {
        return false;
    };

    definition.is_a("NestedArtboard")
        || matches!(
            definition.name,
            "StateMachineListenerSingle"
                | "StateMachineFireTrigger"
                | "ScriptInputViewModelProperty"
        )
}

fn cpp_inline_data_bind_path_property(object: &RuntimeObject) -> Option<&'static str> {
    let definition = definition_by_type_key(object.type_key)?;

    if definition.is_a("NestedArtboard") || definition.name == "ScriptInputViewModelProperty" {
        return Some("dataBindPathIds");
    }

    matches!(
        definition.name,
        "StateMachineListenerSingle" | "StateMachineFireTrigger" | "ListenerInputTypeViewModel"
    )
    .then_some("viewModelPathIds")
}

fn cpp_resolved_state_transition_interpolator<'a>(
    transition: &RuntimeObject,
    artboard_range: (usize, usize),
    objects: &'a [Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) -> Option<&'a RuntimeObject> {
    let interpolator_id = transition.uint_property("interpolatorId")?;
    if interpolator_id == u64::from(u32::MAX) {
        return None;
    }

    let local_id = usize::try_from(interpolator_id).ok()?;
    let slots = runtime_artboard_local_slots(objects, import_statuses, artboard_range);
    let interpolator = local_object_reference(&slots, objects, Some(local_id as u64))?;
    definition_by_type_key(interpolator.type_key)
        .is_some_and(|definition| definition.is_a("KeyFrameInterpolator"))
        .then_some(interpolator)
}

fn cpp_resolved_animation_state_animation<'a>(
    state: &RuntimeObject,
    artboard_animations: &[&'a RuntimeObject],
) -> Option<&'a RuntimeObject> {
    if state.type_name != "AnimationState" {
        return None;
    }

    let animation_index = usize::try_from(state.uint_property("animationId")?).ok()?;
    artboard_animations.get(animation_index).copied()
}

fn definition_is_cpp_scripted_object(definition: &'static Definition) -> bool {
    matches!(
        definition.name,
        "ScriptedDataConverter"
            | "ScriptedDrawable"
            | "ScriptedLayout"
            | "ScriptedTransition"
            | "ScriptedPathEffect"
            | "ScriptedListenerAction"
            | "ScriptedTransitionCondition"
            | "ScriptedInterpolator"
    )
}

fn definition_adds_cpp_state_machine_scripted_object(definition: &'static Definition) -> bool {
    matches!(
        definition.name,
        "ScriptedListenerAction" | "ScriptedTransitionCondition"
    )
}

fn listener_action_imports_successfully(action: &RuntimeObject, context: &ImportContext) -> bool {
    if listener_action_parent_kind_is_listener(action) {
        context.latest(ImportStackKey::StateMachineListener)
    } else {
        context.latest(ImportStackKey::StateMachineLayerComponent)
    }
}

fn state_machine_input_kind(definition: &'static Definition) -> Option<StateMachineInputKind> {
    match definition.name {
        "StateMachineBool" => Some(StateMachineInputKind::Bool),
        "StateMachineNumber" => Some(StateMachineInputKind::Number),
        "StateMachineTrigger" => Some(StateMachineInputKind::Trigger),
        _ => None,
    }
}

fn nested_input_kind(definition: &'static Definition) -> Option<StateMachineInputKind> {
    match definition.name {
        "NestedBool" => Some(StateMachineInputKind::Bool),
        "NestedNumber" => Some(StateMachineInputKind::Number),
        "NestedTrigger" => Some(StateMachineInputKind::Trigger),
        _ => None,
    }
}

fn transition_input_condition_is_invalid(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> bool {
    let Some(expected_kind) = transition_input_condition_kind(definition) else {
        return false;
    };
    let Some(input_id) = object.uint_property("inputId") else {
        return true;
    };
    let Some(actual_kind) = usize::try_from(input_id)
        .ok()
        .and_then(|index| context.state_machine_inputs.get(index))
    else {
        return true;
    };

    match actual_kind {
        Some(actual_kind) => *actual_kind != expected_kind,
        None => false,
    }
}

fn listener_input_change_is_invalid(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> bool {
    let Some(expected_kind) = listener_input_change_kind(definition) else {
        return false;
    };

    if let Some(nested_input_id) = object.uint_property("nestedInputId") {
        if nested_input_id != u64::from(u32::MAX) {
            if let Some(Some(actual_kind)) = usize::try_from(nested_input_id)
                .ok()
                .and_then(|index| context.artboard_local_nested_inputs.get(index))
            {
                return *actual_kind != expected_kind;
            }
        }
    }

    let Some(input_id) = object.uint_property("inputId") else {
        return false;
    };

    let Some(Some(actual_kind)) = usize::try_from(input_id)
        .ok()
        .and_then(|index| context.state_machine_inputs.get(index))
    else {
        return false;
    };

    *actual_kind != expected_kind
}

fn blend_input_is_invalid(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> bool {
    if definition.name == "BlendState1DInput" {
        let Some(input_id) = object.uint_property("inputId") else {
            return false;
        };
        // Generated `BlendState1DInputBase::m_InputId` is a `uint32_t`.
        // Pinned `readVarUintAs<unsigned int>` rejects an oversized value
        // before the concrete owner's empty-id, range, and input-kind checks.
        let Ok(input_id) = u32::try_from(input_id) else {
            return true;
        };
        if input_id == u32::MAX {
            return false;
        }
        return state_machine_input_is_not_number(context, u64::from(input_id));
    }

    if definition.name == "BlendAnimationDirect" && object.uint_property("blendSource") == Some(0) {
        let Some(input_id) = object.uint_property("inputId") else {
            return true;
        };
        return state_machine_input_is_not_number(context, input_id);
    }

    false
}

fn state_machine_input_is_not_number(context: &ImportContext, input_id: u64) -> bool {
    let Some(input_kind) = usize::try_from(input_id)
        .ok()
        .and_then(|index| context.state_machine_inputs.get(index))
    else {
        return true;
    };

    *input_kind != Some(StateMachineInputKind::Number)
}

fn transition_input_condition_kind(
    definition: &'static Definition,
) -> Option<StateMachineInputKind> {
    match definition.name {
        "TransitionBoolCondition" => Some(StateMachineInputKind::Bool),
        "TransitionNumberCondition" => Some(StateMachineInputKind::Number),
        "TransitionTriggerCondition" => Some(StateMachineInputKind::Trigger),
        _ => None,
    }
}

fn listener_input_change_kind(definition: &'static Definition) -> Option<StateMachineInputKind> {
    match definition.name {
        "ListenerBoolChange" => Some(StateMachineInputKind::Bool),
        "ListenerNumberChange" => Some(StateMachineInputKind::Number),
        "ListenerTriggerChange" => Some(StateMachineInputKind::Trigger),
        _ => None,
    }
}

fn listener_action_parent_kind_is_listener(action: &RuntimeObject) -> bool {
    let raw = (action.uint_property("flags").unwrap_or(0) >> 1) & 0x3;
    raw == 0 || raw > 2
}

fn data_bind_target_is_cpp_state_machine_owned(target: Option<&RuntimeObject>) -> bool {
    let Some(target) = target else {
        return false;
    };
    matches!(
        target.type_name,
        "BindablePropertyNumber"
            | "BindablePropertyString"
            | "BindablePropertyBoolean"
            | "BindablePropertyEnum"
            | "BindablePropertyArtboard"
            | "BindablePropertyColor"
            | "BindablePropertyTrigger"
            | "BindablePropertyInteger"
            | "BindablePropertyAsset"
            | "BindablePropertyViewModel"
            | "BindablePropertyList"
            | "TransitionPropertyViewModelComparator"
            | "StateTransition"
    )
}

fn cpp_data_bind_artboard_owner(
    target: Option<CppDataBindTarget<'_>>,
    latest_artboard_index: Option<usize>,
    artboard_local_owners: &[Option<(usize, usize)>],
) -> Option<usize> {
    let Some(target) = target else {
        return None;
    };
    let Some(definition) = definition_by_type_key(target.object.type_key) else {
        return None;
    };

    // Upstream c63a5ba04: a StringTemplateArgument target owns its binds,
    // like a converter or a formula token.
    if data_bind_target_is_cpp_state_machine_owned(Some(target.object))
        || definition.is_a("DataConverter")
        || definition.is_a("FormulaToken")
        || definition.is_a("StringTemplateArgument")
        || definition.name.starts_with("ScriptInput")
    {
        return None;
    }

    if definition.is_a("Component")
        && let Some(Some((artboard_index, _))) = artboard_local_owners.get(target.file_index)
    {
        return Some(*artboard_index);
    }

    latest_artboard_index
}

fn validate_cpp_constraint_parentage(
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> Result<()> {
    for slot in slots {
        let Some(file_index) = *slot else {
            continue;
        };
        let Some(object) = objects[file_index].as_ref() else {
            continue;
        };
        let Some(definition) = definition_by_type_key(object.type_key) else {
            continue;
        };
        if !definition.is_a("Constraint") {
            continue;
        }

        let Some(parent) = local_object_reference(slots, objects, object.uint_property("parentId"))
        else {
            continue;
        };
        if !runtime_object_is_cpp_transform_component(parent) {
            bail!(
                "constraint object {} ({}) has parent that is not TransformComponent",
                object.id,
                object.type_name
            );
        }

        if definition.name == "IKConstraint" && !runtime_object_is_cpp_bone(parent) {
            bail!(
                "IK constraint object {} ({}) has parent that is not Bone",
                object.id,
                object.type_name
            );
        }
    }

    Ok(())
}

fn validate_cpp_text_parentage(
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> Result<()> {
    for slot in slots {
        let Some(file_index) = *slot else {
            continue;
        };
        let Some(object) = objects[file_index].as_ref() else {
            continue;
        };
        let Some(definition) = definition_by_type_key(object.type_key) else {
            continue;
        };

        if matches!(definition.name, "TextStyleAxis" | "TextStyleFeature") {
            let Some(parent) =
                local_object_reference(slots, objects, object.uint_property("parentId"))
            else {
                continue;
            };
            if !runtime_object_is_cpp_text_style(parent) {
                bail!(
                    "text style child object {} ({}) has parent that is not TextStyle",
                    object.id,
                    object.type_name
                );
            }
        }

        if definition.is_a("TextInputDrawable") {
            let Some(parent) =
                local_object_reference(slots, objects, object.uint_property("parentId"))
            else {
                continue;
            };
            if !runtime_object_is_cpp_text_input(parent) {
                bail!(
                    "text input drawable object {} ({}) has parent that is not TextInput",
                    object.id,
                    object.type_name
                );
            }
        }
    }

    Ok(())
}

fn validate_cpp_paint_effects(
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> Result<()> {
    let mut paint_mutators = vec![false; slots.len()];

    for slot in slots {
        let Some(file_index) = *slot else {
            continue;
        };
        let Some(object) = objects[file_index].as_ref() else {
            continue;
        };
        let Some(definition) = definition_by_type_key(object.type_key) else {
            continue;
        };

        if cpp_stroke_effect_requires_effects_container(definition) {
            let Some(parent) =
                local_object_reference(slots, objects, object.uint_property("parentId"))
            else {
                continue;
            };
            if !runtime_object_is_cpp_effects_container(parent) {
                bail!(
                    "stroke effect object {} ({}) has parent that is not an effects container",
                    object.id,
                    object.type_name
                );
            }
        }

        if definition.name == "TrimPath" {
            let mode_value = object.uint_property("modeValue").unwrap_or(0);
            if !cpp_trim_path_mode_is_valid(mode_value) {
                bail!(
                    "trim path object {} has invalid modeValue {}",
                    object.id,
                    mode_value
                );
            }
        }

        if definition_is_cpp_shape_paint_mutator(definition) {
            let Some((parent_local_index, parent)) = local_object_reference_with_local_index(
                slots,
                objects,
                object.uint_property("parentId"),
            ) else {
                continue;
            };
            if !runtime_object_is_cpp_shape_paint(parent) {
                bail!(
                    "shape paint mutator object {} ({}) has parent that is not ShapePaint",
                    object.id,
                    object.type_name
                );
            }
            let Some(seen) = paint_mutators.get_mut(parent_local_index) else {
                continue;
            };
            if *seen {
                bail!(
                    "shape paint mutator object {} ({}) is a duplicate mutator for shape paint local slot {}",
                    object.id,
                    object.type_name,
                    parent_local_index
                );
            }
            *seen = true;
        }
    }

    Ok(())
}

fn validate_cpp_mesh_indices(
    mesh: &RuntimeObject,
    mesh_local_index: usize,
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> Result<()> {
    let Some(index_bytes) = mesh.bytes_property("triangleIndexBytes") else {
        bail!(
            "mesh object {} ({}) is missing triangleIndexBytes",
            mesh.id,
            mesh.type_name
        );
    };

    let vertex_count = cpp_mesh_vertex_count(mesh_local_index, slots, objects);
    for index in decode_cpp_mesh_triangle_indices(index_bytes) {
        if usize::from(index) >= vertex_count {
            bail!(
                "mesh object {} ({}) has triangle index {} outside {} mesh vertices",
                mesh.id,
                mesh.type_name,
                index,
                vertex_count
            );
        }
    }

    Ok(())
}

fn cpp_skin_tendons<'a>(
    skin_local_id: usize,
    slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
) -> Vec<RuntimeTendon<'a>> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(local_id, slot)| {
            let object = slot.and_then(|file_index| objects[file_index].as_ref())?;
            if object.type_name != "Tendon"
                || object.uint_property("parentId") != Some(skin_local_id as u64)
            {
                return None;
            }

            let (bone_local_id, bone) = local_object_reference_with_local_index(
                slots,
                objects,
                object.uint_property("boneId"),
            )
            .filter(|(_, bone)| runtime_object_is_cpp_bone(bone))
            .map(|(local, bone)| (Some(local), Some(bone)))
            .unwrap_or((None, None));

            Some(RuntimeTendon {
                local_id,
                object,
                bone_local_id,
                bone,
            })
        })
        .collect()
}

struct RuntimeArtboardIndex<'a> {
    runtime_objects: &'a [Option<RuntimeObject>],
    local_slots: Vec<Option<usize>>,
    children_by_parent: Vec<Vec<usize>>,
    paths_by_shape: Vec<Vec<usize>>,
}

impl<'a> RuntimeArtboardIndex<'a> {
    fn new(
        runtime_objects: &'a [Option<RuntimeObject>],
        import_statuses: &[RuntimeImportStatus],
        range: (usize, usize),
    ) -> Self {
        let mut local_slots = runtime_artboard_local_slots(runtime_objects, import_statuses, range);
        validate_cpp_artboard_local_slots(&mut local_slots, runtime_objects);

        let mut children_by_parent = vec![Vec::new(); local_slots.len()];
        for (local_id, slot) in local_slots.iter().enumerate() {
            let Some(object) = slot.and_then(|file_index| runtime_objects[file_index].as_ref())
            else {
                continue;
            };
            let Some(parent) = object
                .uint_property("parentId")
                .and_then(|parent| usize::try_from(parent).ok())
                .filter(|parent| *parent < local_slots.len())
            else {
                continue;
            };
            children_by_parent[parent].push(local_id);
        }

        let mut index = Self {
            runtime_objects,
            paths_by_shape: vec![Vec::new(); local_slots.len()],
            local_slots,
            children_by_parent,
        };
        let path_owners = index
            .local_objects()
            .filter(|(_, object)| runtime_object_is_cpp_path(object))
            .filter_map(|(local_id, _)| {
                index
                    .path_owner_shape_local(local_id)
                    .map(|shape_local_id| (shape_local_id, local_id))
            })
            .collect::<Vec<_>>();
        for (shape_local_id, local_id) in path_owners {
            index.paths_by_shape[shape_local_id].push(local_id);
        }
        index
    }

    fn object(&self, local_id: usize) -> Option<&'a RuntimeObject> {
        let file_index = self.local_slots.get(local_id).copied().flatten()?;
        self.runtime_objects.get(file_index)?.as_ref()
    }

    fn local_objects(&self) -> impl Iterator<Item = (usize, &'a RuntimeObject)> + '_ {
        self.local_slots
            .iter()
            .enumerate()
            .filter_map(|(local_id, _)| self.object(local_id).map(|object| (local_id, object)))
    }

    fn children(
        &self,
        parent_local_id: usize,
    ) -> impl Iterator<Item = (usize, &'a RuntimeObject)> + '_ {
        self.children_by_parent
            .get(parent_local_id)
            .into_iter()
            .flatten()
            .filter_map(|local_id| self.object(*local_id).map(|object| (*local_id, object)))
    }

    fn path_owner_shape_local(&self, path_local_id: usize) -> Option<usize> {
        let mut current_local_id =
            usize::try_from(self.object(path_local_id)?.uint_property("parentId")?).ok()?;

        for _ in 0..100 {
            let object = self.object(current_local_id)?;
            if runtime_object_is_cpp_shape(object) {
                return Some(current_local_id);
            }

            let next_local_id = usize::try_from(object.uint_property("parentId")?).ok()?;
            if next_local_id == current_local_id {
                return None;
            }
            current_local_id = next_local_id;
        }

        None
    }

    fn meshes(&self) -> Vec<RuntimeMesh<'a>> {
        self.local_objects()
            .filter_map(|(local_id, object)| {
                (object.type_name == "Mesh").then(|| RuntimeMesh {
                    local_id,
                    object,
                    vertices: cpp_mesh_vertices(local_id, self),
                })
            })
            .collect()
    }

    fn paths(&self) -> Vec<RuntimePath<'a>> {
        self.local_objects()
            .filter_map(|(local_id, object)| {
                runtime_object_is_cpp_path(object).then(|| RuntimePath {
                    local_id,
                    object,
                    vertices: cpp_path_vertices(local_id, self),
                })
            })
            .collect()
    }

    fn shapes(&self) -> Vec<RuntimeShape<'a>> {
        self.local_objects()
            .filter_map(|(local_id, object)| {
                runtime_object_is_cpp_shape(object).then(|| RuntimeShape {
                    local_id,
                    object,
                    paths: cpp_shape_paths(local_id, self),
                    paints: cpp_shape_paints(local_id, self),
                })
            })
            .collect()
    }

    fn shape_paint_containers(&self) -> Vec<RuntimeShapePaintContainer<'a>> {
        self.local_objects()
            .filter_map(|(local_id, object)| {
                if !runtime_object_is_cpp_shape_paint_container(object) {
                    return None;
                }
                let paints = cpp_shape_paint_container_paints(local_id, self);
                (!paints.is_empty()).then_some(RuntimeShapePaintContainer {
                    local_id,
                    object,
                    paints,
                })
            })
            .collect()
    }

    fn n_slicer_details(&self) -> Vec<RuntimeNSlicerDetails<'a>> {
        self.local_objects()
            .filter_map(|(local_id, object)| {
                runtime_object_is_cpp_n_slicer_details(object).then(|| RuntimeNSlicerDetails {
                    local_id,
                    object,
                    x_axes: cpp_n_slicer_axes(local_id, "AxisX", self),
                    y_axes: cpp_n_slicer_axes(local_id, "AxisY", self),
                    tile_modes: cpp_n_slicer_tile_modes(local_id, self),
                })
            })
            .collect()
    }
}

fn cpp_mesh_vertices<'a>(
    mesh_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeMeshVertex<'a>> {
    index
        .children(mesh_local_id)
        .filter_map(|(local_id, object)| {
            if !runtime_object_is_cpp_mesh_vertex(object) {
                return None;
            }

            let (weight_local_id, weight) = cpp_vertex_weight(local_id, index)
                .map(|(local, weight)| (Some(local), Some(weight)))
                .unwrap_or((None, None));

            Some(RuntimeMeshVertex {
                local_id,
                object,
                weight_local_id,
                weight,
            })
        })
        .collect()
}

fn cpp_path_vertices<'a>(
    path_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimePathVertex<'a>> {
    index
        .children(path_local_id)
        .filter_map(|(local_id, object)| {
            if !runtime_object_is_cpp_path_vertex(object) {
                return None;
            }

            let (weight_local_id, weight) = cpp_vertex_weight(local_id, index)
                .map(|(local, weight)| (Some(local), Some(weight)))
                .unwrap_or((None, None));

            Some(RuntimePathVertex {
                local_id,
                object,
                weight_local_id,
                weight,
            })
        })
        .collect()
}

fn cpp_n_slicer_axes<'a>(
    details_local_id: usize,
    axis_type_name: &'static str,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeNSlicerAxis<'a>> {
    index
        .children(details_local_id)
        .filter_map(|(local_id, object)| {
            if object.type_name != axis_type_name {
                return None;
            }

            Some(RuntimeNSlicerAxis { local_id, object })
        })
        .collect()
}

fn cpp_n_slicer_tile_modes<'a>(
    details_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeNSlicerTileMode<'a>> {
    let mut tile_modes = BTreeMap::<u64, RuntimeNSlicerTileMode<'a>>::new();

    for (local_id, object) in index.children(details_local_id) {
        if object.type_name != "NSlicerTileMode" {
            continue;
        }

        let patch_index = object.uint_property("patchIndex").unwrap_or(0);
        tile_modes.insert(
            patch_index,
            RuntimeNSlicerTileMode {
                local_id,
                object,
                patch_index,
                style: object.uint_property("style").unwrap_or(0),
            },
        );
    }

    tile_modes.into_values().collect()
}

fn cpp_shape_paths<'a>(
    shape_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimePath<'a>> {
    index
        .paths_by_shape
        .get(shape_local_id)
        .into_iter()
        .flatten()
        .filter_map(|local_id| {
            let object = index.object(*local_id)?;

            Some(RuntimePath {
                local_id: *local_id,
                object,
                vertices: cpp_path_vertices(*local_id, index),
            })
        })
        .collect()
}

fn cpp_shape_paints<'a>(
    shape_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeShapePaint<'a>> {
    cpp_shape_paint_container_paints(shape_local_id, index)
}

fn cpp_shape_paint_container_paints<'a>(
    container_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeShapePaint<'a>> {
    index
        .children(container_local_id)
        .filter_map(|(local_id, object)| {
            if !runtime_object_is_cpp_shape_paint(object) {
                return None;
            }

            let (mutator_local_id, mutator) = cpp_shape_paint_mutator(local_id, index)
                .map(|(local, mutator)| (Some(local), Some(mutator)))
                .unwrap_or((None, None));
            let mutator_local = mutator_local_id?;
            let (feather_local_id, feather) = cpp_shape_paint_feather(local_id, index)
                .map(|(local, feather)| (Some(local), Some(feather)))
                .unwrap_or((None, None));

            Some(RuntimeShapePaint {
                local_id,
                object,
                mutator_local_id,
                mutator,
                gradient_stops: cpp_gradient_stops(mutator_local, index),
                feather_local_id,
                feather,
                effects: cpp_shape_paint_effects(local_id, index),
            })
        })
        .collect()
}

fn cpp_shape_paint_mutator<'a>(
    shape_paint_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Option<(usize, &'a RuntimeObject)> {
    index
        .children(shape_paint_local_id)
        .find(|(_, object)| runtime_object_is_cpp_shape_paint_mutator(object))
}

fn cpp_shape_paint_feather<'a>(
    shape_paint_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Option<(usize, &'a RuntimeObject)> {
    index
        .children(shape_paint_local_id)
        .filter(|(_, object)| runtime_object_is_cpp_feather(object))
        .last()
}

fn cpp_shape_paint_effects<'a>(
    shape_paint_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeStrokeEffect<'a>> {
    let mut group_stack: Vec<usize> = Vec::new();
    index
        .children(shape_paint_local_id)
        .filter_map(|(local_id, object)| {
            if !runtime_object_is_cpp_registered_stroke_effect(object) {
                return None;
            }

            Some(cpp_stroke_effect(local_id, object, index, &mut group_stack))
        })
        .collect()
}

fn cpp_stroke_effect<'a>(
    local_id: usize,
    object: &'a RuntimeObject,
    index: &RuntimeArtboardIndex<'a>,
    group_stack: &mut Vec<usize>,
) -> RuntimeStrokeEffect<'a> {
    let target = cpp_target_effect_group_effect(object, index);
    let group_effects = target
        .filter(|(group_local, _)| {
            if group_stack.contains(group_local) {
                false
            } else {
                group_stack.push(*group_local);
                true
            }
        })
        .map(|(group_local, _)| {
            let effects = cpp_group_effects(group_local, index, group_stack);
            let _ = group_stack.pop();
            effects
        })
        .unwrap_or_default();

    RuntimeStrokeEffect {
        local_id,
        object,
        target_group_effect_local_id: target.map(|(local, _)| local),
        target_group_effect: target.map(|(_, group)| group),
        group_effects,
    }
}

fn cpp_group_effects<'a>(
    group_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
    group_stack: &mut Vec<usize>,
) -> Vec<RuntimeStrokeEffect<'a>> {
    index
        .children(group_local_id)
        .filter_map(|(local_id, object)| {
            runtime_object_is_cpp_registered_stroke_effect(object)
                .then(|| cpp_stroke_effect(local_id, object, index, group_stack))
        })
        .collect()
}

fn cpp_target_effect_group_effect<'a>(
    effect: &RuntimeObject,
    index: &RuntimeArtboardIndex<'a>,
) -> Option<(usize, &'a RuntimeObject)> {
    if effect.type_name != "TargetEffect" {
        return None;
    }

    let local_id = usize::try_from(effect.uint_property("targetId")?).ok()?;
    let target = index.object(local_id)?;
    runtime_object_is_cpp_group_effect(target).then_some((local_id, target))
}

fn cpp_gradient_stops<'a>(
    gradient_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Vec<RuntimeGradientStop<'a>> {
    let Some(gradient) = index.object(gradient_local_id) else {
        return Vec::new();
    };
    if !runtime_object_is_cpp_linear_gradient(gradient) {
        return Vec::new();
    }

    index
        .children(gradient_local_id)
        .filter_map(|(local_id, object)| {
            if !runtime_object_is_cpp_gradient_stop(object) {
                return None;
            }

            Some(RuntimeGradientStop { local_id, object })
        })
        .collect()
}

fn cpp_vertex_weight<'a>(
    vertex_local_id: usize,
    index: &RuntimeArtboardIndex<'a>,
) -> Option<(usize, &'a RuntimeObject)> {
    index
        .children(vertex_local_id)
        .filter(|(_, object)| runtime_object_is_cpp_weight(object))
        .last()
}

fn cpp_mesh_vertex_count(
    mesh_local_index: usize,
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> usize {
    slots
        .iter()
        .flatten()
        .filter_map(|file_index| objects[*file_index].as_ref())
        .filter(|object| {
            runtime_object_is_cpp_mesh_vertex(object)
                && object.uint_property("parentId") == Some(mesh_local_index as u64)
        })
        .count()
}

fn decode_cpp_mesh_triangle_indices(bytes: &[u8]) -> Vec<u16> {
    let mut indices = Vec::new();
    let mut offset = 0usize;

    while offset < bytes.len() {
        let mut result = 0u64;
        let mut shift = 0u8;

        loop {
            let Some(byte) = bytes.get(offset) else {
                indices.push(0);
                offset = bytes.len();
                break;
            };
            offset += 1;
            result |= u64::from(byte & 0x7f).wrapping_shl(u32::from(shift));

            if byte & 0x80 == 0 {
                if result > u64::from(u16::MAX) {
                    indices.push(0);
                    offset = bytes.len();
                } else {
                    indices.push(result as u16);
                }
                break;
            }

            shift = shift.wrapping_add(7);
        }
    }

    indices
}

fn runtime_artboard_ranges(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) -> Vec<(usize, usize)> {
    let starts = objects
        .iter()
        .enumerate()
        .filter_map(|(index, object)| match object {
            Some(object)
                if object.type_name == "Artboard"
                    && import_statuses.get(index) == Some(&RuntimeImportStatus::Imported) =>
            {
                Some(index)
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            (
                *start,
                starts.get(index + 1).copied().unwrap_or(objects.len()),
            )
        })
        .collect()
}

fn runtime_artboard_indices_by_file_index(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) -> Vec<Option<usize>> {
    let mut indices = vec![None; objects.len()];
    let mut artboard_index = 0;
    for (file_index, object) in objects.iter().enumerate() {
        if import_statuses.get(file_index) != Some(&RuntimeImportStatus::Imported)
            || !object
                .as_ref()
                .is_some_and(|object| object.type_name == "Artboard")
        {
            continue;
        }
        indices[file_index] = Some(artboard_index);
        artboard_index += 1;
    }
    indices
}

fn runtime_artboard_local_slots(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
    range: (usize, usize),
) -> Vec<Option<usize>> {
    let null_object_consumers = range_null_object_consumers(objects, import_statuses, range);
    objects[range.0..range.1]
        .iter()
        .enumerate()
        .filter_map(|(relative_index, object)| {
            let file_index = range.0 + relative_index;
            match object {
                // A serialized null is offered to ImportStack objects in
                // reverse latest-insertion order and is owned by exactly the
                // first importer that accepts it. It becomes an Artboard
                // local slot only when ArtboardImporter wins; StateMachine,
                // StateMachineLayer, and KeyedProperty nulls must not also
                // shift Artboard-local ids (`import_stack.hpp:93-103`).
                None if null_object_consumers.get(relative_index)
                    == Some(&Some(NullObjectConsumer::Artboard)) =>
                {
                    Some(None)
                }
                None => None,
                Some(object) if runtime_object_is_cpp_script_input(object) => {
                    // The exporter numbers inputs with nonzero parent ids,
                    // even when their owner or the input fails to import.
                    if object.uint_property("parentId").unwrap_or(0) != 0 {
                        Some(
                            (import_statuses.get(file_index)
                                == Some(&RuntimeImportStatus::Imported))
                            .then_some(file_index),
                        )
                    } else {
                        None
                    }
                }
                Some(object) if runtime_object_is_cpp_artboard_local(object) => {
                    if import_statuses.get(file_index) == Some(&RuntimeImportStatus::Imported) {
                        Some(Some(file_index))
                    } else {
                        Some(None)
                    }
                }
                Some(_) => None,
            }
        })
        .collect()
}

/// The null-object owners of `objects[range]`, indexed from `range.0`.
///
/// A range that opens with an imported Artboard starts with that importer
/// latest. Every importer that can own a null is either that Artboard or one
/// added after it, so nothing before the range can own a null inside it, and
/// the range is replayed on its own. Any other range replays the whole file.
fn range_null_object_consumers(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
    range: (usize, usize),
) -> Vec<Option<NullObjectConsumer>> {
    let opens_with_artboard = import_statuses.get(range.0) == Some(&RuntimeImportStatus::Imported)
        && objects
            .get(range.0)
            .and_then(|object| object.as_ref())
            .and_then(|object| definition_by_type_key(object.type_key))
            .is_some_and(|definition| definition.name == "Artboard");
    if opens_with_artboard {
        let statuses = &import_statuses
            [range.0.min(import_statuses.len())..range.1.min(import_statuses.len())];
        return runtime_null_object_consumers(&objects[range.0..range.1], statuses);
    }
    let mut consumers = runtime_null_object_consumers(&objects[..range.1], import_statuses);
    consumers.drain(..range.0);
    consumers
}

fn runtime_null_object_consumers(
    objects: &[Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) -> Vec<Option<NullObjectConsumer>> {
    let mut last_added = Vec::new();
    objects
        .iter()
        .enumerate()
        .map(|(file_index, object)| {
            if import_statuses.get(file_index) == Some(&RuntimeImportStatus::NullObject) {
                return last_added
                    .iter()
                    .rev()
                    .find_map(|key: &ImportStackKey| key.null_object_consumer());
            }

            if import_statuses.get(file_index) != Some(&RuntimeImportStatus::Imported) {
                return None;
            }
            let Some(definition) = object
                .as_ref()
                .and_then(|object| definition_by_type_key(object.type_key))
            else {
                return None;
            };
            let key = match definition.name {
                "Artboard" => Some(ImportStackKey::Artboard),
                "KeyedProperty" => Some(ImportStackKey::KeyedProperty),
                "StateMachine" => Some(ImportStackKey::StateMachine),
                "StateMachineLayer" => Some(ImportStackKey::StateMachineLayer),
                _ => None,
            };
            if let Some(key) = key {
                replay_import_stack_make_latest(&mut last_added, key);
            }
            None
        })
        .collect()
}

fn validate_cpp_artboard_local_slots(
    slots: &mut [Option<usize>],
    objects: &[Option<RuntimeObject>],
) {
    for _ in 0..100 {
        let mut changed = false;
        for index in 1..slots.len() {
            if !cpp_artboard_local_slot_is_valid(index, slots, objects) {
                slots[index] = None;
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }
}

fn cpp_artboard_local_slot_is_valid(
    index: usize,
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> bool {
    let Some(file_index) = slots[index] else {
        return true;
    };
    let Some(object) = objects[file_index].as_ref() else {
        return true;
    };
    let Some(definition) = definition_by_type_key(object.type_key) else {
        return false;
    };

    if definition.name == "Artboard" {
        return true;
    }

    if definition.is_a("Component") {
        let Some(parent) = local_object_reference(slots, objects, object.uint_property("parentId"))
        else {
            return false;
        };
        let component_list_machine_selection =
            definition.is_a("NestedAnimation") && parent.type_name == "ArtboardListMapRule";
        if !runtime_object_is_container_component(parent) && !component_list_machine_selection {
            return false;
        }
    }

    if definition.is_a("TargetedConstraint") {
        return match local_object_reference(slots, objects, object.uint_property("targetId")) {
            Some(target) => runtime_object_is_cpp_transform_component(target),
            None => !cpp_targeted_constraint_requires_target(definition.name),
        };
    }

    if definition.is_a("NestedAnimation") {
        let Some(parent) = local_object_reference(slots, objects, object.uint_property("parentId"))
        else {
            return false;
        };
        return runtime_object_is_cpp_nested_artboard(parent)
            || parent.type_name == "ArtboardListMapRule";
    }

    if definition.is_a("TextStyle") {
        let Some(parent) = local_object_reference(slots, objects, object.uint_property("parentId"))
        else {
            return false;
        };
        return runtime_object_is_cpp_text_interface(parent);
    }

    if definition.name == "ScrollBarConstraint" {
        let Some(scroll_constraint) =
            local_object_reference(slots, objects, object.uint_property("scrollConstraintId"))
        else {
            return false;
        };
        return runtime_object_is_cpp_scroll_constraint(scroll_constraint);
    }

    if definition.name == "Feather" {
        let Some(parent) = local_object_reference(slots, objects, object.uint_property("parentId"))
        else {
            return false;
        };
        return runtime_object_is_cpp_shape_paint(parent);
    }

    if definition.name == "ArtboardListMapRule" {
        return artboard_list_map_rule::on_added_dirty_parent_is_valid(object, slots, objects);
    }

    // Upstream 785bca185: DrawTarget::validate requires its drawableId to
    // resolve to a Drawable, as Artboard::initialize dereferences it.
    if definition.name == "DrawTarget" {
        return local_object_reference(slots, objects, object.uint_property("drawableId"))
            .is_some_and(runtime_object_is_cpp_drawable);
    }

    // Upstream d97479357: PaintImage::validate requires a ShapePaint parent.
    if definition.name == "PaintImage" {
        return local_object_reference(slots, objects, object.uint_property("parentId"))
            .is_some_and(runtime_object_is_cpp_shape_paint);
    }

    true
}

fn local_object_reference<'a>(
    slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
    id: Option<u64>,
) -> Option<&'a RuntimeObject> {
    let id = usize::try_from(id?).ok()?;
    let file_index = slots.get(id).and_then(|slot| *slot)?;
    objects.get(file_index).and_then(|object| object.as_ref())
}

fn local_object_reference_with_local_index<'a>(
    slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
    id: Option<u64>,
) -> Option<(usize, &'a RuntimeObject)> {
    let local_index = usize::try_from(id?).ok()?;
    let file_index = slots.get(local_index).and_then(|slot| *slot)?;
    let object = objects.get(file_index).and_then(|object| object.as_ref())?;
    Some((local_index, object))
}

fn cpp_keyed_object_target<'a>(
    keyed_object: &RuntimeObject,
    slots: &[Option<usize>],
    objects: &'a [Option<RuntimeObject>],
) -> Option<&'a RuntimeObject> {
    local_object_reference(slots, objects, keyed_object.uint_property("objectId"))
}

fn cpp_keyed_object_supports_property(
    keyed_object: &RuntimeObject,
    keyed_property: &RuntimeObject,
    slots: &[Option<usize>],
    objects: &[Option<RuntimeObject>],
) -> bool {
    let Some(property_key) = keyed_property.uint_property("propertyKey") else {
        return false;
    };
    let Ok(property_key) = u16::try_from(property_key) else {
        return false;
    };
    let Some(target) = cpp_keyed_object_target(keyed_object, slots, objects) else {
        return false;
    };

    object_supports_property(target.type_key, property_key)
}

fn runtime_object_is_cpp_artboard_local(object: &RuntimeObject) -> bool {
    if runtime_object_is_cpp_script_input(object) {
        return object.uint_property("parentId").unwrap_or(0) != 0;
    }
    definition_by_type_key(object.type_key).is_some_and(definition_is_cpp_artboard_local)
}

fn runtime_object_is_cpp_script_input(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.name.starts_with("ScriptInput"))
}

fn definition_is_cpp_artboard_local(definition: &'static Definition) -> bool {
    (definition.is_a("Component") && !definition.is_a("ScrollPhysics"))
        || definition.is_a("KeyFrameInterpolator")
        || definition.is_a("UserInput")
}

fn runtime_object_is_container_component(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.is_a("ContainerComponent"))
}

fn runtime_object_is_cpp_artboard_component_list(object: &RuntimeObject) -> bool {
    object.type_name == "ArtboardComponentList"
}

fn runtime_object_is_cpp_transform_component(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.is_a("TransformComponent"))
}

fn runtime_object_is_cpp_bone(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("Bone"))
}

fn runtime_object_is_cpp_mesh_vertex(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("MeshVertex"))
}

fn runtime_object_is_cpp_path(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("Path"))
}

fn runtime_object_is_cpp_path_vertex(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("PathVertex"))
}

fn runtime_object_is_cpp_shape(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("Shape"))
}

fn runtime_object_is_cpp_weight(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("Weight"))
}

fn runtime_object_is_cpp_skinnable(object: &RuntimeObject) -> bool {
    matches!(object.type_name, "Mesh" | "PointsPath")
}

fn runtime_object_is_cpp_nested_artboard(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.is_a("NestedArtboard"))
}

fn runtime_object_is_cpp_effects_container(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.is_a("ShapePaint") || definition.name == "GroupEffect")
}

fn runtime_object_is_cpp_drawable(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("Drawable"))
}

fn runtime_object_is_cpp_shape_paint(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("ShapePaint"))
}

fn runtime_object_is_cpp_shape_paint_container(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| {
        matches!(
            definition.name,
            "Artboard"
                | "LayoutComponent"
                | "Shape"
                | "TextStylePaint"
                | "ForegroundLayoutDrawable"
                | "TextInputCursor"
                | "TextInputSelection"
                | "TextInputText"
                | "TextInputSelectedText"
        )
    })
}

fn runtime_object_is_cpp_n_slicer_details(object: &RuntimeObject) -> bool {
    cpp_type_name_is_n_slicer_details(object.type_name)
}

fn cpp_type_name_is_n_slicer_details(type_name: &'static str) -> bool {
    matches!(type_name, "NSlicer" | "NSlicedNode")
}

fn runtime_object_is_cpp_shape_paint_mutator(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(definition_is_cpp_shape_paint_mutator)
}

fn runtime_object_is_cpp_linear_gradient(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.is_a("LinearGradient"))
}

fn runtime_object_is_cpp_gradient_stop(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.name == "GradientStop")
}

fn runtime_object_is_cpp_feather(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.name == "Feather")
}

fn runtime_object_is_cpp_registered_stroke_effect(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(cpp_stroke_effect_requires_effects_container)
}

fn runtime_object_is_cpp_group_effect(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.name == "GroupEffect")
}

fn runtime_object_is_cpp_text_style(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.is_a("TextStyle"))
}

fn runtime_object_is_cpp_text_interface(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| matches!(definition.name, "Text" | "TextInput"))
}

fn runtime_object_is_cpp_text_input(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key).is_some_and(|definition| definition.name == "TextInput")
}

fn runtime_object_is_cpp_scroll_constraint(object: &RuntimeObject) -> bool {
    definition_by_type_key(object.type_key)
        .is_some_and(|definition| definition.name == "ScrollConstraint")
}

fn cpp_targeted_constraint_requires_target(type_name: &str) -> bool {
    !matches!(
        type_name,
        "RotationConstraint" | "ScaleConstraint" | "TranslationConstraint"
    )
}

fn cpp_stroke_effect_requires_effects_container(definition: &'static Definition) -> bool {
    matches!(
        definition.name,
        "DashPath" | "TargetEffect" | "TrimPath" | "ScriptedPathEffect"
    )
}

fn definition_is_cpp_shape_paint_mutator(definition: &'static Definition) -> bool {
    definition.name == "SolidColor" || definition.is_a("LinearGradient")
}

fn cpp_trim_path_mode_is_valid(value: u64) -> bool {
    matches!(value, 1 | 2)
}

fn cpp_drawable_blend_mode_is_valid(value: u8) -> bool {
    matches!(value, 3 | 14..=28)
}

fn apply_cpp_import_mutations(
    objects: &mut [Option<RuntimeObject>],
    import_statuses: &[RuntimeImportStatus],
) {
    importers::backboard_importer::normalize_file_asset_ids(objects, import_statuses);
}

fn read_runtime_object(
    reader: &mut BinaryReader<'_>,
    header: &RuntimeHeader,
    id: u32,
    property_budget: &mut RuntimePropertyBudget,
) -> Result<Option<RuntimeObject>> {
    let raw_type_key = read_cpp_int_var_uint(reader, "object type key")?;
    let definition_type_key = u16::try_from(raw_type_key).ok();
    let definition = definition_type_key
        .and_then(definition_by_type_key)
        .filter(|definition| !definition.abstract_);

    let mut properties = Vec::new();
    let mut property_slots: std::collections::HashMap<u64, u32> = std::collections::HashMap::new();
    let mut skipped_properties = Vec::new();

    loop {
        let property_key = to_u16(reader.read_var_uint()?, "property key")?;
        if property_key == 0 {
            break;
        }
        // Count every serialized occurrence, rather than only retained unique
        // properties. Unknown, skipped, duplicate, and ultimately-null object
        // properties all consume decode work and can otherwise amplify a tiny
        // record into a large temporary allocation.
        property_budget.reserve(1, "runtime object properties")?;

        let Some(definition) = definition else {
            let field = match skip_unknown_property(reader, header, property_key)
                .with_context(|| format!("skipping property {property_key} on unknown object"))?
            {
                UnknownPropertySkip::Skipped { field } => field,
                UnknownPropertySkip::MissingToc => {
                    bail!("Unknown property key {property_key}, missing from property ToC.")
                }
            };
            skipped_properties.push(SkippedProperty {
                key: property_key,
                name: None,
                owner: None,
                reason: SkipReason::UnknownObject,
                field,
                value: None,
                bitmask_passthrough: None,
            });
            continue;
        };

        let Some((owner, property)) =
            property_by_primary_key_in_hierarchy(definition, property_key)
        else {
            let field = match skip_unknown_property(reader, header, property_key)? {
                UnknownPropertySkip::Skipped { field } => field,
                UnknownPropertySkip::MissingToc => {
                    bail!("Unknown property key {property_key}, missing from property ToC.")
                }
            };
            skipped_properties.push(SkippedProperty {
                key: property_key,
                name: None,
                owner: None,
                reason: SkipReason::UnknownProperty,
                field,
                value: None,
                bitmask_passthrough: None,
            });
            continue;
        };

        if property.deserializes {
            let value = read_field_value(reader, property)?;
            upsert_decoded_runtime_property(
                &mut properties,
                &mut property_slots,
                RuntimeProperty {
                    key: property_key,
                    name: property.name,
                    owner,
                    value,
                },
            );
        } else {
            let skipped =
                skip_known_non_deserialized_property(reader, header, property_key, property)?;
            let (field, value) = match skipped {
                KnownPropertySkip::Skipped { field, value } => (field, value),
                KnownPropertySkip::MissingToc => {
                    bail!("Unknown property key {property_key}, missing from property ToC.")
                }
            };
            skipped_properties.push(SkippedProperty {
                key: property_key,
                name: Some(property.name),
                owner: Some(owner),
                reason: skip_reason_for_property(property),
                field,
                value,
                bitmask_passthrough: property.bitmask_passthrough.map(Into::into),
            });
        }
    }

    let Some(definition) = definition else {
        return Ok(None);
    };

    Ok(Some(RuntimeObject {
        id,
        type_key: definition_type_key.expect("known generated type keys fit in u16"),
        type_name: definition.name,
        rust_variant: definition.rust_variant,
        properties,
        skipped_properties,
    }))
}

fn upsert_decoded_runtime_property(
    properties: &mut Vec<RuntimeProperty>,
    property_slots: &mut std::collections::HashMap<u64, u32>,
    property: RuntimeProperty,
) {
    let key = u64::from(property.key);
    if let Some(&index) = property_slots.get(&key) {
        properties[index as usize] = property;
    } else {
        property_slots.insert(key, properties.len() as u32);
        properties.push(property);
    }
}

fn upsert_runtime_property(properties: &mut Vec<RuntimeProperty>, property: RuntimeProperty) {
    if let Some(existing) = properties
        .iter_mut()
        .find(|existing| existing.key == property.key)
    {
        *existing = property;
    } else {
        properties.push(property);
    }
}

/// The property whose primary key is `key` on `definition` or its nearest
/// ancestor, with the name of the definition that declares it. The schema's
/// generated `(type, key)` table also answers alternate keys, so only its
/// primary-key answers are taken.
fn property_by_primary_key_in_hierarchy(
    definition: &'static Definition,
    key: u16,
) -> Option<(&'static str, &'static Property)> {
    nux_schema::property_by_key_in_hierarchy(definition.type_key.int, key)
        .filter(|(_, property)| property.key.int == key)
}

/// The ancestor walk by name the generated table replaced, kept to prove
/// the two agree on every definition and key.
#[cfg(test)]
fn property_by_primary_key_in_hierarchy_walk(
    definition: &'static Definition,
    key: u16,
) -> Option<(&'static str, &'static Property)> {
    definition
        .properties
        .iter()
        .find(|property| property.key.int == key)
        .map(|property| (definition.name, property))
        .or_else(|| {
            definition.ancestors.iter().find_map(|ancestor| {
                let definition = nux_schema::definition_by_name(ancestor)?;
                definition
                    .properties
                    .iter()
                    .find(|property| property.key.int == key)
                    .map(|property| (*ancestor, property))
            })
        })
}

fn property_by_name_in_hierarchy(
    definition: &'static Definition,
    name: &str,
) -> Option<&'static Property> {
    definition
        .properties
        .iter()
        .find(|property| property.name == name)
        .or_else(|| {
            definition.ancestors.iter().find_map(|ancestor| {
                let definition = nux_schema::definition_by_name(ancestor)?;
                definition
                    .properties
                    .iter()
                    .find(|property| property.name == name)
            })
        })
}

enum UnknownPropertySkip {
    Skipped { field: Option<&'static str> },
    MissingToc,
}

enum KnownPropertySkip {
    Skipped {
        field: Option<&'static str>,
        value: Option<FieldValue>,
    },
    MissingToc,
}

fn skip_known_non_deserialized_property(
    reader: &mut BinaryReader<'_>,
    header: &RuntimeHeader,
    key: u16,
    property: &Property,
) -> Result<KnownPropertySkip> {
    if let Some(field) = core_registry_field_kind_by_property_key(key) {
        return read_core_registry_fallback_value(reader, field, property);
    }

    let Some(field) = header.field_for_property(key) else {
        return Ok(KnownPropertySkip::MissingToc);
    };
    let value = read_header_fallback_value(reader, field, property)?;
    Ok(KnownPropertySkip::Skipped {
        field: Some(header_field_name(field)),
        value: Some(value),
    })
}

fn skip_unknown_property(
    reader: &mut BinaryReader<'_>,
    header: &RuntimeHeader,
    key: u16,
) -> Result<UnknownPropertySkip> {
    if let Some(field) = core_registry_field_kind_by_property_key(key) {
        return skip_core_registry_value(reader, field);
    }

    let Some(field) = header.field_for_property(key) else {
        return Ok(UnknownPropertySkip::MissingToc);
    };
    skip_header_value(reader, field)?;
    Ok(UnknownPropertySkip::Skipped {
        field: Some(header_field_name(field)),
    })
}

fn skip_core_registry_value(
    reader: &mut BinaryReader<'_>,
    field: CoreRegistryFieldKind,
) -> Result<UnknownPropertySkip> {
    match field {
        CoreRegistryFieldKind::Uint => {
            // Uint64 deliberately shares the uint field id. Unknown fields do
            // not carry enough schema to select a narrower C++ storage type,
            // so consume the full raw varuint64 just like File::readRuntimeObject.
            reader.read_var_uint()?;
        }
        CoreRegistryFieldKind::Int => {
            reader.read_var_uint()?;
        }
        CoreRegistryFieldKind::StringOrBytes => {
            reader.read_string()?;
        }
        CoreRegistryFieldKind::Double => {
            reader.read_f32()?;
        }
        CoreRegistryFieldKind::Color => {
            reader.read_u32()?;
        }
        CoreRegistryFieldKind::Bool => {
            reader.read_byte()?;
        }
    }

    Ok(UnknownPropertySkip::Skipped {
        field: Some(core_registry_field_name(field)),
    })
}

fn read_core_registry_fallback_value(
    reader: &mut BinaryReader<'_>,
    field: CoreRegistryFieldKind,
    property: &Property,
) -> Result<KnownPropertySkip> {
    let value = match field {
        CoreRegistryFieldKind::Uint => {
            // File::readRuntimeObject skips a full varuint64 after deserialize
            // declines a property, even when its declared storage is uint32.
            FieldValue::Uint(reader.read_var_uint()?)
        }
        CoreRegistryFieldKind::Int => {
            FieldValue::Int(read_known_int_field(reader, property, "int field")?)
        }
        CoreRegistryFieldKind::StringOrBytes => read_string_or_bytes_value(reader, property)?,
        CoreRegistryFieldKind::Double => FieldValue::Double(reader.read_f32()?),
        CoreRegistryFieldKind::Color => FieldValue::Color(reader.read_u32()?),
        CoreRegistryFieldKind::Bool => FieldValue::Bool(reader.read_byte()? == 1),
    };

    Ok(KnownPropertySkip::Skipped {
        field: Some(core_registry_field_name(field)),
        value: Some(value),
    })
}

fn read_header_fallback_value(
    reader: &mut BinaryReader<'_>,
    field: HeaderFieldKind,
    property: &Property,
) -> Result<FieldValue> {
    Ok(match field {
        HeaderFieldKind::Uint if property.runtime_type == FieldKind::Int => {
            FieldValue::Int(read_known_int_field(reader, property, "header int field")?)
        }
        HeaderFieldKind::Uint => FieldValue::Uint(read_known_uint_field(
            reader,
            property,
            "header uint field",
        )?),
        HeaderFieldKind::StringOrBytes => read_string_or_bytes_value(reader, property)?,
        HeaderFieldKind::Double => FieldValue::Double(reader.read_f32()?),
        HeaderFieldKind::Color => FieldValue::Color(reader.read_u32()?),
    })
}

fn skip_header_value(reader: &mut BinaryReader<'_>, kind: HeaderFieldKind) -> Result<()> {
    match kind {
        HeaderFieldKind::Uint => {
            // Header field id 0 is shared by uint32 and uint64. Unknown
            // properties therefore have to consume the full raw varuint.
            reader.read_var_uint()?;
        }
        HeaderFieldKind::StringOrBytes => {
            reader.read_length_prefixed_bytes()?;
        }
        HeaderFieldKind::Double => {
            reader.read_f32()?;
        }
        HeaderFieldKind::Color => {
            reader.read_u32()?;
        }
    }
    Ok(())
}

fn skip_reason_for_property(property: &Property) -> SkipReason {
    if property.bitmask_passthrough.is_some() {
        SkipReason::BitmaskPassthroughProperty
    } else if property.passthrough {
        SkipReason::PassthroughProperty
    } else {
        SkipReason::NonStoredProperty
    }
}

fn preview_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

fn decode_cpp_u32_id_list(bytes: &[u8]) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut offset = 0;

    while offset < bytes.len() {
        let (value, len) = read_cpp_embedded_var_uint64(&bytes[offset..]);
        if len == 0 {
            ids.push(0);
            break;
        }
        offset += len;

        if value > u64::from(u32::MAX) {
            ids.push(0);
            break;
        }

        ids.push(value as u32);
    }

    ids
}

fn read_cpp_embedded_var_uint64(bytes: &[u8]) -> (u64, usize) {
    let mut result = 0u64;
    let mut shift = 0u8;

    for (index, byte) in bytes.iter().copied().enumerate() {
        result |= u64::from(byte & 0x7f).wrapping_shl(u32::from(shift));
        shift = shift.wrapping_add(7);

        if byte & 0x80 == 0 {
            return (result, index + 1);
        }
    }

    (0, 0)
}

fn core_registry_field_name(kind: CoreRegistryFieldKind) -> &'static str {
    match kind {
        CoreRegistryFieldKind::Uint => "uint",
        CoreRegistryFieldKind::Int => "int",
        CoreRegistryFieldKind::StringOrBytes => "stringOrBytes",
        CoreRegistryFieldKind::Double => "double",
        CoreRegistryFieldKind::Color => "color",
        CoreRegistryFieldKind::Bool => "bool",
    }
}

fn header_field_name(kind: HeaderFieldKind) -> &'static str {
    match kind {
        HeaderFieldKind::Uint => "uint",
        HeaderFieldKind::StringOrBytes => "stringOrBytes",
        HeaderFieldKind::Double => "double",
        HeaderFieldKind::Color => "color",
    }
}

fn to_u16(value: u64, label: &str) -> Result<u16> {
    u16::try_from(value).with_context(|| format!("{label} {value} does not fit in u16"))
}

fn read_cpp_int_var_uint(reader: &mut BinaryReader<'_>, label: &str) -> Result<u64> {
    let value = reader.read_var_uint()?;
    if value > i32::MAX as u64 {
        bail!("{label} {value} does not fit in C++ int");
    }
    Ok(value)
}

#[cfg(test)]
mod file_global_state_machine_import_tests {
    use super::{
        FixtureProperty, FixtureRecord, FixtureValue, RuntimeFile, compute_import_statuses,
        cpp_property_key, definition_by_name,
    };

    fn record(type_name: &str) -> FixtureRecord {
        FixtureRecord {
            type_key: definition_by_name(type_name)
                .expect("schema type")
                .type_key
                .int,
            properties: Vec::new(),
        }
    }

    fn uint_record(type_name: &str, property_name: &str, value: u64) -> FixtureRecord {
        uint_properties_record(type_name, &[(property_name, value)])
    }

    fn uint_properties_record(type_name: &str, properties: &[(&str, u64)]) -> FixtureRecord {
        FixtureRecord {
            type_key: definition_by_name(type_name)
                .expect("schema type")
                .type_key
                .int,
            properties: properties
                .iter()
                .map(|(property_name, value)| FixtureProperty {
                    key: u16::try_from(cpp_property_key(type_name, property_name))
                        .expect("schema property key"),
                    value: FixtureValue::Uint(*value),
                })
                .collect(),
        }
    }

    fn with_trailing_unknown(mut file: RuntimeFile) -> RuntimeFile {
        file.objects.push(None);
        file.import_statuses = compute_import_statuses(&file.objects, true);
        file
    }

    fn with_leading_dropped_artboard(mut file: RuntimeFile) -> RuntimeFile {
        let mut dropped_artboard = file.artboard(0).expect("imported Artboard").clone();
        for object in file.objects.iter_mut().flatten() {
            object.id += 1;
        }
        dropped_artboard.id = 0;
        file.objects.insert(0, Some(dropped_artboard));
        file.import_statuses = compute_import_statuses(&file.objects, true);
        assert!(
            !matches!(
                file.import_statuses.first(),
                Some(super::RuntimeImportStatus::Imported)
            ),
            "an Artboard authored before the Backboard must be dropped by C++ import",
        );
        file
    }

    #[test]
    fn layer_cursor_survives_a_later_artboard_and_state_machine_cursor_change() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("Artboard"),
            record("StateMachine"),
            // ImportStack's StateMachineLayer key was not replaced, so this
            // state remains on Artboard A's StateMachine layer.
            record("AnimationState"),
        ])
        .expect("cross-artboard importer fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].layers.len(), 1);
        assert_eq!(first[0].layers[0].states.len(), 4);
        assert_eq!(file.artboard_state_machine_graphs(1).len(), 1);
        assert!(file.artboard_state_machine_graphs(1)[0].layers.is_empty());
    }

    #[test]
    fn dropped_artboard_does_not_shift_imported_artboard_owner_ranges() {
        let file = with_leading_dropped_artboard(
            RuntimeFile::from_fixture_records(vec![
                record("Backboard"),
                record("Artboard"),
                record("CubicEaseInterpolator"),
                record("Event"),
                record("StateMachine"),
                record("StateMachineLayer"),
                record("AnyState"),
                record("EntryState"),
                record("ExitState"),
                record("AnimationState"),
                uint_record("StateMachineFireEvent", "eventId", 2),
                uint_properties_record(
                    "StateTransition",
                    &[("stateToId", 0), ("interpolatorId", 1)],
                ),
            ])
            .expect("valid imported-Artboard owner fixture"),
        );

        assert_eq!(file.artboards().len(), 1);
        let slots = file
            .artboard_local_object_slots(0)
            .expect("valid Artboard local table");
        assert_eq!(
            slots
                .get(1)
                .and_then(|slot| *slot)
                .map(|object| object.type_name),
            Some("CubicEaseInterpolator"),
        );
        assert_eq!(
            slots
                .get(2)
                .and_then(|slot| *slot)
                .map(|object| object.type_name),
            Some("Event"),
        );

        let graphs = file.artboard_state_machine_graphs(0);
        let state = graphs[0].layers[0].states.last().expect("AnimationState");
        assert_eq!(
            state.fire_actions[0].event.map(|event| event.type_name),
            Some("Event"),
            "the StateMachine owner must resolve through the imported Artboard's local table",
        );
        assert_eq!(
            state.transitions[0]
                .interpolator
                .map(|interpolator| interpolator.type_name),
            Some("CubicEaseInterpolator"),
            "the owning Artboard initialization boundary must ignore the dropped Artboard record",
        );
    }

    #[test]
    fn unknown_object_is_owned_by_exactly_one_latest_importer() {
        let artboard_null = with_trailing_unknown(
            RuntimeFile::from_fixture_records(vec![record("Backboard"), record("Artboard")])
                .expect("artboard null-owner fixture imports"),
        );
        assert_eq!(
            artboard_null.artboard_local_object_slots(0).unwrap().len(),
            2,
            "ArtboardImporter owns the trailing unknown as one null local slot",
        );

        let state_machine_null = with_trailing_unknown(
            RuntimeFile::from_fixture_records(vec![
                record("Backboard"),
                record("Artboard"),
                record("StateMachine"),
            ])
            .expect("state-machine null-owner fixture imports"),
        );
        assert_eq!(
            state_machine_null
                .artboard_local_object_slots(0)
                .unwrap()
                .len(),
            1,
            "StateMachineImporter-owned null must not also shift Artboard ids",
        );
        assert_eq!(
            state_machine_null.artboard_state_machine_graphs(0)[0]
                .inputs
                .len(),
            1,
            "the same null remains the StateMachine input slot",
        );

        let layer_null = with_trailing_unknown(
            RuntimeFile::from_fixture_records(vec![
                record("Backboard"),
                record("Artboard"),
                record("StateMachine"),
                record("StateMachineLayer"),
                record("AnyState"),
                record("EntryState"),
                record("ExitState"),
            ])
            .expect("layer null-owner fixture imports"),
        );
        assert_eq!(
            layer_null.artboard_local_object_slots(0).unwrap().len(),
            1,
            "StateMachineLayerImporter-owned null must not also shift Artboard ids",
        );
        assert_eq!(
            layer_null.artboard_state_machine_graphs(0)[0].layers[0]
                .states
                .len(),
            4,
            "the same null remains the generic LayerState occurrence",
        );

        let mut keyed_property_null = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("LinearAnimation"),
            record("KeyedObject"),
            record("KeyedProperty"),
            FixtureRecord {
                type_key: definition_by_name("Shape").unwrap().type_key.int,
                properties: vec![FixtureProperty {
                    key: 5,
                    value: FixtureValue::Uint(0),
                }],
            },
        ])
        .expect("keyed-property null-owner fixture imports");
        let mut shape = keyed_property_null
            .objects
            .pop()
            .flatten()
            .expect("trailing Shape");
        shape.id += 1;
        keyed_property_null.objects.push(None);
        keyed_property_null.objects.push(Some(shape));
        keyed_property_null.import_statuses =
            compute_import_statuses(&keyed_property_null.objects, true);
        let slots = keyed_property_null.artboard_local_object_slots(0).unwrap();
        assert_eq!(
            slots.len(),
            2,
            "KeyedPropertyImporter-owned null must not also shift Artboard ids",
        );
        assert_eq!(slots[1].map(|object| object.type_name), Some("Shape"));
        assert_eq!(
            keyed_property_null.artboard_state_machine_graphs(0)[0].layers[0]
                .states
                .len(),
            3,
            "KeyedPropertyImporter swallows the null without adding a generic layer state",
        );
    }

    #[test]
    fn delayed_animation_state_uses_the_artboard_captured_by_its_layer_importer() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("LinearAnimation"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("Artboard"),
            record("LinearAnimation"),
            // The latest Layer importer still belongs to the first Artboard,
            // even though the mutable Artboard cursor now names the second.
            uint_record("AnimationState", "animationId", 0),
        ])
        .expect("captured-layer-artboard fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        let delayed_state = first[0].layers[0].states.last().unwrap();
        assert_eq!(
            delayed_state.animation.map(|animation| animation.id),
            Some(2),
            "StateMachineLayerImporter resolves against its captured first Artboard",
        );
        assert_ne!(
            delayed_state.animation.map(|animation| animation.id),
            Some(9),
            "the later Artboard's animation table must not leak into the old layer",
        );
    }

    #[test]
    fn layer_created_under_a_later_artboard_captures_that_later_animation_table() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("LinearAnimation"),
            record("StateMachine"),
            // StateMachineImporter A survives, while the latest Artboard
            // importer becomes B before the layer is constructed.
            record("Artboard"),
            record("LinearAnimation"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            uint_record("AnimationState", "animationId", 0),
        ])
        .expect("layer-captured later-Artboard fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        let state = first[0].layers[0].states.last().unwrap();
        assert_eq!(
            state.animation.map(|animation| animation.id),
            Some(5),
            "the layer importer captures Artboard B even though the layer belongs to StateMachine A",
        );
        assert_ne!(state.animation.map(|animation| animation.id), Some(2));
    }

    #[test]
    fn delayed_blend_animation_uses_the_record_time_artboard_importer() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("LinearAnimation"),
            record("StateMachine"),
            record("StateMachineNumber"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("BlendStateDirect"),
            record("Artboard"),
            record("LinearAnimation"),
            FixtureRecord {
                type_key: definition_by_name("BlendAnimationDirect")
                    .unwrap()
                    .type_key
                    .int,
                properties: vec![
                    FixtureProperty {
                        key: 165,
                        value: FixtureValue::Uint(0),
                    },
                    FixtureProperty {
                        key: 168,
                        value: FixtureValue::Uint(0),
                    },
                ],
            },
        ])
        .expect("record-time BlendAnimation Artboard fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        let blend = &first[0].layers[0].states.last().unwrap().blend_animations[0];
        assert_eq!(
            blend.animation.map(|animation| animation.id),
            Some(11),
            "BlendAnimation::import uses the Artboard importer latest for its own record",
        );
        assert_ne!(blend.animation.map(|animation| animation.id), Some(2));
    }

    #[test]
    fn delayed_fire_event_resolves_against_the_state_machine_owner_artboard() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("Event"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("AnimationState"),
            record("Artboard"),
            record("Event"),
            // Both Artboards expose an Event at local id 1. The fire action is
            // still owned by the first StateMachine occurrence.
            uint_record("StateMachineFireEvent", "eventId", 1),
        ])
        .expect("state-machine-owner event fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        let action = &first[0].layers[0].states.last().unwrap().fire_actions[0];
        assert_eq!(action.event.map(|event| event.id), Some(2));
        assert_ne!(action.event.map(|event| event.id), Some(10));
    }

    #[test]
    fn transition_added_after_its_owner_artboard_resolved_keeps_null_interpolator() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("CubicEaseInterpolator"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("AnimationState"),
            // Replacing the Artboard importer initializes the first Artboard
            // before the transition below is attached through the still-latest
            // LayerState importer.
            record("Artboard"),
            record("CubicEaseInterpolator"),
            uint_properties_record(
                "StateTransition",
                &[("stateToId", 0), ("interpolatorId", 1)],
            ),
        ])
        .expect("late-transition importer fixture imports");

        let first = file.artboard_state_machine_graphs(0);
        let transition = &first[0].layers[0].states.last().unwrap().transitions[0];
        assert!(
            transition.interpolator.is_none(),
            "C++ already ran the owner Artboard's onAddedDirty pass, so the late transition cannot resolve an interpolator",
        );
    }

    #[test]
    fn transition_added_after_its_layer_importer_resolved_keeps_null_target() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
            record("AnimationState"),
            // Installing layer 1 resolves layer 0. Until the first state for
            // layer 1 appears, LayerStateImporter still points at layer 0's
            // AnimationState.
            record("StateMachineLayer"),
            uint_record("StateTransition", "stateToId", 0),
            record("AnyState"),
            record("EntryState"),
            record("ExitState"),
        ])
        .expect("late transition after layer resolution imports");

        let graphs = file.artboard_state_machine_graphs(0);
        let transition = &graphs[0].layers[0].states.last().unwrap().transitions[0];
        assert_eq!(transition.state_to_index, None);
        assert!(transition.state_to.is_none());
    }

    #[test]
    fn layer_added_after_its_owner_artboard_initialized_skips_system_state_validation() {
        let file = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("StateMachine"),
            // Replacing Artboard A initializes its existing StateMachine.
            record("Artboard"),
            // StateMachineImporter A is still latest, so this layer attaches to
            // A after A's onAddedDirty validation has already completed.
            record("StateMachineLayer"),
        ])
        .expect("late layer without system states matches pinned C++ import");

        let graphs = file.artboard_state_machine_graphs(0);
        assert_eq!(graphs[0].layers.len(), 1);
        assert!(graphs[0].layers[0].states.is_empty());
    }

    #[test]
    fn system_state_added_after_owner_artboard_initialization_cannot_repair_earlier_failure() {
        let error = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            record("StateMachine"),
            record("StateMachineLayer"),
            record("AnyState"),
            record("ExitState"),
            // Artboard A initializes here and rejects the missing EntryState.
            record("Artboard"),
            record("EntryState"),
        ])
        .expect_err("a state authored after initialization cannot repair the failed layer");
        assert!(
            error.to_string().contains("missing required EntryState"),
            "{error:#}",
        );
    }

    #[test]
    fn shape_paint_mutator_rejects_a_non_shape_paint_parent() {
        let error = RuntimeFile::from_fixture_records(vec![
            record("Backboard"),
            record("Artboard"),
            uint_record("Node", "parentId", 0),
            uint_record("SolidColor", "parentId", 1),
        ])
        .expect_err("ShapePaintMutator::initPaintMutator rejects a non-ShapePaint parent");

        assert!(
            error
                .to_string()
                .contains("has parent that is not ShapePaint"),
            "{error:#}",
        );
    }
}

#[cfg(test)]
mod uint_wire_tests {
    use super::{
        BinaryReader, CoreRegistryFieldKind, HeaderFieldKind, RuntimePropertyBudget,
        definition_by_name, read_known_uint_field, read_runtime_file_with_error_kind,
        read_runtime_file_with_scripting_with_limits, skip_core_registry_value, skip_header_value,
        validate_cpp_manifest_asset_with_budget,
    };

    fn encoded_var_uint(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            bytes.push(byte);
            if value == 0 {
                return bytes;
            }
        }
    }

    fn compact_runtime_file(object_count: usize) -> Vec<u8> {
        let mut bytes = b"RIVE".to_vec();
        bytes.extend_from_slice(&[7, 0, 0, 0]);
        for index in 0..object_count {
            let type_key = if index == 0 {
                definition_by_name("Backboard").expect("Backboard schema")
            } else {
                definition_by_name("Artboard").expect("Artboard schema")
            }
            .type_key
            .int;
            bytes.extend(encoded_var_uint(u64::from(type_key)));
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn bounded_reader_rejects_compact_object_n_plus_one_before_decoding_it() {
        const OBJECT_COUNT: usize = 64;
        let bytes = compact_runtime_file(OBJECT_COUNT);

        let exact =
            read_runtime_file_with_scripting_with_limits(&bytes, Some(OBJECT_COUNT), Some(0))
                .expect("the exact compact-record boundary imports");
        assert_eq!(exact.objects.len(), OBJECT_COUNT);

        let error =
            read_runtime_file_with_scripting_with_limits(&bytes, Some(OBJECT_COUNT - 1), Some(0))
                .expect_err("object N+1 exceeds the parser allocation boundary");
        assert!(
            error.to_string().contains("more than 63 runtime objects"),
            "{error:#}"
        );

        let mut malformed_next_record = compact_runtime_file(1);
        malformed_next_record.push(0x80);
        let error =
            read_runtime_file_with_scripting_with_limits(&malformed_next_record, Some(1), Some(0))
                .expect_err("the limit must fire before decoding malformed object N+1");
        assert!(
            error.to_string().contains("more than 1 runtime objects"),
            "{error:#}"
        );
    }

    fn runtime_file_with_repeated_double_property(
        type_key: u64,
        property_key: u64,
        complete_properties: usize,
        append_incomplete_property: bool,
    ) -> Vec<u8> {
        let mut bytes = b"RIVE".to_vec();
        bytes.extend_from_slice(&[7, 0, 0, 0]);
        bytes.extend(encoded_var_uint(type_key));
        for _ in 0..complete_properties {
            bytes.extend(encoded_var_uint(property_key));
            bytes.extend_from_slice(&1.0f32.to_le_bytes());
        }
        if append_incomplete_property {
            bytes.extend(encoded_var_uint(property_key));
        } else {
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn property_budget_counts_retained_skipped_duplicate_and_null_object_work() {
        const PROPERTY_COUNT: usize = 4;
        let node_type = u64::from(
            definition_by_name("Node")
                .expect("Node schema")
                .type_key
                .int,
        );

        // Alternate Node.x key 9 misses the generated deserialize switch and
        // is retained in skipped_properties after its global double fallback.
        let skipped =
            runtime_file_with_repeated_double_property(node_type, 9, PROPERTY_COUNT, false);
        let file =
            read_runtime_file_with_scripting_with_limits(&skipped, Some(1), Some(PROPERTY_COUNT))
                .expect("the exact skipped-property boundary imports");
        assert_eq!(
            file.object(0).expect("known Node").skipped_properties.len(),
            PROPERTY_COUNT
        );

        let malformed_next =
            runtime_file_with_repeated_double_property(node_type, 9, PROPERTY_COUNT, true);
        let error = read_runtime_file_with_scripting_with_limits(
            &malformed_next,
            Some(1),
            Some(PROPERTY_COUNT),
        )
        .expect_err("property N+1 must be rejected before its missing value is decoded");
        assert!(
            error.to_string().contains("runtime object properties"),
            "{error:#}"
        );

        // Primary Node.x key 13 is stored. Repeated occurrences overwrite one
        // retained slot, but every serialized occurrence still consumes the
        // aggregate budget without a linear scan through prior unique keys.
        let duplicate =
            runtime_file_with_repeated_double_property(node_type, 13, PROPERTY_COUNT, false);
        let file =
            read_runtime_file_with_scripting_with_limits(&duplicate, Some(1), Some(PROPERTY_COUNT))
                .expect("the exact duplicate-property boundary imports");
        assert_eq!(file.object(0).expect("known Node").properties.len(), 1);

        // Unknown objects become null slots, so their temporary skipped list
        // must be charged even though none of it survives in RuntimeFile.
        let unknown = runtime_file_with_repeated_double_property(70_000, 13, PROPERTY_COUNT, true);
        let error =
            read_runtime_file_with_scripting_with_limits(&unknown, Some(1), Some(PROPERTY_COUNT))
                .expect_err("null-object property N+1 must still hit the aggregate budget");
        assert!(
            error.to_string().contains("runtime object properties"),
            "{error:#}"
        );
    }

    #[test]
    fn header_property_budget_precedes_packed_field_allocation_and_decode() {
        const PROPERTY_COUNT: usize = 5;
        let mut exact = b"RIVE".to_vec();
        exact.extend_from_slice(&[7, 0, 0]);
        for _ in 0..PROPERTY_COUNT {
            exact.extend(encoded_var_uint(65_000));
        }
        exact.push(0);
        exact.extend(std::iter::repeat_n(0, PROPERTY_COUNT.div_ceil(4) * 4));

        read_runtime_file_with_scripting_with_limits(&exact, Some(0), Some(PROPERTY_COUNT))
            .expect("the exact header table boundary imports");

        let mut malformed_after_limit = b"RIVE".to_vec();
        malformed_after_limit.extend_from_slice(&[7, 0, 0]);
        for _ in 0..PROPERTY_COUNT {
            malformed_after_limit.extend(encoded_var_uint(65_000));
        }
        // No terminator or packed field ids: the fifth entry must hit the
        // four-entry budget before either missing segment is decoded.
        let error = read_runtime_file_with_scripting_with_limits(
            &malformed_after_limit,
            Some(0),
            Some(PROPERTY_COUNT - 1),
        )
        .expect_err("header property N+1 exceeds the parser allocation boundary");
        assert!(
            error.to_string().contains("header property table entries"),
            "{error:#}"
        );
    }

    fn manifest_section(section: u64, body: Vec<u8>) -> Vec<u8> {
        let mut bytes = encoded_var_uint(section);
        bytes.extend(encoded_var_uint(body.len() as u64));
        bytes.extend(body);
        bytes
    }

    #[test]
    fn manifest_declared_entries_and_components_share_the_property_budget() {
        let mut names = encoded_var_uint(2);
        for id in [10, 11] {
            names.extend(encoded_var_uint(id));
            names.push(1);
            names.push(b'a');
        }
        let mut paths = encoded_var_uint(1);
        paths.extend(encoded_var_uint(20));
        paths.extend(encoded_var_uint(2));
        paths.extend(encoded_var_uint(10));
        paths.extend(encoded_var_uint(11));
        let mut manifest = manifest_section(0, names);
        manifest.extend(manifest_section(1, paths));

        validate_cpp_manifest_asset_with_budget(
            &manifest,
            &mut RuntimePropertyBudget::new(Some(5)),
        )
        .expect("two names, one path, and two components fit the exact boundary");

        let error = validate_cpp_manifest_asset_with_budget(
            &manifest,
            &mut RuntimePropertyBudget::new(Some(4)),
        )
        .expect_err("path-component N+1 exceeds the aggregate budget");
        assert!(
            error.to_string().contains("manifest path components"),
            "{error:#}"
        );

        let declared_only = manifest_section(0, encoded_var_uint(5));
        let error = validate_cpp_manifest_asset_with_budget(
            &declared_only,
            &mut RuntimePropertyBudget::new(Some(4)),
        )
        .expect_err("the declared name count is rejected before entry one is decoded");
        assert!(
            error.to_string().contains("manifest name entries"),
            "{error:#}"
        );

        let mut overflow = RuntimePropertyBudget {
            maximum: None,
            consumed: 1,
        };
        let error = overflow
            .reserve(usize::MAX, "adversarial declared count")
            .expect_err("aggregate arithmetic must be checked");
        assert!(
            error.to_string().contains("arithmetic overflow"),
            "{error:#}"
        );
    }

    #[test]
    fn unknown_uint_skips_consume_full_varuint64() {
        let mut bytes = encoded_var_uint(u64::MAX);
        bytes.push(0x2a);

        let mut core_reader = BinaryReader::new(&bytes);
        skip_core_registry_value(&mut core_reader, CoreRegistryFieldKind::Uint)
            .expect("unknown core uint64 should be skippable");
        assert_eq!(core_reader.read_byte().expect("core sentinel"), 0x2a);

        let mut header_reader = BinaryReader::new(&bytes);
        skip_header_value(&mut header_reader, HeaderFieldKind::Uint)
            .expect("unknown header uint64 should be skippable");
        assert_eq!(header_reader.read_byte().expect("header sentinel"), 0x2a);
    }

    #[test]
    fn known_uint_width_controls_value_validation_without_changing_wire_family() {
        let file_asset = definition_by_name("FileAsset").expect("FileAsset schema");
        let uint32_property = file_asset
            .properties
            .iter()
            .find(|property| property.name == "assetId")
            .expect("FileAsset.assetId schema");
        let uint8_property = definition_by_name("LayoutComponentStyle")
            .expect("LayoutComponentStyle schema")
            .property_by_key_in_hierarchy(
                u16::try_from(crate::cpp_property_key(
                    "LayoutComponentStyle",
                    "displayValue",
                ))
                .expect("displayValue key fits u16"),
            )
            .expect("LayoutComponentStyle.displayValue schema");

        let over_u32 = encoded_var_uint(u64::from(u32::MAX) + 1);
        let error = read_known_uint_field(
            &mut BinaryReader::new(&over_u32),
            uint32_property,
            "uint field",
        )
        .expect_err("known uint32 must retain C++ unsigned-int validation");
        assert!(
            error
                .to_string()
                .contains("does not fit in C++ unsigned int")
        );

        // uint8 changes only generated member storage. Registry dispatch and
        // deserialization accept the complete uint32 wire range, then the
        // generated uint8_t member assignment truncates to its low byte.
        let compact_bytes = encoded_var_uint(u64::from(u32::MAX));
        let mut compact_reader = BinaryReader::new(&compact_bytes);
        assert_eq!(
            read_known_uint_field(&mut compact_reader, uint8_property, "uint8 field")
                .expect("known uint8 alias"),
            u64::from(u8::MAX)
        );
    }
}

#[cfg(test)]
mod manifest_key_tests {
    use super::{
        FixtureProperty, FixtureRecord, FixtureValue, RuntimeFile, cpp_manifest_key,
        cpp_manifest_resolver_key,
    };

    // Pins the intentional u32->i32 (and u64->i32) manifest-key reinterpret.
    // C++ keys its manifest name/path maps by a signed `int`
    // (DataResolver::resolveName(int)), so we reinterpret the unsigned runtime id
    // bit-for-bit rather than saturating. The insert key (cpp_manifest_key) and
    // the lookup key (cpp_manifest_resolver_key) MUST agree for any id, including
    // ids above i32::MAX that wrap negative -- otherwise resolve_name/_path would
    // miss entries decode_cpp_manifest_* inserted.
    #[test]
    fn manifest_key_reinterpret_is_bit_preserving_and_consistent() {
        // In-range ids are unchanged.
        assert_eq!(cpp_manifest_key(0), 0);
        assert_eq!(cpp_manifest_resolver_key(0), 0);
        assert_eq!(cpp_manifest_key(1), 1);
        assert_eq!(cpp_manifest_resolver_key(7), 7);
        assert_eq!(cpp_manifest_key(u64::from(i32::MAX as u32)), i32::MAX);

        // Ids above i32::MAX reinterpret (wrap) to a negative key, NOT saturate.
        assert_eq!(cpp_manifest_key(u64::from(u32::MAX)), -1);
        assert_eq!(cpp_manifest_resolver_key(u32::MAX), -1);
        assert_eq!(cpp_manifest_key(0x8000_0000), i32::MIN);
        assert_eq!(cpp_manifest_resolver_key(0x8000_0000), i32::MIN);

        // Insert key and lookup key agree for every u32 id (the load-bearing
        // property): decode inserts with cpp_manifest_key, resolve reads with
        // cpp_manifest_resolver_key.
        for id in [0u32, 1, 42, i32::MAX as u32, 0x8000_0000, u32::MAX] {
            assert_eq!(
                cpp_manifest_key(u64::from(id)),
                cpp_manifest_resolver_key(id)
            );
        }

        // cpp_manifest_key only inspects the low 32 bits (mirrors C++ truncating
        // the var-uint into an int); the high bits of the u64 do not shift it.
        assert_eq!(cpp_manifest_key(0xFFFF_FFFF_0000_0001), 1);
    }

    #[test]
    fn manifest_known_sections_keep_cpp_partial_mutation_before_size_mismatch() {
        // Pinned ManifestAsset::decodePaths reads known sections through the
        // shared file reader and inserts each decoded path before decode()
        // checks bytesRead against sectionSize. FileAssetImporter::resolve
        // ignores decode()'s boolean result, so this malformed section keeps
        // the path assembled from the trailing bytes.
        let malformed_manifest = vec![1, 1, 0x81, 0x00, 7, 2, 10, 11];
        let runtime = RuntimeFile::from_fixture_records(vec![
            FixtureRecord {
                type_key: 23,
                properties: vec![],
            },
            FixtureRecord {
                type_key: 642,
                properties: vec![FixtureProperty {
                    key: 204,
                    value: FixtureValue::Uint(41),
                }],
            },
            FixtureRecord {
                type_key: 106,
                properties: vec![FixtureProperty {
                    key: 212,
                    value: FixtureValue::Bytes(malformed_manifest),
                }],
            },
        ])
        .expect("malformed manifest contents remain a soft import failure");

        let manifest = runtime
            .manifest()
            .expect("ManifestAsset remains discoverable");
        assert_eq!(
            manifest.resolve_path(7),
            Some([10, 11].as_slice()),
            "the lazy decoder must preserve pinned C++'s pre-check mutation",
        );
        assert_eq!(manifest.paths.len(), 1);
    }

    #[test]
    fn inspection_catalog_includes_manifest_assets_without_changing_the_dense_catalog() {
        let runtime = RuntimeFile::from_fixture_records(vec![
            FixtureRecord {
                type_key: 23,
                properties: vec![],
            },
            FixtureRecord {
                type_key: 105,
                properties: vec![
                    FixtureProperty {
                        key: 203,
                        value: FixtureValue::String("External image".into()),
                    },
                    FixtureProperty {
                        key: 204,
                        value: FixtureValue::Uint(7),
                    },
                ],
            },
            FixtureRecord {
                type_key: 642,
                properties: vec![
                    FixtureProperty {
                        key: 203,
                        value: FixtureValue::String("Manifest".into()),
                    },
                    FixtureProperty {
                        key: 204,
                        value: FixtureValue::Uint(41),
                    },
                ],
            },
            FixtureRecord {
                type_key: 106,
                properties: vec![FixtureProperty {
                    key: 212,
                    value: FixtureValue::Bytes(vec![1, 2, 3]),
                }],
            },
        ])
        .expect("manifest-only fixture records import");

        let dense_catalog = runtime.scripting_file_assets_with_contents();
        let [external_image] = dense_catalog.as_slice() else {
            panic!("dense catalog must contain only the ImageAsset");
        };
        assert_eq!(external_image.asset.type_name, "ImageAsset");
        assert!(!external_image.has_contents_record);
        assert_eq!(external_image.contents, None);
        let inspection_catalog = runtime.imported_file_assets_with_contents();
        let [image, manifest] = inspection_catalog.as_slice() else {
            panic!("inspection catalog must include ImageAsset and ManifestAsset");
        };
        assert_eq!(image.ordinal, 0);
        assert_eq!(image.asset.type_name, "ImageAsset");
        assert!(!image.has_contents_record);
        assert_eq!(image.contents, None);
        assert_eq!(manifest.ordinal, 1);
        assert_eq!(manifest.asset.type_name, "ManifestAsset");
        assert_eq!(manifest.asset.uint_property("assetId"), Some(41));
        assert!(manifest.has_contents_record);
        assert_eq!(manifest.contents, Some([1, 2, 3].as_slice()));
        assert_eq!(runtime.imported_file_asset_contents(image.asset.id), None);
        assert_eq!(
            runtime.imported_file_asset_contents(manifest.asset.id),
            Some([1, 2, 3].as_slice())
        );
        assert!(
            runtime
                .imported_file_assets_with_contents_bounded(1)
                .is_none(),
            "the bounded scan stops before allocating its second entry"
        );
    }

    #[test]
    fn repeated_contents_records_fail_closed_consistently_for_catalog_and_direct_lookup() {
        let runtime = RuntimeFile::from_fixture_records(vec![
            FixtureRecord {
                type_key: 23,
                properties: vec![],
            },
            FixtureRecord {
                type_key: 105,
                properties: vec![FixtureProperty {
                    key: 204,
                    value: FixtureValue::Uint(7),
                }],
            },
            FixtureRecord {
                type_key: 106,
                properties: vec![FixtureProperty {
                    key: 212,
                    value: FixtureValue::Bytes(vec![1, 2, 3]),
                }],
            },
            FixtureRecord {
                type_key: 106,
                properties: vec![],
            },
        ])
        .expect("repeated FileAssetContents records import");

        let catalog = runtime
            .imported_file_assets_with_contents_bounded(1)
            .expect("one imported asset fits the exact bound");
        let [image] = catalog.as_slice() else {
            panic!("inspection catalog must contain the ImageAsset");
        };
        assert_eq!(image.asset.type_name, "ImageAsset");
        assert!(
            image.has_contents_record,
            "any imported contents record keeps the asset embedded for fail-closed host validation"
        );
        assert_eq!(
            image.contents, None,
            "the final contents record deterministically replaces the earlier payload"
        );
        assert_eq!(
            runtime.imported_file_asset_contents(image.asset.id),
            None,
            "direct renderer lookup must use the same last-record-wins presence rule"
        );

        let dense_catalog = runtime.scripting_file_assets_with_contents();
        let [dense_image] = dense_catalog.as_slice() else {
            panic!("dense catalog must contain the same ImageAsset");
        };
        assert!(dense_image.has_contents_record);
        assert_eq!(dense_image.contents, None);
    }
}

#[cfg(test)]
mod hierarchy_lookup_tests {
    use super::*;

    /// The generated table answers exactly what the ancestor walk answers,
    /// for every definition and every key the schema declares.
    #[test]
    fn primary_key_lookup_matches_the_ancestor_walk() {
        let keys = nux_schema::generated::DEFINITIONS
            .iter()
            .flat_map(|definition| definition.properties)
            .flat_map(|property| {
                std::iter::once(property.key.int)
                    .chain(property.alternates.iter().map(|key| key.int))
            })
            .chain([0, u16::MAX])
            .collect::<std::collections::BTreeSet<_>>();
        for definition in nux_schema::generated::DEFINITIONS {
            for &key in &keys {
                let fast = property_by_primary_key_in_hierarchy(definition, key);
                let walk = property_by_primary_key_in_hierarchy_walk(definition, key);
                assert_eq!(
                    fast.map(|(owner, property)| (owner, std::ptr::from_ref(property))),
                    walk.map(|(owner, property)| (owner, std::ptr::from_ref(property))),
                    "{} key {key}",
                    definition.name,
                );
            }
        }
    }

    /// A range that opens with an Artboard is replayed on its own, and gives
    /// the same null owners as replaying the whole file.
    #[test]
    fn artboard_range_null_owners_match_the_whole_file() {
        let artboard = definition_by_name("Artboard").unwrap().type_key.int;
        let keyed_property = definition_by_name("KeyedProperty").unwrap().type_key.int;
        let state_machine = definition_by_name("StateMachine").unwrap().type_key.int;
        let object = |type_key| {
            Some(RuntimeObject {
                id: 0,
                type_key,
                type_name: definition_by_type_key(type_key).unwrap().name,
                rust_variant: definition_by_type_key(type_key).unwrap().rust_variant,
                properties: Vec::new(),
                skipped_properties: Vec::new(),
            })
        };
        let objects = vec![
            object(artboard),
            object(state_machine),
            None,
            object(keyed_property),
            None,
            object(artboard),
            None,
            object(state_machine),
            None,
        ];
        let statuses = objects
            .iter()
            .map(|object| match object {
                Some(_) => RuntimeImportStatus::Imported,
                None => RuntimeImportStatus::NullObject,
            })
            .collect::<Vec<_>>();
        let whole = runtime_null_object_consumers(&objects, &statuses);
        for range in [(0, 5), (5, 9), (2, 9), (0, 9)] {
            assert_eq!(
                range_null_object_consumers(&objects, &statuses, range),
                whole[range.0..range.1],
                "{range:?}",
            );
        }
    }
}
