//! Keyframes, animations, scroll timelines, transitions and animators in a checked program.

#[allow(unused_imports)]
use primer_plan::{RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, Side, Span, Text, TimeOfDay};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

/// A `keyframes` block, checked: one kind of frame, every value written
/// out, its frames in the order of their times.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframesDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    /// Whether its frames are times from its start; else they are percents
    /// of its length.
    pub timed: bool,
    /// Its frames under no heading, earliest first; frames written at one
    /// time keep the order written. Empty in a block of headings.
    pub frames: Vec<FrameDecl>,
    /// Its headings, in the order written, each naming an element by its
    /// `id`; empty in a block of frames alone.
    pub headings: Vec<HeadingDecl>,
    /// Its bare `haptic` sensory track, when written.
    pub haptic: Option<HapticTrackDecl>,
    /// `work-start=`: where the part of it that plays starts.
    pub work_start: Option<Mark>,
    /// `work-end=`: where that part ends.
    pub work_end: Option<Mark>,
    /// `fps=`: its frame rate, frames a second, held at [`MAX_FPS`]. A
    /// block with none keys a frame a millisecond.
    pub fps: Option<u32>,
    /// `quantize=true`: each drawing holds until the next whole frame.
    pub quantize: bool,
    /// Each time written on it, a frame's or its work area's, that falls
    /// between two frames of `fps`, warned where it is written
    /// (`keyframes.off_frame`).
    pub off_frame: Vec<OffFrame>,
    /// With `quantize=true` and no `fps=`, where `quantize=true` is
    /// written and the text that takes it off the line, the space before
    /// it among it, warned (`keyframes.quantize_alone`).
    pub quantize_alone: Option<(Span, Span)>,
    /// Its one cue, when a frame writes one ([`crate::words::CUE`]).
    pub cue: Option<Cue>,
}

/// `450ms cue="landed"`: a named time of a block, which an element that
/// plays it hears by [`crate::words::ANIMATIONCUE`]. It draws nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    /// The attribute, `cue="landed"`.
    pub span: Span,
    /// Its name, as written between the quotes.
    pub name: String,
    /// Its time in milliseconds in a block in times, else its percent.
    pub at: f64,
}

/// The most frames a second a block is written at: a frame a
/// millisecond, as a block with no `fps=` is. A rate written past it is
/// held at it, and a frame then lasts what a written time can say.
pub const MAX_FPS: u32 = 1000;

/// A time written on a block that falls between two of its frames: where
/// it is written, and the time of the nearest frame, in whole
/// milliseconds, that it plays at.
#[derive(Debug, Clone, PartialEq)]
pub struct OffFrame {
    pub at: Span,
    pub written: f64,
    pub lands: f64,
    /// Whether writing `lands` in its place, alone, leaves the block one
    /// the compiler takes: not a frame that lands on another frame's frame
    /// in its group, nor one that moves the block's length, nor a work
    /// area out of order or past the last frame. Only then does the
    /// warning offer it as its edit.
    pub writable: bool,
}

/// A heading of a block: the `id` of the element its frames key, and
/// those frames, earliest first.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadingDecl {
    /// Its line and every line beneath it.
    pub span: Span,
    /// The `id` it names, and where that is written.
    pub id: Text,
    pub frames: Vec<FrameDecl>,
    /// `from=`: where in the block its element starts to be drawn; none
    /// for its start.
    pub from: Option<Mark>,
    /// `to=`: where in the block its element stops being drawn; none for
    /// its end.
    pub to: Option<Mark>,
}

impl HeadingDecl {
    /// Whether it gives its element a stretch of the block to be drawn
    /// in: outside it the element keeps its place and is not drawn.
    pub fn ranged(&self) -> bool {
        self.from.is_some() || self.to.is_some()
    }
}

/// One pulse of a `haptic` track inside a `keyframes` block.
#[derive(Debug, Clone, PartialEq)]
pub struct HapticPulseDecl {
    /// Its line in source.
    pub span: Span,
    /// Its timestamp head (`450ms`, `100%`, `from`, `to`).
    pub head: Span,
    /// When it fires: milliseconds from the block's start in a timed block,
    /// else a percent (`0..=100`) of its length.
    pub at: f64,
    /// Pulse duration in milliseconds (`1..=10_000`).
    pub duration_ms: u32,
    /// Source span of the `duration=` attribute value.
    pub duration_span: Span,
    /// Pulse intensity (`0.0..=1.0`, default `0.5`).
    pub intensity: f32,
    /// Source span of the `intensity=` attribute value when written.
    pub intensity_span: Option<Span>,
}

/// The bare `haptic` track inside a `keyframes` block (either inline pulses
/// or resolved from a top-level `haptic <name>` pulse pattern).
#[derive(Debug, Clone, PartialEq)]
pub struct HapticTrackDecl {
    /// Its line and every pulse beneath it (or the `haptic "<name>"` line).
    pub span: Span,
    /// The keyword `haptic`.
    pub word: Span,
    /// When resolved from a top-level `haptic <name>` pattern, the quoted
    /// reference written inside `keyframes`.
    pub reference: Option<Text>,
    /// File containing `pulses` (same as the `keyframes` file for inline tracks,
    /// or the declaring file of the referenced top-level `haptic` pattern).
    pub pulses_file: FileId,
    /// Pulses in strictly increasing `at` order (shared immutable storage so
    /// repeated references to a top-level `haptic` pattern do not clone pulses).
    pub pulses: Arc<[HapticPulseDecl]>,
}

/// A checked top-level `haptic <name>` declaration: either a preset alias or a
/// reusable multi-pulse pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct HapticDecl {
    pub file: FileId,
    pub span: Span,
    /// The keyword `haptic`.
    pub word: Span,
    /// The declared token name.
    pub name: Name,
    /// Preset alias or multi-pulse pattern body.
    pub body: HapticDeclBody,
}

/// The checked body of a top-level `haptic <name>` declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum HapticDeclBody {
    /// `haptic confirm = "success" [intensity=0.8]`
    Preset {
        preset: String,
        preset_span: Span,
        intensity: Option<f64>,
        intensity_span: Option<Span>,
    },
    /// `haptic coin_burst` followed by validated pulse lines.
    Pattern {
        timed: bool,
        pulses: Arc<[HapticPulseDecl]>,
    },
}

impl KeyframesDecl {
    /// Whether this block contains at least one haptic pulse.
    pub fn has_haptics(&self) -> bool {
        self.haptic.as_ref().is_some_and(|track| !track.pulses.is_empty())
    }

    /// Its own length, in milliseconds: its last frame's time under any
    /// heading or pulse end (`at + duration_ms`), for a block in times, each
    /// list of frames being earliest first. A block in percents has none.
    pub fn length(&self) -> Option<f64> {
        if !self.timed {
            return None;
        }
        let last = |frames: &[FrameDecl]| frames.last().map_or(0.0, |frame| frame.at.max(0.0));
        let visual_end = self.headings.iter().map(|heading| last(&heading.frames)).fold(last(&self.frames), f64::max);
        let haptic_end = self
            .haptic
            .as_ref()
            .map(|track| track.pulses.iter().map(|pulse| (pulse.at + f64::from(pulse.duration_ms)).max(0.0)).fold(0.0, f64::max))
            .unwrap_or(0.0);
        Some(visual_end.max(haptic_end))
    }

    /// The heading that names `id`, by its position.
    pub fn heading(&self, id: &str) -> Option<usize> {
        self.headings.iter().position(|heading| heading.id.text == id)
    }

    /// The nearest frame of `fps` to `ms`, a time from its start in
    /// milliseconds, and whether `ms` is on it: within half a millisecond,
    /// as a time is written in whole milliseconds and a frame of 12 a
    /// second is at `83ms`, `167ms` and `250ms`.
    pub fn nearest(fps: u32, ms: f64) -> (f64, bool) {
        let frame = Self::frames_in(fps, ms).round();
        (frame, (ms - Self::time_of(fps, frame)).abs() <= 0.5)
    }

    /// `ms` milliseconds as frames of `fps`, in one division, so a time on
    /// a frame is judged, warned and written alike.
    pub fn frames_in(fps: u32, ms: f64) -> f64 {
        ms * f64::from(fps) / 1000.0
    }

    /// The time of `frame` of `fps`, in milliseconds, in one division.
    pub fn time_of(fps: u32, frame: f64) -> f64 {
        frame * 1000.0 / f64::from(fps)
    }
}

/// A place in a block: a time from its start, in milliseconds, or a
/// percent of its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Time(f64),
    Percent(f64),
}

/// One frame of a block: when it is, the curve its keys ease along to the
/// next frame that keys each, and the values it keys.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameDecl {
    pub span: Span,
    /// Its time in milliseconds in a block in times, else its percent.
    pub at: f64,
    /// Its `animation-timing-function`, when it writes one; else the
    /// animation's.
    pub curve: Option<Curve>,
    pub keys: Vec<KeyDecl>,
}

/// One value a frame keys: a property the frame names
/// ([`crate::words::KEYED`]), and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyDecl {
    pub span: Span,
    pub property: String,
    pub value: KeyValue,
}

/// A frame's value: one of the look, or one of a part of a drawing, as
/// SVG writes it ([`crate::words::PART_KEYED`]).
#[derive(Debug, Clone, PartialEq)]
pub enum KeyValue {
    Look(Keyed),
    Part(PartValue),
    /// A `path`'s `d` (UNIV-7802): its path data, read to its end.
    Path(String),
}

/// A frame's value of the look, which is one value when the file compiles.
#[derive(Debug, Clone, PartialEq)]
pub enum Keyed {
    /// Written out, as a style writes it.
    Written(Shown),
    /// Worked out from values written out, such as a call of a `fn`: a
    /// number, or a text for a color, that reads nothing that changes. The
    /// emitter asks the machine for it ([`nux_machine::value_at_start`]).
    Worked(Expr),
}

/// The curve a key eases along to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    /// `linear`.
    Linear,
    /// `step-end`: the key's value is held until the next.
    Hold,
    /// `ease` and the other cubic curves, and `cubic-bezier(…)`, by its two
    /// control points, as the scene stores them ([`Curve::cubic`]).
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// `-primer-spring(bounce)` for fixed-length keyframe spans (`UNIV-7930`).
    SpringBounce(f32),
}

impl Curve {
    /// A cubic curve by its control points as written, each held to what
    /// an `f32` holds ([`crate::check::held_number`]), the form the scene
    /// stores: the one place a curve's numbers are narrowed. A `NaN`,
    /// which no number written out is, stays one.
    pub fn cubic(x1: f64, y1: f64, x2: f64, y2: f64) -> Curve {
        let held = |number: f64| crate::check::held_number(number).map_or(f32::NAN, |number| number as f32);
        Curve::Cubic { x1: held(x1), y1: held(y1), x2: held(x2), y2: held(y2) }
    }
}

/// The curve an `animation=` value writes: its name as the value reads,
/// and where the name is in the file. That is known only when the quoted
/// value holds no escape, as each character then stands for itself.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveWritten {
    pub name: String,
    pub at: Option<Span>,
}

/// `animation="breathe 1.6s ease-in-out infinite"` on an element: the
/// block it plays and how, as CSS's shorthand writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    /// Its quoted text, where a refusal of the element's animation points.
    pub span: Span,
    /// Its block, a position in [`Checked::keyframes`].
    pub keyframes: usize,
    /// How long one play lasts, in milliseconds: the first time written,
    /// else the block's own length.
    pub duration: f64,
    /// Whether a duration is written: a block in times written with one is
    /// stretched evenly to it.
    pub stretched: bool,
    /// The curve each frame that names none eases along: `ease` when none
    /// is written.
    pub curve: Curve,
    /// That curve as written, when one is.
    pub curve_written: Option<CurveWritten>,
    /// How long it waits before its first play, in milliseconds: the
    /// second time written.
    pub delay: f64,
    /// Whether a delay (a second time) was written on `animation=`.
    pub delay_written: bool,
    /// `infinite`: it plays again forever.
    pub infinite: bool,
    /// `alternate`: every second play runs backward.
    pub alternate: bool,
    /// Whether a direction word (`normal` or `alternate`) was written on `animation=`.
    pub direction_written: bool,
    /// Whether a fill word (`none`) was written on `animation=`.
    pub fill_written: bool,
    /// Which animation of the Experience it is: one number for each
    /// `animation=` written. An element a heading of its block names is
    /// keyed by a copy of it with the same number, so the scene finds the
    /// one clock they share ([`ElementDecl::joins`]).
    pub clock: usize,
    /// In a block of headings, the heading whose frames key the element
    /// that holds this: none for an element the block names under no
    /// heading, which then keys nothing of its own.
    pub heading: Option<usize>,
    /// The state of its component's `animator` that plays it, by its
    /// layer and its place there: none for an element's own `animation=`
    /// and the elements it moves ([`AnimatorDecl`]).
    pub state: Option<(usize, usize)>,
    /// `animation-timeline=` beside `animation=`: drives this animation
    /// from a `scroll`'s `scroll-timeline` in the same component instead
    /// of time.
    pub follow: Option<Follow>,
    /// Whether this animation is a `-primer-exit-animation=` played once as the
    /// element leaves the view.
    pub exit: bool,
}

/// Swipe drag mode on a swipeable element (`swipe-mode="tug" | "throw"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwipeMode {
    #[default]
    Tug,
    Throw,
}

/// Which axis a `scroll` scrolls along (`axis="y"`, `"x"`, or `"both"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAxis {
    #[default]
    Y,
    X,
    Both,
}

/// How a `scroll` snaps after release (`snap="none"`, `"page"`, or `"item"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollSnap {
    #[default]
    None,
    Page,
    Item,
}

impl ScrollSnap {
    pub const fn wire(self) -> u32 {
        match self {
            Self::None => primer_plan::property::app_keys::SCROLL_SNAP_NONE,
            Self::Page => primer_plan::property::app_keys::SCROLL_SNAP_PAGE,
            Self::Item => primer_plan::property::app_keys::SCROLL_SNAP_ITEM,
        }
    }
}

/// How a snapped `scroll` aligns stops within the viewport (`snap-align="start"` or `"center"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollSnapAlign {
    #[default]
    Start,
    Center,
}

impl ScrollSnapAlign {
    pub const fn wire(self) -> u32 {
        match self {
            Self::Start => primer_plan::property::app_keys::SCROLL_SNAP_ALIGN_START,
            Self::Center => primer_plan::property::app_keys::SCROLL_SNAP_ALIGN_CENTER,
        }
    }
}

/// Which axis of a scroll timeline to read, matching the engine's
/// `AnimationFollow.axis` (`0` for `y`/`block`, `1` for `x`/`inline`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowAxis {
    Y,
    X,
    Presentation,
    PresentationCover,
}

impl FollowAxis {
    pub fn wire(self) -> u32 {
        match self {
            Self::Y => 0,
            Self::X => 1,
            Self::Presentation => 2,
            Self::PresentationCover => 3,
        }
    }
}

/// Unit of a follow range, matching the engine's `AnimationFollow.rangeUnit`
/// (`0` for points, `1` for a fraction of the source's travel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowRangeUnit {
    Points,
    Fraction,
}

impl FollowRangeUnit {
    pub fn wire(self) -> u32 {
        match self {
            Self::Points => 0,
            Self::Fraction => 1,
        }
    }
}

/// `scroll-timeline="--plans y"` declared on a `scroll` element.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollTimeline {
    /// Where the attribute's value is written, for duplicate-name reports.
    pub span: Span,
    /// The timeline's `--` dashed name.
    pub name: String,
    pub axis: FollowAxis,
}

/// `-primer-drag-timeline="--swipe x"` declared on an element with `swiperight=`
/// or `swipeleft=`.
#[derive(Debug, Clone, PartialEq)]
pub struct DragTimeline {
    /// Where the attribute's value is written, for duplicate-name reports.
    pub span: Span,
    /// The timeline's `--` dashed name.
    pub name: String,
    pub axis: FollowAxis,
}

/// `animation-timeline=` (and optional `animation-range=`) on an animated
/// element, resolved against a `scroll` or draggable element in the same
/// component.
#[derive(Debug, Clone, PartialEq)]
pub struct Follow {
    /// Where `animation-timeline=`'s value is written.
    pub span: Span,
    /// The timeline's `--` dashed name.
    pub name: String,
    /// The source `scroll` element's span in the same component, resolved
    /// once the component's whole view is checked.
    pub source: Span,
    pub axis: FollowAxis,
    pub unit: FollowRangeUnit,
    pub range_start: f32,
    pub range_end: f32,
    /// True when `animation-range=` was omitted, so the default range can
    /// follow a drag timeline's armed direction (`0` to `-1` when only
    /// `swipeleft=` is armed).
    pub default_range: bool,
}

/// An animation in the frames the scene writes ([`Animation::frames`]):
/// the checks of `animation=` judge these values, and the scene writes
/// them. A block with no `fps=` is written a frame a millisecond, its
/// times stretched evenly to the duration `animation=` writes; one with
/// `fps=` is written at that rate, its times on its own whole frames, and
/// played at the speed that makes one play last that duration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frames {
    /// How many frames one play lasts, at `fps`.
    pub duration: f32,
    /// How many milliseconds it waits before its first play.
    pub delay: f32,
    /// The part of a play that plays, from its first frame to its last,
    /// where its block names one.
    pub work: Option<(f32, f32)>,
    /// Frames a second: 1000 for a block with no `fps=`.
    pub fps: f32,
    /// How much faster than its frames it plays: 1 for a block with no
    /// `fps=`, whose frames are stretched instead.
    pub speed: f32,
}

impl Frames {
    /// `frames` of one play as the milliseconds they last.
    pub fn ms(&self, frames: f32) -> f64 {
        f64::from(frames) * 1000.0 / f64::from(self.fps) / f64::from(self.speed)
    }
}

impl Animation {
    /// Whether the element's own values come back when it has played: an
    /// element's animation that plays once puts them back, while `infinite`
    /// animations, scroll-followed animations and `animator` states hold
    /// and put back nothing.
    pub fn puts_back(&self) -> bool {
        !self.infinite && !self.exit && self.state.is_none() && self.follow.is_none()
    }

    /// The frames of `block` that key the element that holds this: all of
    /// them in a block of frames alone, else its heading's, and none when
    /// no heading names it.
    pub fn keyed<'b>(&self, block: &'b KeyframesDecl) -> &'b [FrameDecl] {
        if block.headings.is_empty() {
            return &block.frames;
        }
        self.heading.and_then(|at| block.headings.get(at)).map_or(&[], |heading| heading.frames.as_slice())
    }

    /// It in the frames the scene writes, playing `block`: every time it
    /// is written in is turned into a frame here and nowhere else.
    pub fn frames(&self, block: &KeyframesDecl) -> Frames {
        let length = block.length();
        let Some(fps) = self.rate(block) else {
            let work = (block.work_start.is_some() || block.work_end.is_some()).then(|| {
                let start = block.work_start.map_or(0.0, |mark| frame(self.played(length, mark)));
                let end = block.work_end.map_or_else(|| frame(self.duration), |mark| frame(self.played(length, mark)));
                (start, end)
            });
            return Frames { duration: frame(self.duration), delay: frame(self.delay), work, fps: 1000.0, speed: 1.0 };
        };
        let own = length.unwrap_or(self.duration);
        let duration = frame(KeyframesDecl::frames_in(fps, own));
        let work = (block.work_start.is_some() || block.work_end.is_some()).then(|| {
            let start = block.work_start.map_or(0.0, |mark| frame(KeyframesDecl::frames_in(fps, Self::within(own, mark))));
            let end = block.work_end.map_or(duration, |mark| frame(KeyframesDecl::frames_in(fps, Self::within(own, mark))));
            (start, end)
        });
        // One play of its frames lasts the duration written; a block that
        // lands on one frame plays nothing, refused as lasting no time.
        let speed = if duration >= 1.0 { (KeyframesDecl::time_of(fps, f64::from(duration)) / self.duration) as f32 } else { 1.0 };
        let speed = if speed.is_finite() && speed > 0.0 { speed } else { 1.0 };
        Frames { duration, delay: frame(self.delay), work, fps: fps as f32, speed }
    }

    /// The frame `block`'s frame at `at`, its time or its percent, falls
    /// on in one play.
    pub fn key(&self, block: &KeyframesDecl, at: f64) -> f32 {
        self.key_with_length(block, block.length(), at)
    }

    /// Like [`Self::key`], reusing a precomputed `length = block.length()` so
    /// converting many keys in a timed block stays O(N) instead of O(N²).
    pub fn key_with_length(&self, block: &KeyframesDecl, length: Option<f64>, at: f64) -> f32 {
        let mark = if block.timed { Mark::Time(at) } else { Mark::Percent(at) };
        self.marked_with_length(block, length, mark)
    }

    /// The frame `mark` of `block`, a frame's or a heading's `from=` or
    /// `to=`, falls on in one play.
    pub fn marked(&self, block: &KeyframesDecl, mark: Mark) -> f32 {
        self.marked_with_length(block, block.length(), mark)
    }

    fn marked_with_length(&self, block: &KeyframesDecl, length: Option<f64>, mark: Mark) -> f32 {
        match self.rate(block) {
            Some(fps) => frame(KeyframesDecl::frames_in(fps, Self::within(length.unwrap_or(self.duration), mark))),
            None => frame(self.played(length, mark)),
        }
    }

    /// Frames a second `block` is written at, when it writes `fps=` and
    /// one play takes time; else `None`, a frame a millisecond stretched
    /// to the duration. A play that takes no time is refused where it is
    /// written.
    fn rate(&self, block: &KeyframesDecl) -> Option<u32> {
        block.fps.filter(|_| self.duration >= 0.5)
    }

    /// Where `mark` falls in a block `own` milliseconds long, unstretched.
    fn within(own: f64, mark: Mark) -> f64 {
        match mark {
            Mark::Percent(percent) => percent / 100.0 * own,
            Mark::Time(time) => time,
        }
    }

    /// The heading of `block` that names the element that holds this, if
    /// any.
    pub fn heading_of<'b>(&self, block: &'b KeyframesDecl) -> Option<&'b HeadingDecl> {
        self.heading.and_then(|at| block.headings.get(at))
    }

    /// Where `mark` of a block of length `length` falls in one play, in
    /// milliseconds: a share of the duration for a percent, and for a time
    /// in a block in times its time stretched evenly to the duration.
    fn played(&self, length: Option<f64>, mark: Mark) -> f64 {
        match (mark, length) {
            (Mark::Percent(percent), _) => percent / 100.0 * self.duration,
            (Mark::Time(time), Some(length)) if length > 0.0 => time * self.duration / length,
            (Mark::Time(_), Some(_)) => 0.0,
            (Mark::Time(time), None) => time,
        }
    }
}

/// The last frame a scene writes: the engine keeps a timeline's frames as
/// `u32`, written through an `f32`, so the largest `f32` at or below
/// `u32::MAX`, a little over 49 days at a frame a millisecond.
pub(crate) const LAST_FRAME: f64 = 4_294_967_040.0;

/// A count of frames as a frame the scene writes: the nearest whole
/// frame, held to the frames a scene writes ([`LAST_FRAME`]).
fn frame(frames: f64) -> f32 {
    frames.round().clamp(0.0, LAST_FRAME) as f32
}

/// `animator` in a component: its layers, which play together, each in
/// one of its states at a time. The blocks its states play name elements
/// of the component's view, which each join the state's clock
/// ([`ElementDecl::joins`], [`Animation::state`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimatorDecl {
    pub span: Span,
    /// Declared triggers (`trigger <name>`), in declaration order.
    pub triggers: Vec<Name>,
    pub layers: Vec<LayerDecl>,
}

/// `layer name [mix=...] [additive=...]` and its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerDecl {
    pub span: Span,
    pub name: Name,
    /// Optional layer mix weight (`mix=0.5` or `mix=amount`).
    pub mix: Option<LayerMix>,
    /// Whether this layer uses additive blending (`additive=true`).
    pub additive: bool,
    /// `entry` state flags (`random=`, `reset=`).
    pub entry_random: Option<bool>,
    pub entry_reset: Option<bool>,
    /// `any` state flags (`random=`, `reset=`).
    pub any_random: Option<bool>,
    pub any_reset: Option<bool>,
    /// The moves of its `entry` line: the state it starts in.
    pub entry: Vec<MoveDecl>,
    /// The moves of its `any` lines, which can start from every state.
    pub any: Vec<MoveDecl>,
    pub states: Vec<AnimatorStateDecl>,
}

/// A layer's mix weight: literal number or dynamic number expression.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerMix {
    Literal(f64),
    Expr(Expr),
}

/// A state of a layer: plain animation (`state`), 1D blend (`blend`), or direct mix (`mix`).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimatorStateDecl {
    pub span: Span,
    pub name: Name,
    /// The kind of state and the animation(s) it plays.
    pub kind: AnimatorStateKind,
    /// The action that runs each time the state starts.
    pub entered: Option<Press>,
    /// Whether outgoing moves pick randomly (`random=true|false`).
    pub random: Option<bool>,
    /// Whether the state resets on re-entry (`reset=true|false`).
    pub reset: Option<bool>,
    pub moves: Vec<MoveDecl>,
}

/// What a state of an animator layer plays.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimatorStateKind {
    Animation { animation: Animation, speed: Option<f32> },
    /// A `state` with no `animation=`: it plays nothing and holds each
    /// element as it is until its layer moves on. Its `speed=` is kept for
    /// a block it is given later; it is not written while it plays nothing.
    Empty { speed: Option<f32> },
    Blend1D { by: Expr, entries: Vec<Blend1DEntry> },
    BlendDirect { entries: Vec<BlendDirectEntry> },
}

/// One positioned animation entry inside `blend <name> by=<expr>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Blend1DEntry {
    pub span: Span,
    pub position: f32,
    pub animation: Animation,
}

/// One weighted animation entry inside `mix <name>`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendDirectEntry {
    pub span: Span,
    pub animation: Animation,
    pub weight: MixWeight,
}

/// Static literal or dynamic expression weight for a `mix` entry.
#[derive(Debug, Clone, PartialEq)]
pub enum MixWeight {
    Literal(f32),
    Expr(Expr),
}

impl AnimatorStateDecl {
    /// Every animation played by this state (1 for `state`, none for a
    /// `state` with no `animation=`, N for `blend`/`mix`).
    pub fn animations(&self) -> Vec<&Animation> {
        match &self.kind {
            AnimatorStateKind::Animation { animation, .. } => vec![animation],
            AnimatorStateKind::Empty { .. } => Vec::new(),
            AnimatorStateKind::Blend1D { entries, .. } => entries.iter().map(|e| &e.animation).collect(),
            AnimatorStateKind::BlendDirect { entries } => entries.iter().map(|e| &e.animation).collect(),
        }
    }
}

/// `to name` beneath a line of a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveDecl {
    pub span: Span,
    /// The state it moves to, by its place in the layer.
    pub to: usize,
    /// The condition that starts it, a boolean over the component's props
    /// and state; with none, it starts at once, or at its exit time.
    pub when: Option<Expr>,
    /// Optional trigger that fires this move (`on=<trigger>`), by index in `AnimatorDecl::triggers`.
    pub on: Option<usize>,
    /// How long the two states mix, in milliseconds.
    pub duration: f64,
    /// How far through the state it leaves the move waits for.
    pub exit_time: Option<Mark>,
    /// Relative weight for random selection (`weight=<pos int>`).
    pub weight: Option<u32>,
}

/// Where a move of a layer starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveFrom {
    Entry,
    Any,
    /// A state, by its place in the layer.
    State(usize),
}

impl AnimatorDecl {
    /// Each move of each layer, in one order the plan and the scene both
    /// number them by: layer by layer, its `entry` moves, its `any` moves,
    /// then each state's. Each with its layer's place and where it starts.
    pub fn moves(&self) -> Vec<(usize, MoveFrom, &MoveDecl)> {
        let mut all = Vec::new();
        // unmetered: each move once, charged as the checker read it
        for (at, layer) in self.layers.iter().enumerate() {
            all.extend(layer.entry.iter().map(|one| (at, MoveFrom::Entry, one)));
            all.extend(layer.any.iter().map(|one| (at, MoveFrom::Any, one)));
            for (place, state) in layer.states.iter().enumerate() {
                all.extend(state.moves.iter().map(|one| (at, MoveFrom::State(place), one)));
            }
        }
        all
    }
}

/// One transition of `transition=`: the property it covers, and how a
/// change of it eases.
#[derive(Debug, Clone, PartialEq)]
pub struct Eased {
    /// The property as written: one of [`words::EASED`], `padding` or
    /// `margin` for its four sides, or `all`.
    pub property: String,
    /// How long it lasts, in milliseconds: 0 for a spring that runs until
    /// it rests ([`Ease::Physics`]).
    pub duration: f64,
    /// How long a change waits before it eases, in milliseconds, 0 or more.
    pub delay: f64,
    pub ease: Ease,
}

impl Eased {
    /// Whether it covers the bound key `key`, a property of the look: by
    /// name, as `all`, as a shorthand of its sides or longhands (`flex` of
    /// `flex-grow`, [`words::transition_parts`]), or as the part of a
    /// shorthand key that eases (`flex-grow` of `flex`, [`words::eased_part`]).
    pub fn covers(&self, key: &str) -> bool {
        words::eased(key).is_some()
            && (self.property == words::ALL_PROPERTIES
                || self.property == key
                || words::longhands(&self.property).is_some_and(|sides| sides.contains(&key))
                || words::transition_parts(&self.property).contains(&key)
                || words::eased_part(key) == Some(self.property.as_str()))
    }

    /// The transition of `transitions` that eases a change of `key`: the
    /// last that covers it, as CSS takes the last.
    pub fn of<'t>(transitions: &'t [Eased], key: &str) -> Option<&'t Eased> {
        transitions.iter().rev().find(|one| one.covers(key)) // unmetered: an element's few transitions
    }
}

/// The curve a transition eases along.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ease {
    /// One of CSS's curves: `linear`, or a cubic one.
    Curve(Curve),
    /// `-primer-spring(bounce)`: a spring that fills the duration, its
    /// bounce from -1 to 1.
    Bounce(f32),
    /// `-primer-spring(stiffness, damping, mass)`: a spring that runs until
    /// it rests.
    Physics { stiffness: f32, damping: f32, mass: f32 },
}
