//! The C interface: every exported `extern "C"` function of the crate, the
//! constants and the session types `include/nux_machine.h` declares, the
//! session list and the guard each function opens with. The driver's types
//! and the two callbacks the engine calls are in [`crate::driver`]; these
//! two are the only modules with `unsafe`.
//!
//! Every function's body is one call to [`ffi_guard`], which catches a
//! panic and returns `NUX_MACHINE_PANICKED`. A function on a session then
//! enters it through the session list ([`enter`]): a NULL pointer, a pointer
//! the list does not hold, a session in use by another call, and a session
//! a panic poisoned are each answered with a status before the pointer is
//! read. A function that delivers something to the machine enters it
//! through [`delivering`], which clears the last call's rows before the
//! function reads any other argument.
#![allow(unsafe_code)]

use core::panic::AssertUnwindSafe;
use primer_plan::compact_map::EncodedMap;
use std::panic::catch_unwind;
use std::sync::{Mutex, PoisonError};
use std::thread;

use core::ffi::c_void;

use nux_machine::{CallId, Ending, Environment, FailureCode, Gesture, Id, Moment, NoteKind, RecordId};
use primer_plan::{Detent, EntrySurface, Number, Place, Presentation};
use primer_plan::SceneAsset;
use nux_scene_driver::{Half, Phase, PressTarget, SceneTarget, SwipeDirection, SwipeTarget};

use nux_machine::Declined;
use nux_machine_session::engine_path::NuxMachineSceneObject;
use nux_machine_session::world::Clock;
use nux_machine_session::{
    self as session, Argument, ArgumentValue, AskedAbout, Control, Delivery, Given, HostFault, OpenedPlan, Reason, ResourceValueKind, Restore, Row, Session, SlotValue, Status, SwipeDoes, SwipeDown, WebReturnMode,
};

use crate::driver::{self, NuxMachinePlayerDriver, NuxMachineSceneWriterCalls};

// Statuses.
pub const NUX_MACHINE_OK: u32 = 0;
pub const NUX_MACHINE_NULL_ARGUMENT: u32 = 1;
pub const NUX_MACHINE_NOT_A_SESSION: u32 = 2;
pub const NUX_MACHINE_BUSY: u32 = 3;
pub const NUX_MACHINE_PANICKED: u32 = 4;
pub const NUX_MACHINE_NOT_UTF8: u32 = 5;
pub const NUX_MACHINE_REFUSED: u32 = 6;
pub const NUX_MACHINE_DECLINED: u32 = 7;
pub const NUX_MACHINE_ENDED: u32 = 8;
pub const NUX_MACHINE_FAULTED: u32 = 9;
pub const NUX_MACHINE_NO_RECORD: u32 = 10;
pub const NUX_MACHINE_UNKNOWN_EVENT: u32 = 11;
pub const NUX_MACHINE_UNKNOWN_INSTANCE: u32 = 12;
pub const NUX_MACHINE_UNKNOWN_CALL: u32 = 15;
pub const NUX_MACHINE_UNKNOWN_SLOT: u32 = 18;
pub const NUX_MACHINE_VALUE_NOT_CARRIED: u32 = 19;
pub const NUX_MACHINE_OUT_OF_RANGE: u32 = 20;
pub const NUX_MACHINE_WRONG_KIND: u32 = 21;
pub const NUX_MACHINE_NO_ARTBOARD: u32 = 24;
pub const NUX_MACHINE_REPLY_DOES_NOT_FIT: u32 = 25;
pub const NUX_MACHINE_ENVIRONMENT_DOES_NOT_FIT: u32 = 26;
pub const NUX_MACHINE_PLACE_DOES_NOT_FIT: u32 = 27;
pub const NUX_MACHINE_HOST_FAULT_DOES_NOT_FIT: u32 = 29;
pub const NUX_MACHINE_CONTROL_DOES_NOT_FIT: u32 = 30;
pub const NUX_MACHINE_NOT_AN_ISLAND: u32 = 31;
pub const NUX_MACHINE_ISLAND_DOES_NOT_FIT: u32 = 32;
pub const NUX_MACHINE_IN_A_PAGE: u32 = 33;
pub const NUX_MACHINE_ROW_STEP_DOES_NOT_FIT: u32 = 34;
pub const NUX_MACHINE_CLOCK_DOES_NOT_FIT: u32 = 35;
pub const NUX_MACHINE_BYTES_REFUSED: u32 = 36;
pub const NUX_MACHINE_NOT_NEW: u32 = 38;
pub const NUX_MACHINE_DISK_REFUSED: u32 = 39;
pub const NUX_MACHINE_SIGNATURE_INVALID: u32 = 40;
pub const NUX_MACHINE_KEY_INVALID: u32 = 41;
pub const NUX_MACHINE_SERVER_UNAVAILABLE: u32 = 42;
pub const NUX_MACHINE_UNKNOWN_RESOURCE: u32 = 43;
pub const NUX_MACHINE_RESOURCE_DOES_NOT_FIT: u32 = 44;
pub const NUX_MACHINE_NOT_A_PLAN: u32 = 45;

// What the server answered about a send by its name, as the session took
// it (`nux_machine_asked`).
pub const NUX_MACHINE_ASKED_REPLIED: u32 = 0;
pub const NUX_MACHINE_ASKED_WAITS: u32 = 1;
pub const NUX_MACHINE_ASKED_OFFLINE: u32 = 2;

// A row's phase in a step inside its native page
// (`nux_machine_scene_row_phase`).
pub const NUX_MACHINE_PHASE_IDLE: u32 = 0;
pub const NUX_MACHINE_PHASE_ENTERING: u32 = 1;
pub const NUX_MACHINE_PHASE_EXITING: u32 = 2;

// The half of a row's step its machine said had ended
// (`nux_machine_scene_row_half`); 0 when none has.
pub const NUX_MACHINE_HALF_ENTERED: u32 = 1;
pub const NUX_MACHINE_HALF_EXITED: u32 = 2;

// The step a row plays inside its native page
// (`nux_machine_scene_row_step`).
pub const NUX_MACHINE_ROW_STEP_CUT: u32 = 0;
pub const NUX_MACHINE_ROW_STEP_FADE: u32 = 1;
pub const NUX_MACHINE_ROW_STEP_MOVE: u32 = 2;

// A person's act in the platform's field over an island
// (`nux_machine_control`).
pub const NUX_MACHINE_ISLAND_CONTROL_INPUT: u8 = 0;
pub const NUX_MACHINE_ISLAND_CONTROL_BUTTON: u8 = 1;
pub const NUX_MACHINE_ISLAND_CONTROL_TOGGLE: u8 = 2;
pub const NUX_MACHINE_ISLAND_CONTROL_SLIDER: u8 = 3;
pub const NUX_MACHINE_ISLAND_CONTROL_SELECT: u8 = 4;

pub const NUX_MACHINE_CONTROL_CHANGE: u32 = 1;
pub const NUX_MACHINE_CONTROL_SUBMIT: u32 = 2;
pub const NUX_MACHINE_CONTROL_PRESS: u32 = 3;
pub const NUX_MACHINE_CONTROL_TOGGLE: u32 = 4;
pub const NUX_MACHINE_CONTROL_SLIDE: u32 = 5;
pub const NUX_MACHINE_CONTROL_SELECT: u32 = 6;
pub const NUX_MACHINE_CONTROL_BLUR: u32 = 7;

// A committed swipe direction from the engine's `nux_player_step_result_swipe`
// (`nux_machine_scene_swipe`), matching `NUX_PLAYER_SWIPE_DIRECTION_*`.
pub const NUX_MACHINE_SCENE_SWIPE_RIGHT: u32 = 0;
pub const NUX_MACHINE_SCENE_SWIPE_LEFT: u32 = 1;
pub const NUX_MACHINE_SCENE_SWIPE_DOWN: u32 = 2;
pub const NUX_MACHINE_SCENE_SWIPE_UP: u32 = 3;

// Playback events reported by a host for a `video` (`nux_machine_scene_video_event`).
pub const NUX_MACHINE_VIDEO_EVENT_ENDED: u32 = 0;
pub const NUX_MACHINE_VIDEO_EVENT_PAUSE: u32 = 1;
pub const NUX_MACHINE_VIDEO_EVENT_PLAYING: u32 = 2;
pub const NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE: u32 = 3;
pub const NUX_MACHINE_VIDEO_EVENT_DURATIONCHANGE: u32 = 4;

// Bitmask flags returned by `nux_machine_video_events_armed`.
pub const NUX_MACHINE_VIDEO_ARMED_ENDED: u32 = 1;
pub const NUX_MACHINE_VIDEO_ARMED_PAUSE: u32 = 2;
pub const NUX_MACHINE_VIDEO_ARMED_PLAYING: u32 = 4;
pub const NUX_MACHINE_VIDEO_ARMED_TIMEUPDATE: u32 = 8;
pub const NUX_MACHINE_VIDEO_ARMED_DURATIONCHANGE: u32 = 16;

// Why the last start was declined (`nux_machine_declined_reason`). Below
// NUX_MACHINE_DECLINED_WRONG nothing is wrong; at or above it the author's
// file, the host's call or the counts are. [`declined_number`] gives each.
pub const NUX_MACHINE_DECLINED_NOT_ITS_TRIGGER: u32 = 1;
pub const NUX_MACHINE_DECLINED_OTHER_SIDE: u32 = 2;
pub const NUX_MACHINE_DECLINED_IF: u32 = 3;
pub const NUX_MACHINE_DECLINED_ONCE: u32 = 4;
pub const NUX_MACHINE_DECLINED_TOO_SOON: u32 = 5;
pub const NUX_MACHINE_DECLINED_OPEN: u32 = 6;
pub const NUX_MACHINE_DECLINED_NOT_HERE: u32 = 7;
pub const NUX_MACHINE_DECLINED_NOT_CLEAR: u32 = 8;
pub const NUX_MACHINE_DECLINED_REST: u32 = 9;
pub const NUX_MACHINE_DECLINED_UNSTARTED: u32 = 10;
pub const NUX_MACHINE_DECLINED_WRONG: u32 = 64;
pub const NUX_MACHINE_DECLINED_FIELDS: u32 = 64;
pub const NUX_MACHINE_DECLINED_IF_TRIPS: u32 = 65;
pub const NUX_MACHINE_DECLINED_COUNTS: u32 = 66;
pub const NUX_MACHINE_DECLINED_UNMADE: u32 = 67;
pub const NUX_MACHINE_DECLINED_KNOWN: u32 = 68;
pub const NUX_MACHINE_DECLINED_FULL: u32 = 69;

/// A reason's number, the header's `NUX_MACHINE_DECLINED_*`: the one place
/// a reason is given its number, so a reason `begin` gains does not compile
/// until it has one. Its group is the session's ([`Reason::wrong`]): a wrong
/// reason's number is at or above `NUX_MACHINE_DECLINED_WRONG`, a quiet
/// one's below it.
pub const fn declined_number(reason: Reason) -> u32 {
    match reason {
        Reason::Begin(why) => match why {
            Declined::NotItsTrigger => NUX_MACHINE_DECLINED_NOT_ITS_TRIGGER,
            Declined::OtherSide => NUX_MACHINE_DECLINED_OTHER_SIDE,
            Declined::If => NUX_MACHINE_DECLINED_IF,
            Declined::Once => NUX_MACHINE_DECLINED_ONCE,
            Declined::TooSoon => NUX_MACHINE_DECLINED_TOO_SOON,
            Declined::Open => NUX_MACHINE_DECLINED_OPEN,
            Declined::NotHere => NUX_MACHINE_DECLINED_NOT_HERE,
            Declined::NotClear => NUX_MACHINE_DECLINED_NOT_CLEAR,
            Declined::Rest => NUX_MACHINE_DECLINED_REST,
            Declined::Fields => NUX_MACHINE_DECLINED_FIELDS,
            Declined::IfTrips => NUX_MACHINE_DECLINED_IF_TRIPS,
            Declined::Counts => NUX_MACHINE_DECLINED_COUNTS,
            Declined::Unmade => NUX_MACHINE_DECLINED_UNMADE,
            Declined::Known => NUX_MACHINE_DECLINED_KNOWN,
            Declined::Full => NUX_MACHINE_DECLINED_FULL,
        },
        Reason::Unstarted => NUX_MACHINE_DECLINED_UNSTARTED,
    }
}

// Kinds of standalone `Said` payload returned by `nux_machine_report_said`
// (matching `nux_conversation::bytes::encode_said` variant tags).
pub const NUX_MACHINE_SAID_WORD: u32 = 1;
pub const NUX_MACHINE_SAID_TOLD: u32 = 2;
pub const NUX_MACHINE_SAID_START: u32 = 3;
pub const NUX_MACHINE_SAID_OPENED: u32 = 4;
pub const NUX_MACHINE_SAID_SAVED: u32 = 5;
pub const NUX_MACHINE_SAID_NOTE: u32 = 6;
pub const NUX_MACHINE_SAID_SEND: u32 = 7;
pub const NUX_MACHINE_SAID_ENDING: u32 = 8;

// Row kinds.
pub const NUX_MACHINE_ROW_PRESENT: u32 = 1;
pub const NUX_MACHINE_ROW_POP: u32 = 2;
pub const NUX_MACHINE_ROW_DISMISS: u32 = 3;
pub const NUX_MACHINE_ROW_CALL: u32 = 5;
pub const NUX_MACHINE_ROW_WAKE_AT: u32 = 6;
pub const NUX_MACHINE_ROW_END: u32 = 7;
pub const NUX_MACHINE_ROW_NOTE: u32 = 8;
pub const NUX_MACHINE_ROW_HAND_OVER: u32 = 9;
pub const NUX_MACHINE_ROW_SAVE: u32 = 10;
pub const NUX_MACHINE_ROW_OPEN_WEB_SURFACE: u32 = 11;
pub const NUX_MACHINE_ROW_HAPTIC: u32 = 12;

// Entry surfaces (`nux_machine_start_entry_surface`).
pub const NUX_MACHINE_ENTRY_SURFACE_CLIENT: u32 = 0;
pub const NUX_MACHINE_ENTRY_SURFACE_SERVER: u32 = 1;
pub const NUX_MACHINE_ENTRY_SURFACE_WEB: u32 = 2;

// Return navigation modes for `nux_machine_web_surface_resume`.
pub const NUX_MACHINE_WEB_RETURN_PUSH: u32 = 0;
pub const NUX_MACHINE_WEB_RETURN_REPLACE: u32 = 1;
pub const NUX_MACHINE_WEB_RETURN_GO: u32 = 2;

// Presentations.
pub const NUX_MACHINE_PRESENTATION_PUSH: u32 = 0;
pub const NUX_MACHINE_PRESENTATION_SHEET: u32 = 1;
pub const NUX_MACHINE_PRESENTATION_COVER: u32 = 2;
pub const NUX_MACHINE_PRESENTATION_FADE: u32 = 3;
pub const NUX_MACHINE_PRESENTATION_NONE: u32 = 4;
pub const NUX_MACHINE_PRESENTATION_CUSTOM: u32 = 5;

// Heights a sheet may rest at.
pub const NUX_MACHINE_DETENT_MEDIUM: u32 = 0;
pub const NUX_MACHINE_DETENT_LARGE: u32 = 1;
pub const NUX_MACHINE_DETENT_POINTS: u32 = 2;
pub const NUX_MACHINE_DETENT_PERCENT: u32 = 3;
pub const NUX_MACHINE_DETENT_FIT_CONTENT: u32 = 4;

// What a swipe down on a sheet does.
pub const NUX_MACHINE_SWIPE_UNSAID: u32 = 0;
pub const NUX_MACHINE_SWIPE_NONE: u32 = 1;
pub const NUX_MACHINE_SWIPE_CONTROL: u32 = 2;

// A swipe a host lets a person make on a presentation.
pub const NUX_MACHINE_GESTURE_DOWN: u32 = 0;
pub const NUX_MACHINE_GESTURE_BACK: u32 = 1;

// What a swipe does.
pub const NUX_MACHINE_SWIPE_STAYS: u32 = 0;
pub const NUX_MACHINE_SWIPE_PRESSES: u32 = 1;
pub const NUX_MACHINE_SWIPE_CLOSES: u32 = 2;
pub const NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE: u32 = 3;

// Where an extern runs.
pub const NUX_MACHINE_PLACE_CLIENT: u32 = 0;
pub const NUX_MACHINE_PLACE_SERVER: u32 = 1;

// Why a record ended.
pub const NUX_MACHINE_END_FINISHED: u32 = 0;
pub const NUX_MACHINE_END_EXITED: u32 = 1;
pub const NUX_MACHINE_END_FAULT: u32 = 2;

// Kinds of note.
pub const NUX_MACHINE_NOTE_STARTED: u32 = 0;
pub const NUX_MACHINE_NOTE_SHOWN: u32 = 1;
pub const NUX_MACHINE_NOTE_ENDED: u32 = 2;

// Value kinds.
pub const NUX_MACHINE_VALUE_BOOLEAN: u32 = 1;
pub const NUX_MACHINE_VALUE_NUMBER: u32 = 2;
pub const NUX_MACHINE_VALUE_TEXT: u32 = 3;
pub const NUX_MACHINE_VALUE_ENUM: u32 = 4;
pub const NUX_MACHINE_VALUE_NONE: u32 = 5;
pub const NUX_MACHINE_VALUE_DURATION: u32 = 6;
pub const NUX_MACHINE_VALUE_MOMENT: u32 = 7;
pub const NUX_MACHINE_VALUE_SHAPE: u32 = 8;
pub const NUX_MACHINE_VALUE_LIST: u32 = 9;

// Kinds of asset: of a file of the folder handed in, and of an asset of
// the records.
pub const NUX_MACHINE_ASSET_PICTURE: u32 = 1;
pub const NUX_MACHINE_ASSET_FONT: u32 = 2;
pub const NUX_MACHINE_ASSET_PLATFORM_FONT: u32 = 4;
pub const NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC: u32 = 5;
pub const NUX_MACHINE_ASSET_VIDEO: u32 = 6;
pub const NUX_MACHINE_ASSET_SCRIPT: u32 = 7;
pub const NUX_MACHINE_ASSET_SHADER: u32 = 8;
pub const NUX_MACHINE_ASSET_MODEL3D: u32 = 9;
pub const NUX_MACHINE_ASSET_AUDIO: u32 = 10;

// Failure codes, in the order of `FailureCode::ALL`.
pub const NUX_MACHINE_FAILURE_OFFLINE: u32 = 0;
pub const NUX_MACHINE_FAILURE_TIMEOUT: u32 = 1;
pub const NUX_MACHINE_FAILURE_REFUSED: u32 = 2;
pub const NUX_MACHINE_FAILURE_SHAPE: u32 = 3;
pub const NUX_MACHINE_FAILURE_ERROR: u32 = 4;

// Faults a host reports itself.
pub const NUX_MACHINE_HOST_FAULT_FIRST_FRAME_DEADLINE: u32 = 0;
pub const NUX_MACHINE_HOST_FAULT_ENGINE_DEADLINE: u32 = 1;

// The phone's text styles, by their place in an environment's
// `style_sizes` and `style_weights`, in the order of `TextStyle::ALL`; and
// how many there are.
pub const NUX_MACHINE_TEXT_STYLE_LARGE_TITLE: u32 = 0;
pub const NUX_MACHINE_TEXT_STYLE_TITLE1: u32 = 1;
pub const NUX_MACHINE_TEXT_STYLE_TITLE2: u32 = 2;
pub const NUX_MACHINE_TEXT_STYLE_TITLE3: u32 = 3;
pub const NUX_MACHINE_TEXT_STYLE_HEADLINE: u32 = 4;
pub const NUX_MACHINE_TEXT_STYLE_BODY: u32 = 5;
pub const NUX_MACHINE_TEXT_STYLE_CALLOUT: u32 = 6;
pub const NUX_MACHINE_TEXT_STYLE_SUBHEADLINE: u32 = 7;
pub const NUX_MACHINE_TEXT_STYLE_FOOTNOTE: u32 = 8;
pub const NUX_MACHINE_TEXT_STYLE_CAPTION1: u32 = 9;
pub const NUX_MACHINE_TEXT_STYLE_CAPTION2: u32 = 10;
pub const NUX_MACHINE_TEXT_STYLE_COUNT: u32 = 11;

/// How many text styles an environment carries, as an array's length.
const TEXT_STYLES: usize = NUX_MACHINE_TEXT_STYLE_COUNT as usize;

/// Why a send into a mutation got no answer.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineFailure {
    pub code: u32,
    pub reason: NuxMachineStr,
    pub message: NuxMachineStr,
}

/// A session as C holds it, and the bytes it last lent its caller
/// ([`lend`]), which stay valid until the next call on the session.
pub struct NuxMachineSession {
    session: Session,
    lent: Vec<u8>,
}

/// A run of UTF-8 bytes, not terminated by NUL.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineStr {
    pub ptr: *const u8,
    pub len: usize,
}

impl NuxMachineStr {
    /// The absent string.
    pub const NONE: NuxMachineStr = NuxMachineStr {
        ptr: core::ptr::null(),
        len: 0,
    };

    /// A string borrowing `text`.
    pub fn of(text: &str) -> NuxMachineStr {
        NuxMachineStr {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }

    /// The text this names, borrowed for the call: `NUX_MACHINE_NULL_ARGUMENT`
    /// for a NULL pointer with a length, `NUX_MACHINE_NOT_UTF8` for bytes
    /// that are not UTF-8.
    ///
    /// # Safety
    /// A non-NULL `ptr` must be readable for `len` bytes for the call.
    pub unsafe fn read<'a>(self) -> Result<&'a str, u32> {
        if self.ptr.is_null() {
            return if self.len == 0 { Ok("") } else { Err(NUX_MACHINE_NULL_ARGUMENT) };
        }
        // SAFETY: the caller promises `len` readable bytes at `ptr`.
        let bytes = unsafe { core::slice::from_raw_parts(self.ptr, self.len) };
        core::str::from_utf8(bytes).map_err(|_| NUX_MACHINE_NOT_UTF8)
    }
}

/// An extern call's id.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NuxMachineCallId {
    pub record: u64,
    pub generation: u32,
    pub counter: u64,
}

impl NuxMachineCallId {
    fn of(id: CallId) -> NuxMachineCallId {
        NuxMachineCallId {
            record: id.record.0,
            generation: id.generation,
            counter: id.counter,
        }
    }

    fn id(self) -> CallId {
        Id {
            record: RecordId(self.record),
            generation: self.generation,
            counter: self.counter,
        }
    }
}

/// A value read out of a session.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineValue {
    pub kind: u32,
    pub boolean: bool,
    pub number: f64,
    pub text: NuxMachineStr,
}

impl NuxMachineValue {
    fn empty(kind: u32) -> NuxMachineValue {
        NuxMachineValue {
            kind,
            boolean: false,
            number: 0.0,
            text: NuxMachineStr::NONE,
        }
    }

    /// The value this gives, borrowed for the call.
    ///
    /// # Safety
    /// A non-NULL `text.ptr` must be readable for `text.len` bytes.
    unsafe fn given<'a>(self) -> Result<SlotValue<'a>, u32> {
        Ok(match self.kind {
            NUX_MACHINE_VALUE_BOOLEAN => SlotValue::Bool(self.boolean),
            NUX_MACHINE_VALUE_NUMBER => SlotValue::Number(self.number),
            // SAFETY: the caller promises the bytes are readable.
            NUX_MACHINE_VALUE_TEXT => SlotValue::Text(unsafe { self.text.read() }?),
            // SAFETY: as above.
            NUX_MACHINE_VALUE_ENUM => SlotValue::Enum(unsafe { self.text.read() }?),
            NUX_MACHINE_VALUE_NONE => SlotValue::None,
            _ => return Err(NUX_MACHINE_REPLY_DOES_NOT_FIT),
        })
    }

    fn of_slot(value: SlotValue<'_>) -> NuxMachineValue {
        match value {
            SlotValue::Bool(value) => NuxMachineValue {
                boolean: value,
                ..NuxMachineValue::empty(NUX_MACHINE_VALUE_BOOLEAN)
            },
            SlotValue::Number(value) => NuxMachineValue {
                number: value,
                ..NuxMachineValue::empty(NUX_MACHINE_VALUE_NUMBER)
            },
            SlotValue::Text(value) => NuxMachineValue {
                text: NuxMachineStr::of(value),
                ..NuxMachineValue::empty(NUX_MACHINE_VALUE_TEXT)
            },
            SlotValue::Enum(value) => NuxMachineValue {
                text: NuxMachineStr::of(value),
                ..NuxMachineValue::empty(NUX_MACHINE_VALUE_ENUM)
            },
            SlotValue::None => NuxMachineValue::empty(NUX_MACHINE_VALUE_NONE),
        }
    }
}

/// One node of a call's arguments, in pre-order, borrowed from the row.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineArgument {
    pub name: NuxMachineStr,
    pub kind: u32,
    pub boolean: bool,
    pub number: f64,
    pub milliseconds: i64,
    pub text: NuxMachineStr,
    pub children: usize,
}

impl NuxMachineArgument {
    fn of(argument: &Argument) -> NuxMachineArgument {
        let empty = |kind| NuxMachineArgument {
            name: NuxMachineStr::of(&argument.name),
            kind,
            boolean: false,
            number: 0.0,
            milliseconds: 0,
            text: NuxMachineStr::NONE,
            children: 0,
        };
        match &argument.value {
            ArgumentValue::Bool(value) => NuxMachineArgument {
                boolean: *value,
                ..empty(NUX_MACHINE_VALUE_BOOLEAN)
            },
            ArgumentValue::Number(value) => NuxMachineArgument {
                number: *value,
                ..empty(NUX_MACHINE_VALUE_NUMBER)
            },
            ArgumentValue::Text(value) => NuxMachineArgument {
                text: NuxMachineStr::of(value),
                ..empty(NUX_MACHINE_VALUE_TEXT)
            },
            ArgumentValue::Enum(value) => NuxMachineArgument {
                text: NuxMachineStr::of(value),
                ..empty(NUX_MACHINE_VALUE_ENUM)
            },
            ArgumentValue::None => empty(NUX_MACHINE_VALUE_NONE),
            ArgumentValue::Duration(value) => NuxMachineArgument {
                milliseconds: *value,
                ..empty(NUX_MACHINE_VALUE_DURATION)
            },
            ArgumentValue::Moment(value) => NuxMachineArgument {
                milliseconds: *value,
                ..empty(NUX_MACHINE_VALUE_MOMENT)
            },
            ArgumentValue::Shape(children) => NuxMachineArgument {
                children: *children,
                ..empty(NUX_MACHINE_VALUE_SHAPE)
            },
            ArgumentValue::List(children) => NuxMachineArgument {
                children: *children,
                ..empty(NUX_MACHINE_VALUE_LIST)
            },
        }
    }
}

/// Base layout of `NuxMachineEnvironment` prior to adding `locale` and
/// `platform`, accepted for backward-compatible `struct_size` versioning.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct NuxMachineEnvironmentBase {
    struct_size: u32,
    dark: bool,
    platform_controls: bool,
    text_size: f64,
    style_sizes: [f64; TEXT_STYLES],
    style_weights: [f64; TEXT_STYLES],
    reduce_motion: bool,
}

/// Pre-v34 layout of `NuxMachineEnvironment` (through `locale` and `platform`,
/// without `supports_haptics`), accepted for backward-compatible `struct_size`
/// versioning (232 bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct NuxMachineEnvironmentV29 {
    struct_size: u32,
    dark: bool,
    platform_controls: bool,
    text_size: f64,
    style_sizes: [f64; TEXT_STYLES],
    style_weights: [f64; TEXT_STYLES],
    reduce_motion: bool,
    locale: NuxMachineStr,
    platform: NuxMachineStr,
}

/// The session's environment: the machine's fields, behind the size the
/// caller says it has. Each text style's size and weight are at its place
/// (`NUX_MACHINE_TEXT_STYLE_*`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineEnvironment {
    pub struct_size: u32,
    pub dark: bool,
    pub platform_controls: bool,
    pub text_size: f64,
    pub style_sizes: [f64; TEXT_STYLES],
    pub style_weights: [f64; TEXT_STYLES],
    pub reduce_motion: bool,
    pub locale: NuxMachineStr,
    pub platform: NuxMachineStr,
    pub supports_haptics: bool,
}

/// Base `NuxMachinePlace` layout (before `keyboard_inset_height`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct NuxMachinePlaceBase {
    pub struct_size: u32,
    pub inset_top: f64,
    pub inset_right: f64,
    pub inset_bottom: f64,
    pub inset_left: f64,
    pub width: f64,
    pub height: f64,
}

/// Where one presented instance is shown: the machine's fields, behind the
/// size the caller says it has.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachinePlace {
    pub struct_size: u32,
    pub inset_top: f64,
    pub inset_right: f64,
    pub inset_bottom: f64,
    pub inset_left: f64,
    pub width: f64,
    pub height: f64,
    pub keyboard_inset_height: f64,
}

/// A caller-sized struct that starts with its size: read when the size it
/// says is at least this struct's, for the fields this struct has, and
/// refused with `refused` when it is smaller, as a driver's round refuses a
/// smaller round.
///
/// # Safety
/// A non-NULL `given` must be readable for the size it says it has.
unsafe fn read_sized<T: Copy>(given: *const T, refused: u32) -> Result<T, u32> {
    if given.is_null() {
        return Err(NUX_MACHINE_NULL_ARGUMENT);
    }
    // SAFETY: such a struct starts with its size, readable.
    let size = unsafe { given.cast::<u32>().read() };
    if usize::try_from(size).unwrap_or(0) < size_of::<T>() {
        return Err(refused);
    }
    // SAFETY: it says it is at least this struct, readable.
    Ok(unsafe { given.read() })
}

impl NuxMachineEnvironment {
    /// The environment `given` hands the machine. A size smaller than this
    /// struct is refused; a larger one is read for the fields this struct
    /// has. A number that is not finite is refused: the machine holds none.
    ///
    /// # Safety
    /// A non-NULL `given` must be readable for the size it says it has.
    unsafe fn read(given: *const NuxMachineEnvironment) -> Result<Environment, u32> {
        if given.is_null() {
            return Err(NUX_MACHINE_NULL_ARGUMENT);
        }
        // SAFETY: such a struct starts with its size, readable.
        let size = usize::try_from(unsafe { given.cast::<u32>().read() }).unwrap_or(0);
        let base_size = size_of::<NuxMachineEnvironmentBase>();
        let v29_size = size_of::<NuxMachineEnvironmentV29>();
        let full_size = size_of::<NuxMachineEnvironment>();
        if size < base_size
            || (size > base_size && size < v29_size)
            || (size > v29_size && size < full_size)
        {
            return Err(NUX_MACHINE_ENVIRONMENT_DOES_NOT_FIT);
        }
        // SAFETY: `size >= base_size`, readable.
        let base = unsafe { given.cast::<NuxMachineEnvironmentBase>().read() };
        let (locale, platform, supports_haptics) = if size >= full_size {
            // SAFETY: `size >= size_of::<NuxMachineEnvironment>()`, readable.
            let full = unsafe { given.read() };
            let locale = unsafe { full.locale.read() }?.to_owned();
            let platform = unsafe { full.platform.read() }?.to_owned();
            (locale, platform, full.supports_haptics)
        } else if size >= v29_size {
            // SAFETY: `size >= size_of::<NuxMachineEnvironmentV29>()`, readable.
            let v29 = unsafe { given.cast::<NuxMachineEnvironmentV29>().read() };
            let locale = unsafe { v29.locale.read() }?.to_owned();
            let platform = unsafe { v29.platform.read() }?.to_owned();
            (locale, platform, false)
        } else {
            (String::new(), String::new(), false)
        };
        let number = |value: f64| Number::new(value).ok_or(NUX_MACHINE_ENVIRONMENT_DOES_NOT_FIT);
        let numbers = |values: [f64; TEXT_STYLES]| -> Result<[Number; TEXT_STYLES], u32> {
            let mut read = [Number::ZERO; TEXT_STYLES];
            for (at, value) in read.iter_mut().zip(values) {
                *at = number(value)?;
            }
            Ok(read)
        };
        Ok(Environment {
            dark: base.dark,
            text_size: number(base.text_size)?,
            style_sizes: numbers(base.style_sizes)?,
            style_weights: numbers(base.style_weights)?,
            platform_controls: base.platform_controls,
            reduce_motion: base.reduce_motion,
            locale,
            platform,
            supports_haptics,
        })
    }
}

impl NuxMachinePlace {
    /// The place `given` hands the machine, refused as an environment is
    /// (`NuxMachineEnvironment::read`), with its own status. It says the
    /// presentation is on top: whether it is is the session's to say, and
    /// the session says so before it delivers the place
    /// (`Delivery::place`).
    ///
    /// # Safety
    /// A non-NULL `given` must be readable for the size it says it has.
    unsafe fn read(given: *const NuxMachinePlace) -> Result<nux_machine::Place, u32> {
        if given.is_null() {
            return Err(NUX_MACHINE_NULL_ARGUMENT);
        }
        // SAFETY: such a struct starts with its size, readable.
        let size = usize::try_from(unsafe { given.cast::<u32>().read() }).unwrap_or(0);
        let base_size = size_of::<NuxMachinePlaceBase>();
        let full_size = size_of::<NuxMachinePlace>();
        if size < base_size || (size > base_size && size < full_size) {
            return Err(NUX_MACHINE_PLACE_DOES_NOT_FIT);
        }
        // SAFETY: `size >= base_size`, readable.
        let base = unsafe { given.cast::<NuxMachinePlaceBase>().read() };
        let keyboard_inset_height = if size >= full_size {
            // SAFETY: `size >= full_size`, readable.
            unsafe { given.read() }.keyboard_inset_height
        } else {
            0.0
        };
        let number = |value: f64| Number::new(value).ok_or(NUX_MACHINE_PLACE_DOES_NOT_FIT);
        Ok(nux_machine::Place {
            inset_top: number(base.inset_top)?,
            inset_right: number(base.inset_right)?,
            inset_bottom: number(base.inset_bottom)?,
            inset_left: number(base.inset_left)?,
            keyboard_inset_height: number(keyboard_inset_height)?,
            width: number(base.width)?,
            height: number(base.height)?,
            on_top: true,
        })
    }
}

fn status(status: Status) -> u32 {
    match status {
        Status::Declined(_) => NUX_MACHINE_DECLINED,
        Status::Ended => NUX_MACHINE_ENDED,
        Status::Faulted => NUX_MACHINE_FAULTED,
        Status::NoRecord => NUX_MACHINE_NO_RECORD,
        Status::UnknownEvent => NUX_MACHINE_UNKNOWN_EVENT,
        Status::UnknownInstance => NUX_MACHINE_UNKNOWN_INSTANCE,
        Status::UnknownCall => NUX_MACHINE_UNKNOWN_CALL,
        Status::UnknownSlot => NUX_MACHINE_UNKNOWN_SLOT,
        Status::ValueNotCarried => NUX_MACHINE_VALUE_NOT_CARRIED,
        Status::NoArtboard => NUX_MACHINE_NO_ARTBOARD,
        Status::NotAnIsland => NUX_MACHINE_NOT_AN_ISLAND,
        Status::ControlDoesNotFit => NUX_MACHINE_CONTROL_DOES_NOT_FIT,
        Status::InScene => NUX_MACHINE_IN_A_PAGE,
        Status::ReplyDoesNotFit => NUX_MACHINE_REPLY_DOES_NOT_FIT,
        Status::BytesRefused => NUX_MACHINE_BYTES_REFUSED,
        Status::ServerUnavailable => NUX_MACHINE_SERVER_UNAVAILABLE,
        Status::UnknownResource => NUX_MACHINE_UNKNOWN_RESOURCE,
        Status::ResourceDoesNotFit => NUX_MACHINE_RESOURCE_DOES_NOT_FIT,
    }
}

fn resource_value_kind(kind: ResourceValueKind) -> u32 {
    match kind {
        ResourceValueKind::Boolean => NUX_MACHINE_VALUE_BOOLEAN,
        ResourceValueKind::Number => NUX_MACHINE_VALUE_NUMBER,
        ResourceValueKind::Text => NUX_MACHINE_VALUE_TEXT,
        ResourceValueKind::Enum => NUX_MACHINE_VALUE_ENUM,
        ResourceValueKind::None => NUX_MACHINE_VALUE_NONE,
        ResourceValueKind::Duration => NUX_MACHINE_VALUE_DURATION,
        ResourceValueKind::Moment => NUX_MACHINE_VALUE_MOMENT,
        ResourceValueKind::Shape => NUX_MACHINE_VALUE_SHAPE,
        ResourceValueKind::List => NUX_MACHINE_VALUE_LIST,
    }
}

fn code(result: Result<(), Status>) -> u32 {
    result.map_or_else(status, |()| NUX_MACHINE_OK)
}

fn presentation(presentation: Presentation) -> u32 {
    match presentation {
        Presentation::Push => NUX_MACHINE_PRESENTATION_PUSH,
        Presentation::Sheet => NUX_MACHINE_PRESENTATION_SHEET,
        Presentation::Cover => NUX_MACHINE_PRESENTATION_COVER,
        Presentation::Fade => NUX_MACHINE_PRESENTATION_FADE,
        Presentation::None => NUX_MACHINE_PRESENTATION_NONE,
        Presentation::Custom => NUX_MACHINE_PRESENTATION_CUSTOM,
    }
}

/// A detent's kind and, for points and percent, its number.
fn detent(detent: Detent) -> (u32, f64) {
    match detent {
        Detent::Medium => (NUX_MACHINE_DETENT_MEDIUM, 0.0),
        Detent::Large => (NUX_MACHINE_DETENT_LARGE, 0.0),
        Detent::Points(points) => (NUX_MACHINE_DETENT_POINTS, points),
        Detent::Percent(percent) => (NUX_MACHINE_DETENT_PERCENT, percent),
        Detent::FitContent => (NUX_MACHINE_DETENT_FIT_CONTENT, 0.0),
    }
}

fn place(place: Place) -> u32 {
    match place {
        Place::Client => NUX_MACHINE_PLACE_CLIENT,
        Place::Server => NUX_MACHINE_PLACE_SERVER,
    }
}

fn row_kind(row: &Row) -> u32 {
    match row {
        Row::Present { .. } => NUX_MACHINE_ROW_PRESENT,
        Row::Pop { .. } => NUX_MACHINE_ROW_POP,
        Row::Dismiss { .. } => NUX_MACHINE_ROW_DISMISS,
        Row::Call { .. } => NUX_MACHINE_ROW_CALL,
        Row::WakeAt { .. } => NUX_MACHINE_ROW_WAKE_AT,
        Row::End { .. } => NUX_MACHINE_ROW_END,
        Row::Note { .. } => NUX_MACHINE_ROW_NOTE,
        Row::HandOver => NUX_MACHINE_ROW_HAND_OVER,
        Row::Save { .. } => NUX_MACHINE_ROW_SAVE,
        Row::OpenWebSurface { .. } => NUX_MACHINE_ROW_OPEN_WEB_SURFACE,
        Row::Haptic { .. } => NUX_MACHINE_ROW_HAPTIC,
    }
}

/// Catch a panic in `body`: the call returns `NUX_MACHINE_PANICKED`.
#[inline(always)]
pub fn ffi_guard(body: impl FnOnce() -> u32) -> u32 {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(NUX_MACHINE_PANICKED)
}

/// A live session's place in the list: whether a call is in it, whether a
/// panic left it poisoned, and its number, which no other session made by
/// this process has, so a driver names its session exactly even after the
/// address has been reused.
struct Live {
    active: bool,
    poisoned: bool,
    number: u64,
}

/// Every live session, by address.
static SESSIONS: Mutex<EncodedMap<usize, Live>> = Mutex::new(EncodedMap::new());

/// An immutable decoded plan handle shared across sessions (`nux_machine_plan_open`).
pub struct NuxMachinePlan {
    plan: OpenedPlan,
}

/// Every live shared plan handle, by address -> active reader count.
static PLANS: Mutex<EncodedMap<usize, usize>> = Mutex::new(EncodedMap::new());

fn plans() -> std::sync::MutexGuard<'static, EncodedMap<usize, usize>> {
    PLANS.lock().unwrap_or_else(PoisonError::into_inner)
}

struct PlanEntered {
    address: usize,
}

impl Drop for PlanEntered {
    #[inline(never)]
    fn drop(&mut self) {
        if let Some(readers) = plans().get_mut(&self.address) {
            *readers = readers.saturating_sub(1);
        }
    }
}

#[inline(never)]
fn enter_plan(plan: *const NuxMachinePlan) -> Result<PlanEntered, u32> {
    if plan.is_null() {
        return Err(NUX_MACHINE_NULL_ARGUMENT);
    }
    let address = plan as usize;
    let mut list = plans();
    let Some(readers) = list.get_mut(&address) else {
        return Err(NUX_MACHINE_NOT_A_PLAN);
    };
    *readers = readers.saturating_add(1);
    Ok(PlanEntered { address })
}

#[inline(always)]
fn reading_plan(plan: *const NuxMachinePlan, body: impl FnOnce(&OpenedPlan) -> u32) -> u32 {
    let _entered = match enter_plan(plan) {
        Ok(entered) => entered,
        Err(status) => return status,
    };
    // SAFETY: `address` is present in `PLANS` with an active reader count > 0,
    // so `nux_machine_plan_free` returns `NUX_MACHINE_BUSY` until `_entered` drops.
    let opened = unsafe { &(*plan).plan };
    body(opened)
}

/// The next session's number.
static NEXT_NUMBER: Mutex<u64> = Mutex::new(1);

#[inline(never)]
fn sessions() -> std::sync::MutexGuard<'static, EncodedMap<usize, Live>> {
    SESSIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A number for a new session.
fn next_number() -> u64 {
    let mut next = NEXT_NUMBER.lock().unwrap_or_else(PoisonError::into_inner);
    let number = *next;
    *next = number.saturating_add(1);
    number
}

/// A call inside a session. Leaving it marks the session free again, and
/// poisoned when a panic is leaving it.
struct Entered {
    address: usize,
}

impl Drop for Entered {
    #[inline(never)]
    fn drop(&mut self) {
        if let Some(live) = sessions().get_mut(&self.address) {
            live.active = false;
            live.poisoned |= thread::panicking();
        }
    }
}

/// Take the listed session at `address` for one call, in the list the
/// caller holds locked: the one place a session is marked as in a call.
/// `number`, when given, must be the session's: a driver names its session
/// by address and number, and checking it in the same lock that marks the
/// session taken means no free and no new session at the same address can
/// come between the check and the call.
#[inline(never)]
fn take(list: &mut EncodedMap<usize, Live>, address: usize, number: Option<u64>) -> Result<Entered, u32> {
    let live = list.get_mut(&address).ok_or(NUX_MACHINE_NOT_A_SESSION)?;
    if number.is_some_and(|number| number != live.number) {
        return Err(NUX_MACHINE_NOT_A_SESSION);
    }
    if live.active {
        return Err(NUX_MACHINE_BUSY);
    }
    if live.poisoned {
        return Err(NUX_MACHINE_PANICKED);
    }
    live.active = true;
    Ok(Entered { address })
}

/// Enter the session at `session` for one call.
#[inline(never)]
fn enter(session: *const NuxMachineSession) -> Result<Entered, u32> {
    if session.is_null() {
        return Err(NUX_MACHINE_NULL_ARGUMENT);
    }
    take(&mut sessions(), session as usize, None)
}

/// Run `body` on the session at `session` as C holds it, entered.
#[inline(always)]
fn with_held(session: *mut NuxMachineSession, body: impl FnOnce(&mut NuxMachineSession) -> u32) -> u32 {
    let entered = match enter(session) {
        Ok(entered) => entered,
        Err(status) => return status,
    };
    // SAFETY: the list holds this address, so it is a live session made by
    // `hand_out`, and `entered` keeps every other call out
    // of it until this one returns.
    let held = unsafe { &mut *session };
    let status = body(held);
    drop(entered);
    status
}

/// Run `body` on the session at `session`, entered.
#[inline(always)]
fn with_session(session: *mut NuxMachineSession, body: impl FnOnce(&mut Session) -> u32) -> u32 {
    with_held(session, |held| body(&mut held.session))
}

#[inline(never)]
fn begin_delivery(s: &mut Session) -> Result<Delivery<'_>, u32> {
    s.delivery().map_err(status)
}

/// Run `body` as a call that delivers something to the session at
/// `session`. The delivery begins, clearing the last call's rows, before
/// `body` reads any argument it was handed, so no status `body` returns can
/// leave rows from an earlier call. Every export that delivers is one call
/// to this, and it is the only way an export reaches a [`Delivery`], whose
/// every way of delivering leaves what a delivery leaves and gives its
/// fault itself ([`Delivery`]'s gate).
#[inline(always)]
fn delivering(session: *mut NuxMachineSession, body: impl FnOnce(Delivery<'_>) -> u32) -> u32 {
    with_session(session, |s| match begin_delivery(s) {
        Ok(delivery) => body(delivery),
        Err(code) => code,
    })
}

/// Run `body` for one round of the driver whose context is `context`, on
/// its session, entered as any call enters it. `NUX_MACHINE_NOT_A_SESSION`
/// when the driver list no longer holds the driver or the session list no
/// longer holds its session with the same number; `NUX_MACHINE_BUSY` or
/// `NUX_MACHINE_PANICKED` when the session is in a call or poisoned.
///
/// This is the only way a driver reaches a session. The driver is looked
/// up and its session checked and taken under one hold of the session
/// list's lock (the driver list's lock nested inside it, in the order
/// `nux_machine_session_free` takes them). So a free, and a new session at
/// the same address, either came first and the round finds nothing, or
/// comes while the round is in the session and is refused with
/// `NUX_MACHINE_BUSY`, as a free during any call is.
pub(crate) fn with_driven<T>(context: usize, body: impl FnOnce(&mut Session, &driver::Driving) -> T) -> Result<T, u32> {
    let (entered, driving) = {
        let mut list = sessions();
        let driving = driver::registered(context).ok_or(NUX_MACHINE_NOT_A_SESSION)?;
        (take(&mut list, driving.session, Some(driving.number))?, driving)
    };
    let session = core::ptr::with_exposed_provenance_mut::<NuxMachineSession>(driving.session);
    // SAFETY: the list held this address with the driver's number when the
    // session was taken, so it is the live session the driver was handed
    // out for, and `entered` keeps every other call, and its free, out of
    // it until this one returns.
    let held = unsafe { &mut *session };
    let result = body(&mut held.session, &driving);
    drop(entered);
    Ok(result)
}

/// The number of the live session at `session`.
fn number_of(session: *const NuxMachineSession) -> Option<u64> {
    sessions().get(&(session as usize)).map(|live| live.number)
}

/// Run `body` on the session at `session`, entered, to read it.
#[inline(always)]
fn reading(session: *const NuxMachineSession, body: impl FnOnce(&Session) -> u32) -> u32 {
    let entered = match enter(session) {
        Ok(entered) => entered,
        Err(status) => return status,
    };
    // SAFETY: as in `with_session`.
    let held = unsafe { &*session };
    let status = body(&held.session);
    drop(entered);
    status
}

/// The row at `index`.
fn row(session: &Session, index: usize) -> Result<&Row, u32> {
    session.rows().get(index).ok_or(NUX_MACHINE_OUT_OF_RANGE)
}

/// Write `value` to `out`, which was checked to be non-NULL.
///
/// # Safety
/// `out` must be valid for a write of `T`.
unsafe fn put<T>(out: *mut T, value: T) {
    // SAFETY: the caller checked `out` is non-NULL and promises it is valid.
    unsafe { out.write(value) }
}

/// Whether any of these out pointers is NULL.
fn any_null(outs: &[bool]) -> bool {
    outs.iter().any(|null| *null)
}

/// The `len` bytes at `bytes`, borrowed for the call: none for a NULL
/// pointer with a length.
///
/// # Safety
/// A non-NULL `bytes` must be readable for `len` bytes for the call.
unsafe fn bytes_in<'a>(bytes: *const u8, len: usize) -> Option<&'a [u8]> {
    match (len, bytes.is_null()) {
        (0, _) => Some(&[]),
        (_, true) => None,
        // SAFETY: the caller promises `len` readable bytes at `bytes`.
        (len, false) => Some(unsafe { core::slice::from_raw_parts(bytes, len) }),
    }
}

/// What a call that makes a session gives its caller: on `Ok`, the session,
/// boxed and put in the session list, at `*out_session`, and the plan's
/// name at `*out_plan_name`, and `NUX_MACHINE_OK`; on `Err`, NULL at
/// `*out_session`, as much of the text as fits at `refusals`, its whole
/// length at `*out_refusals_len` when that is not NULL, and
/// `NUX_MACHINE_REFUSED`. The one place a session is handed out, for
/// `nux_machine_session_open` and the tests-only library's compile entry.
///
/// # Safety
/// `out_session` and `out_plan_name` must be non-NULL and valid for a
/// write; `refusals` must be writable for `refusals_capacity` bytes (NULL
/// only when that is 0); `out_refusals_len` NULL or valid for a write.
pub unsafe fn hand_out(
    made: Result<(Session, u64), String>,
    out_session: *mut *mut NuxMachineSession,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    match made {
        Ok((session, name)) => {
            let held = Box::into_raw(Box::new(NuxMachineSession { session, lent: Vec::new() }));
            sessions().insert(
                held.expose_provenance(),
                Live {
                    active: false,
                    poisoned: false,
                    number: next_number(),
                },
            );
            // SAFETY: the caller promises both are valid for a write.
            unsafe {
                put(out_session, held);
                put(out_plan_name, name);
            }
            if !out_refusals_len.is_null() {
                // SAFETY: non-NULL, and the caller promises it is valid.
                unsafe { put(out_refusals_len, 0) };
            }
            NUX_MACHINE_OK
        }
        Err(text) => {
            let bytes = text.as_bytes();
            let written = bytes.len().min(refusals_capacity);
            if written > 0 {
                // SAFETY: `refusals` is non-NULL (capacity is not 0) and
                // writable for `refusals_capacity` bytes, at least
                // `written`.
                unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), refusals, written) };
            }
            // SAFETY: the caller promises it is valid for a write.
            unsafe { put(out_session, core::ptr::null_mut()) };
            if !out_refusals_len.is_null() {
                // SAFETY: non-NULL, and the caller promises it is valid.
                unsafe { put(out_refusals_len, bytes.len()) };
            }
            NUX_MACHINE_REFUSED
        }
    }
}

/// # Safety
/// `plan` must be readable for `plan_len` bytes, NULL only when its length is
/// 0; `out_plan` and `out_plan_name` valid for a write; `refusals` writable
/// for `refusals_capacity` bytes; `out_refusals_len` NULL or valid for a write.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_plan_open(
    plan: *const u8,
    plan_len: usize,
    out_plan: *mut *mut NuxMachinePlan,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        if out_plan.is_null() || out_plan_name.is_null() || (refusals.is_null() && refusals_capacity != 0) {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        // SAFETY: the caller promises `plan` is readable for `plan_len` bytes.
        let Some(plan_bytes) = (unsafe { bytes_in(plan, plan_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        match OpenedPlan::open(plan_bytes) {
            Ok(opened) => {
                let name = opened.name();
                let held = Box::into_raw(Box::new(NuxMachinePlan { plan: opened }));
                plans().insert(held.expose_provenance(), 0);
                // SAFETY: checked non-NULL above; caller promised valid write pointers.
                unsafe {
                    put(out_plan, held);
                    put(out_plan_name, name);
                }
                if !out_refusals_len.is_null() {
                    // SAFETY: checked non-NULL above; caller promised valid write pointer.
                    unsafe { put(out_refusals_len, 0) };
                }
                NUX_MACHINE_OK
            }
            Err(refused) => {
                let text = format!("{refused}\n");
                let bytes = text.as_bytes();
                let written = bytes.len().min(refusals_capacity);
                if written > 0 {
                    // SAFETY: `refusals` is non-NULL and writable for `refusals_capacity` bytes.
                    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), refusals, written) };
                }
                // SAFETY: checked non-NULL above; caller promised valid write pointer.
                unsafe { put(out_plan, core::ptr::null_mut()) };
                if !out_refusals_len.is_null() {
                    // SAFETY: checked non-NULL above; caller promised valid write pointer.
                    unsafe { put(out_refusals_len, bytes.len()) };
                }
                NUX_MACHINE_REFUSED
            }
        }
    })
}

/// # Safety
/// `plan` must be NULL or a pointer `nux_machine_plan_open` gave that has not
/// been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_plan_free(plan: *mut NuxMachinePlan) -> u32 {
    ffi_guard(|| {
        if plan.is_null() {
            return NUX_MACHINE_OK;
        }
        let address = plan as usize;
        {
            let mut list = plans();
            match list.get(&address) {
                None => return NUX_MACHINE_NOT_A_PLAN,
                Some(&readers) if readers > 0 => return NUX_MACHINE_BUSY,
                Some(_) => {}
            }
            list.remove(&address);
        }
        // SAFETY: `address` was created by `Box::into_raw` in `nux_machine_plan_open`
        // and removed from `PLANS` with zero active readers.
        drop(unsafe { Box::from_raw(plan) });
        NUX_MACHINE_OK
    })
}

/// # Safety
/// `plan` must be NULL or a live plan handle; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_plan_start_count(
    plan: *const NuxMachinePlan,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading_plan(plan, |p| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { put(out_count, p.start_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `plan` must be NULL or a live plan handle; `out_event` and `out_place`
/// valid for writes. Borrowed `out_event` stays valid until `nux_machine_plan_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_plan_start_event(
    plan: *const NuxMachinePlan,
    index: usize,
    out_event: *mut NuxMachineStr,
    out_place: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading_plan(plan, |p| {
            if any_null(&[out_event.is_null(), out_place.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(start) = p.start_event(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL above; `start.event` borrows from immutable `OpenedPlan`.
            unsafe {
                put(out_event, NuxMachineStr::of(start.event));
                put(out_place, place(start.place));
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `plan` must be NULL or a live plan handle; `out_requires` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_plan_start_entry_requires_server_answers(
    plan: *const NuxMachinePlan,
    start_index: usize,
    out_requires: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading_plan(plan, |p| {
            if out_requires.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(requires) = p.start_entry_requires_server_answers(start_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { put(out_requires, requires) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `plan` must be NULL or a live plan handle; `out_session` and `out_plan_name`
/// valid for writes; `refusals` writable for `refusals_capacity` bytes;
/// `out_refusals_len` NULL or valid for a write.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_session_open_plan(
    plan: *const NuxMachinePlan,
    out_session: *mut *mut NuxMachineSession,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        if out_session.is_null() || out_plan_name.is_null() || (refusals.is_null() && refusals_capacity != 0) {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        reading_plan(plan, |p| {
            let opened = Session::open_plan(p).map_err(|refused| format!("{refused}\n"));
            // SAFETY: out pointers were checked non-NULL above and caller promised validity.
            unsafe { hand_out(opened, out_session, out_plan_name, refusals, refusals_capacity, out_refusals_len) }
        })
    })
}

/// # Safety
/// Same pointer requirements as [`nux_machine_session_open_plan`].
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_session_open_plan_standalone(
    plan: *const NuxMachinePlan,
    out_session: *mut *mut NuxMachineSession,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        if out_session.is_null() || out_plan_name.is_null() || (refusals.is_null() && refusals_capacity != 0) {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        reading_plan(plan, |p| {
            let opened = Session::open_plan_standalone(p).map_err(|refused| format!("{refused}\n"));
            // SAFETY: out pointers were checked non-NULL above and caller promised validity.
            unsafe { hand_out(opened, out_session, out_plan_name, refusals, refusals_capacity, out_refusals_len) }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_requires` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_entry_requires_server_answers(
    session: *const NuxMachineSession,
    start_index: usize,
    out_requires: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_requires.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(requires) = s.start_entry_requires_server_answers(start_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { put(out_requires, requires) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_ready` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_entry_server_reads_ready(
    session: *const NuxMachineSession,
    start_index: usize,
    out_ready: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_ready.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(ready) = s.start_entry_server_reads_ready(start_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { put(out_ready, ready) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `route`'s bytes readable;
/// `out_ordinals` writable for `capacity` entries (NULL allowed only when
/// `capacity == 0`); `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_screen_assets(
    session: *const NuxMachineSession,
    route: NuxMachineStr,
    out_ordinals: *mut usize,
    capacity: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() || (capacity > 0 && out_ordinals.is_null()) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: caller promises `route` bytes are readable.
            let route_name = match unsafe { route.read() } {
                Ok(s) => s,
                Err(status) => return status,
            };
            let Some(ordinals) = s.scene_screen_assets(route_name) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let to_copy = ordinals.len().min(capacity);
            if to_copy > 0 {
                // SAFETY: `out_ordinals` is non-NULL and writable for `capacity >= to_copy` entries.
                unsafe { core::ptr::copy_nonoverlapping(ordinals.as_ptr(), out_ordinals, to_copy) };
            }
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { put(out_count, ordinals.len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `plan` must be readable for `plan_len` bytes, NULL only when its length is
/// 0; `out_session` and `out_plan_name` valid for a write; `refusals` writable
/// for `refusals_capacity` bytes; `out_refusals_len` NULL or valid for a write.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_session_open(
    plan: *const u8,
    plan_len: usize,
    out_session: *mut *mut NuxMachineSession,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        if out_session.is_null() || out_plan_name.is_null() || (refusals.is_null() && refusals_capacity != 0) {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        // SAFETY: the caller promises `plan` is readable for `plan_len` bytes.
        let Some(plan) = (unsafe { bytes_in(plan, plan_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        let opened = Session::open(plan).map_err(|refused| format!("{refused}\n"));
        // SAFETY: the out pointers were checked as the function says, and
        // the caller promises they are valid.
        unsafe { hand_out(opened, out_session, out_plan_name, refusals, refusals_capacity, out_refusals_len) }
    })
}

/// # Safety
/// Same pointer requirements as [`nux_machine_session_open`].
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_session_open_standalone(
    plan: *const u8,
    plan_len: usize,
    out_session: *mut *mut NuxMachineSession,
    out_plan_name: *mut u64,
    refusals: *mut u8,
    refusals_capacity: usize,
    out_refusals_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        if out_session.is_null() || out_plan_name.is_null() || (refusals.is_null() && refusals_capacity != 0) {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        // SAFETY: the caller promises `plan` is readable for `plan_len` bytes.
        let Some(plan) = (unsafe { bytes_in(plan, plan_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        let opened = Session::open_standalone(plan).map_err(|refused| format!("{refused}\n"));
        // SAFETY: the out pointers were checked as the function says, and
        // the caller promises they are valid.
        unsafe { hand_out(opened, out_session, out_plan_name, refusals, refusals_capacity, out_refusals_len) }
    })
}

/// # Safety
/// `session` must be NULL or a live session pointer; `out_status` must be
/// non-NULL and valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_take_round_refusal(
    session: *mut NuxMachineSession,
    out_status: *mut u32,
) -> u32 {
    ffi_guard(|| {
        if out_status.is_null() {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        with_session(session, |s| {
            let code = match s.take_last_round_refusal() {
                Some(refused) => status(refused),
                None => NUX_MACHINE_OK,
            };
            // SAFETY: checked non-NULL above; caller promised valid write pointer.
            unsafe { *out_status = code };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a pointer `nux_machine_session_open` gave that
/// has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_session_free(session: *mut NuxMachineSession) -> u32 {
    ffi_guard(|| {
        if session.is_null() {
            return NUX_MACHINE_OK;
        }
        let address = session as usize;
        {
            let mut list = sessions();
            let number = match list.get(&address) {
                None => return NUX_MACHINE_NOT_A_SESSION,
                Some(live) if live.active => return NUX_MACHINE_BUSY,
                Some(live) => live.number,
            };
            list.remove(&address);
            driver::forget(address, number);
        }
        // SAFETY: the list held this address, so `hand_out`
        // made it with `Box::into_raw`, and it has just left the list, so no
        // other call can reach it.
        drop(unsafe { Box::from_raw(session) });
        NUX_MACHINE_OK
    })
}

/// One value of an event, by the name its `event` line gives it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineNamedValue {
    pub name: NuxMachineStr,
    pub value: NuxMachineValue,
}

/// # Safety
/// `session` must be NULL or a live session; `event`'s bytes readable;
/// `values` NULL or readable for `value_count` values, each name's and
/// text's bytes readable; `out_declined` and `out_dropped` NULL or valid
/// for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_with(
    session: *mut NuxMachineSession,
    event: NuxMachineStr,
    values: *const NuxMachineNamedValue,
    value_count: usize,
    now: i64,
    out_declined: *mut NuxMachineStr,
    out_dropped: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises the bytes are readable.
            let event = match unsafe { event.read() } {
                Ok(event) => event,
                Err(status) => return status,
            };
            let values: &[NuxMachineNamedValue] = match (values.is_null(), value_count) {
                (_, 0) => &[],
                (true, _) => return NUX_MACHINE_NULL_ARGUMENT,
                // SAFETY: the caller promises `value_count` readable values.
                (false, count) => unsafe { core::slice::from_raw_parts(values, count) },
            };
            let mut given = Vec::with_capacity(values.len());
            for named in values {
                // SAFETY: the caller promises each name's bytes are readable.
                let name = match unsafe { named.name.read() } {
                    Ok(name) => name,
                    Err(status) => return status,
                };
                // A value of no kind a value has does not fit; text that
                // cannot be read is the caller's mistake.
                // SAFETY: the caller promises each text's bytes are readable.
                let value = match (named.value.kind, unsafe { named.value.given() }) {
                    (_, Ok(value)) => Some(value),
                    (NUX_MACHINE_VALUE_TEXT | NUX_MACHINE_VALUE_ENUM, Err(status)) => return status,
                    (_, Err(_)) => None,
                };
                given.push((name, value));
            }
            let (result, dropped) = delivery.start_with(event, &given, now);
            if let (Err(Status::Declined(why)), false) = (result, out_declined.is_null()) {
                // SAFETY: non-NULL, and the caller promises it is valid.
                unsafe { put(out_declined, NuxMachineStr::of(why)) };
            }
            if !out_dropped.is_null() {
                // SAFETY: non-NULL, and the caller promises it is valid.
                unsafe { put(out_dropped, NuxMachineStr::of(dropped)) };
            }
            code(result)
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `event`'s bytes readable;
/// `out_declined` NULL or valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start(
    session: *mut NuxMachineSession,
    event: NuxMachineStr,
    now: i64,
    out_declined: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises the bytes are readable.
            let event = match unsafe { event.read() } {
                Ok(event) => event,
                Err(status) => return status,
            };
            let result = delivery.start(event, now);
            if let (Err(Status::Declined(why)), false) = (result, out_declined.is_null()) {
                // SAFETY: non-NULL, and the caller promises it is valid.
                unsafe { put(out_declined, NuxMachineStr::of(why)) };
            }
            code(result)
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_resumed` may be NULL or
/// valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_resume(
    session: *mut NuxMachineSession,
    now: i64,
    out_resumed: *mut bool,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| match delivery.resume(now) {
            Ok(resumed) => {
                if !out_resumed.is_null() {
                    // SAFETY: non-NULL, and the caller promises it is valid.
                    unsafe { put(out_resumed, resumed) };
                }
                NUX_MACHINE_OK
            }
            Err(err) => status(err),
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.start_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_event(
    session: *const NuxMachineSession,
    index: usize,
    out_event: *mut NuxMachineStr,
    out_place: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_event.is_null(), out_place.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(start) = s.start_event(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_event, NuxMachineStr::of(start.event));
                put(out_place, place(start.place));
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write;
/// `out_read_ids` valid for `capacity` writes when `capacity > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_entry_client_reads(
    session: *const NuxMachineSession,
    start_index: usize,
    out_read_ids: *mut u32,
    capacity: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() || (capacity > 0 && out_read_ids.is_null()) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(entry_id) = s.start_entry_id(start_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let reads = s.entry_client_reads(entry_id);
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, reads.len()) };
            let write_len = reads.len().min(capacity);
            for (idx, read_id) in reads.iter().take(write_len).enumerate() {
                // SAFETY: `capacity > 0` checked `out_read_ids` non-NULL and `idx < capacity`.
                unsafe { out_read_ids.add(idx).write(read_id.0) };
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_surface` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_start_entry_surface(
    session: *const NuxMachineSession,
    start_index: usize,
    out_surface: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_surface.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(surface) = s.start_entry_surface(start_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let code = match surface {
                EntrySurface::Client => NUX_MACHINE_ENTRY_SURFACE_CLIENT,
                EntrySurface::Server => NUX_MACHINE_ENTRY_SURFACE_SERVER,
                EntrySurface::Web => NUX_MACHINE_ENTRY_SURFACE_WEB,
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_surface, code) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_reason` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_declined_reason(session: *const NuxMachineSession, out_reason: *mut u32) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_reason.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let (reason, status) = match s.declined() {
                Some(reason) => (declined_number(reason), NUX_MACHINE_OK),
                None => (0, NUX_MACHINE_NO_RECORD),
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_reason, reason) };
            status
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_closed(session: *mut NuxMachineSession, instance: u64, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.closed(instance, now))))
}

/// # Safety
/// `session` must be NULL or a live session; `route` and `state_json` readable
/// for their byte lengths; `params` readable for `param_count` entries when
/// `param_count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_web_surface_resume(
    session: *mut NuxMachineSession,
    route: NuxMachineStr,
    params: *const NuxMachineStr,
    param_count: usize,
    state_json: NuxMachineStr,
    mode: u32,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            let return_mode = match mode {
                NUX_MACHINE_WEB_RETURN_PUSH => WebReturnMode::Push,
                NUX_MACHINE_WEB_RETURN_REPLACE => WebReturnMode::Replace,
                NUX_MACHINE_WEB_RETURN_GO => WebReturnMode::Go,
                _ => return NUX_MACHINE_VALUE_NOT_CARRIED,
            };
            // SAFETY: caller promises `route` is readable for `route.len` bytes.
            let route = match unsafe { route.read() } {
                Ok(s) => s,
                Err(status) => return status,
            };
            // SAFETY: caller promises `state_json` is readable for `state_json.len` bytes.
            let state_json = match unsafe { state_json.read() } {
                Ok(s) => s,
                Err(status) => return status,
            };
            let mut param_strs: Vec<&str> = Vec::with_capacity(param_count);
            if param_count > 0 {
                if params.is_null() {
                    return NUX_MACHINE_NULL_ARGUMENT;
                }
                // SAFETY: checked non-NULL; caller promises `param_count` valid elements.
                let slice = unsafe { core::slice::from_raw_parts(params, param_count) };
                for p in slice {
                    // SAFETY: caller promises each parameter string is readable.
                    match unsafe { p.read() } {
                        Ok(s) => param_strs.push(s),
                        Err(status) => return status,
                    }
                }
            }
            code(delivery.web_surface_resume_json(route, &param_strs, state_json, return_mode, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_web_surface_cancel(session: *mut NuxMachineSession, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.web_surface_cancel(now))))
}

/// The host fault a code names (`NUX_MACHINE_HOST_FAULT_*`).
fn host_fault(code: u32) -> Option<HostFault> {
    match code {
        NUX_MACHINE_HOST_FAULT_FIRST_FRAME_DEADLINE => Some(HostFault::FirstFrameDeadline),
        NUX_MACHINE_HOST_FAULT_ENGINE_DEADLINE => Some(HostFault::EngineDeadline),
        _ => None,
    }
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_host_fault(session: *mut NuxMachineSession, fault: u32) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| match host_fault(fault) {
            Some(fault) => code(delivery.host_fault(fault)),
            None => NUX_MACHINE_HOST_FAULT_DOES_NOT_FIT,
        })
    })
}

/// What a reply gives, read out of its C form.
///
/// # Safety
/// As [`nux_machine_reply`]'s.
unsafe fn given<'a>(
    fields: *const NuxMachineValue,
    field_count: usize,
    failure: *const NuxMachineFailure,
) -> Result<Given<'a>, u32> {
    // SAFETY: the caller promises a non-NULL `failure` is readable.
    if let Some(failure) = unsafe { failure.as_ref() } {
        let code = usize::try_from(failure.code)
            .ok()
            .and_then(|code| FailureCode::ALL.get(code))
            .ok_or(NUX_MACHINE_REPLY_DOES_NOT_FIT)?;
        return Ok(Given::Failure {
            code: *code,
            // SAFETY: as above.
            reason: unsafe { failure.reason.read() }?,
            // SAFETY: as above.
            message: unsafe { failure.message.read() }?,
        });
    }
    if field_count == 0 {
        return Ok(Given::Fields(Vec::new()));
    }
    if fields.is_null() {
        return Err(NUX_MACHINE_NULL_ARGUMENT);
    }
    // SAFETY: the caller promises `field_count` readable values at `fields`.
    let fields = unsafe { core::slice::from_raw_parts(fields, field_count) };
    // SAFETY: as above, for each value's text.
    let fields = fields.iter().map(|value| unsafe { value.given() }).collect::<Result<_, _>>()?;
    Ok(Given::Fields(fields))
}

/// # Safety
/// `session` must be NULL or a live session; `fields` NULL or readable for
/// `field_count` values; `failure` NULL or readable; every string's bytes
/// readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_reply(
    session: *mut NuxMachineSession,
    call: NuxMachineCallId,
    fields: *const NuxMachineValue,
    field_count: usize,
    failure: *const NuxMachineFailure,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises the pointers are readable.
            match unsafe { given(fields, field_count, failure) } {
                Ok(given) => code(delivery.reply(call.id(), given, now)),
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `json` must be readable for
/// `json.len` UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_reply_json(
    session: *mut NuxMachineSession,
    call: NuxMachineCallId,
    json: NuxMachineStr,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `json` is readable for its length.
            let json = match unsafe { json.read() } {
                Ok(json) => json,
                Err(status) => return status,
            };
            code(delivery.reply_json(call.id(), json, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_wake(session: *mut NuxMachineSession, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.wake(now))))
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presence(session: *mut NuxMachineSession, here: bool, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.presence(here, now))))
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_clear(session: *mut NuxMachineSession, clear: bool, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.clear(clear, now))))
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_online(session: *mut NuxMachineSession, online: bool, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.online(online, now))))
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_resource_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.resource_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_resource_info(
    session: *const NuxMachineSession,
    index: usize,
    out_name: *mut NuxMachineStr,
    out_value_kind: *mut u32,
    out_optional: *mut bool,
    out_place: *mut u32,
    out_host_settable: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[
                out_name.is_null(),
                out_value_kind.is_null(),
                out_optional.is_null(),
                out_place.is_null(),
                out_host_settable.is_null(),
            ]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(info) = s.resource_info(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: each checked non-NULL; the caller promises they are valid.
            unsafe {
                put(out_name, NuxMachineStr::of(info.name));
                put(out_value_kind, resource_value_kind(info.value_kind));
                put(out_optional, info.optional);
                put(out_place, place(info.place));
                put(out_host_settable, info.host_settable);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `name` and any text inside
/// `value` must be readable for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_set_resource(
    session: *mut NuxMachineSession,
    name: NuxMachineStr,
    value: NuxMachineValue,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `name` is readable for its length.
            let name = match unsafe { name.read() } {
                Ok(name) => name,
                Err(status) => return status,
            };
            // SAFETY: the caller promises any text in `value` is readable for its length.
            let given = match unsafe { value.given() } {
                Ok(given) => given,
                Err(NUX_MACHINE_REPLY_DOES_NOT_FIT) => return NUX_MACHINE_RESOURCE_DOES_NOT_FIT,
                Err(status) => return status,
            };
            code(delivery.set_resource(name, given, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `name` and `json` must be
/// readable for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_set_resource_json(
    session: *mut NuxMachineSession,
    name: NuxMachineStr,
    json: NuxMachineStr,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `name` and `json` are readable for their lengths.
            let name = match unsafe { name.read() } {
                Ok(name) => name,
                Err(status) => return status,
            };
            let json = match unsafe { json.read() } {
                Ok(json) => json,
                Err(status) => return status,
            };
            code(delivery.set_resource_json(name, json, now))
        })
    })
}

/// The person's clock, as the host hands it in: a function that answers
/// when her clock next shows a time of day, and the context it is called
/// with. Behind the size the caller says it has.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineClock {
    pub struct_size: u32,
    pub context: *mut c_void,
    pub next_time_of_day: Option<unsafe extern "C" fn(context: *mut c_void, after: i64, hour: u32, minute: u32, out_at: *mut i64) -> bool>,
}

/// A clock the host handed in, called through its function with its
/// context. The host promises both stay valid until the session is freed
/// or another clock replaces this one.
struct HostClock {
    context: *mut c_void,
    next: unsafe extern "C" fn(*mut c_void, i64, u32, u32, *mut i64) -> bool,
}

impl Clock for HostClock {
    fn next_time_of_day(&self, after: Moment, hour: u8, minute: u8) -> Option<Moment> {
        let mut at = 0i64;
        // SAFETY: the host promised the function and its context stay
        // valid while the session holds them (`nux_machine_clock`), and
        // `at` is a live `i64` for the call.
        let answered = unsafe { (self.next)(self.context, after.0, u32::from(hour), u32::from(minute), &raw mut at) };
        answered.then_some(Moment(at))
    }
}

impl NuxMachineClock {
    /// The clock `given` hands the session. A size smaller than this
    /// struct, or no function, is `NUX_MACHINE_CLOCK_DOES_NOT_FIT`.
    ///
    /// # Safety
    /// A non-NULL `given` must be readable for the size it says it has.
    unsafe fn read(given: *const NuxMachineClock) -> Result<HostClock, u32> {
        // SAFETY: the caller's promise, passed on.
        let given = unsafe { read_sized(given, NUX_MACHINE_CLOCK_DOES_NOT_FIT) }?;
        let next = given.next_time_of_day.ok_or(NUX_MACHINE_CLOCK_DOES_NOT_FIT)?;
        Ok(HostClock { context: given.context, next })
    }
}

/// # Safety
/// `session` must be NULL or a live session; `clock` NULL or readable for
/// the size it says it has, its function and context valid until the
/// session is freed or another clock is handed in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_clock(session: *mut NuxMachineSession, clock: *const NuxMachineClock, now: i64) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises it is readable for its size.
            match unsafe { NuxMachineClock::read(clock) } {
                Ok(clock) => code(delivery.clock(Box::new(clock), now)),
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `environment` NULL or
/// readable for the size it says it has.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_environment(
    session: *mut NuxMachineSession,
    environment: *const NuxMachineEnvironment,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises it is readable for its size.
            match unsafe { NuxMachineEnvironment::read(environment) } {
                Ok(environment) => code(delivery.environment(environment, now)),
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `place` NULL or readable for
/// the size it says it has.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_place(
    session: *mut NuxMachineSession,
    instance: u64,
    place: *const NuxMachinePlace,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises it is readable for its size.
            match unsafe { NuxMachinePlace::read(place) } {
                Ok(place) => code(delivery.place(instance, place, now)),
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.rows().len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_kind` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_kind(
    session: *const NuxMachineSession,
    index: usize,
    out_kind: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_kind.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(found) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_kind, row_kind(found)) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_present(
    session: *const NuxMachineSession,
    index: usize,
    out_route: *mut NuxMachineStr,
    out_instance: *mut u64,
    out_presentation: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_route.is_null(), out_instance.is_null(), out_presentation.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Present {
                    route,
                    instance,
                    presentation: shown,
                }) => {
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe {
                        put(out_route, NuxMachineStr::of(route));
                        put(out_instance, *instance);
                        put(out_presentation, presentation(*shown));
                    }
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_instance` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_pop(
    session: *const NuxMachineSession,
    index: usize,
    out_instance: *mut u64,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_instance.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Pop { instance }) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_instance, *instance) };
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_dismiss(
    session: *const NuxMachineSession,
    index: usize,
    out_has_reason: *mut bool,
    out_reason: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_has_reason.is_null(), out_reason.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Dismiss { reason }) => {
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe {
                        put(out_has_reason, reason.is_some());
                        put(out_reason, reason.as_deref().map_or(NuxMachineStr::NONE, NuxMachineStr::of));
                    }
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_call(
    session: *const NuxMachineSession,
    index: usize,
    out_id: *mut NuxMachineCallId,
    out_extern_name: *mut NuxMachineStr,
    out_awaited: *mut bool,
    out_place: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_id.is_null(), out_extern_name.is_null(), out_awaited.is_null(), out_place.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Call {
                    id,
                    ext,
                    awaited,
                    place: runs,
                    ..
                }) => {
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe {
                        put(out_id, NuxMachineCallId::of(*id));
                        put(out_extern_name, NuxMachineStr::of(ext));
                        put(out_awaited, *awaited);
                        put(out_place, place(*runs));
                    }
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_library` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_row_call_library(
    session: *const NuxMachineSession,
    index: usize,
    out_library: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_library.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Call { library, .. }) => {
                    let value = library.as_deref().map_or(NuxMachineStr::NONE, NuxMachineStr::of);
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_library, value) };
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// The arguments of the call row `index`, or the status to return.
fn call_arguments(session: &Session, index: usize) -> Result<&[Argument], u32> {
    match row(session, index)? {
        Row::Call { arguments, .. } => Ok(arguments),
        _ => Err(NUX_MACHINE_WRONG_KIND),
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_call_argument_count(
    session: *const NuxMachineSession,
    index: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match call_arguments(s, index) {
                Ok(arguments) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, arguments.len()) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_argument` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_call_argument(
    session: *const NuxMachineSession,
    index: usize,
    node: usize,
    out_argument: *mut NuxMachineArgument,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_argument.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let arguments = match call_arguments(s, index) {
                Ok(arguments) => arguments,
                Err(status) => return status,
            };
            let Some(argument) = arguments.get(node) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_argument, NuxMachineArgument::of(argument)) };
            NUX_MACHINE_OK
        })
    })
}

/// The values of the save row `index`, or the status to return.
fn save_values(session: &Session, index: usize) -> Result<&[Argument], u32> {
    match row(session, index)? {
        Row::Save { values } => Ok(values),
        _ => Err(NUX_MACHINE_WRONG_KIND),
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_save_value_count(
    session: *const NuxMachineSession,
    index: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match save_values(s, index) {
                Ok(values) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, values.len()) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_value` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_save_value(
    session: *const NuxMachineSession,
    index: usize,
    node: usize,
    out_value: *mut NuxMachineArgument,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_value.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let values = match save_values(s, index) {
                Ok(values) => values,
                Err(status) => return status,
            };
            let Some(value) = values.get(node) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_value, NuxMachineArgument::of(value)) };
            NUX_MACHINE_OK
        })
    })
}

/// Preset name and intensity of an `NUX_MACHINE_ROW_HAPTIC` row, or the status to return.
fn haptic_row(session: &Session, index: usize) -> Result<(&str, f32), u32> {
    match row(session, index)? {
        Row::Haptic { preset, intensity } => Ok((preset.as_str(), *intensity)),
        _ => Err(NUX_MACHINE_WRONG_KIND),
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_preset` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_haptic_preset(
    session: *const NuxMachineSession,
    index: usize,
    out_preset: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_preset.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match haptic_row(s, index) {
                Ok((preset, _)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_preset, NuxMachineStr::of(preset)) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_intensity` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_haptic_intensity(
    session: *const NuxMachineSession,
    index: usize,
    out_intensity: *mut f32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_intensity.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match haptic_row(s, index) {
                Ok((_, intensity)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_intensity, intensity) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// The route, named params, query string, and persisted state nodes of an
/// `NUX_MACHINE_ROW_OPEN_WEB_SURFACE` row, or the status to return.
fn open_web_surface(
    session: &Session,
    index: usize,
) -> Result<(&str, &[(String, String)], &str, &[Argument]), u32> {
    match row(session, index)? {
        Row::OpenWebSurface {
            route,
            params,
            query,
            persisted_state,
        } => Ok((route.as_str(), params.as_slice(), query.as_str(), persisted_state.as_slice())),
        _ => Err(NUX_MACHINE_WRONG_KIND),
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_route` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_route(
    session: *const NuxMachineSession,
    index: usize,
    out_route: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_route.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match open_web_surface(s, index) {
                Ok((route, _, _, _)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_route, NuxMachineStr::of(route)) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_query` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_query(
    session: *const NuxMachineSession,
    index: usize,
    out_query: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_query.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match open_web_surface(s, index) {
                Ok((_, _, query, _)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_query, NuxMachineStr::of(query)) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_param_count(
    session: *const NuxMachineSession,
    index: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match open_web_surface(s, index) {
                Ok((_, params, _, _)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, params.len()) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_name` and `out_value` valid
/// for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_param(
    session: *const NuxMachineSession,
    index: usize,
    param_index: usize,
    out_name: *mut NuxMachineStr,
    out_value: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_name.is_null(), out_value.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let params = match open_web_surface(s, index) {
                Ok((_, params, _, _)) => params,
                Err(status) => return status,
            };
            let Some((name, value)) = params.get(param_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises they are valid.
            unsafe {
                put(out_name, NuxMachineStr::of(name));
                put(out_value, NuxMachineStr::of(value));
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_state_count(
    session: *const NuxMachineSession,
    index: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match open_web_surface(s, index) {
                Ok((_, _, _, state)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, state.len()) };
                    NUX_MACHINE_OK
                }
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_value` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_open_web_surface_state_value(
    session: *const NuxMachineSession,
    index: usize,
    node: usize,
    out_value: *mut NuxMachineArgument,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_value.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let state = match open_web_surface(s, index) {
                Ok((_, _, _, state)) => state,
                Err(status) => return status,
            };
            let Some(value) = state.get(node) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_value, NuxMachineArgument::of(value)) };
            NUX_MACHINE_OK
        })
    })
}

/// Lend `bytes` to the caller until the next call on the session: the
/// session holds them, and `*out_bytes` and `*out_len` name them.
///
/// # Safety
/// `out_bytes` and `out_len` must be non-NULL and valid for a write.
unsafe fn lend(held: &mut NuxMachineSession, bytes: Vec<u8>, out_bytes: *mut *const u8, out_len: *mut usize) {
    held.lent = bytes;
    // SAFETY: the caller promises both are valid for a write.
    unsafe {
        put(out_bytes, held.lent.as_ptr());
        put(out_len, held.lent.len());
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_bytes` and `out_len`
/// valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_disk(session: *mut NuxMachineSession, out_bytes: *mut *const u8, out_len: *mut usize) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match held.session.disk() {
                // SAFETY: each checked non-NULL; the caller promises they
                // are valid.
                Ok(bytes) => unsafe {
                    lend(held, bytes, out_bytes, out_len);
                    NUX_MACHINE_OK
                },
                Err(_) => NUX_MACHINE_DISK_REFUSED,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `bytes` readable for `len`
/// bytes, NULL only when `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_restore(session: *mut NuxMachineSession, bytes: *const u8, len: usize) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            // SAFETY: the caller promises `len` readable bytes.
            let Some(bytes) = (unsafe { bytes_in(bytes, len) }) else {
                return NUX_MACHINE_NULL_ARGUMENT;
            };
            match s.restore(bytes) {
                Ok(()) => NUX_MACHINE_OK,
                Err(Restore::NotNew) => NUX_MACHINE_NOT_NEW,
                Err(Restore::Disk(_) | Restore::CloudSnapshotInStandalone | Restore::InvalidStandaloneCheckpoint) => {
                    NUX_MACHINE_DISK_REFUSED
                }
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_reached(session: *mut NuxMachineSession) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            s.reached();
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_say(session: *mut NuxMachineSession) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            s.say();
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_report_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.reports().len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_report(
    session: *mut NuxMachineSession,
    index: usize,
    out_number: *mut u64,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_number.is_null(), out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some((number, _)) = held.session.reports().get(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let number = number.0;
            match held.session.report(index) {
                // SAFETY: each checked non-NULL; the caller promises they
                // are valid.
                Some(Ok(bytes)) => unsafe {
                    put(out_number, number);
                    lend(held, bytes, out_bytes, out_len);
                    NUX_MACHINE_OK
                },
                Some(Err(_)) => NUX_MACHINE_BYTES_REFUSED,
                None => NUX_MACHINE_OUT_OF_RANGE,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_report_said(
    session: *mut NuxMachineSession,
    index: usize,
    out_number: *mut u64,
    out_kind: *mut u32,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_number.is_null(), out_kind.is_null(), out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match held.session.report_said(index) {
                // SAFETY: each checked non-NULL; the caller promises they
                // are valid.
                Some(Ok((number, kind, bytes))) => unsafe {
                    put(out_number, number.0);
                    put(out_kind, kind);
                    lend(held, bytes, out_bytes, out_len);
                    NUX_MACHINE_OK
                },
                Some(Err(_)) => NUX_MACHINE_BYTES_REFUSED,
                None => NUX_MACHINE_OUT_OF_RANGE,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_held_copy(
    session: *const NuxMachineSession,
    out_has_copy: *mut bool,
    out_record: *mut u64,
    out_generation: *mut u32,
    out_has_entry: *mut bool,
    out_entry: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[
                out_has_copy.is_null(),
                out_record.is_null(),
                out_generation.is_null(),
                out_has_entry.is_null(),
                out_entry.is_null(),
            ]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.held_copy() {
                Some(copy) => {
                    // SAFETY: each checked non-NULL; the caller promises they are valid.
                    unsafe {
                        put(out_has_copy, true);
                        put(out_record, copy.id.0);
                        put(out_generation, copy.generation);
                        put(out_has_entry, copy.entry.is_some());
                        put(out_entry, copy.entry.map_or(0, |entry| entry.0));
                    }
                }
                None => {
                    // SAFETY: each checked non-NULL; the caller promises they are valid.
                    unsafe {
                        put(out_has_copy, false);
                        put(out_record, 0);
                        put(out_generation, 0);
                        put(out_has_entry, false);
                        put(out_entry, 0);
                    }
                }
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_track_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.track_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_track(
    session: *mut NuxMachineSession,
    index: usize,
    out_record: *mut u64,
    out_generation: *mut u32,
    out_counter: *mut u64,
    out_at: *mut i64,
    out_name: *mut NuxMachineStr,
    out_props: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[
                out_record.is_null(),
                out_generation.is_null(),
                out_counter.is_null(),
                out_at.is_null(),
                out_name.is_null(),
                out_props.is_null(),
            ]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(track) = held.session.track(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // The name, then the props, lent as one run of bytes until the
            // next call, as a report's bytes are.
            let split = track.name.len();
            let mut lent = track.name.into_bytes();
            lent.extend_from_slice(track.props.as_bytes());
            held.lent = lent;
            let (name, props) = held.lent.split_at(split);
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid. Both halves are whole UTF-8 strings, the name and the
            // props, borrowed from the session's lent bytes.
            unsafe {
                put(out_record, track.sent.record.0);
                put(out_generation, track.sent.generation);
                put(out_counter, track.sent.counter);
                put(out_at, track.at.0);
                put(out_name, NuxMachineStr { ptr: name.as_ptr(), len: name.len() });
                put(out_props, NuxMachineStr { ptr: props.as_ptr(), len: props.len() });
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `bytes` readable for `len`
/// bytes, NULL only when `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_taken(session: *mut NuxMachineSession, bytes: *const u8, len: usize) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `len` readable bytes.
            match unsafe { bytes_in(bytes, len) } {
                Some(bytes) => code(delivery.taken(bytes)),
                None => NUX_MACHINE_NULL_ARGUMENT,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_taken_number(session: *mut NuxMachineSession, taken_number: u64) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| code(delivery.taken_through(taken_number)))
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_ask_if_current(
    session: *mut NuxMachineSession,
    out_asks: *mut bool,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_asks.is_null(), out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let asks = held.session.ask_if_current();
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_asks, asks.is_some());
                lend(held, asks.unwrap_or_default(), out_bytes, out_len);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `bytes` readable for `len`
/// bytes, NULL only when `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_answer(session: *mut NuxMachineSession, bytes: *const u8, len: usize) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `len` readable bytes.
            match unsafe { bytes_in(bytes, len) } {
                Some(bytes) => code(delivery.answer(bytes)),
                None => NUX_MACHINE_NULL_ARGUMENT,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_call_ask_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.call_asks().len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_call_ask(
    session: *mut NuxMachineSession,
    index: usize,
    out_call: *mut NuxMachineCallId,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_call.is_null(), out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some((call, bytes)) = held.session.call_ask(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_call, NuxMachineCallId::of(call));
                lend(held, bytes, out_bytes, out_len);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_call_arrival(
    session: *mut NuxMachineSession,
    call: NuxMachineCallId,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match held.session.call_arrival(call.id()) {
                Ok(bytes) => {
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe { lend(held, bytes, out_bytes, out_len) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_call_arrival_json(
    session: *mut NuxMachineSession,
    call: NuxMachineCallId,
    out_send: *mut NuxMachineStr,
    out_arguments: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[out_send.is_null(), out_arguments.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match held.session.call_arrival_json(call.id()) {
                Ok((send, arguments)) => {
                    let split = send.len();
                    let mut lent = send.into_bytes();
                    lent.extend_from_slice(arguments.as_bytes());
                    held.lent = lent;
                    let (send_bytes, arg_bytes) = held.lent.split_at(split);
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid. Both halves are valid UTF-8 strings borrowed
                    // from the session's lent buffer.
                    unsafe {
                        put(out_send, NuxMachineStr { ptr: send_bytes.as_ptr(), len: send_bytes.len() });
                        put(out_arguments, NuxMachineStr { ptr: arg_bytes.as_ptr(), len: arg_bytes.len() });
                    }
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `bytes` readable for `len`
/// bytes, NULL only when `len` is 0; `out_answered` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_asked(
    session: *mut NuxMachineSession,
    call: NuxMachineCallId,
    bytes: *const u8,
    len: usize,
    now: i64,
    out_answered: *mut u32,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if out_answered.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: the caller promises `len` readable bytes.
            let Some(bytes) = (unsafe { bytes_in(bytes, len) }) else {
                return NUX_MACHINE_NULL_ARGUMENT;
            };
            match delivery.asked(call.id(), bytes, now) {
                Ok(answered) => {
                    let answered = match answered {
                        AskedAbout::Replied => NUX_MACHINE_ASKED_REPLIED,
                        AskedAbout::Waits => NUX_MACHINE_ASKED_WAITS,
                        AskedAbout::Offline => NUX_MACHINE_ASKED_OFFLINE,
                    };
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_answered, answered) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `bytes` readable for `len`
/// bytes, NULL only when `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_copy(session: *mut NuxMachineSession, bytes: *const u8, len: usize, now: i64) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            // SAFETY: the caller promises `len` readable bytes.
            match unsafe { bytes_in(bytes, len) } {
                Some(bytes) => code(delivery.copy(bytes, now)),
                None => NUX_MACHINE_NULL_ARGUMENT,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_wake_at(
    session: *const NuxMachineSession,
    index: usize,
    out_has_moment: *mut bool,
    out_moment: *mut i64,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_has_moment.is_null(), out_moment.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::WakeAt { at }) => {
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe {
                        put(out_has_moment, at.is_some());
                        put(out_moment, at.unwrap_or(0));
                    }
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_end(
    session: *const NuxMachineSession,
    index: usize,
    out_reason: *mut u32,
    out_has_fault: *mut bool,
    out_fault: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_reason.is_null(), out_has_fault.is_null(), out_fault.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::End { reason }) => {
                    let (why, fault) = match reason {
                        Ending::Finished => (NUX_MACHINE_END_FINISHED, None),
                        Ending::Exited => (NUX_MACHINE_END_EXITED, None),
                        Ending::Fault(code) => (NUX_MACHINE_END_FAULT, Some(code.as_str())),
                        // A call's record ends so, and only the server runs
                        // one: a client host refuses a server program at
                        // load, so no session's record ends this way.
                        Ending::Answered(_) | Ending::Failed(_) => return NUX_MACHINE_WRONG_KIND,
                        // A start that changed nothing is declined, its
                        // rows dropped: no row ends so.
                        Ending::Unstarted => return NUX_MACHINE_WRONG_KIND,
                    };
                    // SAFETY: each checked non-NULL; the caller promises they
                    // are valid.
                    unsafe {
                        put(out_reason, why);
                        put(out_has_fault, fault.is_some());
                        put(out_fault, fault.map_or(NuxMachineStr::NONE, NuxMachineStr::of));
                    }
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_kind` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_effect_note(
    session: *const NuxMachineSession,
    index: usize,
    out_kind: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_kind.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match row(s, index) {
                Ok(Row::Note { kind }) => {
                    let kind = match kind {
                        NoteKind::Started => NUX_MACHINE_NOTE_STARTED,
                        NoteKind::Shown => NUX_MACHINE_NOTE_SHOWN,
                        NoteKind::Ended => NUX_MACHINE_NOTE_ENDED,
                    };
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_kind, kind) };
                    NUX_MACHINE_OK
                }
                Ok(_) => NUX_MACHINE_WRONG_KIND,
                Err(status) => status,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_open` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_record_open(session: *const NuxMachineSession, out_open: *mut bool) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_open.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_open, s.record_open()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_waiting` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_is_waiting_web_surface(
    session: *const NuxMachineSession,
    out_waiting: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_waiting.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_waiting, s.is_waiting_web_surface()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_top_route(
    session: *const NuxMachineSession,
    out_has_route: *mut bool,
    out_route: *mut NuxMachineStr,
    out_instance: *mut u64,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_has_route.is_null(), out_route.is_null(), out_instance.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let top = s.top_route();
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_has_route, top.is_some());
                put(out_route, top.map_or(NuxMachineStr::NONE, |(route, _)| NuxMachineStr::of(route)));
                put(out_instance, top.map_or(0, |(_, instance)| instance));
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presented_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.presented_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presented(
    session: *const NuxMachineSession,
    index: usize,
    out_journey: *mut u64,
    out_instance: *mut u64,
    out_route: *mut NuxMachineStr,
    out_presentation: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_journey.is_null(), out_instance.is_null(), out_route.is_null(), out_presentation.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(shown) = s.presented(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_journey, shown.presentation.journey);
                put(out_instance, shown.presentation.instance);
                put(out_route, NuxMachineStr::of(shown.route));
                put(out_presentation, presentation(shown.presented_as));
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presented_detent_count(
    session: *const NuxMachineSession,
    index: usize,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(detents) = s.presented_detents(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, detents.len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presented_detent(
    session: *const NuxMachineSession,
    index: usize,
    nth: usize,
    out_kind: *mut u32,
    out_value: *mut f64,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_kind.is_null(), out_value.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(&one) = s.presented_detents(index).as_deref().and_then(|detents| detents.get(nth)) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let (kind, value) = detent(one);
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_kind, kind);
                put(out_value, value);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presented_swipe(
    session: *const NuxMachineSession,
    index: usize,
    out_kind: *mut u32,
    out_control: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_kind.is_null(), out_control.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(swipe) = s.presented_swipe(index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let (kind, control) = match swipe {
                SwipeDown::Unsaid => (NUX_MACHINE_SWIPE_UNSAID, NuxMachineStr::NONE),
                SwipeDown::None => (NUX_MACHINE_SWIPE_NONE, NuxMachineStr::NONE),
                SwipeDown::Control(control) => (NUX_MACHINE_SWIPE_CONTROL, NuxMachineStr::of(control)),
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_kind, kind);
                put(out_control, control);
            }
            NUX_MACHINE_OK
        })
    })
}

/// The gesture a code names (`NUX_MACHINE_GESTURE_*`).
fn gesture(code: u32) -> Option<Gesture> {
    match code {
        NUX_MACHINE_GESTURE_DOWN => Some(Gesture::Down),
        NUX_MACHINE_GESTURE_BACK => Some(Gesture::Back),
        _ => None,
    }
}

/// The code of what a swipe does (`NUX_MACHINE_SWIPE_*`).
fn swipe_does(does: SwipeDoes) -> u32 {
    match does {
        SwipeDoes::Stays => NUX_MACHINE_SWIPE_STAYS,
        SwipeDoes::Presses { .. } => NUX_MACHINE_SWIPE_PRESSES,
        SwipeDoes::PressesInteractive { .. } => NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE,
        SwipeDoes::Closes { .. } => NUX_MACHINE_SWIPE_CLOSES,
    }
}

/// # Safety
/// `session` must be NULL or a live session; `out_does` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_swipe_would(
    session: *const NuxMachineSession,
    index: usize,
    gesture_code: u32,
    out_does: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_does.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(gesture) = gesture(gesture_code) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            let Some(does) = s.swipe_would(index, gesture) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_does, swipe_does(does)) };
            NUX_MACHINE_OK
        })
    })
}

/// The address a host hands, as UTF-8: `length` bytes at `address`, none
/// when `length` is 0.
///
/// # Safety
/// `address` readable for `length` bytes when `length` is not 0.
unsafe fn address_of<'a>(address: *const u8, length: usize) -> Result<&'a str, u32> {
    let bytes: &[u8] = match (length, address.is_null()) {
        (0, _) => &[],
        (_, true) => return Err(NUX_MACHINE_NULL_ARGUMENT),
        // SAFETY: the caller promises `length` readable bytes.
        (len, false) => unsafe { core::slice::from_raw_parts(address, len) },
    };
    core::str::from_utf8(bytes).map_err(|_| NUX_MACHINE_NOT_UTF8)
}

/// # Safety
/// `session` must be NULL or a live session; `address` readable for
/// `length` bytes when `length` is not 0; `out_takes` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_navigate_would(
    session: *const NuxMachineSession,
    address: *const u8,
    length: usize,
    out_takes: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_takes.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: the caller promises `length` readable bytes.
            let address = match unsafe { address_of(address, length) } {
                Ok(address) => address,
                Err(found) => return found,
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_takes, s.navigate_would(address)) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `address` readable for
/// `length` bytes when `length` is not 0; `out_taken` valid for a write.
/// It delivers only when the address is taken, so the rows are left as
/// they were when it is not and on every status that stops it before a
/// delivery: it begins its delivery in the session
/// ([`Session::navigate`]), not through `delivering`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_navigate(
    session: *mut NuxMachineSession,
    address: *const u8,
    length: usize,
    now: i64,
    out_taken: *mut bool,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            if out_taken.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: the caller promises `length` readable bytes.
            let address = match unsafe { address_of(address, length) } {
                Ok(address) => address,
                Err(found) => return found,
            };
            match s.navigate(address, now) {
                Ok(taken) => {
                    // SAFETY: checked non-NULL; the caller promises it is
                    // valid.
                    unsafe { put(out_taken, taken) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_did` valid for a write.
/// It delivers only when the answer is a press or a close, so the rows are
/// left as they were on `NUX_MACHINE_SWIPE_STAYS` and on every status that
/// stops it before a delivery: it begins its delivery in the session
/// ([`Session::swipe`]), not through `delivering`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_swipe(
    session: *mut NuxMachineSession,
    index: usize,
    gesture_code: u32,
    now: i64,
    out_did: *mut u32,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            if out_did.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(gesture) = gesture(gesture_code) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            let Some(result) = s.swipe(index, gesture, now) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            match result {
                Ok(does) => {
                    // SAFETY: checked non-NULL; the caller promises it is
                    // valid.
                    unsafe { put(out_did, swipe_does(does)) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `name`'s bytes readable;
/// `out_value` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_slot(
    session: *const NuxMachineSession,
    name: NuxMachineStr,
    out_value: *mut NuxMachineValue,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_value.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: the caller promises the bytes are readable.
            let name = match unsafe { name.read() } {
                Ok(name) => name,
                Err(status) => return status,
            };
            match s.slot(name) {
                Ok(value) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_value, NuxMachineValue::of_slot(value)) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_records(
    session: *const NuxMachineSession,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_bytes.is_null(), out_len.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let records = s.records();
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_bytes, records.as_ptr());
                put(out_len, records.len());
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_artboard` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_artboard(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_artboard: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_artboard.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.artboard(session::Presentation { journey, instance }).map(usize::try_from) {
                Ok(Ok(artboard)) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_artboard, artboard) };
                    NUX_MACHINE_OK
                }
                Ok(Err(_)) => NUX_MACHINE_NO_ARTBOARD,
                Err(found) => status(found),
            }
        })
    })
}

/// Resolved system status bar and home/navigation bar appearance for a
/// presented screen.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NuxMachineSystemBars {
    pub status_light_ink: bool,
    pub status_visible: bool,
    pub home_light_ink: bool,
    pub home_auto_hide: bool,
}

/// # Safety
/// `session` must be NULL or a live session; `out_bars` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_system_bars(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_bars: *mut NuxMachineSystemBars,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_bars.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.system_bars(session::Presentation { journey, instance }) {
                Ok(bars) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe {
                        put(
                            out_bars,
                            NuxMachineSystemBars {
                                status_light_ink: bars.status_light_ink,
                                status_visible: bars.status_visible,
                                home_light_ink: bars.home_light_ink,
                                home_auto_hide: bars.home_auto_hide,
                            },
                        )
                    };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_argb` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_canvas(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_argb: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_argb.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.canvas(session::Presentation { journey, instance }) {
                Ok(argb) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_argb, argb) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_holds` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_holds_writes(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_holds: *mut bool,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_holds.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.holds_writes(session::Presentation { journey, instance }) {
                Ok(holds) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_holds, holds) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_asset_count(session: *const NuxMachineSession, out_count: *mut usize) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.assets().len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_asset(
    session: *const NuxMachineSession,
    position: usize,
    out_kind: *mut u32,
    out_path: *mut NuxMachineStr,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_kind.is_null(), out_path.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(asset) = s.assets().get(position) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let (kind, path) = match asset {
                SceneAsset::PlatformFont { italic: false } => (NUX_MACHINE_ASSET_PLATFORM_FONT, NuxMachineStr::NONE),
                SceneAsset::PlatformFont { italic: true } => (NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC, NuxMachineStr::NONE),
                SceneAsset::Font { path } => (NUX_MACHINE_ASSET_FONT, NuxMachineStr::of(path)),
                SceneAsset::Picture { path, .. } => (NUX_MACHINE_ASSET_PICTURE, NuxMachineStr::of(path)),
                SceneAsset::Video { path, .. } => (NUX_MACHINE_ASSET_VIDEO, NuxMachineStr::of(path)),
                SceneAsset::Script { path } => (NUX_MACHINE_ASSET_SCRIPT, NuxMachineStr::of(path)),
                SceneAsset::Shader { path } => (NUX_MACHINE_ASSET_SHADER, NuxMachineStr::of(path)),
                SceneAsset::Model3d { path } => (NUX_MACHINE_ASSET_MODEL3D, NuxMachineStr::of(path)),
                SceneAsset::Audio { path } => (NUX_MACHINE_ASSET_AUDIO, NuxMachineStr::of(path)),
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_kind, kind);
                put(out_path, path);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_asset_dimensions(
    session: *const NuxMachineSession,
    position: usize,
    out_width: *mut u32,
    out_height: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_width.is_null(), out_height.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(asset) = s.assets().get(position) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let (width, height) = match asset {
                SceneAsset::Picture { width, height, .. } | SceneAsset::Video { width, height, .. } => (*width, *height),
                SceneAsset::PlatformFont { .. }
                | SceneAsset::Font { .. }
                | SceneAsset::Script { .. }
                | SceneAsset::Shader { .. }
                | SceneAsset::Model3d { .. }
                | SceneAsset::Audio { .. } => (0, 0),
            };
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid.
            unsafe {
                put(out_width, width);
                put(out_height, height);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_component_artboard_count(
    session: *const NuxMachineSession,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_count, s.scene_component_artboard_count()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn nux_machine_scene_component_artboard(
    session: *mut NuxMachineSession,
    index: usize,
    fallback_width: f32,
    fallback_height: f32,
    out_name: *mut NuxMachineStr,
    out_width: *mut f32,
    out_height: *mut f32,
    out_nxcb: *mut *const u8,
    out_nxcb_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        with_held(session, |held| {
            if any_null(&[
                out_name.is_null(),
                out_width.is_null(),
                out_height.is_null(),
                out_nxcb.is_null(),
                out_nxcb_len.is_null(),
            ]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let artboard = match held
                .session
                .scene_component_artboard(index, fallback_width, fallback_height)
            {
                Ok(Some(artboard)) => artboard,
                Ok(None) => return NUX_MACHINE_OUT_OF_RANGE,
                Err(found) => return status(found),
            };
            // Pack `name` followed by `nxcb` in `held.lent` so both borrowed
            // views stay valid until the next call on the session (rule 3).
            let split = artboard.name.len();
            let mut lent = Vec::with_capacity(split.saturating_add(artboard.nxcb.len()));
            lent.extend_from_slice(artboard.name.as_bytes());
            lent.extend_from_slice(&artboard.nxcb);
            held.lent = lent;
            let (name, nxcb) = held.lent.split_at(split);
            // SAFETY: each checked non-NULL; the caller promises they are
            // valid. `name` is valid UTF-8 and both slices point into
            // `held.lent` (even when `nxcb` is empty, `nxcb.as_ptr()` is a
            // valid non-NULL pointer within `held.lent`).
            unsafe {
                put(out_name, NuxMachineStr { ptr: name.as_ptr(), len: name.len() });
                put(out_width, artboard.width);
                put(out_height, artboard.height);
                put(out_nxcb, nxcb.as_ptr());
                put(out_nxcb_len, nxcb.len());
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_set_now(session: *mut NuxMachineSession, now: i64) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            s.set_now(now);
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `calls` readable as this
/// header's whole `NuxMachineSceneWriterCalls` (the table carries no size,
/// so hosts are built against the header of the library they link);
/// `out_driver` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_driver(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    calls: *const NuxMachineSceneWriterCalls,
    out_driver: *mut NuxMachinePlayerDriver,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            if any_null(&[calls.is_null(), out_driver.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let presentation = match s.driver_for(session::Presentation { journey, instance }) {
                Ok(presentation) => presentation,
                Err(found) => return status(found),
            };
            let Some(number) = number_of(session) else {
                return NUX_MACHINE_NOT_A_SESSION;
            };
            // SAFETY: checked non-NULL; the caller promises it is readable.
            let table = unsafe { calls.read() };
            match driver::hand_out(session as usize, number, presentation, &table) {
                Some(handed) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_driver, handed) };
                    NUX_MACHINE_OK
                }
                None => NUX_MACHINE_NULL_ARGUMENT,
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_instance` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_native_page(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_instance: *mut u64,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_instance.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.native_page(session::Presentation { journey, instance }) {
                Ok(page) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_instance, page.instance) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_len` valid for a write;
/// `out_key` valid for `capacity` bytes of writes when `capacity` is not 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_key(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_key: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_len.is_null() || (capacity != 0 && out_key.is_null()) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let key = match s.row_key(session::Presentation { journey, instance }) {
                Ok(key) => key,
                Err(found) => return status(found),
            };
            // SAFETY: checked non-NULL; the caller promises it is valid.
            unsafe { put(out_len, key.len()) };
            if capacity < key.len() {
                return NUX_MACHINE_OUT_OF_RANGE;
            }
            // SAFETY: checked non-NULL with room for the key; the caller
            // promises `capacity` writable bytes.
            unsafe { core::ptr::copy_nonoverlapping(key.as_ptr(), out_key, key.len()) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_name` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_page_list(session: *const NuxMachineSession, out_name: *mut NuxMachineStr) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_name.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.page_list() {
                Ok(name) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_name, NuxMachineStr::of(name)) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_held` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_phase(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    phase: u32,
    out_held: *mut bool,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            if out_held.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let phase = match phase {
                NUX_MACHINE_PHASE_IDLE => Phase::Idle,
                NUX_MACHINE_PHASE_ENTERING => Phase::Entering,
                NUX_MACHINE_PHASE_EXITING => Phase::Exiting,
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            match s.write_phase(session::Presentation { journey, instance }, phase) {
                Ok(held) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_held, held) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_started` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_begin_interactive(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    gesture_code: u32,
    out_started: *mut bool,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            if out_started.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let Some(gesture) = gesture(gesture_code) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            match s.presentation_begin_interactive(session::Presentation { journey, instance }, gesture) {
                Ok(started) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_started, started) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_scrub(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    progress: f32,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            code(s.presentation_scrub(session::Presentation { journey, instance }, progress))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_release(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    commit: bool,
    velocity: f32,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            code(s.presentation_release(session::Presentation { journey, instance }, commit, velocity))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_force_settle_interactive(
    session: *mut NuxMachineSession,
) -> u32 {
    ffi_guard(|| with_session(session, |s| code(s.presentation_force_settle_interactive())))
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_begin_native_interactive(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            code(s.presentation_begin_native_interactive(session::Presentation { journey, instance }))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_end_native_interactive(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
) -> u32 {
    ffi_guard(|| {
        with_session(session, |s| {
            code(s.presentation_end_native_interactive(session::Presentation { journey, instance }))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_presentation_settled(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            code(delivery.presentation_settled(session::Presentation { journey, instance }, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; every out pointer valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_half(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_done: *mut bool,
    out_half: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if any_null(&[out_done.is_null(), out_half.is_null()]) {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.half(session::Presentation { journey, instance }) {
                Ok(half) => {
                    let number = match half {
                        None => 0,
                        Some(Half::Entered) => NUX_MACHINE_HALF_ENTERED,
                        Some(Half::Exited) => NUX_MACHINE_HALF_EXITED,
                    };
                    // SAFETY: each checked non-NULL; the caller promises
                    // they are valid.
                    unsafe {
                        put(out_done, half.is_some());
                        put(out_half, number);
                    }
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// The step a row plays inside its native page
/// (`nux_machine_scene_row_step`): its style (`NUX_MACHINE_ROW_STEP_*`);
/// for a named step, the other row's instance, the step's name, borrowed,
/// and its length; for the plain fade, each half's length.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineRowStep {
    pub struct_size: u32,
    pub style: u32,
    pub other: u64,
    pub name: NuxMachineStr,
    pub length_ms: u32,
    pub entering_ms: u32,
    pub exiting_ms: u32,
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `out` valid for a
/// read of its size and a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_step(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out: *mut NuxMachineRowStep,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; such a struct starts with its size,
            // readable.
            let size = unsafe { out.cast::<u32>().read() };
            if usize::try_from(size).unwrap_or(0) < size_of::<NuxMachineRowStep>() {
                return NUX_MACHINE_ROW_STEP_DOES_NOT_FIT;
            }
            let step = match s.row_step(session::Presentation { journey, instance }) {
                Ok(step) => step,
                Err(found) => return status(found),
            };
            let mut read = NuxMachineRowStep {
                struct_size: u32::try_from(size_of::<NuxMachineRowStep>()).unwrap_or(u32::MAX),
                style: NUX_MACHINE_ROW_STEP_CUT,
                other: 0,
                name: NuxMachineStr::NONE,
                length_ms: 0,
                entering_ms: 0,
                exiting_ms: 0,
            };
            match step {
                session::RowStep::Cut => {}
                session::RowStep::Fade(halves) => {
                    read.style = NUX_MACHINE_ROW_STEP_FADE;
                    read.entering_ms = halves.entering_ms;
                    read.exiting_ms = halves.exiting_ms;
                }
                session::RowStep::Move { other, length_ms } => {
                    read.style = NUX_MACHINE_ROW_STEP_MOVE;
                    read.other = other;
                    read.length_ms = length_ms;
                }
                session::RowStep::FadeCarrying { halves, other } => {
                    read.style = NUX_MACHINE_ROW_STEP_FADE;
                    read.entering_ms = halves.entering_ms;
                    read.exiting_ms = halves.exiting_ms;
                    read.other = other;
                }
            }
            // SAFETY: checked non-NULL and at least this struct's size; the
            // caller promises it is valid.
            unsafe { put(out, read) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_begun(session: *mut NuxMachineSession, journey: u64, instance: u64, now: i64) -> u32 {
    ffi_guard(|| delivering(session, |delivery| code(delivery.row_begun(session::Presentation { journey, instance }, now))))
}

/// # Safety
/// `session` must be NULL or a live session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_row_left(session: *mut NuxMachineSession, journey: u64, instance: u64) -> u32 {
    ffi_guard(|| with_session(session, |s| code(s.left(session::Presentation { journey, instance }))))
}

/// One platform control island (`nux_machine_scene_island`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineIsland {
    pub struct_size: u32,
    pub r#box: NuxMachineSceneObject,
    pub field: u32,
    pub has_placeholder: u32,
    pub placeholder: u32,
    pub kind: u32,
    pub field_created_id: u64,
    pub placeholder_created_id: u64,
    pub control_kind: u8,
    pub _reserved_control_pad: [u8; 7],
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
}

/// One engine-drawn `input` (`appearance="custom"`), returned by
/// `nux_machine_scene_drawn_field`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineDrawnField {
    pub struct_size: u32,
    pub r#box: NuxMachineSceneObject,
    pub field: u32,
    pub has_placeholder: u32,
    pub placeholder: u32,
    pub kind: u32,
    pub field_created_id: u64,
    pub placeholder_created_id: u64,
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
}

/// Live evaluated state of a platform island (`nux_machine_scene_island_state`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineIslandState {
    pub struct_size: u32,
    pub control_kind: u8,
    pub disabled: bool,
    pub checked: bool,
    pub has_slider_step: bool,
    pub slider_value: f64,
    pub slider_min: f64,
    pub slider_max: f64,
    pub slider_step: f64,
    pub label: *const u8,
    pub label_len: usize,
    pub placeholder: *const u8,
    pub placeholder_len: usize,
    pub select_value: *const u8,
    pub select_value_len: usize,
    pub option_count: usize,
    /// Declarative desired focus state (`focus=<boolean>`):
    /// `0` = unbound, `1` = `false` (blur), `2` = `true` (focus).
    pub focus_desired: u8,
}

/// First published size of `NuxMachineIslandState` (through `option_count`),
/// kept so callers compiled before `focus_desired` remain ABI-compatible.
const NUX_MACHINE_ISLAND_STATE_MIN_SIZE: usize =
    core::mem::offset_of!(NuxMachineIslandState, option_count) + size_of::<usize>();

/// One live `option` of a platform `select` island (`nux_machine_scene_island_option`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineIslandOption {
    pub struct_size: u32,
    pub value: *const u8,
    pub value_len: usize,
    pub label: *const u8,
    pub label_len: usize,
    pub disabled: bool,
}

/// First published size of `NuxMachineIsland` (through `kind`), kept so older
/// callers remain ABI-compatible while newer callers read `field_created_id`,
/// `placeholder_created_id`, and `control_kind`.
const NUX_MACHINE_ISLAND_MIN_SIZE: usize = core::mem::offset_of!(NuxMachineIsland, kind) + size_of::<u32>();
/// Size of `NuxMachineIsland` through `placeholder_created_id` (before `control_kind`).
const NUX_MACHINE_ISLAND_CREATED_SIZE: usize = core::mem::offset_of!(NuxMachineIsland, placeholder_created_id) + size_of::<u64>();
/// Size of `NuxMachineIsland` through `control_kind`.
const NUX_MACHINE_ISLAND_CONTROL_SIZE: usize = core::mem::offset_of!(NuxMachineIsland, control_kind) + size_of::<u8>();
/// Minimum `NuxMachineDrawnField` size (before `autofocus`, `autocomplete`, `return_key`).
const NUX_MACHINE_DRAWN_FIELD_MIN_SIZE: usize = core::mem::offset_of!(NuxMachineDrawnField, placeholder_created_id) + size_of::<u64>();

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a
/// write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_island_count(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.islands(session::Presentation { journey, instance }) {
                Ok(islands) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, islands.count()) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `out` readable for
/// its `struct_size` and valid for a write of `NuxMachineIsland`.
/// Returns how many bytes `nux_machine_scene_island` may write into a caller's
/// `NuxMachineIsland` buffer of `caller_size` bytes, or `None` when the buffer
/// is too small to represent `r#box`, `field`, and `placeholder` without
/// truncating command-created ids.
fn island_write_size(
    caller_size: usize,
    r#box: SceneTarget,
    field: SceneTarget,
    placeholder: Option<SceneTarget>,
    control_kind: u8,
) -> Option<usize> {
    if caller_size < NUX_MACHINE_ISLAND_MIN_SIZE {
        return None;
    }
    let needs_created_ids = matches!(r#box, SceneTarget::Created(_))
        || matches!(field, SceneTarget::Created(_))
        || matches!(placeholder, Some(SceneTarget::Created(_)));
    if needs_created_ids && caller_size < NUX_MACHINE_ISLAND_CREATED_SIZE {
        return None;
    }
    if control_kind != NUX_MACHINE_ISLAND_CONTROL_INPUT && caller_size < NUX_MACHINE_ISLAND_CONTROL_SIZE {
        return None;
    }
    Some(caller_size.min(size_of::<NuxMachineIsland>()))
}

/// # Safety
/// `session` must be NULL or a live session; `out` must be NULL or readable
/// for the size it starts with and writable for that many bytes. Only the
/// starting size is read before it is checked.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_island(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    index: usize,
    out: *mut NuxMachineIsland,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; such a struct starts with its size,
            // readable.
            let size = unsafe { out.cast::<u32>().read() };
            let caller_size = usize::try_from(size).unwrap_or(0);
            if caller_size < NUX_MACHINE_ISLAND_MIN_SIZE {
                return NUX_MACHINE_ISLAND_DOES_NOT_FIT;
            }
            let island = match s.islands(session::Presentation { journey, instance }) {
                Ok(mut islands) => islands.nth(index),
                Err(found) => return status(found),
            };
            let Some(island) = island else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let Some(write_size) = island_write_size(caller_size, island.r#box, island.field, island.placeholder, island.control_kind) else {
                return NUX_MACHINE_ISLAND_DOES_NOT_FIT;
            };
            let (field, field_created_id) = match island.field {
                SceneTarget::Loaded(local_id) => (local_id, 0),
                SceneTarget::Created(id) => (0, id),
            };
            let (placeholder, placeholder_created_id) = match island.placeholder {
                Some(SceneTarget::Loaded(local_id)) => (local_id, 0),
                Some(SceneTarget::Created(id)) => (0, id),
                None => (0, 0),
            };
            let read = NuxMachineIsland {
                struct_size: u32::try_from(write_size).unwrap_or(u32::MAX),
                r#box: island.object(island.r#box),
                field,
                has_placeholder: u32::from(island.placeholder.is_some()),
                placeholder,
                kind: u32::from(island.kind),
                field_created_id,
                placeholder_created_id,
                control_kind: island.control_kind,
                _reserved_control_pad: [0; 7],
                autofocus: island.autofocus,
                autocomplete: island.autocomplete,
                return_key: island.return_key,
            };
            // SAFETY: checked non-NULL and at least `NUX_MACHINE_ISLAND_MIN_SIZE`;
            // copy only `write_size` bytes so callers built against the earlier
            // header size do not get written past their struct.
            unsafe {
                core::ptr::copy_nonoverlapping((&raw const read).cast::<u8>(), out.cast::<u8>(), write_size);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_state` must be NULL or readable
/// for its leading `struct_size` and writable for `size_of::<NuxMachineIslandState>()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_island_state(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    index: usize,
    out_state: *mut NuxMachineIslandState,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_state.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; leading `u32` is `struct_size`.
            let size = unsafe { out_state.cast::<u32>().read() };
            let caller_size = usize::try_from(size).unwrap_or(0);
            if caller_size < NUX_MACHINE_ISLAND_STATE_MIN_SIZE {
                return NUX_MACHINE_ISLAND_DOES_NOT_FIT;
            }
            let write_size = caller_size.min(size_of::<NuxMachineIslandState>());
            let island = match s.islands(session::Presentation { journey, instance }) {
                Ok(mut islands) => islands.nth(index),
                Err(found) => return status(found),
            };
            let Some(island) = island else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let st = &island.state;
            let focus_desired = match st.focus_desired {
                None => 0u8,
                Some(false) => 1u8,
                Some(true) => 2u8,
            };
            let read = NuxMachineIslandState {
                struct_size: u32::try_from(write_size).unwrap_or(u32::MAX),
                control_kind: st.control_kind,
                disabled: st.disabled,
                checked: st.checked,
                has_slider_step: st.slider_step.is_some(),
                slider_value: st.slider_value,
                slider_min: st.slider_min,
                slider_max: st.slider_max,
                slider_step: st.slider_step.unwrap_or(0.0),
                label: if st.label.is_empty() { core::ptr::null() } else { st.label.as_ptr() },
                label_len: st.label.len(),
                placeholder: if st.placeholder.is_empty() { core::ptr::null() } else { st.placeholder.as_ptr() },
                placeholder_len: st.placeholder.len(),
                select_value: if st.select_value.is_empty() { core::ptr::null() } else { st.select_value.as_ptr() },
                select_value_len: st.select_value.len(),
                option_count: st.options.len(),
                focus_desired,
            };
            // SAFETY: checked non-NULL and at least `NUX_MACHINE_ISLAND_STATE_MIN_SIZE`.
            unsafe {
                core::ptr::copy_nonoverlapping((&raw const read).cast::<u8>(), out_state.cast::<u8>(), write_size);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_option` must be NULL or readable
/// for its leading `struct_size` and writable for `size_of::<NuxMachineIslandOption>()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_island_option(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    island_index: usize,
    option_index: usize,
    out_option: *mut NuxMachineIslandOption,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_option.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; leading `u32` is `struct_size`.
            let size = unsafe { out_option.cast::<u32>().read() };
            let caller_size = usize::try_from(size).unwrap_or(0);
            if caller_size < size_of::<NuxMachineIslandOption>() {
                return NUX_MACHINE_ISLAND_DOES_NOT_FIT;
            }
            let island = match s.islands(session::Presentation { journey, instance }) {
                Ok(mut islands) => islands.nth(island_index),
                Err(found) => return status(found),
            };
            let Some(island) = island else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let Some(opt) = island.state.options.get(option_index) else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let read = NuxMachineIslandOption {
                struct_size: u32::try_from(size_of::<NuxMachineIslandOption>()).unwrap_or(u32::MAX),
                value: if opt.value.is_empty() { core::ptr::null() } else { opt.value.as_ptr() },
                value_len: opt.value.len(),
                label: if opt.label.is_empty() { core::ptr::null() } else { opt.label.as_ptr() },
                label_len: opt.label.len(),
                disabled: opt.disabled,
            };
            // SAFETY: checked non-NULL and at least `size_of::<NuxMachineIslandOption>()`.
            unsafe { put(out_option, read) };
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out_count` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_drawn_field_count(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    out_count: *mut usize,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out_count.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            match s.drawn_fields(session::Presentation { journey, instance }) {
                Ok(fields) => {
                    // SAFETY: checked non-NULL; the caller promises it is valid.
                    unsafe { put(out_count, fields.count()) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; `out` must be NULL or readable
/// for its leading `struct_size` and writable for `size_of::<NuxMachineDrawnField>()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_drawn_field(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    index: usize,
    out: *mut NuxMachineDrawnField,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if out.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; leading `u32` is `struct_size`.
            let size = unsafe { out.cast::<u32>().read() };
            let caller_size = usize::try_from(size).unwrap_or(0);
            if caller_size < NUX_MACHINE_DRAWN_FIELD_MIN_SIZE {
                return NUX_MACHINE_ISLAND_DOES_NOT_FIT;
            }
            let drawn = match s.drawn_fields(session::Presentation { journey, instance }) {
                Ok(mut fields) => fields.nth(index),
                Err(found) => return status(found),
            };
            let Some(drawn) = drawn else {
                return NUX_MACHINE_OUT_OF_RANGE;
            };
            let write_size = caller_size.min(size_of::<NuxMachineDrawnField>());
            let (field, field_created_id) = match drawn.field {
                SceneTarget::Loaded(local_id) => (local_id, 0),
                SceneTarget::Created(id) => (0, id),
            };
            let (placeholder, placeholder_created_id) = match drawn.placeholder {
                Some(SceneTarget::Loaded(local_id)) => (local_id, 0),
                Some(SceneTarget::Created(id)) => (0, id),
                None => (0, 0),
            };
            let read = NuxMachineDrawnField {
                struct_size: u32::try_from(write_size).unwrap_or(u32::MAX),
                r#box: drawn.object(drawn.r#box),
                field,
                has_placeholder: u32::from(drawn.placeholder.is_some()),
                placeholder,
                kind: u32::from(drawn.kind),
                field_created_id,
                placeholder_created_id,
                autofocus: drawn.autofocus,
                autocomplete: drawn.autocomplete,
                return_key: drawn.return_key,
            };
            // SAFETY: checked non-NULL and at least `NUX_MACHINE_DRAWN_FIELD_MIN_SIZE`;
            // copy only `write_size` bytes so older callers are not overrun.
            unsafe {
                core::ptr::copy_nonoverlapping((&raw const read).cast::<u8>(), out.cast::<u8>(), write_size);
            }
            NUX_MACHINE_OK
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `field` readable as
/// `NuxMachineSceneObject` says, its path and row keys included; `text`
/// readable for `text_len` bytes when `text_len` is not 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_control(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    field: *const NuxMachineSceneObject,
    event: u32,
    text: *const u8,
    text_len: usize,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if field.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; the caller promises the rest.
            let Some((path, local_id)) = (unsafe { driver::read_object(field) }) else {
                return NUX_MACHINE_CONTROL_DOES_NOT_FIT;
            };
            // SAFETY: `driver::read_object` verified `field` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*field).object_kind, (*field).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => SceneTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_NOT_AN_ISLAND,
                },
                2 => SceneTarget::Created(created_id),
                _ => return NUX_MACHINE_NOT_AN_ISLAND,
            };
            let bytes: &[u8] = match (text_len, text.is_null()) {
                (0, _) => &[],
                (_, true) => return NUX_MACHINE_NULL_ARGUMENT,
                // SAFETY: the caller promises `text_len` readable bytes.
                (len, false) => unsafe { core::slice::from_raw_parts(text, len) },
            };
            let control = match event {
                NUX_MACHINE_CONTROL_CHANGE => match core::str::from_utf8(bytes) {
                    Ok(text) => Control::Change(text),
                    Err(_) => return NUX_MACHINE_NOT_UTF8,
                },
                NUX_MACHINE_CONTROL_SUBMIT if bytes.is_empty() => Control::Submit,
                NUX_MACHINE_CONTROL_PRESS if bytes.is_empty() => Control::Press,
                NUX_MACHINE_CONTROL_TOGGLE => match core::str::from_utf8(bytes) {
                    Ok("true") => Control::Toggle(true),
                    Ok("false") => Control::Toggle(false),
                    Ok(_) => return NUX_MACHINE_CONTROL_DOES_NOT_FIT,
                    Err(_) => return NUX_MACHINE_NOT_UTF8,
                },
                NUX_MACHINE_CONTROL_SLIDE => match core::str::from_utf8(bytes) {
                    Ok(text) => match text.parse::<f64>() {
                        Ok(val) if val.is_finite() => Control::Slide(val),
                        _ => return NUX_MACHINE_CONTROL_DOES_NOT_FIT,
                    },
                    Err(_) => return NUX_MACHINE_NOT_UTF8,
                },
                NUX_MACHINE_CONTROL_SELECT => match core::str::from_utf8(bytes) {
                    Ok(text) => Control::Select(text),
                    Err(_) => return NUX_MACHINE_NOT_UTF8,
                },
                NUX_MACHINE_CONTROL_BLUR if bytes.is_empty() => Control::Blur,
                _ => return NUX_MACHINE_CONTROL_DOES_NOT_FIT,
            };
            code(delivery.control(session::Presentation { journey, instance }, &path, target, control, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `object` readable as
/// `NuxMachineSceneObject` says, its path and row keys included.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_swipe(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    object: *const NuxMachineSceneObject,
    direction: u32,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if object.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let direction = match direction {
                NUX_MACHINE_SCENE_SWIPE_RIGHT => SwipeDirection::Right,
                NUX_MACHINE_SCENE_SWIPE_LEFT => SwipeDirection::Left,
                NUX_MACHINE_SCENE_SWIPE_DOWN => SwipeDirection::Down,
                NUX_MACHINE_SCENE_SWIPE_UP => SwipeDirection::Up,
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            // SAFETY: checked non-NULL; `driver::read_object` checks `struct_size`
            // before reading the struct, its path, and its row keys.
            let Some((path, local_id)) = (unsafe { driver::read_object(object) }) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            // SAFETY: `driver::read_object` verified `object` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*object).object_kind, (*object).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => SwipeTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_WRONG_KIND,
                },
                2 => SwipeTarget::Created(created_id),
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            code(delivery.scene_swipe(session::Presentation { journey, instance }, target, direction, &path, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `object` readable as
/// `NuxMachineSceneObject` says, its path and row keys included.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_press(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    object: *const NuxMachineSceneObject,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if object.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; `driver::read_object` checks `struct_size`
            // before reading the struct, its path, and its row keys.
            let Some((path, local_id)) = (unsafe { driver::read_object(object) }) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            // SAFETY: `driver::read_object` verified `object` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*object).object_kind, (*object).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => PressTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_WRONG_KIND,
                },
                2 => PressTarget::Created(created_id),
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            code(delivery.scene_press(session::Presentation { journey, instance }, target, &path, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `object` readable as
/// `NuxMachineSceneObject` says, its path and row keys included.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_slide(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    object: *const NuxMachineSceneObject,
    normalized: f64,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if object.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            if !normalized.is_finite() {
                return NUX_MACHINE_CONTROL_DOES_NOT_FIT;
            }
            // SAFETY: checked non-NULL; `driver::read_object` checks `struct_size`
            // before reading the struct, its path, and its row keys.
            let Some((path, local_id)) = (unsafe { driver::read_object(object) }) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            // SAFETY: `driver::read_object` verified `object` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*object).object_kind, (*object).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => PressTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_WRONG_KIND,
                },
                2 => PressTarget::Created(created_id),
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            code(delivery.scene_slide(session::Presentation { journey, instance }, target, &path, normalized, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `object` readable as
/// `NuxMachineSceneObject` says, its path and row keys included.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_scene_video_event(
    session: *mut NuxMachineSession,
    journey: u64,
    instance: u64,
    object: *const NuxMachineSceneObject,
    event: u32,
    seconds: f64,
    now: i64,
) -> u32 {
    ffi_guard(|| {
        delivering(session, |delivery| {
            if object.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            let event = match event {
                NUX_MACHINE_VIDEO_EVENT_ENDED => session::VideoEvent::Ended,
                NUX_MACHINE_VIDEO_EVENT_PAUSE => session::VideoEvent::Pause,
                NUX_MACHINE_VIDEO_EVENT_PLAYING => session::VideoEvent::Playing,
                NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE => {
                    if !seconds.is_finite() || seconds < 0.0 {
                        return NUX_MACHINE_WRONG_KIND;
                    }
                    session::VideoEvent::TimeUpdate(seconds)
                }
                NUX_MACHINE_VIDEO_EVENT_DURATIONCHANGE => {
                    if !seconds.is_finite() || seconds < 0.0 {
                        return NUX_MACHINE_WRONG_KIND;
                    }
                    session::VideoEvent::DurationChange(seconds)
                }
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            // SAFETY: checked non-NULL; `driver::read_object` checks `struct_size`
            // before reading the struct, its path, and its row keys.
            let Some((path, local_id)) = (unsafe { driver::read_object(object) }) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            // SAFETY: `driver::read_object` verified `object` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*object).object_kind, (*object).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => SceneTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_WRONG_KIND,
                },
                2 => SceneTarget::Created(created_id),
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            code(delivery.scene_video_event(session::Presentation { journey, instance }, target, event, &path, now))
        })
    })
}

/// # Safety
/// `session` must be NULL or a live session; a non-NULL `object` readable as
/// `NuxMachineSceneObject` says; `out_flags` valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_video_events_armed(
    session: *const NuxMachineSession,
    journey: u64,
    instance: u64,
    object: *const NuxMachineSceneObject,
    out_flags: *mut u32,
) -> u32 {
    ffi_guard(|| {
        reading(session, |s| {
            if object.is_null() || out_flags.is_null() {
                return NUX_MACHINE_NULL_ARGUMENT;
            }
            // SAFETY: checked non-NULL; `driver::read_object` checks `struct_size`
            // before reading the struct, its path, and its row keys.
            let Some((path, local_id)) = (unsafe { driver::read_object(object) }) else {
                return NUX_MACHINE_WRONG_KIND;
            };
            // SAFETY: `driver::read_object` verified `object` is readable for `NuxMachineSceneObject`.
            let (object_kind, created_id) = unsafe { ((*object).object_kind, (*object).created_id) };
            let target = match object_kind {
                0 | 1 => match u32::try_from(local_id) {
                    Ok(local_id) => SceneTarget::Loaded(local_id),
                    Err(_) => return NUX_MACHINE_WRONG_KIND,
                },
                2 => SceneTarget::Created(created_id),
                _ => return NUX_MACHINE_WRONG_KIND,
            };
            match s.video_events_armed(session::Presentation { journey, instance }, target, &path) {
                Ok(flags) => {
                    // SAFETY: checked non-NULL above.
                    unsafe { put(out_flags, flags) };
                    NUX_MACHINE_OK
                }
                Err(found) => status(found),
            }
        })
    })
}

/// A pinned Ed25519 public key handed to
/// `nux_machine_verify_manifest_signature`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachinePinnedKey {
    /// Optional `keyId` filter (`{ NULL, 0 }` matches any `keyId`).
    pub key_id: NuxMachineStr,
    /// Raw 32-byte Ed25519 public key.
    pub public_key: [u8; 32],
}

/// Strictly verifies a 64-byte RFC 8032 Ed25519 signature over `message`
/// using `VerifyingKey::verify_strict` (rejecting small-order keys and
/// malleable `S >= L` signatures).
///
/// # Safety
/// `message` may be NULL only when `message_len == 0`. `signature` and
/// `public_key` must be readable for `signature_len` and `public_key_len`
/// bytes respectively.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_verify_ed25519_strict(
    message: *const u8,
    message_len: usize,
    signature: *const u8,
    signature_len: usize,
    public_key: *const u8,
    public_key_len: usize,
) -> u32 {
    ffi_guard(|| {
        // SAFETY: caller upholds pointer/length readability for this call.
        let Some(msg) = (unsafe { bytes_in(message, message_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        if signature.is_null() || public_key.is_null() {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        if public_key_len != nux_bundle_verify::PUBLIC_KEY_BYTES {
            return NUX_MACHINE_KEY_INVALID;
        }
        if signature_len != nux_bundle_verify::SIGNATURE_BYTES {
            return NUX_MACHINE_SIGNATURE_INVALID;
        }
        // SAFETY: checked non-NULL and length == 32 / 64 above.
        let pk_slice = unsafe { core::slice::from_raw_parts(public_key, public_key_len) };
        let sig_slice = unsafe { core::slice::from_raw_parts(signature, signature_len) };
        let Ok(pk_arr): Result<[u8; 32], _> = pk_slice.try_into() else {
            return NUX_MACHINE_KEY_INVALID;
        };
        let Ok(sig_arr): Result<[u8; 64], _> = sig_slice.try_into() else {
            return NUX_MACHINE_SIGNATURE_INVALID;
        };
        let Ok(pk) = nux_bundle_verify::PublicKey::from_bytes(&pk_arr) else {
            return NUX_MACHINE_KEY_INVALID;
        };
        match nux_bundle_verify::verify_ed25519_strict(msg, &sig_arr, &pk) {
            Ok(()) => NUX_MACHINE_OK,
            Err(nux_bundle_verify::VerifyError::InvalidKey(_)) => NUX_MACHINE_KEY_INVALID,
            Err(_) => NUX_MACHINE_SIGNATURE_INVALID,
        }
    })
}

/// Strictly verifies a detached `nux.signature.v1` JSON envelope against
/// verbatim `manifest.json` bytes using domain-separated Ed25519
/// (`"nux-bundle-sig-v1\0" || manifest_bytes`) before JSON parsing of the
/// manifest.
///
/// # Safety
/// `manifest_bytes` and `signature_json_bytes` must be readable for their
/// lengths (NULL allowed only with len 0). `pinned_keys` must be readable for
/// `pinned_key_count` entries. `out_matched_key_index` may be NULL or valid
/// for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_machine_verify_manifest_signature(
    manifest_bytes: *const u8,
    manifest_len: usize,
    signature_json_bytes: *const u8,
    signature_json_len: usize,
    pinned_keys: *const NuxMachinePinnedKey,
    pinned_key_count: usize,
    out_matched_key_index: *mut usize,
) -> u32 {
    ffi_guard(|| {
        // SAFETY: caller upholds readability for the duration of the call.
        let Some(manifest) = (unsafe { bytes_in(manifest_bytes, manifest_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        let Some(sig_json) = (unsafe { bytes_in(signature_json_bytes, signature_json_len) }) else {
            return NUX_MACHINE_NULL_ARGUMENT;
        };
        if pinned_key_count == 0 || pinned_key_count > nux_bundle_verify::MAX_PINNED_KEYS {
            return NUX_MACHINE_KEY_INVALID;
        }
        if pinned_keys.is_null() {
            return NUX_MACHINE_NULL_ARGUMENT;
        }
        // SAFETY: checked non-NULL and 1..=MAX_PINNED_KEYS above.
        let raw_keys = unsafe { core::slice::from_raw_parts(pinned_keys, pinned_key_count) };
        let mut keys = Vec::with_capacity(pinned_key_count);
        for raw in raw_keys {
            // SAFETY: caller upholds `key_id` readability for the call.
            let key_id_str = match unsafe { raw.key_id.read() } {
                Ok(s) => s,
                Err(code) => return code,
            };
            let Ok(pk) = nux_bundle_verify::PublicKey::from_bytes(&raw.public_key) else {
                return NUX_MACHINE_KEY_INVALID;
            };
            let key_id = if key_id_str.is_empty() {
                None
            } else {
                Some(key_id_str.to_owned())
            };
            keys.push(nux_bundle_verify::PinnedKey { key_id, public_key: pk });
        }
        match nux_bundle_verify::verify_manifest_signature(manifest, sig_json, &keys) {
            Ok(verified) => {
                if !out_matched_key_index.is_null() {
                    // SAFETY: checked non-NULL above.
                    unsafe { put(out_matched_key_index, verified.pinned_index) };
                }
                NUX_MACHINE_OK
            }
            Err(nux_bundle_verify::VerifyError::InvalidKey(_)) => NUX_MACHINE_KEY_INVALID,
            Err(_) => NUX_MACHINE_SIGNATURE_INVALID,
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// An address no allocation has, entered in the list by hand and never
    /// read.
    fn listed(address: usize) -> *const NuxMachineSession {
        sessions().insert(
            address,
            Live {
                active: false,
                poisoned: false,
                number: 0,
            },
        );
        address as *const NuxMachineSession
    }

    #[test]
    fn a_session_in_a_call_is_busy_until_the_call_returns() {
        let session = listed(0x10);
        let first = enter(session).expect("entered");
        assert_eq!(enter(session).err(), Some(NUX_MACHINE_BUSY));
        drop(first);
        assert!(enter(session).is_ok());
        sessions().remove(&0x10);
    }

    use core::ffi::c_void;

    use nux_machine_session::engine_path::NuxMachineBytes;

    // Writer calls that are never called: no session here is reached.
    unsafe extern "C" fn set_number(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: f32, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn unsigned(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: u32, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn boolean(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: bool, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn text(_: *mut c_void, _: *const NuxMachineSceneObject, _: u16, _: NuxMachineStr, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn reset(_: *mut c_void, _: *const NuxMachineSceneObject, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn row(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn move_row(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: usize, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn row_from(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: u32, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn row_input(_: *mut c_void, _: *const NuxMachineSceneObject, _: NuxMachineBytes, _: NuxMachineStr, _: f32, _: *mut bool) -> u32 {
        0
    }
    unsafe extern "C" fn commands(_: *mut c_void, _: *const NuxMachineSceneObject, _: *const u8, _: usize, _: *mut crate::NuxMachineSceneCommandOutcome) -> u32 {
        0
    }

    /// A driver handed out for the listed session at `address` with
    /// `number`.
    fn handed(address: usize, number: u64) -> NuxMachinePlayerDriver {
        let calls = NuxMachineSceneWriterCalls {
            set_number: Some(set_number),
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
        };
        let presentation = session::Presentation { journey: 1, instance: 1 };
        driver::hand_out(address, number, presentation, &calls).expect("a driver")
    }

    /// The listed session at `address` is free for a call: not taken and
    /// not poisoned.
    fn free_for_a_call(address: usize) -> bool {
        enter(address as *const NuxMachineSession).is_ok()
    }

    #[test]
    fn a_driver_never_enters_a_later_session_at_its_sessions_address() {
        // The driver's session, number 7, was freed, and a new session,
        // number 8, was made at the same address.
        let context = handed(0x30, 7).context.addr();
        listed(0x30);
        sessions().get_mut(&0x30).expect("listed").number = 8;
        assert_eq!(with_driven(context, |_, _| panic!("entered the later session")).err(), Some(NUX_MACHINE_NOT_A_SESSION));
        assert!(free_for_a_call(0x30), "the later session is left as it was");
        sessions().remove(&0x30);
    }

    #[test]
    fn a_driver_never_enters_its_session_while_a_call_is_in_it() {
        let context = handed(0x40, 0).context.addr();
        let session = listed(0x40);
        let call = enter(session).expect("entered");
        assert_eq!(with_driven(context, |_, _| panic!("entered a session in a call")).err(), Some(NUX_MACHINE_BUSY));
        drop(call);
        assert!(free_for_a_call(0x40));
        sessions().remove(&0x40);
    }

    #[test]
    fn a_released_or_forgotten_driver_enters_nothing() {
        let released = handed(0x50, 0);
        let forgotten = handed(0x50, 0);
        listed(0x50);
        // SAFETY: the engine's release, once, with its own context.
        unsafe { (released.release.expect("a release"))(released.context) };
        driver::forget(0x50, 0);
        for context in [released.context.addr(), forgotten.context.addr()] {
            assert_eq!(with_driven(context, |_, _| panic!("a driver no longer handed out entered")).err(), Some(NUX_MACHINE_NOT_A_SESSION));
        }
        assert!(free_for_a_call(0x50));
        sessions().remove(&0x50);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn a_panic_inside_a_call_poisons_the_session() {
        let session = listed(0x20);
        // A session holds a host's clock, which may hold anything; the
        // pointer is only entered and never read here.
        let caught = catch_unwind(AssertUnwindSafe(|| {
            let _entered = enter(session).expect("entered");
            panic!("inside a call");
        }));
        assert!(caught.is_err());
        assert_eq!(enter(session).err(), Some(NUX_MACHINE_PANICKED));
        sessions().remove(&0x20);
        assert_eq!(ffi_guard(|| panic!("inside the guard")), NUX_MACHINE_PANICKED);
    }

    #[test]
    fn created_island_rejects_undersized_struct_size() {
        let min = NUX_MACHINE_ISLAND_MIN_SIZE;
        let created = NUX_MACHINE_ISLAND_CREATED_SIZE;
        let full = size_of::<NuxMachineIsland>();
        assert!(created > min, "created-id fields extend NuxMachineIsland past MIN_SIZE");
        assert!(full >= NUX_MACHINE_ISLAND_CONTROL_SIZE);
        assert!(
            core::mem::offset_of!(NuxMachineIsland, autofocus) >= 112 && full > 112,
            "v35 input metadata must sit past the prior 112-byte padded NuxMachineIsland size"
        );

        // Loaded input islands still fit in the legacy MIN_SIZE header.
        assert_eq!(island_write_size(min - 1, SceneTarget::Loaded(1), SceneTarget::Loaded(2), None, NUX_MACHINE_ISLAND_CONTROL_INPUT), None);
        assert_eq!(island_write_size(min, SceneTarget::Loaded(1), SceneTarget::Loaded(2), Some(SceneTarget::Loaded(3)), NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(min));
        assert_eq!(island_write_size(full, SceneTarget::Loaded(1), SceneTarget::Loaded(2), None, NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(full));
        assert_eq!(island_write_size(full + 16, SceneTarget::Loaded(1), SceneTarget::Loaded(2), None, NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(full));

        // Any command-created input target refuses MIN_SIZE and created - 4 instead of truncating created ids.
        for (r#box, field, placeholder) in [
            (SceneTarget::Created(10), SceneTarget::Loaded(2), None),
            (SceneTarget::Loaded(1), SceneTarget::Created(11), None),
            (SceneTarget::Loaded(1), SceneTarget::Loaded(2), Some(SceneTarget::Created(12))),
            (SceneTarget::Created(10), SceneTarget::Created(11), Some(SceneTarget::Created(12))),
        ] {
            assert_eq!(island_write_size(min, r#box, field, placeholder, NUX_MACHINE_ISLAND_CONTROL_INPUT), None);
            assert_eq!(island_write_size(created - 4, r#box, field, placeholder, NUX_MACHINE_ISLAND_CONTROL_INPUT), None);
            assert_eq!(island_write_size(created, r#box, field, placeholder, NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(created));
            assert_eq!(island_write_size(full, r#box, field, placeholder, NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(full));
            assert_eq!(island_write_size(full + 8, r#box, field, placeholder, NUX_MACHINE_ISLAND_CONTROL_INPUT), Some(full));
        }

        // Non-input controls require control_kind to fit.
        assert_eq!(island_write_size(created, SceneTarget::Created(10), SceneTarget::Created(10), None, NUX_MACHINE_ISLAND_CONTROL_TOGGLE), None);
        assert_eq!(island_write_size(full, SceneTarget::Created(10), SceneTarget::Created(10), None, NUX_MACHINE_ISLAND_CONTROL_TOGGLE), Some(full));
    }
}
