//! Compiled take schedules, kept strictly beside (and never inside) the
//! shipped Experience plan bytes.
//!
//! The compiler lowers each `take` block into a [`TakeProgram`] containing its
//! initial `given` read answers, device settings, clock rules, and ordered
//! steps with precomputed take-clock timing. A real-engine host such as
//! `browser-host`'s `NuxTakePlayer` consumes [`TakeProgram`] directly without
//! carrying the compiler.

use crate::{ExternId, FactId, Place, Plain, ReadId, ResourceId, RouteId, StackRouteId, Value};

/// One compiled `take`, ready for deterministic playback on a fixed clock.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeProgram {
    /// Name of the `take` block as authored.
    pub name: String,
    /// Source file declaring the `take` (with `.pr`).
    pub file: String,
    /// Each `next HH:MM` resource row the client reads on the person's clock.
    pub times: Vec<TakeNextTime>,
    /// The `nux/app` `device` resource row when the program reads it.
    pub connection: Option<ResourceId>,
    /// Initial `given` answers folded for root reads before step 0.
    pub answers: Vec<TakeAnswered>,
    /// Starting device settings written before step 0.
    pub settings: TakeSettings,
    /// Total length of this take on its own clock, in milliseconds.
    pub duration_ms: i64,
    /// Ordered steps of the take with resolved timing on the take's clock.
    pub steps: Vec<TakeStep>,
}

/// One `next HH:MM` clock resource row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeNextTime {
    pub row: ResourceId,
    pub hour: u8,
    pub minute: u8,
}

/// One host row answered by a `given` line before or during a take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeHostRow {
    Fact(FactId),
    Resource(ResourceId),
    Read(ReadId),
}

/// One answered read folded before the take begins.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeAnswered {
    pub row: TakeHostRow,
    pub value: Value,
}

/// Starting device settings declared at the top of a `take` or its file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TakeSettings {
    pub size: Option<(u32, u32)>,
    pub dark: Option<bool>,
    pub reduce_motion: Option<bool>,
    pub text_size: Option<f64>,
}

/// Precomputed take-clock timing for one step of a [`TakeProgram`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TakeStepTiming {
    /// Moment on the take's own clock when the step starts, in milliseconds.
    pub start_ms: i64,
    /// Pause before the gesture's active phase begins, in milliseconds.
    pub lead_ms: i64,
    /// Active phase duration (hold, drag/swipe/scroll motion, typing, or wait),
    /// in milliseconds. For `TapTwice`, this is the duration of a single hold;
    /// the gap between the two taps is [`TakeStepTiming::gap_ms`].
    pub active_ms: i64,
    /// Gap between the two taps of `TapTwice`, in milliseconds (`0` otherwise).
    pub gap_ms: i64,
    /// Pause after the gesture's active phase ends, in milliseconds.
    pub after_ms: i64,
    /// Total duration of the step on the take's own clock, in milliseconds.
    pub duration_ms: i64,
    /// Optional touch start point as shares of the target element's box in `0.0..=1.0`.
    pub from: Option<(f64, f64)>,
}

impl TakeStepTiming {
    /// Moment on the take's clock when the step finishes, in milliseconds.
    pub fn end_ms(self) -> i64 {
        self.start_ms.saturating_add(self.duration_ms)
    }

    /// Moment on the take's clock when a gesture's active phase begins.
    pub fn active_start_ms(self) -> i64 {
        self.start_ms.saturating_add(self.lead_ms)
    }

    /// Moment on the take's clock when a single-phase gesture's active phase ends.
    pub fn active_end_ms(self) -> i64 {
        self.active_start_ms().saturating_add(self.active_ms)
    }
}

/// One scheduled step of a [`TakeProgram`].
#[derive(Debug, Clone, PartialEq)]
pub struct TakeStep {
    /// Zero-based index of this step in the take.
    pub index: usize,
    /// 1-based `(line, column)` start position in [`TakeProgram::file`] for diagnostics.
    pub span: (u32, u32),
    /// Resolved take-clock timing for this step.
    pub timing: TakeStepTiming,
    /// Action or check executed by this step.
    pub action: TakeAction,
}

/// Direction of a swipe or flick gesture on an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeSwipeDirection {
    Up,
    Down,
    Left,
    Right,
}

/// What a `type` step enters into a text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeTyped {
    /// Text replacing the field's current content.
    Text(String),
    /// Pressing Return/Enter to submit the field.
    Enter,
}

/// What a `reply` step answers an outgoing send or source ask with.
#[derive(Debug, Clone, PartialEq)]
pub enum TakeReplyParts {
    Fields(Vec<Value>),
    One(Value),
    Written(Plain),
}

/// One action or assertion in a [`TakeProgram`].
#[derive(Debug, Clone, PartialEq)]
pub enum TakeAction {
    /// Update a host-answered fact or resource row.
    Given { row: TakeHostRow, value: Value },
    /// Jump the person's wall clock to this moment (take clock does not advance).
    ClockTo(i64),
    /// Jump the person's wall clock forward by this many milliseconds (take clock does not advance).
    ClockBy(i64),
    /// Deliver a client or server event with its typed field values.
    Event { name: String, side: Place, fields: Vec<Value> },
    /// Let this many milliseconds pass on the take's own clock.
    Wait(i64),
    /// Tap the element with authored `id` via real engine pointer down/up.
    Tap { id: String },
    /// Double-tap the element with authored `id`.
    TapTwice { id: String },
    /// Press and hold the element with authored `id`.
    Press { id: String },
    /// Type text or press Enter in the `input` element with authored `id`.
    Type { id: String, typed: TakeTyped },
    /// Dismiss the top sheet with a swipe down.
    Swipe,
    /// Pop the top pushed page with an edge swipe back.
    SwipeBack,
    /// Swipe the element with authored `id` in `direction` by `share` of its box.
    SwipeElement { id: String, direction: TakeSwipeDirection, share: f64 },
    /// Ballistic flick on the element with authored `id` in `direction`.
    Flick { id: String, direction: TakeSwipeDirection },
    /// Scroll the `scroll` element with authored `id` by `(x, y)` points.
    Scroll { id: String, x: f64, y: f64 },
    /// Scroll the `scroll` element with authored `id` to a 0-based snap index
    /// (for snapped scrolls) or offset in points (for non-snapped scrolls).
    ScrollTo { id: String, target: f64 },
    /// Drag the element with authored `id` by `(x, y)` points.
    Drag { id: String, x: f64, y: f64 },
    /// Pull the top sheet by `(x, y)` points.
    PullSheet { x: f64, y: f64 },
    /// Platform back action on the top page or sheet.
    Back,
    /// App goes to background.
    AppCloses,
    /// App returns to foreground.
    AppOpens,
    /// Device loses network connectivity.
    Offline,
    /// Device regains network connectivity.
    Online,
    /// Open a deep-link address on the router.
    Navigate { address: String, refused: bool },
    /// Answer the oldest outgoing call of `ext`.
    Reply { ext: ExternId, reply: TakeReplyParts },
    /// Fail the oldest outgoing call of `ext`.
    Fail { ext: ExternId, code: usize, reason: String, message: String },
    /// Update viewport size in points.
    Size { width: u32, height: u32 },
    /// Update light/dark color scheme.
    Scheme { dark: bool },
    /// Update reduced-motion preference.
    Motion { reduce: bool },
    /// Update body text size in points.
    TextSize(f64),
    /// Assert the top route (or none).
    ExpectRoute(Option<RouteId>),
    /// Assert the top router entry (or none).
    ExpectEntry(Option<StackRouteId>),
    /// Assert that the Experience record has ended.
    ExpectEnded,
    /// Assert that the element with authored `id` is currently drawn.
    ExpectHas { id: String },
    /// Assert that the element with authored `id` is not currently drawn.
    ExpectMissing { id: String },
    /// Assert that the element with authored `id` is drawn and shows `words`.
    ExpectText { id: String, words: String },
    /// Switch active device in a multi-device take (`on <device>`).
    OnDevice { device: u8 },
    /// A machine-level expectation verified by `nux check` (such as `expect state`,
    /// `expect sent`, `expect owed`) that is a no-op during visual playback.
    ExpectMachineOnly,
}
