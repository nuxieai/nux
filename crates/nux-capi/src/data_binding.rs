//! C ownership and mutation adapter for runtime data binding.
//!
//! The C interface is deliberately flat: catalogs and value snapshots own all
//! of their bytes, while mutation batches are fixed-stride borrowed input.
//! Graph traversal, alias preservation, and whole-batch validation remain
//! behind this module's interface.

use super::*;

const MAX_CATALOG_ITEMS: usize = 4_096;
#[allow(dead_code)]
const MAX_SNAPSHOT_INSTANCES: usize = 1_024;
#[allow(dead_code)]
const MAX_SNAPSHOT_VALUES: usize = 16_384;
#[allow(dead_code)]
const MAX_LIST_ITEMS: usize = 16_384;
const MAX_MUTATIONS: usize = 1_024;
const MAX_PROPERTY_PATH_BYTES: usize = 4_096;
const MAX_VALUE_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    static TEST_VM_COMMIT_PANIC_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
    static TEST_VM_RESULT_PUBLICATION_PANIC: Cell<bool> = const { Cell::new(false) };
    static TEST_TEXT_COMMIT_PANIC_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(test)]
fn inject_vm_commit_panic_after(applied_count: Option<usize>) {
    TEST_VM_COMMIT_PANIC_AFTER.set(applied_count);
}

#[cfg(test)]
fn inject_vm_result_publication_panic(armed: bool) {
    TEST_VM_RESULT_PUBLICATION_PANIC.set(armed);
}

#[cfg(test)]
fn inject_text_commit_panic_after(applied_count: Option<usize>) {
    TEST_TEXT_COMMIT_PANIC_AFTER.set(applied_count);
}

#[cfg(test)]
fn maybe_panic_during_vm_commit(applied_count: usize) {
    if TEST_VM_COMMIT_PANIC_AFTER.get() == Some(applied_count) {
        panic!("injected view-model commit failure");
    }
}

#[cfg(not(test))]
#[allow(dead_code)]
fn maybe_panic_during_vm_commit(_applied_count: usize) {}

#[cfg(test)]
fn maybe_panic_during_text_commit(applied_count: usize) {
    if TEST_TEXT_COMMIT_PANIC_AFTER.get() == Some(applied_count) {
        panic!("injected text-run commit failure");
    }
}

#[cfg(not(test))]
#[allow(dead_code)]
fn maybe_panic_during_text_commit(_applied_count: usize) {}

fn owned_string_view(value: &[u8]) -> NuxStringView {
    NuxStringView {
        data: value.as_ptr().cast(),
        len: value.len(),
    }
}

fn owned_byte_view(value: &[u8]) -> NuxByteView {
    NuxByteView {
        data: value.as_ptr(),
        len: value.len(),
    }
}

fn classify_property(type_name: &str) -> u32 {
    match type_name {
        "ViewModelPropertyString" => NUX_VIEW_MODEL_VALUE_KIND_STRING,
        "ViewModelPropertyNumber" | "ViewModelPropertyInteger" => NUX_VIEW_MODEL_VALUE_KIND_NUMBER,
        "ViewModelPropertyBoolean" => NUX_VIEW_MODEL_VALUE_KIND_BOOL,
        "ViewModelPropertyColor" => NUX_VIEW_MODEL_VALUE_KIND_COLOR,
        "ViewModelPropertyEnum" | "ViewModelPropertyEnumCustom" | "ViewModelPropertyEnumSystem" => {
            NUX_VIEW_MODEL_VALUE_KIND_ENUM
        }
        "ViewModelPropertyTrigger" => NUX_VIEW_MODEL_VALUE_KIND_TRIGGER,
        "ViewModelPropertySymbolListIndex" => NUX_VIEW_MODEL_VALUE_KIND_LIST_INDEX,
        "ViewModelPropertyList" => NUX_VIEW_MODEL_VALUE_KIND_LIST,
        "ViewModelPropertyViewModel" => NUX_VIEW_MODEL_VALUE_KIND_VIEW_MODEL,
        "ViewModelPropertyAsset" | "ViewModelPropertyAssetImage" => NUX_VIEW_MODEL_VALUE_KIND_IMAGE,
        "ViewModelPropertyAssetFont" => NUX_VIEW_MODEL_VALUE_KIND_FONT,
        "ViewModelPropertyAssetBlob" => NUX_VIEW_MODEL_VALUE_KIND_BLOB,
        "ViewModelPropertyArtboard" => NUX_VIEW_MODEL_VALUE_KIND_ARTBOARD,
        _ => NUX_VIEW_MODEL_VALUE_KIND_UNSUPPORTED,
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxViewModelValueKind {
    Unsupported = 0,
    String = 1,
    Number = 2,
    Bool = 3,
    Color = 4,
    Enum = 5,
    Trigger = 6,
    ListIndex = 7,
    List = 8,
    ViewModel = 9,
    Image = 10,
    Font = 11,
    Blob = 12,
    Artboard = 13,
}

pub const NUX_VIEW_MODEL_VALUE_KIND_UNSUPPORTED: u32 = NuxViewModelValueKind::Unsupported as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_STRING: u32 = NuxViewModelValueKind::String as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_NUMBER: u32 = NuxViewModelValueKind::Number as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_BOOL: u32 = NuxViewModelValueKind::Bool as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_COLOR: u32 = NuxViewModelValueKind::Color as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_ENUM: u32 = NuxViewModelValueKind::Enum as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_TRIGGER: u32 = NuxViewModelValueKind::Trigger as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_LIST_INDEX: u32 = NuxViewModelValueKind::ListIndex as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_LIST: u32 = NuxViewModelValueKind::List as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_VIEW_MODEL: u32 = NuxViewModelValueKind::ViewModel as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_IMAGE: u32 = NuxViewModelValueKind::Image as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_FONT: u32 = NuxViewModelValueKind::Font as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_BLOB: u32 = NuxViewModelValueKind::Blob as u32;
pub const NUX_VIEW_MODEL_VALUE_KIND_ARTBOARD: u32 = NuxViewModelValueKind::Artboard as u32;

#[derive(Debug, Clone)]
struct OwnedCatalogSchema {
    name: Box<[u8]>,
    first_property: usize,
    property_count: usize,
    first_instance: usize,
    instance_count: usize,
    default_authored_instance: usize,
    is_global: bool,
}

#[derive(Debug, Clone)]
struct OwnedCatalogProperty {
    schema_index: usize,
    property_index: usize,
    name: Box<[u8]>,
    kind: u32,
    referenced_schema_index: usize,
    first_enum_label: usize,
    enum_label_count: usize,
}

#[derive(Debug, Clone)]
struct OwnedCatalogInstance {
    schema_index: usize,
    instance_index: usize,
    name: Option<Box<[u8]>>,
}

/// Owned schemas and the shared host policy retained by one imported file.
#[derive(Clone)]
pub struct NuxViewModelCatalog {
    schemas: Vec<OwnedCatalogSchema>,
    properties: Vec<OwnedCatalogProperty>,
    instances: Vec<OwnedCatalogInstance>,
    enum_labels: Vec<Box<[u8]>>,
}

impl NuxViewModelCatalog {
    pub(super) fn empty() -> Self {
        Self {
            schemas: Vec::new(),
            properties: Vec::new(),
            instances: Vec::new(),
            enum_labels: Vec::new(),
        }
    }

    #[cfg(feature = "scripting")]
    #[allow(dead_code)]
    pub(super) fn global_schema_name(&self, index: usize) -> Option<&str> {
        std::str::from_utf8(&self.schemas.get(index)?.name).ok()
    }

    #[allow(dead_code)]
    pub(super) fn global_schema_named(&self, name: &str) -> Option<usize> {
        self.schemas
            .iter()
            .position(|schema| schema.is_global && schema.name.as_ref() == name.as_bytes())
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelCatalogInfo {
    pub struct_size: u32,
    pub schema_count: usize,
    pub property_count: usize,
    pub authored_instance_count: usize,
    pub enum_label_count: usize,
}

impl Default for NuxViewModelCatalogInfo {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            schema_count: 0,
            property_count: 0,
            authored_instance_count: 0,
            enum_label_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_CATALOG_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelCatalogInfo, enum_label_count) + std::mem::size_of::<usize>();

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelSchemaView {
    pub struct_size: u32,
    pub schema_index: usize,
    pub name: NuxStringView,
    pub first_property: usize,
    pub property_count: usize,
    pub first_authored_instance: usize,
    pub authored_instance_count: usize,
    /// Catalog-authored-instance index, or `SIZE_MAX` when generated defaults apply.
    pub default_authored_instance: usize,
    pub is_global: u32,
}

impl Default for NuxViewModelSchemaView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            schema_index: 0,
            name: NuxStringView::default(),
            first_property: 0,
            property_count: 0,
            first_authored_instance: 0,
            authored_instance_count: 0,
            default_authored_instance: usize::MAX,
            is_global: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_SCHEMA_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelSchemaView, is_global) + std::mem::size_of::<u32>();

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelPropertyView {
    pub struct_size: u32,
    pub schema_index: usize,
    pub property_index: usize,
    pub name: NuxStringView,
    pub kind: u32,
    /// `SIZE_MAX` when this is not a nested view-model property.
    pub referenced_schema_index: usize,
    pub first_enum_label: usize,
    pub enum_label_count: usize,
}

impl Default for NuxViewModelPropertyView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            schema_index: 0,
            property_index: 0,
            name: NuxStringView::default(),
            kind: NUX_VIEW_MODEL_VALUE_KIND_UNSUPPORTED,
            referenced_schema_index: usize::MAX,
            first_enum_label: 0,
            enum_label_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_PROPERTY_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelPropertyView, enum_label_count) + std::mem::size_of::<usize>();

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelAuthoredInstanceView {
    pub struct_size: u32,
    pub schema_index: usize,
    pub instance_index: usize,
    /// NULL+0 means the authored instance has no name.
    pub name: NuxStringView,
}

impl Default for NuxViewModelAuthoredInstanceView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            schema_index: 0,
            instance_index: 0,
            name: NuxStringView::default(),
        }
    }
}

pub const NUX_VIEW_MODEL_AUTHORED_INSTANCE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelAuthoredInstanceView, name)
        + std::mem::size_of::<NuxStringView>();

pub(super) fn build_catalog_from_bytes(bytes: &[u8]) -> Result<NuxViewModelCatalog, NuxStatus> {
    let file =
        nux_binary::read_runtime_file_with_scripting(bytes).map_err(|_| NuxStatus::ImportError)?;
    let source_schemas = file.view_models();
    if source_schemas.len() > MAX_CATALOG_ITEMS {
        return Err(NuxStatus::LimitExceeded);
    }
    let mut schemas = Vec::new();
    let mut properties = Vec::new();
    let mut instances = Vec::new();
    let mut enum_labels = Vec::new();
    let mut content_bytes = 0usize;
    for (schema_index, schema) in source_schemas.into_iter().enumerate() {
        let name = schema
            .object
            .string_property("name")
            .unwrap_or_default()
            .as_bytes()
            .to_vec()
            .into_boxed_slice();
        content_bytes = content_bytes
            .checked_add(name.len())
            .ok_or(NuxStatus::LimitExceeded)?;
        let first_property = properties.len();
        for (property_index, property) in schema.properties.iter().copied().enumerate() {
            if properties.len() >= MAX_CATALOG_ITEMS {
                return Err(NuxStatus::LimitExceeded);
            }
            let property_name = property
                .string_property("name")
                .unwrap_or_default()
                .as_bytes()
                .to_vec()
                .into_boxed_slice();
            content_bytes = content_bytes
                .checked_add(property_name.len())
                .ok_or(NuxStatus::LimitExceeded)?;
            let descriptor = property;
            let kind = classify_property(property.type_name);
            let referenced_schema_index = if kind == NUX_VIEW_MODEL_VALUE_KIND_VIEW_MODEL {
                descriptor
                    .uint_property("viewModelReferenceId")
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or(NuxStatus::RuntimeError)?
            } else {
                usize::MAX
            };
            let first_enum_label = enum_labels.len();
            if kind == NUX_VIEW_MODEL_VALUE_KIND_ENUM {
                while let Some(label) = file.view_model_property_enum_value_for_index_object(
                    descriptor,
                    enum_labels.len().saturating_sub(first_enum_label),
                ) {
                    if enum_labels.len() >= MAX_CATALOG_ITEMS {
                        return Err(NuxStatus::LimitExceeded);
                    }
                    content_bytes = content_bytes
                        .checked_add(label.len())
                        .ok_or(NuxStatus::LimitExceeded)?;
                    enum_labels.push(label.to_vec().into_boxed_slice());
                }
            }
            properties.push(OwnedCatalogProperty {
                schema_index,
                property_index,
                name: property_name,
                kind,
                referenced_schema_index,
                first_enum_label,
                enum_label_count: enum_labels.len().saturating_sub(first_enum_label),
            });
        }
        let first_instance = instances.len();
        for (instance_index, instance) in schema.instances.iter().enumerate() {
            if instances.len() >= MAX_CATALOG_ITEMS {
                return Err(NuxStatus::LimitExceeded);
            }
            let authored_name = instance
                .object
                .string_property("name")
                .map(|name| name.as_bytes().to_vec().into_boxed_slice());
            content_bytes = content_bytes
                .checked_add(authored_name.as_ref().map_or(0, |name| name.len()))
                .ok_or(NuxStatus::LimitExceeded)?;
            instances.push(OwnedCatalogInstance {
                schema_index,
                instance_index,
                name: authored_name,
            });
        }
        schemas.push(OwnedCatalogSchema {
            name,
            first_property,
            property_count: properties.len().saturating_sub(first_property),
            first_instance,
            instance_count: instances.len().saturating_sub(first_instance),
            default_authored_instance: if instances.len() == first_instance {
                usize::MAX
            } else {
                first_instance
            },
            is_global: schema.object.uint_property("viewModelType") == Some(2),
        });
    }
    if content_bytes > MAX_TOTAL_BYTES {
        return Err(NuxStatus::LimitExceeded);
    }
    Ok(NuxViewModelCatalog {
        schemas,
        properties,
        instances,
        enum_labels,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_view_model_catalog(
    file: *const NuxFile,
    out_catalog: *mut *mut NuxViewModelCatalog,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_catalog.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_catalog = ptr::null_mut() };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let catalog = (*file.view_model_catalog).clone();
        let handle = Box::into_raw(Box::new(catalog));
        register_handle(handle, HandleKind::ViewModelCatalog, file.owner_thread);
        unsafe { *out_catalog = handle };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_free(
    catalog: *mut NuxViewModelCatalog,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if catalog.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(catalog, HandleKind::ViewModelCatalog) {
            return status;
        }
        unsafe { drop(Box::from_raw(catalog)) };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_info(
    catalog: *const NuxViewModelCatalog,
    out_info: *mut NuxViewModelCatalogInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(catalog, HandleKind::ViewModelCatalog);
        let Some(catalog) = (unsafe { catalog.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let value = NuxViewModelCatalogInfo {
            schema_count: catalog.schemas.len(),
            property_count: catalog.properties.len(),
            authored_instance_count: catalog.instances.len(),
            enum_label_count: catalog.enum_labels.len(),
            ..NuxViewModelCatalogInfo::default()
        };
        unsafe { write_caller_struct(out_info, &value, NUX_VIEW_MODEL_CATALOG_INFO_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_schema(
    catalog: *const NuxViewModelCatalog,
    index: usize,
    out_schema: *mut NuxViewModelSchemaView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(catalog, HandleKind::ViewModelCatalog);
        let Some(catalog) = (unsafe { catalog.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(schema) = catalog.schemas.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxViewModelSchemaView {
            schema_index: index,
            name: owned_string_view(&schema.name),
            first_property: schema.first_property,
            property_count: schema.property_count,
            first_authored_instance: schema.first_instance,
            authored_instance_count: schema.instance_count,
            default_authored_instance: schema.default_authored_instance,
            is_global: u32::from(schema.is_global),
            ..NuxViewModelSchemaView::default()
        };
        unsafe { write_caller_struct(out_schema, &value, NUX_VIEW_MODEL_SCHEMA_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_property(
    catalog: *const NuxViewModelCatalog,
    index: usize,
    out_property: *mut NuxViewModelPropertyView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(catalog, HandleKind::ViewModelCatalog);
        let Some(catalog) = (unsafe { catalog.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(property) = catalog.properties.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxViewModelPropertyView {
            schema_index: property.schema_index,
            property_index: property.property_index,
            name: owned_string_view(&property.name),
            kind: property.kind,
            referenced_schema_index: property.referenced_schema_index,
            first_enum_label: property.first_enum_label,
            enum_label_count: property.enum_label_count,
            ..NuxViewModelPropertyView::default()
        };
        unsafe {
            write_caller_struct(
                out_property,
                &value,
                NUX_VIEW_MODEL_PROPERTY_VIEW_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_authored_instance(
    catalog: *const NuxViewModelCatalog,
    index: usize,
    out_instance: *mut NuxViewModelAuthoredInstanceView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(catalog, HandleKind::ViewModelCatalog);
        let Some(catalog) = (unsafe { catalog.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(instance) = catalog.instances.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxViewModelAuthoredInstanceView {
            schema_index: instance.schema_index,
            instance_index: instance.instance_index,
            name: instance
                .name
                .as_deref()
                .map(owned_string_view)
                .unwrap_or_default(),
            ..NuxViewModelAuthoredInstanceView::default()
        };
        unsafe {
            write_caller_struct(
                out_instance,
                &value,
                NUX_VIEW_MODEL_AUTHORED_INSTANCE_VIEW_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_catalog_enum_label(
    catalog: *const NuxViewModelCatalog,
    index: usize,
    out_label: *mut NuxStringView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_label.is_null() {
            return NuxStatus::NullArgument;
        }
        let _call = enter_status_handle!(catalog, HandleKind::ViewModelCatalog);
        let Some(catalog) = (unsafe { catalog.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(label) = catalog.enum_labels.get(index) else {
            return NuxStatus::NotFound;
        };
        unsafe { *out_label = owned_string_view(label) };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_new(
    file: *const NuxFile,
    schema_index: usize,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (file, schema_index);
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_new_authored(
    file: *const NuxFile,
    schema_index: usize,
    authored_instance_index: usize,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (file, schema_index, authored_instance_index);
            NuxStatus::NotFound
        }
    })
}

/// Instantiate the schema's first authored instance, falling back to generated
/// property defaults when the schema has no authored instances.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_new_schema_default(
    file: *const NuxFile,
    schema_index: usize,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let authored = file
            .view_model_catalog
            .schemas
            .get(schema_index)
            .ok_or(NuxStatus::NotFound);
        let Ok(authored) = authored else {
            return NuxStatus::NotFound;
        };
        {
            let _ = authored;
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_share(
    instance: *const NuxViewModelInstance,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let _call = enter_status_handle!(instance, HandleKind::ViewModel);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = instance;
            NuxStatus::NotFound
        }
    })
}

/// Acquire a retained handle to the existing ViewModel instance at `index` of
/// owner's list property. list_path uses reference-property path syntax, without
/// list indices. The result preserves native identity, values and aliases and
/// remains valid after move, removal or freeing owner. Release with
/// nux_view_model_instance_free. Acquisition never creates an instance or artboard,
/// mounts, changes membership/order, emits notifications, or advances/presents.
/// Call on owner's runtime thread. On failure a valid out_instance is set to NULL.
/// Compare the acquired identity with any earlier snapshot: indices are positions.
/// Returns NULL_ARGUMENT for required null pointers; INVALID_ARGUMENT for invalid
/// UTF-8 or empty/malformed paths; NOT_FOUND for absent/non-list properties,
/// out-of-range indices or null children; HANDLE_MISMATCH for invalid/stale handles;
/// WRONG_THREAD or REENTRANT_CALL for lane/borrow violations; LIMIT_EXCEEDED for
/// paths over 4096 bytes; RUNTIME_ERROR for unexpected guarded failures.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_list_item_acquire(
    owner: *const NuxViewModelInstance,
    list_path: NuxStringView,
    index: usize,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let _call = enter_status_handle!(owner, HandleKind::ViewModel);
        let owner = unsafe { &*owner };
        if list_path.len > MAX_PROPERTY_PATH_BYTES {
            return NuxStatus::LimitExceeded;
        }
        let path = match with_utf8_view(list_path, str::to_owned) {
            Ok(path) => path,
            Err(status) => return status,
        };
        if path.split('/').any(str::is_empty) {
            return NuxStatus::InvalidArgument;
        }
        {
            let _ = (owner, index);
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_identity(
    instance: *const NuxViewModelInstance,
    out_identity: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_identity.is_null() {
            return NuxStatus::NullArgument;
        }
        let _call = enter_status_handle!(instance, HandleKind::ViewModel);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        unsafe { *out_identity = instance.identity };
        NuxStatus::Ok
    })
}

#[derive(Debug)]
struct OwnedSnapshotInstance {
    id: u64,
    schema_index: usize,
    first_value: usize,
    value_count: usize,
}

#[derive(Debug)]
#[allow(dead_code)]
enum OwnedSnapshotPayload {
    None,
    Bytes(Box<[u8]>),
    Number(f32),
    Integer(u64),
    Bool(bool),
    Reference(u64),
    List { first: usize, count: usize },
}

#[derive(Debug)]
struct OwnedSnapshotValue {
    owner_instance_id: u64,
    property_index: usize,
    name: Box<[u8]>,
    kind: u32,
    payload: OwnedSnapshotPayload,
}

pub struct NuxViewModelSnapshot {
    root_instance_id: u64,
    instances: Vec<OwnedSnapshotInstance>,
    values: Vec<OwnedSnapshotValue>,
    list_items: Vec<u64>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelSnapshotInfo {
    pub struct_size: u32,
    pub root_instance_id: u64,
    pub instance_count: usize,
    pub value_count: usize,
    pub list_item_count: usize,
}

impl Default for NuxViewModelSnapshotInfo {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            root_instance_id: 0,
            instance_count: 0,
            value_count: 0,
            list_item_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_SNAPSHOT_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelSnapshotInfo, list_item_count) + std::mem::size_of::<usize>();

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelSnapshotInstanceView {
    pub struct_size: u32,
    pub instance_id: u64,
    pub schema_index: usize,
    pub first_value: usize,
    pub value_count: usize,
}

impl Default for NuxViewModelSnapshotInstanceView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            instance_id: 0,
            schema_index: 0,
            first_value: 0,
            value_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_SNAPSHOT_INSTANCE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelSnapshotInstanceView, value_count)
        + std::mem::size_of::<usize>();

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelSnapshotValueView {
    pub struct_size: u32,
    pub owner_instance_id: u64,
    pub property_index: usize,
    pub name: NuxStringView,
    pub kind: u32,
    pub number_value: f32,
    pub integer_value: u64,
    pub bool_value: u32,
    pub bytes_value: NuxByteView,
    pub referenced_instance_id: u64,
    pub first_list_item: usize,
    pub list_item_count: usize,
}

impl Default for NuxViewModelSnapshotValueView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            owner_instance_id: 0,
            property_index: 0,
            name: NuxStringView::default(),
            kind: NUX_VIEW_MODEL_VALUE_KIND_UNSUPPORTED,
            number_value: 0.0,
            integer_value: 0,
            bool_value: 0,
            bytes_value: NuxByteView::default(),
            referenced_instance_id: 0,
            first_list_item: 0,
            list_item_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_SNAPSHOT_VALUE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelSnapshotValueView, list_item_count)
        + std::mem::size_of::<usize>();

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_snapshot(
    instance: *const NuxViewModelInstance,
    out_snapshot: *mut *mut NuxViewModelSnapshot,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_snapshot.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_snapshot = ptr::null_mut() };
        let _call = enter_status_handle!(instance, HandleKind::ViewModel);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = instance;
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_snapshot_free(
    snapshot: *mut NuxViewModelSnapshot,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if snapshot.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(snapshot, HandleKind::ViewModelSnapshot) {
            return status;
        }
        unsafe { drop(Box::from_raw(snapshot)) };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_snapshot_info(
    snapshot: *const NuxViewModelSnapshot,
    out_info: *mut NuxViewModelSnapshotInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::ViewModelSnapshot);
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let value = NuxViewModelSnapshotInfo {
            root_instance_id: snapshot.root_instance_id,
            instance_count: snapshot.instances.len(),
            value_count: snapshot.values.len(),
            list_item_count: snapshot.list_items.len(),
            ..NuxViewModelSnapshotInfo::default()
        };
        unsafe { write_caller_struct(out_info, &value, NUX_VIEW_MODEL_SNAPSHOT_INFO_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_snapshot_instance(
    snapshot: *const NuxViewModelSnapshot,
    index: usize,
    out_instance: *mut NuxViewModelSnapshotInstanceView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::ViewModelSnapshot);
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(instance) = snapshot.instances.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxViewModelSnapshotInstanceView {
            instance_id: instance.id,
            schema_index: instance.schema_index,
            first_value: instance.first_value,
            value_count: instance.value_count,
            ..NuxViewModelSnapshotInstanceView::default()
        };
        unsafe {
            write_caller_struct(
                out_instance,
                &value,
                NUX_VIEW_MODEL_SNAPSHOT_INSTANCE_VIEW_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_snapshot_value(
    snapshot: *const NuxViewModelSnapshot,
    index: usize,
    out_value: *mut NuxViewModelSnapshotValueView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::ViewModelSnapshot);
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(value) = snapshot.values.get(index) else {
            return NuxStatus::NotFound;
        };
        let mut view = NuxViewModelSnapshotValueView {
            owner_instance_id: value.owner_instance_id,
            property_index: value.property_index,
            name: owned_string_view(&value.name),
            kind: value.kind,
            ..NuxViewModelSnapshotValueView::default()
        };
        match &value.payload {
            OwnedSnapshotPayload::None => {}
            OwnedSnapshotPayload::Bytes(bytes) => view.bytes_value = owned_byte_view(bytes),
            OwnedSnapshotPayload::Number(number) => view.number_value = *number,
            OwnedSnapshotPayload::Integer(integer) => view.integer_value = *integer,
            OwnedSnapshotPayload::Bool(boolean) => view.bool_value = u32::from(*boolean),
            OwnedSnapshotPayload::Reference(id) => view.referenced_instance_id = *id,
            OwnedSnapshotPayload::List { first, count } => {
                view.first_list_item = *first;
                view.list_item_count = *count;
            }
        }
        unsafe {
            write_caller_struct(
                out_value,
                &view,
                NUX_VIEW_MODEL_SNAPSHOT_VALUE_VIEW_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_snapshot_list_item(
    snapshot: *const NuxViewModelSnapshot,
    index: usize,
    out_instance_id: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance_id.is_null() {
            return NuxStatus::NullArgument;
        }
        let _call = enter_status_handle!(snapshot, HandleKind::ViewModelSnapshot);
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(id) = snapshot.list_items.get(index) else {
            return NuxStatus::NotFound;
        };
        unsafe { *out_instance_id = *id };
        NuxStatus::Ok
    })
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxViewModelMutationKind {
    SetString = 0,
    SetNumber = 1,
    SetBool = 2,
    SetColor = 3,
    SetEnum = 4,
    FireTrigger = 5,
    SetListIndex = 6,
    SetImage = 7,
    SetViewModel = 8,
    ListInsert = 9,
    ListRemove = 10,
    ListSwap = 11,
    ListMove = 12,
    ListSet = 13,
    ListClear = 14,
}

pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_STRING: u32 = NuxViewModelMutationKind::SetString as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_NUMBER: u32 = NuxViewModelMutationKind::SetNumber as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_BOOL: u32 = NuxViewModelMutationKind::SetBool as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_COLOR: u32 = NuxViewModelMutationKind::SetColor as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_ENUM: u32 = NuxViewModelMutationKind::SetEnum as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_FIRE_TRIGGER: u32 =
    NuxViewModelMutationKind::FireTrigger as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_LIST_INDEX: u32 =
    NuxViewModelMutationKind::SetListIndex as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_IMAGE: u32 = NuxViewModelMutationKind::SetImage as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_SET_VIEW_MODEL: u32 =
    NuxViewModelMutationKind::SetViewModel as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_INSERT: u32 =
    NuxViewModelMutationKind::ListInsert as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_REMOVE: u32 =
    NuxViewModelMutationKind::ListRemove as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_SWAP: u32 = NuxViewModelMutationKind::ListSwap as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_MOVE: u32 = NuxViewModelMutationKind::ListMove as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_SET: u32 = NuxViewModelMutationKind::ListSet as u32;
pub const NUX_VIEW_MODEL_MUTATION_KIND_LIST_CLEAR: u32 = NuxViewModelMutationKind::ListClear as u32;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelMutation {
    pub kind: u32,
    pub instance: *mut NuxViewModelInstance,
    pub path: NuxStringView,
    pub related_instance: *mut NuxViewModelInstance,
    pub bytes_value: NuxByteView,
    pub number_value: f32,
    pub integer_value: u64,
    /// Canonical C boolean: exactly 0 or 1.
    pub bool_value: u32,
    pub index: usize,
    pub second_index: usize,
}

impl Default for NuxViewModelMutation {
    fn default() -> Self {
        Self {
            kind: NUX_VIEW_MODEL_MUTATION_KIND_SET_STRING,
            instance: ptr::null_mut(),
            path: NuxStringView::default(),
            related_instance: ptr::null_mut(),
            bytes_value: NuxByteView::default(),
            number_value: 0.0,
            integer_value: 0,
            bool_value: 0,
            index: 0,
            second_index: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelMutationBatch {
    pub struct_size: u32,
    pub mutations: *const NuxViewModelMutation,
    pub mutation_count: usize,
    /// Opaque caller identity copied into every successful change entry.
    pub correlation_id: u64,
}

impl Default for NuxViewModelMutationBatch {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            mutations: ptr::null(),
            mutation_count: 0,
            correlation_id: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_MUTATION_BATCH_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelMutationBatch, mutation_count) + std::mem::size_of::<usize>();

unsafe fn read_view_model_mutation_batch(
    batch: *const NuxViewModelMutationBatch,
) -> Result<NuxViewModelMutationBatch, NuxStatus> {
    if batch.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { batch.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_VIEW_MODEL_MUTATION_BATCH_V3_MIN_SIZE) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let mut value = NuxViewModelMutationBatch::default();
    let read_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<NuxViewModelMutationBatch>());
    unsafe {
        ptr::copy_nonoverlapping(
            batch.cast::<u8>(),
            (&mut value as *mut NuxViewModelMutationBatch).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

pub struct NuxViewModelMutationResult {
    status: NuxStatus,
    applied_count: usize,
    correlation_id: u64,
    code: Box<[u8]>,
    message: Box<[u8]>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxViewModelMutationResultInfo {
    pub struct_size: u32,
    pub status: NuxStatus,
    pub applied_count: usize,
    /// Bounded diagnostic code bytes borrowed from the result until it is freed.
    pub code: NuxStringView,
    /// Bounded diagnostic message bytes borrowed from the result until it is freed.
    pub message: NuxStringView,
    pub correlation_id: u64,
    pub change_count: usize,
    pub rule_report_count: usize,
}

impl Default for NuxViewModelMutationResultInfo {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            status: NuxStatus::Ok,
            applied_count: 0,
            code: NuxStringView::default(),
            message: NuxStringView::default(),
            correlation_id: 0,
            change_count: 0,
            rule_report_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_MUTATION_RESULT_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelMutationResultInfo, message)
        + std::mem::size_of::<NuxStringView>();

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxViewModelChangeOrigin {
    Caller = 0,
    Runtime = 1,
}

pub const NUX_VIEW_MODEL_CHANGE_ORIGIN_CALLER: u32 = NuxViewModelChangeOrigin::Caller as u32;
pub const NUX_VIEW_MODEL_CHANGE_ORIGIN_RUNTIME: u32 = NuxViewModelChangeOrigin::Runtime as u32;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
/// One ordered after-value from an owned mutation or player-step result.
/// Every borrowed field expires when that containing result is freed.
pub struct NuxViewModelChangeView {
    pub struct_size: u32,
    pub origin: u32,
    pub correlation_id: u64,
    pub owner_instance_id: u64,
    pub property_index: usize,
    pub kind: u32,
    /// String after-value bytes borrowed from the containing result.
    /// Absent for other value kinds.
    pub bytes_value: NuxByteView,
    pub number_value: f32,
    pub integer_value: u64,
    pub bool_value: u32,
    pub referenced_instance_id: u64,
    pub list_item_count: usize,
}

impl Default for NuxViewModelChangeView {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            origin: NUX_VIEW_MODEL_CHANGE_ORIGIN_RUNTIME,
            correlation_id: 0,
            owner_instance_id: 0,
            property_index: 0,
            kind: NUX_VIEW_MODEL_VALUE_KIND_UNSUPPORTED,
            bytes_value: NuxByteView::default(),
            number_value: 0.0,
            integer_value: 0,
            bool_value: 0,
            referenced_instance_id: 0,
            list_item_count: 0,
        }
    }
}

pub const NUX_VIEW_MODEL_CHANGE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxViewModelChangeView, list_item_count) + std::mem::size_of::<usize>();

#[derive(Clone)]
#[allow(dead_code)]
struct ResolvedMutation {
    kind: u32,
    instance: usize,
    related: Option<usize>,
    path: String,
    bytes: Box<[u8]>,
    number: f32,
    integer: u64,
    boolean: bool,
    index: usize,
    second_index: usize,
}

fn mutation_error(status: NuxStatus, message: impl AsRef<[u8]>) -> (NuxStatus, Box<[u8]>) {
    (status, bounded_diagnostic_bytes(message))
}

fn validate_mutation_input(
    mutation: &NuxViewModelMutation,
) -> Result<ResolvedMutation, (NuxStatus, Box<[u8]>)> {
    if mutation.kind > NUX_VIEW_MODEL_MUTATION_KIND_LIST_CLEAR {
        return Err(mutation_error(
            NuxStatus::InvalidArgument,
            "unknown mutation kind",
        ));
    }
    let path = with_utf8_view(mutation.path, str::to_owned)
        .map_err(|status| mutation_error(status, "invalid property path"))?;
    if path.is_empty() {
        return Err(mutation_error(
            NuxStatus::InvalidArgument,
            "property path is empty",
        ));
    }
    if path.len() > MAX_PROPERTY_PATH_BYTES {
        return Err(mutation_error(
            NuxStatus::LimitExceeded,
            "property path is too long",
        ));
    }
    if mutation.instance.is_null() {
        return Err(mutation_error(NuxStatus::NullArgument, "instance is null"));
    }
    if mutation.bytes_value.data.is_null() && mutation.bytes_value.len != 0 {
        return Err(mutation_error(
            NuxStatus::NullArgument,
            "bytes value is null",
        ));
    }
    if mutation.bytes_value.len > MAX_VALUE_BYTES {
        return Err(mutation_error(
            NuxStatus::LimitExceeded,
            "bytes value is too large",
        ));
    }
    let bytes =
        unsafe { super::borrowed_byte_slice(mutation.bytes_value.data, mutation.bytes_value.len) }
            .map_err(|status| (status, Box::from(*b"invalid bytes_value slice")))?
            .to_vec();
    if mutation.kind == NUX_VIEW_MODEL_MUTATION_KIND_SET_NUMBER
        && !mutation.number_value.is_finite()
    {
        return Err(mutation_error(
            NuxStatus::InvalidArgument,
            "number must be finite",
        ));
    }
    if mutation.kind == NUX_VIEW_MODEL_MUTATION_KIND_SET_BOOL && mutation.bool_value > 1 {
        return Err(mutation_error(
            NuxStatus::InvalidArgument,
            "boolean must be 0 or 1",
        ));
    }
    let needs_related = matches!(
        mutation.kind,
        NUX_VIEW_MODEL_MUTATION_KIND_SET_VIEW_MODEL
            | NUX_VIEW_MODEL_MUTATION_KIND_LIST_INSERT
            | NUX_VIEW_MODEL_MUTATION_KIND_LIST_SET
    );
    if needs_related && mutation.related_instance.is_null() {
        return Err(mutation_error(
            NuxStatus::NullArgument,
            "related instance is null",
        ));
    }
    Ok(ResolvedMutation {
        kind: mutation.kind,
        instance: mutation.instance as usize,
        related: needs_related.then_some(mutation.related_instance as usize),
        path,
        bytes: bytes.into_boxed_slice(),
        number: mutation.number_value,
        integer: mutation.integer_value,
        boolean: mutation.bool_value == 1,
        index: mutation.index,
        second_index: mutation.second_index,
    })
}

fn publish_mutation_result(
    out_result: *mut *mut NuxViewModelMutationResult,
    status: NuxStatus,
    applied_count: usize,
    message: impl AsRef<[u8]>,
) {
    let pending = PendingHandlePublication::new(
        NuxViewModelMutationResult {
            status,
            applied_count,
            correlation_id: 0,
            code: bounded_diagnostic_bytes(status_code(status)),
            message: bounded_diagnostic_bytes(message),
        },
        HandleKind::ViewModelMutationResult,
    );
    register_handle(
        pending.handle,
        HandleKind::ViewModelMutationResult,
        thread::current().id(),
    );
    unsafe { *out_result = pending.handle };
    let _ = pending.finish();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutate(
    batch: *const NuxViewModelMutationBatch,
    out_result: *mut *mut NuxViewModelMutationResult,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let batch = match unsafe { read_view_model_mutation_batch(batch) } {
            Ok(batch) => batch,
            Err(status) => {
                publish_mutation_result(
                    out_result,
                    status,
                    0,
                    if status == NuxStatus::NullArgument {
                        "batch is null"
                    } else {
                        "batch prefix is too small"
                    },
                );
                return status;
            }
        };
        if batch.mutation_count > MAX_MUTATIONS {
            publish_mutation_result(
                out_result,
                NuxStatus::LimitExceeded,
                0,
                "mutation count exceeds the limit",
            );
            return NuxStatus::LimitExceeded;
        }
        if batch.mutations.is_null() && batch.mutation_count != 0 {
            publish_mutation_result(
                out_result,
                NuxStatus::NullArgument,
                0,
                "mutation array is null",
            );
            return NuxStatus::NullArgument;
        }
        let mutations =
            match unsafe { super::borrowed_slice(batch.mutations, batch.mutation_count) } {
                Ok(mutations) => mutations,
                Err(status) => return status,
            };
        let mut resolved = Vec::with_capacity(mutations.len());
        let mut total_bytes = 0usize;
        for mutation in mutations {
            let mutation = match validate_mutation_input(mutation) {
                Ok(mutation) => mutation,
                Err((status, message)) => {
                    publish_mutation_result(out_result, status, 0, message);
                    return status;
                }
            };
            total_bytes = match total_bytes
                .checked_add(mutation.path.len())
                .and_then(|total| total.checked_add(mutation.bytes.len()))
            {
                Some(total) if total <= MAX_TOTAL_BYTES => total,
                _ => {
                    publish_mutation_result(
                        out_result,
                        NuxStatus::LimitExceeded,
                        0,
                        "mutation payload exceeds the limit",
                    );
                    return NuxStatus::LimitExceeded;
                }
            };
            resolved.push(mutation);
        }

        let mut addresses = Vec::with_capacity(resolved.len().saturating_mul(2));
        for mutation in &resolved {
            addresses.push(mutation.instance);
            if let Some(related) = mutation.related {
                addresses.push(related);
            }
        }
        nux::render_api::compact_sort::sort(&mut addresses);
        addresses.dedup();
        let mut guards = Vec::with_capacity(addresses.len());
        for address in &addresses {
            match enter_handle(
                *address as *const NuxViewModelInstance,
                HandleKind::ViewModel,
            ) {
                Ok(guard) => guards.push(guard),
                Err(status) => {
                    publish_mutation_result(
                        out_result,
                        status,
                        0,
                        "view-model handle validation failed",
                    );
                    return status;
                }
            }
        }
        {
            drop(guards);
            if !resolved.is_empty() {
                publish_mutation_result(
                    out_result,
                    NuxStatus::NotFound,
                    0,
                    "view-model mutations are not supported on this build",
                );
                return NuxStatus::NotFound;
            }
            let pending = PendingHandlePublication::new(
                NuxViewModelMutationResult {
                    status: NuxStatus::Ok,
                    applied_count: 0,
                    correlation_id: batch.correlation_id,
                    code: bounded_diagnostic_bytes(status_code(NuxStatus::Ok)),
                    message: Box::default(),
                },
                HandleKind::ViewModelMutationResult,
            );
            register_handle(
                pending.handle,
                HandleKind::ViewModelMutationResult,
                thread::current().id(),
            );
            unsafe { *out_result = pending.handle };
            let _ = pending.finish();
            NuxStatus::Ok
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_info(
    result: *const NuxViewModelMutationResult,
    out_info: *mut NuxViewModelMutationResultInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(result, HandleKind::ViewModelMutationResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let value = NuxViewModelMutationResultInfo {
            status: result.status,
            applied_count: result.applied_count,
            code: owned_string_view(&result.code),
            message: owned_string_view(&result.message),
            correlation_id: result.correlation_id,
            change_count: 0,
            rule_report_count: 0,
            ..NuxViewModelMutationResultInfo::default()
        };
        unsafe {
            write_caller_struct(
                out_info,
                &value,
                NUX_VIEW_MODEL_MUTATION_RESULT_INFO_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_change(
    result: *const NuxViewModelMutationResult,
    index: usize,
    out_change: *mut NuxViewModelChangeView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(result, HandleKind::ViewModelMutationResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (result, index, out_change);
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_change_list_item(
    result: *const NuxViewModelMutationResult,
    change_index: usize,
    item_index: usize,
    out_instance_id: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance_id.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance_id = 0 };
        let _call = enter_status_handle!(result, HandleKind::ViewModelMutationResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (result, change_index, item_index);
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_free(
    result: *mut NuxViewModelMutationResult,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if result.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(result, HandleKind::ViewModelMutationResult) {
            return status;
        }
        unsafe { drop(Box::from_raw(result)) };
        NuxStatus::Ok
    })
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxTextRunMutation {
    /// Exact, case-sensitive authored root `TextValueRun` name.
    pub name: NuxStringView,
    /// Replacement text bytes, borrowed only for the synchronous call.
    pub text: NuxByteView,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxTextRunMutationBatch {
    pub struct_size: u32,
    pub mutations: *const NuxTextRunMutation,
    pub mutation_count: usize,
}

impl Default for NuxTextRunMutationBatch {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            mutations: ptr::null(),
            mutation_count: 0,
        }
    }
}

pub const NUX_TEXT_RUN_MUTATION_BATCH_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextRunMutationBatch, mutation_count) + std::mem::size_of::<usize>();

unsafe fn read_text_run_mutation_batch(
    batch: *const NuxTextRunMutationBatch,
) -> Result<NuxTextRunMutationBatch, NuxStatus> {
    if batch.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { batch.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_TEXT_RUN_MUTATION_BATCH_V3_MIN_SIZE) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let mut value = NuxTextRunMutationBatch::default();
    let read_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<NuxTextRunMutationBatch>());
    unsafe {
        ptr::copy_nonoverlapping(
            batch.cast::<u8>(),
            (&mut value as *mut NuxTextRunMutationBatch).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

/// Atomically replace a bounded batch of exact-name root text runs.
///
/// Every name and buffer is validated before the first write. `out_changed` is
/// optional and receives canonical 0/1. An unexpected commit divergence or
/// panic drops the runtime-owned transaction, restoring every staged write
/// and discarding every deferred invalidation before this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_set_text_runs(
    instance: *mut NuxArtboardInstance,
    batch: *const NuxTextRunMutationBatch,
    out_changed: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if !out_changed.is_null() {
            unsafe { *out_changed = 0 };
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let batch = match unsafe { read_text_run_mutation_batch(batch) } {
            Ok(batch) => batch,
            Err(status) => return status,
        };
        if batch.mutation_count > MAX_MUTATIONS {
            return NuxStatus::LimitExceeded;
        }
        if batch.mutations.is_null() && batch.mutation_count != 0 {
            return NuxStatus::NullArgument;
        }
        let mutations =
            match unsafe { super::borrowed_slice(batch.mutations, batch.mutation_count) } {
                Ok(mutations) => mutations,
                Err(status) => return status,
            };
        let mut resolved = Vec::with_capacity(mutations.len());
        let mut total_bytes = 0usize;
        for mutation in mutations {
            let name = match with_utf8_view(mutation.name, str::to_owned) {
                Ok(name) if !name.is_empty() => name,
                Ok(_) => return NuxStatus::InvalidArgument,
                Err(status) => return status,
            };
            if name.len() > MAX_PROPERTY_PATH_BYTES || mutation.text.len > MAX_VALUE_BYTES {
                return NuxStatus::LimitExceeded;
            }
            if mutation.text.data.is_null() && mutation.text.len != 0 {
                return NuxStatus::NullArgument;
            }
            total_bytes = match total_bytes
                .checked_add(name.len())
                .and_then(|total| total.checked_add(mutation.text.len))
            {
                Some(total) if total <= MAX_TOTAL_BYTES => total,
                _ => return NuxStatus::LimitExceeded,
            };
            let text = if mutation.text.len == 0 {
                String::new()
            } else {
                let bytes = match unsafe {
                    super::borrowed_byte_slice(mutation.text.data, mutation.text.len)
                } {
                    Ok(bytes) => bytes,
                    Err(status) => return status,
                };
                match str::from_utf8(bytes) {
                    Ok(text) => text.to_owned(),
                    Err(_) => return NuxStatus::InvalidArgument,
                }
            };
            resolved.push((name, text));
        }

        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        {
            if resolved.is_empty() {
                return NuxStatus::Ok;
            }
            NuxStatus::NotFound
        }
    })
}

/// Read a rule report; refusing writes are excluded from applied_count.
/// NULL result/output returns NULL_ARGUMENT; wrong handle kind returns
/// HANDLE_MISMATCH; wrong thread returns WRONG_THREAD; active access returns
/// REENTRANT_CALL. A failed result returns its operation status. An absent index
/// returns NOT_FOUND. Initialize out.struct_size to sizeof(NuxValueRuleReportView);
/// a smaller buffer returns INVALID_STRUCT_SIZE. A larger buffer's tail is left
/// untouched. The nested attempted view is output, not a second input size.
/// Borrowed text bytes and retained list identities live until result free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_rule_report(
    result: *const NuxViewModelMutationResult,
    index: usize,
    out: *mut NuxValueRuleReportView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(result, HandleKind::ViewModelMutationResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let _ = (index, out);
        NuxStatus::NotFound
    })
}

/// Read one attempted list member's identity from a rule report.
/// NULL output returns NULL_ARGUMENT; otherwise it is cleared before validation.
/// Handle/thread/reentry and failed-result statuses match the report getter.
/// Missing report/item returns NOT_FOUND; a non-list report returns
/// INVALID_ARGUMENT. The returned identity belongs to the result's retained
/// attempted list and is available until result free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_mutation_result_rule_report_list_item(
    result: *const NuxViewModelMutationResult,
    report_index: usize,
    item_index: usize,
    out_identity: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_identity.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_identity = 0 };
        let _call = enter_status_handle!(result, HandleKind::ViewModelMutationResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let _ = (report_index, item_index);
        NuxStatus::NotFound
    })
}
