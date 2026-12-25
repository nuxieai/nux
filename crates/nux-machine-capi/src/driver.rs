//! A session's driver for one native page on the engine's player: the
//! engine's driver types mirrored on this side, the drivers handed out, and
//! the two callbacks the engine calls.
//!
//! The machine's library and the engine's library do not link each other.
//! The engine's driver table, round and report are declared here as
//! `#[repr(C)]` mirrors of the engine's (`nux_capi.generated.h`), and the
//! engine's `nux_scene_writer_*` functions reach this side as a table of
//! function pointers the host fills ([`NuxMachineSceneWriterCalls`]). A
//! test (`tests/driver.rs`) holds every mirror to the engine's size,
//! alignment and field offsets.
//!
//! A path through a row of a keyed list is the engine's path segments and,
//! beside them in path order, the row keys of the lists it passes
//! ([`NuxMachineSceneRowKey`], laid out in
//! [`nux_machine_session::engine_path`]): written on every object a write
//! names, and read from every report.
//!
//! A driver's context is not a pointer into memory: it is the driver's
//! number in the list of drivers handed out ([`DRIVERS`]), which names its
//! session by the session list's address and number and the native page it
//! stands for, by the presentation of the page's bottom entry. Once that
//! presentation has ended (its instance gone, its Journey ended or
//! replaced, the session ended by a fault or freed, or the driver
//! released) every round does nothing and succeeds, and `release` finds
//! nothing to free.
#![allow(unsafe_code)]

use core::ffi::c_void;
use core::panic::AssertUnwindSafe;
use primer_plan::compact_map::EncodedMap;
use std::panic::catch_unwind;
use std::sync::{Mutex, PoisonError};

use nux_scene_driver::{Operation, Segment};
use primer_plan::property::Written;

use nux_machine_session::engine_path::{NuxMachineBytes, NuxMachineScenePathSegment, NuxMachineSceneObject, NuxMachineSceneRowKey};
use nux_machine_session::{Presentation, Reported, ReportedScriptPayload, Status};

use crate::ffi::{NUX_MACHINE_NOT_A_SESSION, NuxMachineStr, with_driven};

/// The engine's `NUX_STATUS_OK`: a round that succeeded, and a writer call
/// that did.
pub const ENGINE_OK: u32 = 0;
/// The engine's `NUX_STATUS_RUNTIME_ERROR`: every round that fails returns
/// it, which fails the engine's step. Both values are the engine's
/// `NuxStatus` variants, so the engine reads only values it declares.
pub const ENGINE_RUNTIME_ERROR: u32 = 4;

/// The engine's twelve `nux_scene_writer_*` functions, which the host puts
/// here. Each takes the engine's `NuxSceneWriter *` as `writer` and returns
/// the engine's `NuxStatus`. The five row calls name the keyed list as the
/// object and the row by its key's bytes; `mount_row_from` also names the
/// artboard the row is made from, by its position among the file's, and
/// `set_row_input_number` the input of the row's machine, by its name, and
/// its value. `apply_commands` names the artboard instance a command
/// buffer goes to (local id 0 there) and the buffer, and writes its answer
/// to the outcome it is handed: the engine's whole refusal when it refuses
/// the batch. The driver reads only the status; a host that wants the
/// refusal puts a function here that calls the engine's and copies what it
/// needs from the outcome before the round's `drive` returns.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineSceneWriterCalls {
    pub set_number: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, f32, *mut bool) -> u32>,
    pub set_unsigned: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, u32, *mut bool) -> u32>,
    pub set_bool: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, bool, *mut bool) -> u32>,
    pub set_color: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, u32, *mut bool) -> u32>,
    pub set_text: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, NuxMachineStr, *mut bool) -> u32>,
    pub reset: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, *mut bool) -> u32>,
    pub mount_row: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, *mut bool) -> u32>,
    pub remove_row: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, *mut bool) -> u32>,
    pub move_row: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, usize, *mut bool) -> u32>,
    pub mount_row_from: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, u32, *mut bool) -> u32>,
    pub set_row_input_number: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, NuxMachineStr, f32, *mut bool) -> u32>,
    pub apply_commands: Option<unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, *const u8, usize, *mut NuxMachineSceneCommandOutcome) -> u32>,
}

/// The engine's `NuxSceneCommandObject`: an object a batch's receipt names,
/// by its kind (loaded or made by command) and its table index or id.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NuxMachineSceneCommandObject {
    pub kind: u32,
    pub reserved: u32,
    pub value: u64,
}

/// The engine's `NuxSceneCommandOutcome`: what `apply_commands` answered,
/// the receipt of a batch that applied or the refusal of one that did not
/// (its kind, its code, the command or byte it names, and its words). Its
/// views point into memory the engine's writer owns until the round's
/// `drive` returns.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineSceneCommandOutcome {
    pub struct_size: u32,
    pub refusal: u32,
    pub problem: u32,
    pub has_command_index: bool,
    pub command_index: usize,
    pub has_byte_offset: bool,
    pub byte_offset: usize,
    pub reason: NuxMachineStr,
    pub revision: u64,
    pub rebuilt: bool,
    pub created: *const u64,
    pub created_count: usize,
    pub dropped: *const NuxMachineSceneCommandObject,
    pub dropped_count: usize,
    pub moved: *const NuxMachineSceneCommandObject,
    pub moved_count: usize,
    pub played: *const u64,
    pub played_count: usize,
    pub ended: *const u64,
    pub ended_count: usize,
}

impl NuxMachineSceneCommandOutcome {
    /// An outcome for the engine to write, its size set.
    pub fn empty() -> NuxMachineSceneCommandOutcome {
        NuxMachineSceneCommandOutcome {
            struct_size: u32::try_from(size_of::<NuxMachineSceneCommandOutcome>()).unwrap_or(u32::MAX),
            refusal: 0,
            problem: 0,
            has_command_index: false,
            command_index: 0,
            has_byte_offset: false,
            byte_offset: 0,
            reason: NuxMachineStr { ptr: core::ptr::null(), len: 0 },
            revision: 0,
            rebuilt: false,
            created: core::ptr::null(),
            created_count: 0,
            dropped: core::ptr::null(),
            dropped_count: 0,
            moved: core::ptr::null(),
            moved_count: 0,
            played: core::ptr::null(),
            played_count: 0,
            ended: core::ptr::null(),
            ended_count: 0,
        }
    }
}

/// The engine's `NuxPlayerDriver`: what a host passes to
/// `nux_player_driver_set`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachinePlayerDriver {
    pub struct_size: u32,
    pub context: *mut c_void,
    pub drive: Option<unsafe extern "C" fn(*mut c_void, *const NuxPlayerDriverRound, *mut c_void) -> u32>,
    pub release: Option<unsafe extern "C" fn(*mut c_void)>,
}

/// The engine's `NuxPlayerDriverRound`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxPlayerDriverRound {
    pub struct_size: u32,
    pub index: usize,
    pub reports: *const NuxPlayerDriverReport,
    pub report_count: usize,
    pub report_stride: usize,
}

/// The engine's `TYPE_SCENE3D_EVENT_SLOT` core type key for outbound `<scene3d>` script events.
const TYPE_SCENE3D_EVENT_SLOT: u32 = 63101;
/// The engine's `TYPE_SCROLL_CONSTRAINT` core type key for snapped `<scroll>` index reports.
const TYPE_SCROLL_CONSTRAINT: u32 = 521;
/// Engine `NUX_PLAYER_EVENT_PROPERTY_KIND_*` discriminants.
const EVENT_PROPERTY_KIND_NUMBER: u32 = 0;
const EVENT_PROPERTY_KIND_BOOL: u32 = 1;
const EVENT_PROPERTY_KIND_STRING: u32 = 2;

/// The engine's `NuxPlayerEventPropertyView`, mirrored for reading typed
/// `<scene3d>` script event payloads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxPlayerEventPropertyView {
    pub struct_size: u32,
    pub kind: u32,
    pub name: NuxMachineStr,
    pub number_value: f32,
    pub bool_value: bool,
    pub string_value: NuxMachineBytes,
    pub color_value: u32,
    pub integer_value: u64,
}

/// The engine's `NuxPlayerDriverReport`. The views this side does not read
/// (list rows) are untyped pointers: only their place in the record matters here.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxPlayerDriverReport {
    pub struct_size: u32,
    pub event_local_index: usize,
    pub event_core_type: u32,
    pub name: NuxMachineStr,
    pub url: NuxMachineStr,
    pub target: NuxMachineStr,
    pub seconds_delay: f32,
    pub has_source_artboard_global_id: bool,
    pub source_artboard_global_id: u32,
    pub has_listener_target: bool,
    pub listener_target_local_id: usize,
    pub path: *const NuxMachineScenePathSegment,
    pub path_len: usize,
    pub list_items: *const c_void,
    pub list_item_count: usize,
    pub properties: *const c_void,
    pub property_count: usize,
    pub property_stride: usize,
    pub row_keys: *const NuxMachineSceneRowKey,
    pub row_key_count: usize,
    /// Whether the report comes from a text field, which carries its text.
    pub has_field_text: bool,
    pub field_text: NuxMachineStr,
    /// Whether this report is a command-played one-shot motion reaching its
    /// end (`Play`), rather than a scene event.
    pub has_motion_ended: bool,
    /// The `CommandId` given to `Play` for the one-shot motion that reached
    /// its end, valid when `has_motion_ended` is true (`0` otherwise).
    pub motion_ended: u64,
    /// Whether this report targets a command-created object (such as `<scene3d>`).
    pub has_created_target: bool,
    /// The command-created object id when `has_created_target` is true (`0` otherwise).
    pub created_target_id: u64,
}

/// The writer calls, each checked present when the driver was handed out.
#[derive(Clone, Copy)]
struct Calls {
    set_number: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, f32, *mut bool) -> u32,
    set_unsigned: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, u32, *mut bool) -> u32,
    set_bool: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, bool, *mut bool) -> u32,
    set_color: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, u32, *mut bool) -> u32,
    set_text: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, u16, NuxMachineStr, *mut bool) -> u32,
    reset: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, *mut bool) -> u32,
    mount_row: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, *mut bool) -> u32,
    remove_row: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, *mut bool) -> u32,
    move_row: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, usize, *mut bool) -> u32,
    mount_row_from: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, u32, *mut bool) -> u32,
    set_row_input_number: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, NuxMachineBytes, NuxMachineStr, f32, *mut bool) -> u32,
    apply_commands: unsafe extern "C" fn(*mut c_void, *const NuxMachineSceneObject, *const u8, usize, *mut NuxMachineSceneCommandOutcome) -> u32,
}

impl Calls {
    /// The table's calls, or none when one is NULL.
    fn of(table: &NuxMachineSceneWriterCalls) -> Option<Calls> {
        Some(Calls {
            set_number: table.set_number?,
            set_unsigned: table.set_unsigned?,
            set_bool: table.set_bool?,
            set_color: table.set_color?,
            set_text: table.set_text?,
            reset: table.reset?,
            mount_row: table.mount_row?,
            remove_row: table.remove_row?,
            move_row: table.move_row?,
            mount_row_from: table.mount_row_from?,
            set_row_input_number: table.set_row_input_number?,
            apply_commands: table.apply_commands?,
        })
    }

    /// Apply `operation` through `writer`: whether the engine took it. The
    /// object's path is the engine's segments, with the key of each row it
    /// goes through beside them, in path order.
    fn apply(&self, writer: *mut c_void, operation: &Operation) -> bool {
        let (path, local_id, created_id, object_kind) = match operation {
            Operation::Set { path, local_id, .. }
            | Operation::Reset { path, local_id }
            | Operation::Mount { path, local_id, .. }
            | Operation::Remove { path, local_id, .. }
            | Operation::Move { path, local_id, .. }
            | Operation::MountFrom { path, local_id, .. }
            | Operation::RowInputNumber { path, local_id, .. } => (path, *local_id, 0u64, 0u32),
            // `NUX_SCENE_COMMAND_OBJECT_ID` (2): a command-created object by its id.
            Operation::SetCreated { path, id, .. } => (path, 0, *id, 2u32),
            // A batch goes to the artboard instance itself.
            Operation::Commands { path, .. } => (path, 0, 0u64, 0u32),
        };
        let Ok(local_id) = usize::try_from(local_id) else {
            return false;
        };
        let Some(segments) = path.iter().map(NuxMachineScenePathSegment::of).collect::<Option<Vec<_>>>() else {
            return false;
        };
        let rows: Vec<NuxMachineSceneRowKey> = path
            .iter()
            .zip(&segments)
            .filter_map(|(segment, at)| {
                let key = segment.key.as_deref()?;
                Some(NuxMachineSceneRowKey { artboard_global_id: at.artboard_global_id, host_local_id: at.local_id, key: NuxMachineBytes::of(key) })
            })
            .collect();
        let object = NuxMachineSceneObject {
            struct_size: u32::try_from(size_of::<NuxMachineSceneObject>()).unwrap_or(u32::MAX),
            local_id,
            path: if segments.is_empty() { core::ptr::null() } else { segments.as_ptr() },
            path_len: segments.len(),
            row_keys: if rows.is_empty() { core::ptr::null() } else { rows.as_ptr() },
            row_key_count: rows.len(),
            created_id,
            object_kind,
        };
        let changed = core::ptr::null_mut();
        // SAFETY: the host put the engine's writer functions in the table,
        // `writer` is the engine's writer for the round this runs in, and
        // `object`, its path, its row keys and any text or key live for the
        // call.
        let status = unsafe {
            match operation {
                Operation::Reset { .. } => (self.reset)(writer, &object, changed),
                Operation::Mount { key, .. } => (self.mount_row)(writer, &object, NuxMachineBytes::of(key), changed),
                Operation::Remove { key, .. } => (self.remove_row)(writer, &object, NuxMachineBytes::of(key), changed),
                Operation::Move { key, place, .. } => {
                    let Ok(place) = usize::try_from(*place) else {
                        return false;
                    };
                    (self.move_row)(writer, &object, NuxMachineBytes::of(key), place, changed)
                }
                Operation::MountFrom { key, artboard, .. } => (self.mount_row_from)(writer, &object, NuxMachineBytes::of(key), *artboard, changed),
                Operation::RowInputNumber { key, input, value, .. } => {
                    (self.set_row_input_number)(writer, &object, NuxMachineBytes::of(key), NuxMachineStr::of(input), *value, changed)
                }
                Operation::Commands { buffer, .. } => {
                    let mut outcome = NuxMachineSceneCommandOutcome::empty();
                    (self.apply_commands)(writer, &object, buffer.as_ptr(), buffer.len(), &mut outcome)
                }
                Operation::Set { property, value, .. } | Operation::SetCreated { property, value, .. } => match value {
                    Written::Number(value) => (self.set_number)(writer, &object, *property, *value, changed),
                    Written::Unsigned(value) => (self.set_unsigned)(writer, &object, *property, *value, changed),
                    Written::Bool(value) => (self.set_bool)(writer, &object, *property, *value, changed),
                    Written::Color(value) => (self.set_color)(writer, &object, *property, *value, changed),
                    Written::Text(value) => (self.set_text)(writer, &object, *property, NuxMachineStr::of(value), changed),
                },
            }
        };
        status == ENGINE_OK
    }
}

/// One driver handed out: its session, by the session list's address and
/// number, the native page it stands for, by its bottom entry's
/// presentation, and the writer calls. A round compares nothing else: the
/// session list says whether the session is the same one, and the session
/// whether the presentation has ended.
#[derive(Clone, Copy)]
pub(crate) struct Driving {
    pub(crate) session: usize,
    pub(crate) number: u64,
    presentation: Presentation,
    calls: Calls,
}

/// Every driver handed out and not yet released or forgotten with its
/// session, by number, and the next number. Numbers start at 1, so no
/// context is NULL, and are never reused.
static DRIVERS: Mutex<(usize, EncodedMap<usize, Driving>)> = Mutex::new((1, EncodedMap::new()));

fn drivers() -> std::sync::MutexGuard<'static, (usize, EncodedMap<usize, Driving>)> {
    DRIVERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hand out a driver for the native page whose bottom entry is
/// `presentation`, of the session at `session` with `number`, its writes
/// going through `table`: the engine's driver table, or none when a writer
/// call is NULL.
pub(crate) fn hand_out(
    session: usize,
    number: u64,
    presentation: Presentation,
    table: &NuxMachineSceneWriterCalls,
) -> Option<NuxMachinePlayerDriver> {
    let calls = Calls::of(table)?;
    let mut list = drivers();
    let id = list.0;
    list.0 = id.checked_add(1)?;
    list.1.insert(id, Driving { session, number, presentation, calls });
    Some(NuxMachinePlayerDriver {
        struct_size: u32::try_from(size_of::<NuxMachinePlayerDriver>()).unwrap_or(u32::MAX),
        context: core::ptr::without_provenance_mut(id),
        drive: Some(drive),
        release: Some(release),
    })
}

/// The driver whose context is `context`, if it is still handed out. Only
/// [`with_driven`] asks, holding the session list's lock.
pub(crate) fn registered(context: usize) -> Option<Driving> {
    drivers().1.get(&context).copied()
}

/// Forget every driver of the session at `session` with `number`, which
/// is being freed. The caller holds the session list's lock.
pub(crate) fn forget(session: usize, number: u64) {
    drivers().1.retain(|_, driving| driving.session != session || driving.number != number);
}

/// Catch a panic in a callback: it returns `fallback`.
fn callback_guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// The reports of `round`, or none when the round's views are not the
/// engine's.
///
/// # Safety
/// `round` must be NULL or the engine's round for this call.
unsafe fn reports<'a>(round: *const NuxPlayerDriverRound) -> Option<(usize, Vec<Reported<'a>>)> {
    // SAFETY: the engine hands a round valid for the call, or NULL.
    let round = unsafe { round.as_ref() }?;
    if usize::try_from(round.struct_size).ok()? < size_of::<NuxPlayerDriverRound>() {
        return None;
    }
    if round.report_count == 0 {
        return Some((round.index, Vec::new()));
    }
    if round.reports.is_null() || round.report_stride < size_of::<NuxPlayerDriverReport>() {
        return None;
    }
    let mut heard = Vec::with_capacity(round.report_count);
    for at in 0..round.report_count {
        let offset = at.checked_mul(round.report_stride)?;
        // SAFETY: the engine lays out `report_count` reports
        // `report_stride` bytes apart, each valid for the call.
        let report = unsafe { &*round.reports.cast::<u8>().add(offset).cast::<NuxPlayerDriverReport>() };
        if usize::try_from(report.struct_size).ok()? < size_of::<NuxPlayerDriverReport>() {
            return None;
        }
        let event = if report.name.ptr.is_null() {
            None
        } else {
            // SAFETY: the engine's name view is valid for the call.
            let bytes = unsafe { core::slice::from_raw_parts(report.name.ptr, report.name.len) };
            core::str::from_utf8(bytes).ok()
        };
        let text = match (report.has_field_text, report.field_text.len) {
            (false, _) => None,
            (true, 0) => Some(""),
            (true, _) if report.field_text.ptr.is_null() => return None,
            (true, len) => {
                // SAFETY: the engine's field text view holds `len` bytes,
                // valid for the call.
                let bytes = unsafe { core::slice::from_raw_parts(report.field_text.ptr, len) };
                // The engine's text is UTF-8: anything else is not its view.
                Some(core::str::from_utf8(bytes).ok()?)
            }
        };
        let mut path: Vec<Segment> = match report.path_len {
            0 => Vec::new(),
            _ if report.path.is_null() => return None,
            // SAFETY: the engine's path view holds `path_len` segments,
            // valid for the call.
            len => unsafe { core::slice::from_raw_parts(report.path, len) }.iter().map(NuxMachineScenePathSegment::read).collect(),
        };
        // SAFETY: the engine's row key view holds `row_key_count` keys,
        // each with its bytes, valid for the call.
        unsafe { keyed(&mut path, report.row_keys, report.row_key_count) }?;
        let script_event = if report.event_core_type == TYPE_SCENE3D_EVENT_SLOT {
            Some(unsafe { read_script_payload(report) }?)
        } else {
            None
        };
        let scroll_snap = if report.event_core_type == TYPE_SCROLL_CONSTRAINT {
            Some(unsafe { read_scroll_snap_index(report) }?)
        } else {
            None
        };
        heard.push(Reported {
            listener_target: report.has_listener_target.then_some(report.listener_target_local_id),
            created_id: report.has_created_target.then_some(report.created_target_id),
            event,
            path,
            text,
            script_event,
            scroll_snap,
        });
    }
    Some((round.index, heard))
}

/// Reads the optional `"payload"` property carried on an outbound `<scene3d>`
/// script event report (`event_core_type == 63101`).
///
/// # Safety
/// `report` must be a valid engine `NuxPlayerDriverReport` for the current round.
unsafe fn read_script_payload<'a>(report: &NuxPlayerDriverReport) -> Option<ReportedScriptPayload<'a>> {
    if report.property_count == 0 {
        return Some(ReportedScriptPayload::None);
    }
    if report.properties.is_null() || report.property_stride < size_of::<NuxPlayerEventPropertyView>() {
        return None;
    }
    for idx in 0..report.property_count {
        let offset = idx.checked_mul(report.property_stride)?;
        // SAFETY: the engine lays out `property_count` property views `property_stride` bytes apart.
        let prop = unsafe {
            &*report.properties.cast::<u8>().add(offset).cast::<NuxPlayerEventPropertyView>()
        };
        if usize::try_from(prop.struct_size).ok()? < size_of::<NuxPlayerEventPropertyView>() {
            return None;
        }
        let prop_name = if prop.name.ptr.is_null() {
            ""
        } else {
            // SAFETY: the engine's property name view is valid for the call.
            let bytes = unsafe { core::slice::from_raw_parts(prop.name.ptr, prop.name.len) };
            core::str::from_utf8(bytes).ok()?
        };
        if prop_name != "payload" {
            continue;
        }
        return match prop.kind {
            EVENT_PROPERTY_KIND_NUMBER => Some(ReportedScriptPayload::Number(f64::from(prop.number_value))),
            EVENT_PROPERTY_KIND_BOOL => Some(ReportedScriptPayload::Bool(prop.bool_value)),
            EVENT_PROPERTY_KIND_STRING => match prop.string_value.len {
                0 => Some(ReportedScriptPayload::Text("")),
                _ if prop.string_value.data.is_null() => None,
                len => {
                    // SAFETY: the engine's byte view holds `len` bytes, valid for the call.
                    let bytes = unsafe { core::slice::from_raw_parts(prop.string_value.data, len) };
                    Some(ReportedScriptPayload::Text(core::str::from_utf8(bytes).ok()?))
                }
            },
            _ => Some(ReportedScriptPayload::None),
        };
    }
    Some(ReportedScriptPayload::None)
}

/// Reads the 0-based `"index"` property carried on a snapped `<scroll>` report
/// (`event_core_type == 521`).
///
/// # Safety
/// `report` must be a valid engine `NuxPlayerDriverReport` for the current round.
unsafe fn read_scroll_snap_index(report: &NuxPlayerDriverReport) -> Option<u32> {
    if report.property_count == 0
        || report.properties.is_null()
        || report.property_stride < size_of::<NuxPlayerEventPropertyView>()
    {
        return None;
    }
    for idx in 0..report.property_count {
        let offset = idx.checked_mul(report.property_stride)?;
        // SAFETY: the engine lays out `property_count` property views `property_stride` bytes apart.
        let prop = unsafe {
            &*report.properties.cast::<u8>().add(offset).cast::<NuxPlayerEventPropertyView>()
        };
        if usize::try_from(prop.struct_size).ok()? < size_of::<NuxPlayerEventPropertyView>() {
            return None;
        }
        let prop_name = if prop.name.ptr.is_null() {
            ""
        } else {
            // SAFETY: the engine's property name view is valid for the call.
            let bytes = unsafe { core::slice::from_raw_parts(prop.name.ptr, prop.name.len) };
            core::str::from_utf8(bytes).ok()?
        };
        if prop_name != "index" || prop.kind != EVENT_PROPERTY_KIND_NUMBER {
            continue;
        }
        if prop.integer_value > 0 && prop.integer_value <= u64::from(u32::MAX) {
            return u32::try_from(prop.integer_value).ok();
        }
        if prop.number_value.is_finite() && prop.number_value >= 0.0 {
            return Some(prop.number_value.round().min(u32::MAX as f32) as u32);
        }
        return None;
    }
    None
}

/// The object a host hands back by its path and row keys, as the session
/// reads a report's: the path, each row key on its segment, and the
/// object's local id. None when its size is smaller than this struct or
/// its views do not hold what they say.
///
/// # Safety
/// A non-NULL `object` must be readable for the size it starts with, its
/// path for `path_len` segments and its row keys for `row_key_count` keys,
/// each with its bytes. Only that size is read before it is checked.
pub(crate) unsafe fn read_object(object: *const NuxMachineSceneObject) -> Option<(Vec<Segment>, usize)> {
    if object.is_null() {
        return None;
    }
    // SAFETY: non-NULL; such a struct starts with its size, readable.
    let size = unsafe { object.cast::<u32>().read() };
    if usize::try_from(size).ok()? < size_of::<NuxMachineSceneObject>() {
        return None;
    }
    // SAFETY: the caller's promise, and readable for this struct's size.
    let object = unsafe { object.as_ref() }?;
    let mut path: Vec<Segment> = match object.path_len {
        0 => Vec::new(),
        _ if object.path.is_null() => return None,
        // SAFETY: the caller's promise.
        len => unsafe { core::slice::from_raw_parts(object.path, len) }.iter().map(NuxMachineScenePathSegment::read).collect(),
    };
    // SAFETY: the caller's promise.
    unsafe { keyed(&mut path, object.row_keys, object.row_key_count) }?;
    Some((path, object.local_id))
}

/// Each of `count` row keys at `keys` beside `path`, in path order, on the
/// segment of its list's host, its bytes copied. None when a key names no
/// segment left of the path or its view is not the engine's: the round's
/// views are not then the engine's.
///
/// # Safety
/// `keys` must be the engine's row key view of `count` keys for the call.
unsafe fn keyed(path: &mut [Segment], keys: *const NuxMachineSceneRowKey, count: usize) -> Option<()> {
    if count == 0 {
        return Some(());
    }
    if keys.is_null() || count > path.len() {
        return None;
    }
    // SAFETY: as the caller says.
    let keys = unsafe { core::slice::from_raw_parts(keys, count) };
    let mut segments = path.iter_mut();
    for key in keys {
        let host = u32::try_from(key.host_local_id).ok()?;
        let segment = segments.find(|segment| segment.artboard == key.artboard_global_id && segment.host == host)?;
        let bytes = match key.key.len {
            0 => &[][..],
            _ if key.key.data.is_null() => return None,
            // SAFETY: the engine's byte view holds `len` bytes for the call.
            len => unsafe { core::slice::from_raw_parts(key.key.data, len) },
        };
        segment.key = Some(bytes.to_vec());
    }
    Some(())
}

/// The engine's `drive`: one round of the driver whose number is
/// `context`, its writes through the engine's `writer`.
///
/// # Safety
/// The engine calls it with the context it was handed, the round and the
/// writer of this call.
unsafe extern "C" fn drive(context: *mut c_void, round: *const NuxPlayerDriverRound, writer: *mut c_void) -> u32 {
    callback_guard(ENGINE_RUNTIME_ERROR, || {
        // SAFETY: the engine's round for this call.
        let Some((index, heard)) = (unsafe { reports(round) }) else {
            return ENGINE_RUNTIME_ERROR;
        };
        let done = with_driven(context.addr(), |session, driving| {
            let mut apply = |operation: &Operation| driving.calls.apply(writer, operation);
            session.round(driving.presentation, index == 0, &heard, &mut apply)
        });
        match done {
            Ok(Ok(())) | Ok(Err(Status::ServerUnavailable)) => ENGINE_OK,
            // The driver was released, or its session freed: its
            // presentation has ended, and there is nothing to do.
            Err(NUX_MACHINE_NOT_A_SESSION) => ENGINE_OK,
            Ok(Err(_)) | Err(_) => ENGINE_RUNTIME_ERROR,
        }
    })
}

/// The engine's `release`: the driver whose number is `context` is
/// forgotten, if its session has not forgotten it already. It never
/// reaches the session. A round already in its session when another
/// thread releases the driver finishes on that session, which stays live
/// until the round leaves it; every later round finds nothing.
///
/// # Safety
/// The engine calls it once, with the context it was handed.
unsafe extern "C" fn release(context: *mut c_void) {
    callback_guard((), || {
        drivers().1.remove(&context.addr());
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use std::cell::RefCell;

    use super::*;

    thread_local! {
        /// What each `apply_commands` call was handed: the object's local
        /// id and path length, the buffer, and the outcome's size.
        static HANDED: RefCell<Vec<(usize, usize, Vec<u8>, u32)>> = const { RefCell::new(Vec::new()) };
        /// What the next `apply_commands` call answers.
        static ANSWER: RefCell<u32> = const { RefCell::new(ENGINE_OK) };
    }

    unsafe extern "C" fn number(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: f32, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn unsigned(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: u32, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn boolean(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: bool, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn text(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: NuxMachineStr, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn reset(_: *mut c_void, _: *const NuxMachineSceneObject, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn row(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn move_row(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: usize, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn row_from(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: u32, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    unsafe extern "C" fn row_input(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: NuxMachineStr, _: f32, _: *mut bool) -> u32 {
        ENGINE_OK
    }
    /// Logs what it is handed and answers [`ANSWER`].
    unsafe extern "C" fn commands(_: *mut c_void, object: *const NuxMachineSceneObject, buffer: *const u8, len: usize, outcome: *mut NuxMachineSceneCommandOutcome) -> u32 {
        // SAFETY: the session hands a live object, buffer and outcome for
        // the call.
        let (object, bytes, outcome) = unsafe { (&*object, core::slice::from_raw_parts(buffer, len), &*outcome) };
        HANDED.with(|handed| handed.borrow_mut().push((object.local_id, object.path_len, bytes.to_vec(), outcome.struct_size)));
        ANSWER.with(|answer| *answer.borrow())
    }

    fn calls() -> Calls {
        Calls::of(&NuxMachineSceneWriterCalls {
            set_number: Some(number),
            set_unsigned: Some(unsigned),
            set_bool: Some(boolean),
            set_color: Some(unsigned),
            set_text: Some(text),
            reset: Some(reset),
            mount_row: Some(row),
            remove_row: Some(row),
            move_row: Some(move_row),
            mount_row_from: Some(row_from),
            set_row_input_number: Some(row_input),
            apply_commands: Some(commands),
        })
        .expect("every call")
    }

    #[test]
    fn a_batch_goes_whole_to_the_artboard_instance_and_a_refusal_fails_the_write() {
        let calls = calls();
        let path = vec![Segment { artboard: 3, host: 7, key: None }, Segment { artboard: 4, host: 2, key: Some(vec![9]) }];
        let batch = Operation::Commands { path, buffer: vec![1, 2, 3, 4, 5] };
        assert!(calls.apply(core::ptr::null_mut(), &batch), "a batch the engine takes");
        ANSWER.with(|answer| *answer.borrow_mut() = ENGINE_RUNTIME_ERROR);
        assert!(!calls.apply(core::ptr::null_mut(), &batch), "a batch the engine refuses");
        let size = u32::try_from(size_of::<NuxMachineSceneCommandOutcome>()).unwrap();
        let handed = HANDED.with(|handed| handed.borrow().clone());
        assert_eq!(handed, vec![(0, 2, vec![1, 2, 3, 4, 5], size); 2]);
    }
}
