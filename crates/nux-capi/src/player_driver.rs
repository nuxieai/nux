//! A host driver on a player, at the C edge.
//!
//! A host registers a table of function pointers and a context pointer. In
//! every ordinary `nux_player_step` the player calls `drive` once after its
//! advance and again after each round that changed the scene, up to
//! `NUX_PLAYER_DRIVER_MAX_ROUNDS`. During that call the host may write
//! properties, reset subtrees and apply batches of commands that build and
//! edit an instance's tree through the `NuxSceneWriter` it receives;
//! the writer is valid only until `drive` returns.
use std::ffi::c_void;

use nux::page_player::{
    CommandRefusal, MAX_DRIVER_ROUNDS, ObjectRef, RuntimeGeometryHitPathSegment, RuntimeListRowKey,
    SceneObject, SceneWriteError,
};

struct SceneWriter<'a>(std::marker::PhantomData<&'a ()>);
impl<'a> SceneWriter<'a> {
    fn set_number(&mut self, _: &SceneObject, _: u16, _: f32) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_unsigned(&mut self, _: &SceneObject, _: u16, _: u32) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_bool(&mut self, _: &SceneObject, _: u16, _: bool) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_color(&mut self, _: &SceneObject, _: u16, _: u32) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_text(&mut self, _: &SceneObject, _: u16, _: &str) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn reset(&mut self, _: &SceneObject) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn replace_instance(&mut self, _: &SceneObject) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn mount_row(&mut self, _: &SceneObject, _: &[u8]) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn mount_row_from(
        &mut self,
        _: &SceneObject,
        _: &[u8],
        _: u32,
    ) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn remove_row(&mut self, _: &SceneObject, _: &[u8]) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn move_row(&mut self, _: &SceneObject, _: &[u8], _: usize) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_row_input_number(
        &mut self,
        _: &SceneObject,
        _: &[u8],
        _: &str,
        _: f32,
    ) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
    fn set_row_input_bool(
        &mut self,
        _: &SceneObject,
        _: &[u8],
        _: &str,
        _: bool,
    ) -> Result<bool, SceneWriteError> {
        Err(SceneWriteError::NotFound)
    }
}

use super::{
    HandleKind, NuxByteView, NuxPlayer, NuxPlayerEventPropertyView, NuxStatus, NuxStringView,
    enter_handle, ffi_guard, optional_byte_view, struct_size_supports, with_utf8_view,
    write_caller_struct,
};

/// The most rounds a driver is asked in one step. A driver still writing in
/// the last round is cut off; the step returns unsettled and the next step
/// carries on.
pub const NUX_PLAYER_DRIVER_MAX_ROUNDS: usize = 8;

const _: () = assert!(NUX_PLAYER_DRIVER_MAX_ROUNDS == MAX_DRIVER_ROUNDS);

/// One object of the player's artboard, or of one nested artboard or keyed
/// list row occurrence under it. Fields may be appended; initialize
/// `struct_size` to `sizeof(NuxSceneObject)`.
///
/// `path` leads from the player's artboard to the occurrence that holds the
/// object: the host of each nested artboard or keyed list on the way, each by
/// its local id in the artboard the path has reached, with that artboard's
/// file-global id, as a report's `path` carries it. `row_keys` names the row
/// of each keyed list step, in path order, as a report's `row_keys` carries
/// them. NULL with `path_len` 0 names the player's own artboard; a caller
/// whose `struct_size` ends before `path` names it too, and one whose
/// `struct_size` ends before `row_keys` names no row.
///
/// `object_kind` says how the object is named in the artboard instance the
/// path leads to, with the kinds a command buffer names objects by:
/// `NUX_SCENE_COMMAND_OBJECT_LOADED` (1) by `local_id`, its local id there;
/// `NUX_SCENE_COMMAND_OBJECT_ID` (2) by `created_id`, the id the batch of
/// commands that created it gave it (`nux_scene_writer_apply_commands`), for
/// as long as it lives, and `local_id` is not read. 0, as a struct left
/// zeroed holds it, names a loaded object too, and so does a caller whose
/// `struct_size` ends before `object_kind`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxSceneObject {
    pub struct_size: u32,
    pub local_id: usize,
    pub path: *const NuxScenePathSegment,
    pub path_len: usize,
    pub row_keys: *const NuxSceneRowKey,
    pub row_key_count: usize,
    /// Read when `object_kind` is `NUX_SCENE_COMMAND_OBJECT_ID`. It comes
    /// before the kind so that no target pads the struct ahead of it.
    pub created_id: u64,
    /// 0, `NUX_SCENE_COMMAND_OBJECT_LOADED` or `NUX_SCENE_COMMAND_OBJECT_ID`.
    pub object_kind: u32,
}

pub const NUX_SCENE_OBJECT_MIN_SIZE: usize =
    std::mem::offset_of!(NuxSceneObject, local_id) + std::mem::size_of::<usize>();

/// The size of a `NuxSceneObject` that carries a path.
pub const NUX_SCENE_OBJECT_PATH_SIZE: usize =
    std::mem::offset_of!(NuxSceneObject, path_len) + std::mem::size_of::<usize>();

/// The size of a `NuxSceneObject` that carries row keys.
pub const NUX_SCENE_OBJECT_ROWS_SIZE: usize =
    std::mem::offset_of!(NuxSceneObject, row_key_count) + std::mem::size_of::<usize>();

/// The size of a `NuxSceneObject` that can name a created object: the whole
/// struct, trailing padding included, since that is the size a header gives.
pub const NUX_SCENE_OBJECT_ID_SIZE: usize = std::mem::size_of::<NuxSceneObject>();

/// Where one field of `NuxSceneObject` sits: its offset, size and alignment.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SceneObjectFieldPlace {
    pub(crate) offset: usize,
    #[allow(dead_code)]
    pub(crate) size: usize,
    pub(crate) align: usize,
}

macro_rules! scene_object_field {
    ($field:ident: $type:ty) => {
        SceneObjectFieldPlace {
            offset: std::mem::offset_of!(NuxSceneObject, $field),
            size: std::mem::size_of::<$type>(),
            align: std::mem::align_of::<$type>(),
        }
    };
}

/// Every field of `NuxSceneObject`, in order. A host's struct of a given
/// size holds the fields that start within it, and aligns as they do
/// (`scene_object_align`). A test lays these end to end and checks they make
/// the whole struct, so a field appended without a place here fails it.
pub(crate) const NUX_SCENE_OBJECT_FIELDS: [SceneObjectFieldPlace; 8] = [
    scene_object_field!(struct_size: u32),
    scene_object_field!(local_id: usize),
    scene_object_field!(path: *const NuxScenePathSegment),
    scene_object_field!(path_len: usize),
    scene_object_field!(row_keys: *const NuxSceneRowKey),
    scene_object_field!(row_key_count: usize),
    scene_object_field!(created_id: u64),
    scene_object_field!(object_kind: u32),
];

/// The alignment of a host's `NuxSceneObject` that is `size` bytes long,
/// laid out as `fields` (`NUX_SCENE_OBJECT_FIELDS` on this target): the
/// largest of the fields that start within it.
pub(crate) fn scene_object_align(fields: &[SceneObjectFieldPlace], size: usize) -> usize {
    fields
        .iter()
        .filter(|field| field.offset < size)
        .map(|field| field.align)
        .max()
        .unwrap_or(std::mem::align_of::<u32>())
}

/// One keyed list row on the way from the player's artboard to an
/// occurrence: the list's host, by its local id in the artboard with
/// `artboard_global_id`, and the bytes of the key the row was mounted by.
/// The engine compares a key only for equality. In a report, `key` borrows
/// the round. This record's layout is fixed.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxSceneRowKey {
    pub artboard_global_id: u32,
    pub host_local_id: usize,
    pub key: NuxByteView,
}

/// One nested artboard on the way from the player's artboard to where an
/// event was reported. This record's layout is fixed.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxScenePathSegment {
    pub artboard_global_id: u32,
    pub local_id: usize,
}

/// One list row on the way from the player's artboard to where an event was
/// reported. This record's layout is fixed.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxSceneListItem {
    pub artboard_global_id: u32,
    pub host_local_id: usize,
    pub item_index: usize,
    pub occurrence_identity: u64,
}

/// One reported event, as a driver sees it. Every view borrows the round and
/// is valid only during the `drive` call that received it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerDriverReport {
    pub struct_size: u32,
    pub event_local_index: usize,
    pub event_core_type: u32,
    pub name: NuxStringView,
    pub url: NuxStringView,
    pub target: NuxStringView,
    pub seconds_delay: f32,
    pub has_source_artboard_global_id: bool,
    pub source_artboard_global_id: u32,
    /// Whether a listener's action reported the event. Events reported by a
    /// state, a transition or a timeline have no listener target.
    pub has_listener_target: bool,
    /// Local id of the listener's target object, in the artboard the path
    /// leads to (the player's artboard when the path is empty).
    pub listener_target_local_id: usize,
    pub path: *const NuxScenePathSegment,
    pub path_len: usize,
    pub list_items: *const NuxSceneListItem,
    pub list_item_count: usize,
    /// `property_count` views, `property_stride` bytes apart.
    pub properties: *const NuxPlayerEventPropertyView,
    pub property_count: usize,
    pub property_stride: usize,
    /// The row of each keyed list step of `path`, in path order. A report
    /// from a row of a list that is not keyed has none; its rows are in
    /// `list_items`.
    pub row_keys: *const NuxSceneRowKey,
    pub row_key_count: usize,
    /// Whether the reporting listener is on a text field. A report whose
    /// `struct_size` ends before `has_field_text` carries no field text.
    pub has_field_text: bool,
    /// The text in the field the reporting listener is on, as it stood when
    /// the event was reported. Valid only during the `drive` call.
    pub field_text: NuxStringView,
    /// Whether this report is a command-played one-shot motion reaching its
    /// end (`Play`), rather than a scene event. A report whose `struct_size`
    /// ends before `has_motion_ended` carries no motion-ended id.
    pub has_motion_ended: bool,
    /// The `CommandId` given to `Play` for the one-shot motion that reached
    /// its end, valid when `has_motion_ended` is true (`0` otherwise).
    pub motion_ended: u64,
    /// Whether this report targets a command-created object (such as a `<scene3d>`
    /// node created via NXCB) rather than a loaded local id. A report whose
    /// `struct_size` ends before `has_created_target` carries no created target id.
    pub has_created_target: bool,
    /// The command-created object id when `has_created_target` is true (`0` otherwise).
    pub created_target_id: u64,
}

/// The size of a `NuxPlayerDriverReport` that carries field text.
pub const NUX_PLAYER_DRIVER_REPORT_FIELD_TEXT_SIZE: usize =
    std::mem::offset_of!(NuxPlayerDriverReport, field_text) + std::mem::size_of::<NuxStringView>();

/// The size of a `NuxPlayerDriverReport` that carries `motion_ended`.
pub const NUX_PLAYER_DRIVER_REPORT_MOTION_ENDED_SIZE: usize =
    std::mem::offset_of!(NuxPlayerDriverReport, motion_ended) + std::mem::size_of::<u64>();

/// The size of a `NuxPlayerDriverReport` that carries `created_target_id`.
pub const NUX_PLAYER_DRIVER_REPORT_CREATED_TARGET_SIZE: usize =
    std::mem::offset_of!(NuxPlayerDriverReport, created_target_id) + std::mem::size_of::<u64>();

/// One round of a step. `reports` holds `report_count` reports,
/// `report_stride` bytes apart: in round 0 the step's own reports and any the
/// previous step's last round left, later the reports of the previous
/// round's settle.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerDriverRound {
    pub struct_size: u32,
    pub index: usize,
    pub reports: *const NuxPlayerDriverReport,
    pub report_count: usize,
    pub report_stride: usize,
}

pub(crate) type NuxPlayerDriverDriveFn = unsafe extern "C" fn(
    *mut c_void,
    *const NuxPlayerDriverRound,
    *mut NuxSceneWriter,
) -> NuxStatus;

pub(crate) type NuxPlayerDriverReleaseFn = unsafe extern "C" fn(*mut c_void);

pub(crate) enum WriterBackend {
    Engine(*mut nux::engine::EngineWriter<'static>),
}

/// Writes into the player's artboard, valid for one `drive` call.
pub struct NuxSceneWriter {
    pub(crate) backend: WriterBackend,
    /// What each `nux_scene_writer_apply_commands` call of this turn
    /// answered, which its outcome's views borrow until the turn ends.
    pub(crate) outcomes: Vec<CommandOutcome>,
}

/// A host driver: `drive` is required; `release`, when set, is called once
/// with `context` when the driver is cleared or replaced, or its player is
/// freed. A status other than OK from `drive` fails the step and poisons the
/// player, since the step's advance and earlier writes cannot be undone.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerDriver {
    pub struct_size: u32,
    pub context: *mut c_void,
    pub drive: Option<
        unsafe extern "C" fn(
            context: *mut c_void,
            round: *const NuxPlayerDriverRound,
            writer: *mut NuxSceneWriter,
        ) -> NuxStatus,
    >,
    pub release: Option<unsafe extern "C" fn(context: *mut c_void)>,
}

pub const NUX_PLAYER_DRIVER_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerDriver, release) + std::mem::size_of::<usize>();

/// Set the player's driver, replacing and releasing any earlier one. `drive`
/// must be set. The driver table is copied; `context` must stay valid until
/// `release` is called (or, without `release`, until the driver is cleared or
/// the player freed). Fails with REENTRANT_CALL from inside a step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_driver_set(
    player: *mut NuxPlayer,
    driver: *const NuxPlayerDriver,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if driver.is_null() {
            return NuxStatus::NullArgument;
        }
        let caller_size = unsafe { driver.cast::<u32>().read() };
        if !struct_size_supports(caller_size, NUX_PLAYER_DRIVER_MIN_SIZE) {
            return NuxStatus::InvalidStructSize;
        }
        let table = unsafe { driver.read() };
        let Some(drive) = table.drive else {
            return NuxStatus::NullArgument;
        };
        let _player_call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let engine_driver = super::engine_backend::EngineCDriver {
                context: table.context,
                drive,
                release: table.release,
            };
            engine.player.set_driver(Some(Box::new(engine_driver)));
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Clear the player's driver, releasing it. Clearing a player with no driver
/// succeeds. Fails with REENTRANT_CALL from inside a step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_driver_clear(player: *mut NuxPlayer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _player_call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            engine.player.set_driver(None);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

pub(crate) fn write_status_pub(error: SceneWriteError) -> NuxStatus {
    write_status(error)
}

fn write_status(error: SceneWriteError) -> NuxStatus {
    match error {
        SceneWriteError::NotFound
        | SceneWriteError::PathNotFound
        | SceneWriteError::KeyNotFound
        | SceneWriteError::NoRowArtboard => NuxStatus::NotFound,
        SceneWriteError::UnknownProperty
        | SceneWriteError::InvalidValue
        | SceneWriteError::NotKeyedList
        | SceneWriteError::NotRowArtboard
        | SceneWriteError::KeyExists
        | SceneWriteError::PlaceOutOfRange
        | SceneWriteError::NotReplaceable
        | SceneWriteError::UnknownInput
        | SceneWriteError::UnknownObjectKind => NuxStatus::InvalidArgument,
    }
}

/// Borrow `len` bytes at `data`: NULL is allowed only with `len` 0.
unsafe fn byte_slice<'a>(data: *const u8, len: usize) -> Result<&'a [u8], NuxStatus> {
    if len == 0 {
        return Ok(&[]);
    }
    unsafe { super::borrowed_byte_slice(data, len) }
}

/// Why a host's scene object names no object.
pub(crate) enum SceneObjectFault {
    /// The struct cannot be read: NULL_ARGUMENT for a NULL struct or a NULL
    /// pointer it gives with a length, INVALID_STRUCT_SIZE for a size no
    /// header gave. Answered by its status alone.
    Unreadable(NuxStatus),
    /// The struct reads, and names nothing a write can reach: list rows with
    /// no path through to them, or an object kind this runtime does not
    /// know. A batch apply refuses it as a target, with its outcome written.
    Target(SceneWriteError),
}

impl SceneObjectFault {
    /// The status a call that reads a scene object answers for this fault.
    pub(crate) fn status(self) -> NuxStatus {
        match self {
            Self::Unreadable(status) => status,
            Self::Target(error) => write_status(error),
        }
    }
}

/// The object a host's scene object names, or the status its fault answers
/// (`SceneObjectFault::status`).
pub(crate) unsafe fn read_scene_object(
    object: *const NuxSceneObject,
) -> Result<SceneObject, NuxStatus> {
    unsafe { read_scene_target(object) }.map_err(SceneObjectFault::status)
}

/// The object a host's scene object names, or why it names none.
unsafe fn read_scene_target(
    object: *const NuxSceneObject,
) -> Result<SceneObject, SceneObjectFault> {
    use SceneObjectFault::{Target, Unreadable};
    if object.is_null() {
        return Err(Unreadable(NuxStatus::NullArgument));
    }
    let caller_size = unsafe { object.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_SCENE_OBJECT_MIN_SIZE) {
        return Err(Unreadable(NuxStatus::InvalidStructSize));
    }
    let caller_size = caller_size as usize;
    // A caller built before the path, the row keys or the id were appended
    // passes a shorter struct: 16 bytes names an object of the player's own
    // artboard, 32 a path with no row keys, 48 a loaded object. Only the
    // prefix the caller wrote is read.
    let known = [
        NUX_SCENE_OBJECT_MIN_SIZE,
        NUX_SCENE_OBJECT_PATH_SIZE,
        NUX_SCENE_OBJECT_ROWS_SIZE,
    ];
    if caller_size < NUX_SCENE_OBJECT_ID_SIZE && !known.contains(&caller_size) {
        return Err(Unreadable(NuxStatus::InvalidStructSize));
    }
    let mut value = NuxSceneObject {
        struct_size: 0,
        local_id: 0,
        path: std::ptr::null(),
        path_len: 0,
        row_keys: std::ptr::null(),
        row_key_count: 0,
        object_kind: NUX_SCENE_COMMAND_OBJECT_NONE,
        created_id: 0,
    };
    let prefix = caller_size.min(std::mem::size_of::<NuxSceneObject>());
    unsafe {
        std::ptr::copy_nonoverlapping(object.cast::<u8>(), (&raw mut value).cast::<u8>(), prefix);
    }
    let named = |path, rows| match value.object_kind {
        NUX_SCENE_COMMAND_OBJECT_NONE | NUX_SCENE_COMMAND_OBJECT_LOADED => {
            Ok(SceneObject::in_rows(path, rows, value.local_id))
        }
        NUX_SCENE_COMMAND_OBJECT_ID => Ok(SceneObject::created(path, rows, value.created_id)),
        _ => Err(Target(SceneWriteError::UnknownObjectKind)),
    };
    if value.path_len == 0 {
        return if value.row_key_count == 0 {
            named(Vec::new(), Vec::new())
        } else {
            // Row keys need a path through the lists they name.
            Err(Target(SceneWriteError::PathNotFound))
        };
    }
    let path = unsafe { super::borrowed_slice(value.path, value.path_len) }
        .map_err(Unreadable)?
        .iter()
        .map(|segment| RuntimeGeometryHitPathSegment {
            artboard_global_id: segment.artboard_global_id,
            local_id: segment.local_id,
        })
        .collect();
    if value.row_key_count == 0 {
        return named(path, Vec::new());
    }
    let rows = unsafe { super::borrowed_slice(value.row_keys, value.row_key_count) }
        .map_err(Unreadable)?
        .iter()
        .map(|row| {
            Ok(RuntimeListRowKey {
                artboard_global_id: row.artboard_global_id,
                host_local_id: row.host_local_id,
                key: unsafe { byte_slice(row.key.data, row.key.len) }
                    .map_err(Unreadable)?
                    .into(),
            })
        })
        .collect::<Result<Vec<_>, SceneObjectFault>>()?;
    named(path, rows)
}

/// Run one writer call: check the writer is this turn's, read the object,
/// write `changed` when the caller asked for it.
fn with_writer(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    out_changed: *mut bool,
    engine_body: impl FnOnce(
        &mut nux::engine::EngineWriter<'static>,
        nux::engine::ObjectRef,
    ) -> Result<bool, NuxStatus>,
    legacy_body: impl FnOnce(&mut SceneWriter<'static>, &SceneObject) -> Result<bool, SceneWriteError>,
) -> NuxStatus {
    {
        let _writer_call = match enter_handle(writer, HandleKind::SceneWriter) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        // The handle is registered only while its turn's `drive` call runs,
        // and the turn holds the scene borrowed for exactly that long.
        let _ = legacy_body;
        match unsafe { &(*writer).backend } {
            WriterBackend::Engine(writer_ptr) => {
                let Some(engine_writer) = (unsafe { writer_ptr.as_mut() }) else {
                    return NuxStatus::RuntimeError;
                };
                let Some(target) = crate::engine_backend::scene_object_to_engine_ref(&object)
                else {
                    return NuxStatus::NotFound;
                };
                if engine_writer
                    .scene()
                    .object_schema_type_key(target)
                    .is_none()
                {
                    return NuxStatus::NotFound;
                }
                match engine_body(engine_writer, target) {
                    Ok(changed) => {
                        if !out_changed.is_null() {
                            unsafe { *out_changed = changed };
                        }
                        NuxStatus::Ok
                    }
                    Err(status) => status,
                }
            }
        }
    }
}

fn engine_require_property_kind(
    engine: &nux::engine::EngineWriter<'_>,
    target: nux::engine::ObjectRef,
    property_key: u16,
    expected: nux::engine::DriverPropertyKind,
) -> Result<(), NuxStatus> {
    match engine
        .scene()
        .object_supports_driver_property(target, property_key, expected)
    {
        None => Err(NuxStatus::NotFound),
        Some(false) => Err(NuxStatus::InvalidArgument),
        Some(true) => Ok(()),
    }
}

/// Set a number property of `object` by property key. `out_changed`, when
/// not NULL, receives whether the value changed. Inside an instance a
/// driver page step carries, the value eases from the one it held to
/// `value` over the rest of the flight, and is `value` once the step lands
/// or is cancelled; a path through the placement the instance left leads
/// nowhere until then. NOT_FOUND for an unknown object or a path that leads
/// to no mounted nested artboard occurrence; INVALID_ARGUMENT for a key the
/// object has no number property of, or a value that is not finite.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_number(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    property_key: u16,
    value: f32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            object,
            out_changed,
            |engine, target| {
                if !value.is_finite() {
                    return Err(NuxStatus::InvalidArgument);
                }
                engine_require_property_kind(
                    engine,
                    target,
                    property_key,
                    nux::engine::DriverPropertyKind::Number,
                )?;
                Ok(engine.set_number(target, property_key, value))
            },
            |scene, object| scene.set_number(object, property_key, value),
        )
    })
}

/// Set an unsigned property (a count, an id, an enum such as a layout
/// record's display) of `object` by property key.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_unsigned(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    property_key: u16,
    value: u32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            object,
            out_changed,
            |engine, target| {
                engine_require_property_kind(
                    engine,
                    target,
                    property_key,
                    nux::engine::DriverPropertyKind::Unsigned,
                )?;
                Ok(engine.set_unsigned(target, property_key, value))
            },
            |scene, object| scene.set_unsigned(object, property_key, value),
        )
    })
}

/// Set a boolean property of `object` by property key.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_bool(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    property_key: u16,
    value: bool,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            object,
            out_changed,
            |engine, target| {
                engine_require_property_kind(
                    engine,
                    target,
                    property_key,
                    nux::engine::DriverPropertyKind::Bool,
                )?;
                Ok(engine.set_bool(target, property_key, value))
            },
            |scene, object| scene.set_bool(object, property_key, value),
        )
    })
}

/// Set a color property of `object` by property key, as 0xAARRGGBB. Inside
/// an instance a driver page step carries, it eases as a number does
/// (nux_scene_writer_set_number).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_color(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    property_key: u16,
    value: u32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            object,
            out_changed,
            |engine, target| {
                engine_require_property_kind(
                    engine,
                    target,
                    property_key,
                    nux::engine::DriverPropertyKind::Color,
                )?;
                Ok(engine.set_color(target, property_key, value))
            },
            |scene, object| scene.set_color(object, property_key, value),
        )
    })
}

/// Set a text property of `object` by property key, such as a text run's
/// text. `value` must be UTF-8; it is copied.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_text(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    property_key: u16,
    value: NuxStringView,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let text = match with_utf8_view(value, str::to_owned) {
            Ok(text) => text,
            Err(status) => return status,
        };
        with_writer(
            writer,
            object,
            out_changed,
            |engine, target| {
                engine_require_property_kind(
                    engine,
                    target,
                    property_key,
                    nux::engine::DriverPropertyKind::Text,
                )?;
                Ok(engine.set_text(target, property_key, &text))
            },
            |scene, object| scene.set_text(object, property_key, &text),
        )
    })
}

/// Reset what the engine holds under `object`, the object included. A reset
/// returns the engine's state holders under the object to their start and
/// leaves every property value alone, whoever wrote it. So a property that
/// an animation or a state wrote, and that the starting state does not key,
/// keeps its value until something writes it. The state holders are scroll
/// positions, typed text, nested artboards' state machines and animations,
/// list rows, the artboard a paint paints with, layout motion in flight, and
/// the presses and hovers the player's listeners hold there. `out_changed`,
/// when not NULL, receives whether anything was reset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_reset(
    writer: *mut NuxSceneWriter,
    object: *const NuxSceneObject,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            object,
            out_changed,
            |_engine, _target| Ok(false),
            |scene, object| scene.reset(object),
        )
    })
}

/// `NuxSceneCommandOutcome::refusal`: the batch applied.
pub const NUX_SCENE_COMMAND_REFUSAL_NONE: u32 = 0;
/// The buffer is malformed, refused whole: `byte_offset` names the byte
/// where it went wrong and `command_index`, when set, the record it was in.
pub const NUX_SCENE_COMMAND_REFUSAL_BUFFER: u32 = 1;
/// The buffer was made against another schema, refused whole; `reason`
/// names both digests.
pub const NUX_SCENE_COMMAND_REFUSAL_SCHEMA: u32 = 2;
/// The target names no artboard instance the round can reach, or names its
/// object by a kind this runtime does not know.
pub const NUX_SCENE_COMMAND_REFUSAL_TARGET: u32 = 3;
/// The engine refused the command at `command_index`, or attaching what the
/// batch created failed; nothing changed.
pub const NUX_SCENE_COMMAND_REFUSAL_COMMAND: u32 = 4;

/// The first four bytes of a command buffer, "NXCB", read as a
/// little-endian `uint32_t`.
pub const NUX_SCENE_COMMAND_BUFFER_MAGIC: u32 = 0x4243584E;
/// The command buffer revision this runtime reads.
pub const NUX_SCENE_COMMAND_BUFFER_REVISION: u16 = 1;
/// The command buffer header's size in bytes.
pub const NUX_SCENE_COMMAND_BUFFER_HEADER_SIZE: usize = 24;
/// The schema digest this runtime reads command buffers by. A buffer that
/// carries another is refused whole.
pub const NUX_SCENE_COMMAND_SCHEMA_DIGEST: u64 = 0x618c198528098166u64;
/// Command record tags. A `Create` whose parent is
/// `NUX_SCENE_COMMAND_OBJECT_NONE` makes a part of a motion's definition; a
/// `Drop` record longer than its element carries an exit, as a `Play`
/// record carries its motion. A runtime older than a record refuses a
/// buffer holding it whole (`NUX_SCENE_COMMAND_REFUSAL_BUFFER`).
pub const NUX_SCENE_COMMAND_TAG_CREATE: u16 = 1;
pub const NUX_SCENE_COMMAND_TAG_SET: u16 = 2;
pub const NUX_SCENE_COMMAND_TAG_DROP: u16 = 3;
pub const NUX_SCENE_COMMAND_TAG_MOVE: u16 = 4;
pub const NUX_SCENE_COMMAND_TAG_PLAY: u16 = 5;
pub const NUX_SCENE_COMMAND_TAG_END: u16 = 6;
pub const NUX_SCENE_COMMAND_TAG_PLAY_FOLLOW: u16 = 7;
pub const NUX_SCENE_COMMAND_TAG_BIND_SOURCE: u16 = 8;
pub const NUX_SCENE_COMMAND_TAG_BIND: u16 = 9;
pub const NUX_SCENE_COMMAND_TAG_INPUT: u16 = 10;
pub const NUX_SCENE_COMMAND_TAG_FIRE: u16 = 11;
pub const NUX_SCENE_COMMAND_TAG_SLEEP: u16 = 12;
pub const NUX_SCENE_COMMAND_TAG_BEGIN_FLIGHTS: u16 = 13;
pub const NUX_SCENE_COMMAND_TAG_END_FLIGHTS: u16 = 14;
/// Object reference kinds, in a buffer and in `NuxSceneCommandObject`: none
/// (where a command takes none), an object the instance was loaded with by
/// its table index, an object created by command by its id.
pub const NUX_SCENE_COMMAND_OBJECT_NONE: u32 = 0;
pub const NUX_SCENE_COMMAND_OBJECT_LOADED: u32 = 1;
pub const NUX_SCENE_COMMAND_OBJECT_ID: u32 = 2;
/// Value kinds of a `Set` record.
pub const NUX_SCENE_COMMAND_VALUE_NUMBER: u8 = 1;
pub const NUX_SCENE_COMMAND_VALUE_UNSIGNED: u8 = 2;
pub const NUX_SCENE_COMMAND_VALUE_BOOL: u8 = 3;
pub const NUX_SCENE_COMMAND_VALUE_COLOR: u8 = 4;
pub const NUX_SCENE_COMMAND_VALUE_TEXT: u8 = 5;
pub const NUX_SCENE_COMMAND_VALUE_BYTES: u8 = 6;
pub const NUX_SCENE_COMMAND_VALUE_ID: u8 = 7;
pub const NUX_SCENE_COMMAND_VALUE_ASSET: u8 = 8;

// The header carries these as literals; each is the runtime's own.

/// An object as a batch's receipt names it: `kind` is
/// `NUX_SCENE_COMMAND_OBJECT_LOADED` with its table index in `value`, or
/// `NUX_SCENE_COMMAND_OBJECT_ID` with the id its create gave it. A command
/// id is 64 bits wide, as in a buffer: ids are never given twice, and a
/// 32-bit counter at a sustained thousand creates a second runs out in
/// about 49 days. `reserved` is zero. This record's layout is fixed.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NuxSceneCommandObject {
    pub kind: u32,
    pub reserved: u32,
    pub value: u64,
}

/// What `nux_scene_writer_apply_commands` answered. Fields may be appended;
/// initialize `struct_size` to `sizeof(NuxSceneCommandOutcome)`.
///
/// `refusal` is `NUX_SCENE_COMMAND_REFUSAL_NONE` for a batch that applied,
/// and then the receipt fields hold what it did; otherwise it is the kind of
/// refusal, `problem` its stable code within that kind, and nothing changed.
/// `reason` describes a refusal in words, for logs. The views (`reason`,
/// `created`, `dropped`, `moved`, `played`, `ended`) point into memory the
/// writer owns. An outcome whose `struct_size` ends at `moved_count`, as
/// one did before `played` and `ended` were added, is written up to there
/// and not past it. Each call's views stay valid and unchanged, later calls
/// in the same turn included, until the `drive` call that received the
/// writer returns; the writer and every view it gave are then freed. Copy
/// what is needed before `drive` returns, and never free or write through a
/// view. A view with a count of zero may hold any pointer and is not read.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxSceneCommandOutcome {
    pub struct_size: u32,
    /// One of the `NUX_SCENE_COMMAND_REFUSAL_*` constants.
    pub refusal: u32,
    /// The refusal's code within its kind; 0 for a batch that applied.
    pub problem: u32,
    /// Whether `command_index` names the command refused, or the record a
    /// malformation is in.
    pub has_command_index: bool,
    pub command_index: usize,
    /// Whether `byte_offset` names the byte of the buffer where it went
    /// wrong (a malformed buffer only).
    pub has_byte_offset: bool,
    pub byte_offset: usize,
    pub reason: NuxStringView,
    /// The instance's tree revision after the batch: a batch that creates,
    /// drops or moves anything, or starts a box leaving, moves it by one.
    pub revision: u64,
    /// Whether the batch rebuilt what the instance derives: it created,
    /// dropped or moved anything, set a property of the `Tree` class (a
    /// box's `clip`), or started a motion or an exit. A batch of other sets
    /// does not rebuild.
    pub rebuilt: bool,
    /// The ids of the objects created, in batch order (64 bits, as in a
    /// buffer).
    pub created: *const u64,
    pub created_count: usize,
    /// Every object taken out, in table order: each dropped element with
    /// everything under it.
    pub dropped: *const NuxSceneCommandObject,
    pub dropped_count: usize,
    /// The boxes moved, in batch order, each as its move named it.
    pub moved: *const NuxSceneCommandObject,
    pub moved_count: usize,
    /// The motions the batch started with `Play`, in batch order, by
    /// motion id (64 bits, as in a buffer).
    pub played: *const u64,
    pub played_count: usize,
    /// The motions the batch named in `End`, in batch order, one that had
    /// ended already included.
    pub ended: *const u64,
    pub ended_count: usize,
}

/// The smallest outcome a caller may hand: one that ends at `moved_count`,
/// as the outcome did before `played` and `ended` were appended.
pub const NUX_SCENE_COMMAND_OUTCOME_MIN_SIZE: usize =
    std::mem::offset_of!(NuxSceneCommandOutcome, moved_count) + std::mem::size_of::<usize>();

/// The storage an outcome's views borrow.
pub(crate) struct CommandOutcome {
    pub(crate) reason: String,
    pub(crate) created: Vec<u64>,
    pub(crate) dropped: Vec<NuxSceneCommandObject>,
    pub(crate) moved: Vec<NuxSceneCommandObject>,
    pub(crate) played: Vec<u64>,
    pub(crate) ended: Vec<u64>,
}

pub(crate) fn command_object(object: &ObjectRef) -> NuxSceneCommandObject {
    match *object {
        ObjectRef::Loaded(index) => NuxSceneCommandObject {
            kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
            reserved: 0,
            value: u64::from(index),
        },
        ObjectRef::Id(value) => NuxSceneCommandObject {
            kind: NUX_SCENE_COMMAND_OBJECT_ID,
            reserved: 0,
            value,
        },
    }
}

/// Apply the batch of commands in the buffer `commands` to the artboard
/// instance `target` names, inside this round: the player's own artboard
/// (local id 0 with no path), or the artboard of the nested occurrence or
/// keyed list row its path and rows lead to (local id 0 there). The buffer
/// is read during the call and not kept; its layout is the
/// `NUX_SCENE_COMMAND_BUFFER_*` header followed by one record per command
/// (docs/page-player.md, "Host driver"). The batch is checked whole and
/// applied whole or not at all, and a batch that applied counts as a change,
/// so the round settles and lays it out in this step.
///
/// `out_outcome` is required and receives the receipt or the refusal. The
/// status alone says whether it was written. These always write it, and its
/// `struct_size` then reads the smaller of the caller's size and this
/// runtime's: OK for a batch that applied; INVALID_ARGUMENT for a malformed
/// buffer, one made against another schema, a batch the engine refused, or
/// a target whose `object_kind` this runtime does not know; NOT_FOUND for a
/// target that leads nowhere (list rows named with no path included). On a
/// player whose state machine is bound to its artboard (every page with a
/// machine), drops and moves are refused and creates and sets apply. No
/// other status writes a byte of `out_outcome`, its `struct_size` included,
/// or applies anything: NULL_ARGUMENT for a NULL `writer`, `out_outcome` or
/// `target`, a NULL path, row keys or row key bytes the target gives with a
/// length, or a NULL `commands` with a length; INVALID_STRUCT_SIZE for an
/// outcome too small or a target of a size no header gave; HANDLE_MISMATCH
/// for a writer whose turn has ended; WRONG_THREAD, REENTRANT_CALL and
/// RUNTIME_ERROR as for any handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_apply_commands(
    writer: *mut NuxSceneWriter,
    target: *const NuxSceneObject,
    commands: *const u8,
    commands_len: usize,
    out_outcome: *mut NuxSceneCommandOutcome,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _writer_call = match enter_handle(writer, HandleKind::SceneWriter) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        // The outcome is checked before anything applies, so an applied
        // batch always has its receipt read back.
        if out_outcome.is_null() {
            return NuxStatus::NullArgument;
        }
        let caller_size = unsafe { out_outcome.cast::<u32>().read() };
        if !struct_size_supports(caller_size, NUX_SCENE_COMMAND_OUTCOME_MIN_SIZE) {
            return NuxStatus::InvalidStructSize;
        }
        // A target that cannot be read answers its status with nothing
        // written. One that reads but names nothing a write can reach (rows
        // with no path, an unknown object kind) is refused as a target, with
        // the outcome written, as a path that leads nowhere is.
        let target = match unsafe { read_scene_target(target) } {
            Ok(target) => Ok(target),
            Err(SceneObjectFault::Target(error)) => Err(CommandRefusal::Target(error)),
            Err(SceneObjectFault::Unreadable(status)) => return status,
        };
        let bytes = match unsafe { byte_slice(commands, commands_len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        // The handle is registered only while its turn's `drive` call runs,
        // and the turn holds the scene borrowed for exactly that long.
        let Some(writer) = (unsafe { writer.as_mut() }) else {
            return NuxStatus::RuntimeError;
        };
        let (status, stored, refusal, problem, command_index, byte_offset, revision, rebuilt) =
            match writer.backend {
                WriterBackend::Engine(engine_ptr) => {
                    let Some(engine_writer) = (unsafe { engine_ptr.as_mut() }) else {
                        return NuxStatus::RuntimeError;
                    };
                    let out =
                        super::engine_backend::apply_engine_commands(engine_writer, target, bytes);
                    (
                        out.status,
                        out.stored,
                        out.refusal,
                        out.problem,
                        out.command_index,
                        out.byte_offset,
                        out.revision,
                        out.rebuilt,
                    )
                }
            };
        writer.outcomes.push(stored);
        let Some(stored) = writer.outcomes.last() else {
            return NuxStatus::RuntimeError;
        };
        let outcome = NuxSceneCommandOutcome {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>())
                .unwrap_or(u32::MAX),
            refusal,
            problem,
            has_command_index: command_index.is_some(),
            command_index: command_index.unwrap_or(0),
            has_byte_offset: byte_offset.is_some(),
            byte_offset: byte_offset.unwrap_or(0),
            reason: optional_byte_view(Some(stored.reason.as_bytes())),
            revision,
            rebuilt,
            created: stored.created.as_ptr(),
            created_count: stored.created.len(),
            dropped: stored.dropped.as_ptr(),
            dropped_count: stored.dropped.len(),
            moved: stored.moved.as_ptr(),
            moved_count: stored.moved.len(),
            played: stored.played.as_ptr(),
            played_count: stored.played.len(),
            ended: stored.ended.as_ptr(),
            ended_count: stored.ended.len(),
        };
        match unsafe {
            write_caller_struct(out_outcome, &outcome, NUX_SCENE_COMMAND_OUTCOME_MIN_SIZE)
        } {
            Ok(()) => status,
            Err(status) => status,
        }
    })
}

/// Replace the instance the nested artboard host `host` holds with a fresh
/// instance of the same artboard, made from the file: its objects hold the
/// file's values, its scripts run their setup, and nothing the old instance
/// played or was written reaches it. The old instance and its scripts are
/// discarded at once. The host keeps its nested animations, which start
/// again on the new instance at their entries; its focus, accessibility
/// place and layout take the new instance, which plays its first frame, so
/// an object inside it can be written in the same round. `out_changed`, when
/// not NULL, receives true. NOT_FOUND for an object that is not found or a
/// path that leads nowhere; INVALID_ARGUMENT for an object that hosts no
/// nested artboard or nothing now, or one a live move, a bound artboard
/// property or a view model owns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_replace_instance(
    writer: *mut NuxSceneWriter,
    host: *const NuxSceneObject,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_writer(
            writer,
            host,
            out_changed,
            |_engine, _target| Err(NuxStatus::InvalidArgument),
            |scene, host| scene.replace_instance(host),
        )
    })
}

/// Run one row call on the keyed list `list` with `key`: check the writer is
/// this turn's, read the list and the key, write `changed` when the caller
/// asked for it.
fn with_row(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    out_changed: *mut bool,
    body: impl FnOnce(&mut SceneWriter<'static>, &SceneObject, &[u8]) -> Result<bool, SceneWriteError>,
) -> NuxStatus {
    let key = match unsafe { byte_slice(key.data, key.len) } {
        Ok(key) => key,
        Err(status) => return status,
    };
    with_writer(
        writer,
        list,
        out_changed,
        |_engine, _target| Err(NuxStatus::InvalidArgument),
        |scene, list| body(scene, list, key),
    )
}

/// Mount a row by `key` at the end of the keyed list `list`: a fresh
/// instance of the list's row artboard with its machine at entry and the
/// file's values. An object inside the row can be written in the same
/// round. The key's bytes are copied and compared only for equality.
/// `out_changed`, when not NULL, receives true. NOT_FOUND for a list that
/// is not found, or whose row artboard the file does not have;
/// INVALID_ARGUMENT for an object that is not a keyed list, or a key already
/// mounted there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_mount_row(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.mount_row(list, key)
        })
    })
}

/// Mount a row by `key` at the end of the keyed list `list`, as
/// `nux_scene_writer_mount_row` does, made from `artboard`: an index into the
/// file's artboards that the list declares, its row artboard or one of its
/// further declared artboards. `out_changed`, when not NULL, receives true.
/// NOT_FOUND for a list that is not found, or a declared artboard the file
/// does not have; INVALID_ARGUMENT for an object that is not a keyed list,
/// an artboard the list does not declare, or a key already mounted there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_mount_row_from(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    artboard: u32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.mount_row_from(list, key, artboard)
        })
    })
}

/// Remove the row mounted by `key` from the keyed list `list`. Its
/// instance, machine and every state they hold are discarded; a later mount
/// of the same key makes a new row. `out_changed`, when not NULL, receives
/// true. NOT_FOUND for a list that is not found or a key not mounted there;
/// INVALID_ARGUMENT for an object that is not a keyed list.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_remove_row(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.remove_row(list, key)
        })
    })
}

/// Move the row mounted by `key` to `place` among the keyed list's rows, 0
/// being the first; the other rows keep their order, and the row keeps its
/// instance and all its state. `out_changed`, when not NULL, receives
/// whether its place changed. NOT_FOUND for a list that is not found or a
/// key not mounted there; INVALID_ARGUMENT for an object that is not a
/// keyed list or a place past the last row.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_move_row(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    place: usize,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.move_row(list, key, place)
        })
    })
}

/// Set the number input named `input` of the machine the keyed list `list`
/// plays on the row mounted by `key`: the row artboard's default machine, or
/// its first. A row mounted in the same round has its machine already. A new
/// value wakes a quiet row, and the round's settle lets the machine take a
/// transition it opens within the step; a sleeping row keeps the value until
/// it wakes. `out_changed`, when not NULL, receives whether the value
/// changed. NOT_FOUND for a list that is not found or a key not mounted
/// there; INVALID_ARGUMENT for an object that is not a keyed list, a value
/// that is not finite, a row with no machine, or an input the machine does
/// not have by that name as a number.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_row_input_number(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    input: NuxStringView,
    value: f32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let input = match with_utf8_view(input, str::to_owned) {
            Ok(input) => input,
            Err(status) => return status,
        };
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.set_row_input_number(list, key, &input, value)
        })
    })
}

/// Set the bool input named `input` of the machine the keyed list `list`
/// plays on the row mounted by `key`, as
/// `nux_scene_writer_set_row_input_number` does. INVALID_ARGUMENT for an
/// input the machine does not have by that name as a bool.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_scene_writer_set_row_input_bool(
    writer: *mut NuxSceneWriter,
    list: *const NuxSceneObject,
    key: NuxByteView,
    input: NuxStringView,
    value: bool,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let input = match with_utf8_view(input, str::to_owned) {
            Ok(input) => input,
            Err(status) => return status,
        };
        with_row(writer, list, key, out_changed, |scene, list, key| {
            scene.set_row_input_bool(list, key, &input, value)
        })
    })
}
