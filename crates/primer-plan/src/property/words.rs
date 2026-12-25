//! The words and marks of the language a running Experience reads as well
//! as the compiler: the engine events an `input` reports and the key its
//! binding writes, the slant a face is chosen by, a weight's words, and how
//! a length's parts are read. The compiler's own table of words
//! (`primer_compile::words`) takes these from here.

/// `change=rename`: the action an `input` runs with its text each time the
/// person edits it, and the engine event that reports the edit. Also a
/// task's `change` schedule.
pub const CHANGE: &str = "change";
/// `submit=save`: the action an `input` runs when the person presses
/// Return in it, and the engine event that reports the press.
pub const SUBMIT: &str = "submit";
/// `swiperight=accept`: the action an element runs when a swipe right ends
/// past its threshold, and the handler event that reports it.
pub const SWIPERIGHT: &str = "swiperight";
/// `swipeleft=skip`: the action an element runs when a swipe left ends
/// past its threshold, and the handler event that reports it.
pub const SWIPELEFT: &str = "swipeleft";
/// `swipeup=expand`: the action an element runs when a swipe up ends
/// past its threshold, and the handler event that reports it.
pub const SWIPEUP: &str = "swipeup";
/// `swipedown=dismiss`: the action an element runs when a swipe down ends
/// past its threshold, and the handler event that reports it.
pub const SWIPEDOWN: &str = "swipedown";
/// `transitionend=settled`: the action an element runs when its `transition=` settles.
pub const TRANSITIONEND: &str = "transitionend";
/// `presentationend=arrived`: the action run when a `custom` or `fade` presentation lands.
pub const PRESENTATIONEND: &str = "presentationend";
/// `presentation-timing="380ms -primer-spring(0.2)"`: enter/exit timing on `custom` or `fade` routes.
pub const PRESENTATION_TIMING: &str = "presentation-timing";
/// `shared-element="hero"`: dynamic shared-element flight key.
pub const SHARED_ELEMENT: &str = "shared-element";
/// `status-bar=...`: system status bar appearance on a component's root element.
pub const STATUS_BAR: &str = "status-bar";
/// `home-bar=...`: system home/navigation bar appearance on a component's root element.
pub const HOME_BAR: &str = "home-bar";
/// `ended=done`: the action a `video` runs when playback reaches the end.
pub const VIDEO_ENDED: &str = "ended";
/// `pause=on_pause`: the action a `video` runs when playback pauses.
pub const VIDEO_PAUSE: &str = "pause";
/// `playing=on_playing`: the action a `video` runs when playback starts or resumes.
pub const VIDEO_PLAYING: &str = "playing";
/// `timeupdate=on_time`: the action a `video` runs with the current position in seconds.
pub const VIDEO_TIMEUPDATE: &str = "timeupdate";
/// `durationchange=on_duration`: the action a `video` runs with the media duration in seconds.
pub const VIDEO_DURATIONCHANGE: &str = "durationchange";
/// All events a `video` element can report to handlers.
pub const VIDEO_EVENTS: &[&str] = &[
    VIDEO_ENDED,
    VIDEO_PAUSE,
    VIDEO_PLAYING,
    VIDEO_TIMEUPDATE,
    VIDEO_DURATIONCHANGE,
];
/// `value=name`: the text an `input` shows, and the key its binding writes.
pub const VALUE: &str = "value";
/// `snap="page" | "item" | "none"`: snap behavior on a `scroll`.
pub const SCROLL_SNAP: &str = "snap";
/// `snap-align="start" | "center"`: alignment of snap stops on a `scroll`.
pub const SCROLL_SNAP_ALIGN: &str = "snap-align";
/// `index=page`: controlled 0-based snap index on a snapped `scroll`.
pub const SCROLL_INDEX: &str = "index";
/// `scroll-to=offset`: programmatic scroll offset in points on a `scroll`.
pub const SCROLL_TO: &str = "scroll-to";
/// Control live-state binding keys (read by `nux-scene-driver`,
/// `nux-machine-session`, and `nux-machine-harness` from
/// `ComponentView::written`).
pub const CONTROL_LABEL: &str = "control label";
pub const CONTROL_DISABLED: &str = "control disabled";
pub const CONTROL_CHECKED: &str = "control checked";
pub const CONTROL_VALUE: &str = "control value";
pub const CONTROL_MIN: &str = "control min";
pub const CONTROL_MAX: &str = "control max";
pub const CONTROL_STEP: &str = "control step";
pub const CONTROL_PLACEHOLDER: &str = "control placeholder";
pub const CONTROL_SLIDER_PROGRESS: &str = "control slider progress";
pub const CONTROL_OPTION_VALUE: &str = "control option value";
pub const CONTROL_OPTION_LABEL: &str = "control option label";
pub const CONTROL_OPTION_DISABLED: &str = "control option disabled";
/// Internal binding key for a `toggle`'s track fill when no author background is given.
pub const CONTROL_TOGGLE_TRACK_BG: &str = "control toggle track bg";
/// Internal binding key for a `toggle`'s thumb justification (`flex-start` / `flex-end`).
pub const CONTROL_TOGGLE_JUSTIFY: &str = "control toggle justify";
/// Internal binding key for a `select`'s displayed trigger text (matched option label or placeholder).
pub const CONTROL_SELECT_DISPLAY: &str = "control select display";
/// Internal binding key for a `progress` bar's fill percentage (`0..=100`).
pub const CONTROL_PROGRESS_FILL: &str = "control progress fill";
/// Internal binding key for a `progress` bar's formatted percentage value (`"50%"`).
pub const CONTROL_PROGRESS_VALUE: &str = "control progress value";
/// Control live-state keys that carry evaluated values in `ComponentView::written`
/// without targeting an engine object property directly.
pub fn is_control_state_key(key: &str) -> bool {
    matches!(
        key,
        CONTROL_LABEL
            | CONTROL_DISABLED
            | CONTROL_CHECKED
            | CONTROL_VALUE
            | CONTROL_MIN
            | CONTROL_MAX
            | CONTROL_STEP
            | CONTROL_PLACEHOLDER
            | CONTROL_OPTION_VALUE
            | CONTROL_OPTION_LABEL
            | CONTROL_OPTION_DISABLED
    )
}
/// System-bar live-state keys (`status-bar`, `home-bar`) evaluated into
/// `ComponentView::written` and consumed by hosts via `Session::system_bars`.
pub fn is_system_bar_key(key: &str) -> bool {
    matches!(key, STATUS_BAR | HOME_BAR)
}

/// Binding keys evaluated by `nux-machine` into `ComponentView::written`
/// for host consumption rather than direct engine scene-object writes.
pub fn is_host_state_key(key: &str) -> bool {
    is_control_state_key(key) || is_system_bar_key(key)
}
/// `italic`: the slant that is not upright, as `font-style` and a font's
/// file line write it (`400 italic = "assets/brand-italic.ttf"`).
pub const ITALIC: &str = "italic";
/// The weight a text draws at when none is given, CSS's `normal`.
pub const NORMAL_WEIGHT: f64 = 400.0;
/// `font-weight`'s words, as the weights CSS gives them.
pub const WEIGHT_WORDS: &[(&str, f64)] = &[("normal", NORMAL_WEIGHT), ("bold", 700.0)];
/// After a number, a percent: `50%`.
pub const PERCENT: char = '%';

/// Which of `count` sides written, one to four, the side `side` reads
/// (0 top, 1 right, 2 bottom, 3 left), as CSS reads them: one is every
/// side's, two are the top and bottom's then the sides', three are the
/// top's, the sides' and the bottom's. The one reading of a list of
/// sides, for the checker and for the records alike.
pub fn side_of(count: usize, side: u8) -> Option<usize> {
    Some(match (count, side) {
        (1, _) | (2 | 3, 0) | (2, 2) => 0,
        (2 | 3, 1 | 3) => 1,
        (3, _) => 2,
        (4, side) if side < 4 => usize::from(side),
        _ => return None,
    })
}
