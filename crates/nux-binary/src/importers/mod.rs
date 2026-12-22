use super::*;

#[derive(Default)]
pub(crate) struct ImportContext {
    pub(crate) import_stack: CppImportStack,
    pub(crate) latest_layer_state_accepts_blend_animation: bool,
    pub(crate) state_machine_inputs: Vec<Option<StateMachineInputKind>>,
    pub(crate) artboard_local_nested_inputs: Vec<Option<StateMachineInputKind>>,
    pub(crate) scripted_input_parent_id: Option<u64>,
    /// Type of `BackboardImporter::lastDataConverter()`: the latest converter
    /// the current BackboardImporter imported.
    pub(crate) last_data_converter: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct CppImportStack {
    latest: u32,
    last_added: Vec<ImportStackKey>,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ImportStackKey {
    Backboard,
    Artboard,
    FileAsset,
    LinearAnimation,
    KeyedObject,
    KeyedProperty,
    StateMachine,
    StateMachineLayer,
    LayerState,
    StateTransition,
    StateMachineLayerComponent,
    StateMachineListener,
    ListenerInputTypeGamepad,
    ListenerInputTypeKeyboard,
    ListenerInputTypeSemantic,
    DataEnumCustom,
    ViewModel,
    ViewModelInstance,
    ViewModelInstanceList,
    TransitionViewModelCondition,
    BindableProperty,
    DataConverterGroup,
    DataConverterFormula,
    DataBindPath,
    ScriptedObject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateMachineInputKind {
    Bool,
    Number,
    Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NullObjectConsumer {
    Artboard,
    KeyedProperty,
    StateMachine,
    StateMachineLayer,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CppDataBindTarget<'a> {
    pub(crate) file_index: usize,
    pub(crate) object: &'a RuntimeObject,
}

impl ImportContext {
    pub(crate) fn latest(&self, key: ImportStackKey) -> bool {
        self.import_stack.latest(key)
    }

    fn make_latest(&mut self, key: ImportStackKey) {
        self.import_stack.make_latest(key);
    }

    /// File::readObjects claims the exported slot before invoking import.
    pub(crate) fn claim_artboard_slot(&mut self, object: &RuntimeObject) -> Option<usize> {
        if !self.latest(ImportStackKey::Artboard)
            || object.type_name == "Artboard"
            || !runtime_object_is_cpp_artboard_local(object)
        {
            return None;
        }
        let slot = self.artboard_local_nested_inputs.len();
        self.artboard_local_nested_inputs
            .push(definition_by_type_key(object.type_key).and_then(nested_input_kind));
        Some(slot)
    }

    pub(crate) fn read_null_object(&mut self) {
        match self.import_stack.latest_null_object_consumer() {
            Some(NullObjectConsumer::Artboard) => {
                self.artboard_local_nested_inputs.push(None);
            }
            Some(NullObjectConsumer::KeyedProperty) => {
                let consumed = keyed_property_importer::read_null_object();
                debug_assert!(consumed);
            }
            Some(NullObjectConsumer::StateMachine) => {
                let consumed = state_machine_importer::read_null_object_context(
                    &mut self.state_machine_inputs,
                );
                debug_assert!(consumed);
            }
            _ => {}
        }
    }
}

pub(crate) mod artboard_importer;
pub(crate) mod backboard_importer;
mod bindable_property_importer;
mod dash_importer;
mod data_bind_path_importer;
mod data_converter_formula_importer;
mod data_converter_group_importer;
mod enum_importer;
mod file_asset_importer;
mod keyed_object_importer;
mod keyed_property_importer;
mod layer_state_importer;
mod linear_animation_importer;
mod listener_input_type;
mod listener_input_type_gamepad_importer;
mod listener_input_type_keyboard_importer;
mod listener_input_type_semantic_importer;
mod scripted_object_importer;
mod state_machine_importer;
mod state_machine_layer_component_importer;
mod state_machine_layer_importer;
mod state_machine_listener_importer;
mod state_transition_importer;
mod string_template_argument;
pub(crate) mod text_asset_importer;
pub(super) mod transition_viewmodel_condition_importer;
mod viewmodel_importer;
mod viewmodel_instance_importer;
mod viewmodel_instance_list_importer;

impl CppImportStack {
    fn latest(&self, key: ImportStackKey) -> bool {
        (self.latest & (1u32 << (key as u8))) != 0
    }

    fn make_latest(&mut self, key: ImportStackKey) {
        if let Some(index) = self
            .last_added
            .iter()
            .rposition(|candidate| *candidate == key)
        {
            self.last_added.remove(index);
        }
        self.latest |= 1u32 << (key as u8);
        self.last_added.push(key);
    }

    fn latest_null_object_consumer(&self) -> Option<NullObjectConsumer> {
        self.last_added
            .iter()
            .rev()
            .find_map(|key| key.null_object_consumer())
    }
}

/// The graph projection replays only the importer keys that affect the graph
/// shape. Preserve the exact ImportStack “replace this key, then append it to
/// reverse insertion order” rule for null-object ownership.
pub(crate) fn replay_import_stack_make_latest(
    last_added: &mut Vec<ImportStackKey>,
    key: ImportStackKey,
) {
    if let Some(index) = last_added.iter().rposition(|candidate| *candidate == key) {
        last_added.remove(index);
    }
    last_added.push(key);
}

impl ImportStackKey {
    pub(crate) fn null_object_consumer(self) -> Option<NullObjectConsumer> {
        match self {
            Self::Artboard => Some(NullObjectConsumer::Artboard),
            Self::KeyedProperty => Some(NullObjectConsumer::KeyedProperty),
            Self::StateMachine => Some(NullObjectConsumer::StateMachine),
            Self::StateMachineLayer => Some(NullObjectConsumer::StateMachineLayer),
            _ => None,
        }
    }
}

pub(crate) fn compute_import_statuses(
    objects: &[Option<RuntimeObject>],
    script_assets_create_importers: bool,
) -> Vec<RuntimeImportStatus> {
    let mut context = ImportContext::default();
    objects
        .iter()
        .map(|object| {
            let Some(object) = object.as_ref() else {
                context.read_null_object();
                return RuntimeImportStatus::NullObject;
            };
            let Some(definition) = definition_by_type_key(object.type_key) else {
                context.read_null_object();
                return RuntimeImportStatus::NullObject;
            };

            // File::readObjects reserves the exported index before import,
            // preserving an empty slot if import fails.
            let slot = context.claim_artboard_slot(object);
            if let Some(reason) = object_import_failure_reason(object, definition, &context) {
                if let Some(slot) = slot {
                    context.artboard_local_nested_inputs[slot] = None;
                }
                return RuntimeImportStatus::Dropped { reason };
            }

            update_import_context(
                object,
                definition,
                &mut context,
                script_assets_create_importers,
            );
            RuntimeImportStatus::Imported
        })
        .collect()
}

fn object_import_failure_reason(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> Option<RuntimeImportDropReason> {
    if !object_imports_successfully(object, definition, context) {
        return Some(RuntimeImportDropReason::MissingObject);
    }

    if transition_input_condition_is_invalid(object, definition, context) {
        return Some(RuntimeImportDropReason::InvalidObject);
    }

    if listener_input_change_is_invalid(object, definition, context) {
        return Some(RuntimeImportDropReason::InvalidObject);
    }

    if blend_input_is_invalid(object, definition, context) {
        return Some(RuntimeImportDropReason::InvalidObject);
    }

    if definition.is_a("BlendAnimation") && !context.latest_layer_state_accepts_blend_animation {
        return Some(RuntimeImportDropReason::InvalidObject);
    }

    None
}

fn object_imports_successfully(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &ImportContext,
) -> bool {
    if !crate::assets::file_asset_referencer::register_referencer_succeeds(definition, context) {
        return false;
    }

    // ScriptedListenerAction::import and ScriptedTransitionCondition::import
    // both require the enclosing StateMachineImporter after registering their
    // file-asset reference, then continue through their normal Super import.
    if matches!(
        definition.name,
        "ScriptedListenerAction" | "ScriptedTransitionCondition"
    ) && !context.latest(ImportStackKey::StateMachine)
    {
        return false;
    }

    if let Some(decision) =
        enum_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    match definition.name {
        "Backboard" => {
            return backboard_importer::imports_successfully(object, definition, context)
                .expect("Backboard is owned by BackboardImporter");
        }
        "ViewModel" => {
            return viewmodel_importer::imports_successfully(object, definition, context)
                .expect("ViewModel is owned by ViewModelImporter");
        }
        "KeyedProperty" => {
            return keyed_property_importer::imports_successfully(object, definition, context)
                .expect("KeyedProperty is owned by KeyedPropertyImporter");
        }
        "StateMachine" => {
            return state_machine_importer::imports_successfully(object, definition, context)
                .expect("StateMachine is owned by StateMachineImporter");
        }
        "BlendState1DViewModel"
        | "ListenerViewModelChange"
        | "TransitionPropertyViewModelComparator" => {
            return bindable_property_importer::imports_successfully(object, definition, context)
                .expect("bindable consumer is owned by BindablePropertyImporter");
        }
        "BlendAnimationDirect" => {
            if let Some(decision) =
                bindable_property_importer::imports_successfully(object, definition, context)
            {
                return decision;
            }
        }
        "ViewModelInstance"
        | "ViewModelInstanceAsset"
        | "ViewModelInstanceAssetImage"
        | "ViewModelInstanceAssetFont"
        | "ViewModelInstanceAssetBlob" => {
            return viewmodel_instance_importer::imports_successfully(object, definition, context)
                .expect("view-model instance object is owned by ViewModelInstanceImporter");
        }
        "ViewModelInstanceListItem" => {
            return viewmodel_instance_list_importer::imports_successfully(
                object, definition, context,
            )
            .expect("list item is owned by ViewModelInstanceListImporter");
        }
        _ => {}
    }

    if let Some(decision) =
        artboard_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        scripted_object_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) = listener_input_type_gamepad_importer::dispatch_imports_successfully(
        object, definition, context,
    ) {
        return decision;
    }
    if let Some(decision) = listener_input_type_keyboard_importer::dispatch_imports_successfully(
        object, definition, context,
    ) {
        return decision;
    }
    if let Some(decision) = listener_input_type_semantic_importer::dispatch_imports_successfully(
        object, definition, context,
    ) {
        return decision;
    }
    if let Some(decision) =
        linear_animation_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        keyed_object_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        keyed_property_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        state_machine_layer_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        state_transition_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        data_converter_group_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if let Some(decision) =
        text_asset_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) =
        file_asset_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }
    if let Some(decision) = transition_viewmodel_condition_importer::dispatch_imports_successfully(
        object, definition, context,
    ) {
        return decision;
    }

    if let Some(decision) = state_machine_layer_component_importer::dispatch_imports_successfully(
        object, definition, context,
    ) {
        return decision;
    }

    if let Some(decision) =
        state_machine_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if let Some(decision) = listener_input_type::imports_successfully(definition, context) {
        return decision;
    }

    if let Some(decision) =
        state_machine_listener_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if let Some(decision) =
        layer_state_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if definition.is_a("ViewModelProperty") {
        return viewmodel_importer::imports_successfully(object, definition, context)
            .expect("property is owned by ViewModelImporter");
    }

    if definition.is_a("ViewModelInstanceValue") {
        return viewmodel_instance_importer::imports_successfully(object, definition, context)
            .expect("value is owned by ViewModelInstanceImporter");
    }

    if let Some(decision) =
        data_bind_path_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if let Some(decision) = string_template_argument::imports_successfully(definition, context) {
        return decision;
    }

    if definition.is_a("DataBind") || definition.is_a("DataConverter") {
        return backboard_importer::imports_successfully(object, definition, context)
            .expect("Backboard owns data-bind and converter objects");
    }

    if let Some(decision) =
        data_converter_formula_importer::dispatch_imports_successfully(object, definition, context)
    {
        return decision;
    }

    if definition.is_a("ScrollPhysics") || definition.is_a("KeyFrameInterpolator") {
        return backboard_importer::imports_successfully(object, definition, context)
            .expect("Backboard owns file-global physics/interpolators");
    }

    if let Some(decision) = artboard_importer::component_imports_successfully(definition, context) {
        return decision;
    }

    true
}

pub(crate) fn update_import_context(
    object: &RuntimeObject,
    definition: &'static Definition,
    context: &mut ImportContext,
    script_assets_create_importers: bool,
) {
    backboard_importer::dispatch_add_data_converter(definition, context);
    match definition.name {
        "Backboard" => backboard_importer::update_context(definition, context),
        "KeyedProperty" => keyed_property_importer::update_context(definition, context),
        "StateMachine" => state_machine_importer::update_context(definition, context),
        "ViewModel" => viewmodel_importer::update_context(definition, context),
        "ViewModelInstance" => viewmodel_instance_importer::update_context(definition, context),
        "ViewModelInstanceList" => {
            viewmodel_instance_list_importer::update_context(definition, context);
        }
        _ => {}
    }

    artboard_importer::dispatch_update_context(definition, context);
    linear_animation_importer::dispatch_update_context(definition, context);
    keyed_object_importer::dispatch_update_context(definition, context);
    state_machine_layer_importer::dispatch_update_context(definition, context);
    state_transition_importer::dispatch_update_context(definition, context);
    enum_importer::dispatch_update_context(definition, context);
    data_converter_group_importer::dispatch_update_context(definition, context);
    data_converter_formula_importer::dispatch_update_context(definition, context);
    file_asset_importer::dispatch_update_context(
        definition,
        context,
        script_assets_create_importers,
    );
    listener_input_type_gamepad_importer::dispatch_update_context(definition, context);
    listener_input_type_keyboard_importer::dispatch_update_context(definition, context);
    listener_input_type_semantic_importer::dispatch_update_context(definition, context);
    state_machine_layer_component_importer::dispatch_update_context(definition, context);
    layer_state_importer::dispatch_update_context(definition, context);
    state_machine_listener_importer::dispatch_update_context(definition, context);
    state_machine_importer::dispatch_update_input_context(definition, context);
    if definition.name == "Artboard" {
        context.artboard_local_nested_inputs.push(None);
    }
    transition_viewmodel_condition_importer::dispatch_update_context(definition, context);
    if definition.is_a("BindableProperty") {
        bindable_property_importer::update_context(definition, context);
    }
    data_bind_path_importer::dispatch_update_context(definition, context);
    scripted_object_importer::dispatch_update_context(definition, context);

    let _ = object;
}
