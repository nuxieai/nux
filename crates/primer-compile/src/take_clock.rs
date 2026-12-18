//! A take's own clock: the built-in pauses around gestures, default
//! gesture lengths, and the timing the compiler computes once for every
//! step of a `take`.
//!
//! All built-in timing defaults live in this module so the compiler,
//! its tests and any recording renderer share one source of truth.

use crate::words::{DOWN, LEFT, RIGHT, UP};

/// Built-in pause before a gesture starts, in milliseconds (0.4 s).
pub const GESTURE_LEAD_MS: i64 = 400;

/// Built-in pause after a gesture finishes, in milliseconds (0.3 s).
pub const GESTURE_AFTER_MS: i64 = 300;

/// Built-in finger-down hold for a quick `tap`, in milliseconds (0.09 s).
pub const TAP_HOLD_MS: i64 = 90;

/// Built-in gap between the two taps of `tap "<id>" twice`, in
/// milliseconds.
pub const DOUBLE_TAP_GAP_MS: i64 = 120;

/// Built-in finger-down hold for a long `press`, in milliseconds.
pub const PRESS_HOLD_MS: i64 = 500;

/// Default movement length of a `swipe` (bare, `swipe back`, or on an
/// element), in milliseconds.
pub const SWIPE_DURATION_MS: i64 = 350;

/// Default movement length of a ballistic `flick`, in milliseconds.
pub const FLICK_DURATION_MS: i64 = 160;

/// Default movement length of a `scroll`, in milliseconds.
pub const SCROLL_DURATION_MS: i64 = 450;

/// Default movement length of a `drag`, in milliseconds.
pub const DRAG_DURATION_MS: i64 = 450;

/// Default movement length of a `pull sheet`, in milliseconds.
pub const PULL_SHEET_DURATION_MS: i64 = 400;

/// Built-in typing pace per character for `type "<id>" "..."`, in
/// milliseconds.
pub const TYPE_CHAR_MS: i64 = 60;

/// Minimum active typing length for `type "<id>" "..."`, in
/// milliseconds.
pub const TYPE_MIN_MS: i64 = 200;

/// Default active length for pressing a single key (`type "<id>" key
/// ...`), in milliseconds.
pub const TYPE_KEY_MS: i64 = TAP_HOLD_MS;

/// Default distance of `swipe "<id>" <direction>` when no share is
/// written, as a share of the element's box (0 to 1).
pub const DEFAULT_SWIPE_SHARE: f64 = 0.6;

/// Which way a `swipe "<id>" <direction>` or `flick "<id>" <direction>`
/// moves across the element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeDirection {
    Up,
    Down,
    Left,
    Right,
}

impl SwipeDirection {
    /// The direction as the author writes it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Up => UP,
            Self::Down => DOWN,
            Self::Left => LEFT,
            Self::Right => RIGHT,
        }
    }
}

/// When a step of a `take` starts on the take's own clock and how long
/// it lasts, worked out once by the compiler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepTiming {
    /// Moment on the take's own clock when the step begins, in
    /// milliseconds from the start of the take.
    pub start_ms: i64,
    /// Total duration of the step on the take's own clock, in
    /// milliseconds. Includes [`GESTURE_LEAD_MS`] and
    /// [`GESTURE_AFTER_MS`] for gesture steps, the `wait` length for
    /// `wait`, and `0` for steps that take no time (`given`, `event`,
    /// `answers`, `fails`, `expect`, `clock`, and settings).
    pub duration_ms: i64,
    /// Starting point on the element's box when `from=<x> <y>` was
    /// written, each share in `0.0..=1.0`.
    pub from: Option<(f64, f64)>,
}

/// Total duration of a single gesture on the take's clock, wrapping its
/// active time in [`GESTURE_LEAD_MS`] and [`GESTURE_AFTER_MS`].
pub fn gesture_total_ms(active_ms: i64) -> i64 {
    GESTURE_LEAD_MS.saturating_add(active_ms).saturating_add(GESTURE_AFTER_MS)
}

/// Total duration of `tap "<id>" twice` on the take's clock: lead, two
/// holds separated by [`DOUBLE_TAP_GAP_MS`], and after.
pub fn double_tap_total_ms(hold_ms: i64) -> i64 {
    GESTURE_LEAD_MS
        .saturating_add(hold_ms)
        .saturating_add(DOUBLE_TAP_GAP_MS)
        .saturating_add(hold_ms)
        .saturating_add(GESTURE_AFTER_MS)
}

/// Default active typing duration for `text`, in milliseconds.
pub fn type_text_default_ms(text: &str) -> i64 {
    let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    chars.saturating_mul(TYPE_CHAR_MS).max(TYPE_MIN_MS)
}

/// Formats a millisecond moment on the take's clock as a Nux duration
/// literal (`0s`, `2s`, `1500ms`) for refusal messages and fixes.
pub fn format_ms(ms: i64) -> String {
    if ms.checked_rem(1_000) == Some(0) {
        let seconds = ms.checked_div(1_000).unwrap_or(0);
        format!("{seconds}s")
    } else {
        format!("{ms}ms")
    }
}
