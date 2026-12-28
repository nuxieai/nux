//! The editor's map data model and JSON serializer (plan format, section 7).
//!
//! Pure data structures shared between `primer-compile` (which builds a [`Map`]
//! from a checked program) and `editor` / `browser-host` / `primer-document`
//! (which consume precompiled maps without linking the compiler).

use std::fmt::Write as _;

use primer_plan::{ComponentId, ObjectId, RegionId};

use crate::json::json_string;
use crate::keyable::touches;
use crate::span::Span;

/// Which surface renders a route row of a `routes` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RouteSurface {
    #[default]
    Default,
    Web,
}

impl RouteSurface {
    pub fn plan(self) -> primer_plan::RouteSurface {
        match self {
            RouteSurface::Default => primer_plan::RouteSurface::Default,
            RouteSurface::Web => primer_plan::RouteSurface::Web,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            RouteSurface::Default => "default",
            RouteSurface::Web => "web",
        }
    }
}

/// An element of a component's view, the one way the editor names it: the
/// plan's row of the component whose view holds it, and its place among
/// that view's elements in the view's order (the module says which
/// order). The plan's element rows of a component are in the same order,
/// each element before what it holds, so a row the plan writes for an
/// element is the row of the element at the same place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ElementKey {
    pub component: ComponentId,
    pub element: u32,
}

/// The editor's map of one build ([`Map`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Map {
    /// Every file an extent names, by its position: the program's files in
    /// the order the checker reads them.
    pub files: Vec<MapFile>,
    /// Each color of the theme, in declaration order, with where the theme
    /// gives it and its color values.
    pub theme: Vec<MapThemeColor>,
    /// Each shape emitted into the plan, in declaration order, with its plan
    /// type id, declared name, declaring file, field names, and the folder
    /// files where it is in scope by name.
    pub shapes: Vec<MapShape>,
    /// Each component with a view, in the order of its artboard.
    pub components: Vec<MapComponent>,
    /// Each `keyframes` block of the program, in the order the checker
    /// keeps them: what an element's animation names by its position
    /// ([`MapAnimation::keyframes`]).
    pub keyframes: Vec<MapKeyframes>,
    /// Each top-level `haptic` declaration of the program, in declaration order.
    pub haptics: Vec<MapHaptic>,
    /// Each `preview` block of the program, in the order checked: the
    /// component it shows, its name, where it is written, its optional color
    /// scheme, and each prop's written place and starting value.
    pub previews: Vec<MapPreview>,
    /// Each `person` block of the root file, in source order: her name, where
    /// she is written, and her `given` lines as `PlayWorld` given lines.
    pub people: Vec<MapPerson>,
    /// The flow between the components the root presents, worked out from
    /// the checked program.
    pub flow: MapFlow,
    /// Each `style` declaration of the program's non-shipped files, in file
    /// and source order.
    pub styles: Vec<MapStyle>,
    /// Each `font` declaration of the program's non-shipped files, in file
    /// and source order.
    pub fonts: Vec<MapFont>,
    /// Each `take` block of the program's non-shipped files, in file and
    /// source order.
    pub takes: Vec<MapTake>,
    /// Whether this Experience declares any hosted web surface (`event web` or
    /// any `surface="web"` route).
    pub has_web_surface: bool,
    /// Hosted web entry event name (`event web <name>`), if any.
    pub web_entry_event: Option<String>,
    /// Names of all `surface="web"` routes, in stack route order.
    pub web_routes: Vec<String>,
    /// Names of default-surface routes with an outgoing transition to at least
    /// one `surface="web"` route, in stack route order.
    pub native_to_web_transitions: Vec<String>,
}

/// The flow between the components the root presents: starts, tap and wait
/// lines, ends, backs, and stack route rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapFlow {
    pub starts: Vec<MapFlowStart>,
    pub lines: Vec<MapFlowLine>,
    pub ends: Vec<MapFlowEnd>,
    pub backs: Vec<MapFlowBack>,
    /// Each stack row use in the root's view, with the extents of its
    /// `presentation=`, `detent=`, and `swipe=` attributes when written.
    pub routes: Vec<MapFlowRoute>,
}

/// One stack route row in the root's view, carrying the component it shows
/// and the value extents of its `presentation=`, `detent=`, and `swipe=`
/// attributes when written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowRoute {
    pub name: String,
    pub component: ComponentId,
    /// Which surface renders this route (`default` or `web`).
    pub surface: RouteSurface,
    /// The stack row component use as written in the root's view.
    pub at: Extent,
    /// The value of `presentation=`, when written.
    pub presentation: Option<Extent>,
    /// The value of `detent=`, when written.
    pub detent: Option<Extent>,
    /// The value of `swipe=`, when written.
    pub swipe: Option<Extent>,
}

/// One member line of a [`MapStyle`] or [`MapStylePart`].
pub type MapStyleMember = Look;

/// A top-level `style` declaration: its name, extent, optional base style
/// (`from Base`), base look members, and state/pseudo parts (`:disabled`,
/// `:checked`, `:active`, `::placeholder`).
#[derive(Debug, Clone, PartialEq)]
pub struct MapStyle {
    pub name: String,
    pub at: Extent,
    pub from: Option<String>,
    pub members: Vec<MapStyleMember>,
    pub parts: Vec<MapStylePart>,
}

/// One state or pseudo part block inside a [`MapStyle`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapStylePart {
    pub kind: StylePartKind,
    pub at: Extent,
    pub members: Vec<MapStyleMember>,
}

/// A top-level `font` declaration: its family name, extent, and declared faces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFont {
    pub family: String,
    pub at: Extent,
    pub faces: Vec<MapFontFace>,
}

/// One face entry of a [`MapFont`]: inclusive weight range, italic flag, and
/// folder file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFontFace {
    pub weights: (u16, u16),
    pub italic: bool,
    pub file: String,
}

/// A top-level `take` block: its name, extent, and steps in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTake {
    pub name: String,
    pub at: Extent,
    pub name_at: Extent,
    pub steps: Vec<MapTakeStep>,
}

/// One step of a [`MapTake`]: its extent, step kind, source text, and pacing
/// words (`hold=`, `duration=`, `at=`, `from=`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTakeStep {
    pub at: Extent,
    pub kind: String,
    pub text: String,
    pub pacing: Vec<MapTakePacing>,
}

/// One pacing word written on a [`MapTakeStep`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTakePacing {
    pub word: String,
    pub at: Extent,
}

/// A panel clause carried beside a start, wait, or store-call line:
/// readable words and the source extent it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowClause {
    pub words: String,
    pub at: Extent,
}

/// One way into the Experience: an `on` line of the root, a task that starts
/// an Experience by itself, or a wait task no button arms that opens a
/// component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowStart {
    pub words: String,
    pub once: bool,
    pub at: Extent,
    pub to: Vec<ComponentId>,
    pub only_if: Option<MapFlowClause>,
    pub goal: Option<MapFlowClause>,
}

/// One line from a button to the component it opens, on tap or after a wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowLine {
    /// The route component whose board draws the button.
    pub board: ComponentId,
    /// The button, keyed as the map names elements.
    pub from: ElementKey,
    /// The route component the line lands on.
    pub to: ComponentId,
    /// What it waits for before opening `to`, when it is not a tap.
    pub wait: Option<MapFlowWait>,
    /// Outcome label when this line comes from a store-call / mutation arm
    /// (for example "Bought").
    pub outcome: Option<String>,
    /// Non-navigating outcomes on the same store call (for example "Failed:
    /// Stays here"), listed for the panel.
    pub stays: Vec<MapFlowClause>,
    /// Spans the panel's code button shows (press, actions on the way, stack change).
    pub at: Vec<Extent>,
}

/// What a wait line waits for, in the words of its tab ("6 pm", "6 h", "Every hour").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowWait {
    pub words: String,
    pub at: Extent,
    pub only_if: Option<MapFlowClause>,
    pub give_up: Option<MapFlowClause>,
}

/// A button that ends the Experience (`exit`, or `empty(nav)` when no wait
/// line leaves the same action).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowEnd {
    pub board: ComponentId,
    pub from: ElementKey,
    pub at: Extent,
}

/// A button that goes back (`nav = back(nav)`), naming its destination only
/// when the source proves it uniquely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFlowBack {
    pub board: ComponentId,
    pub from: ElementKey,
    pub to: Option<ComponentId>,
    pub at: Extent,
}

/// A top-level `preview` block: the component it shows, its name, where it is
/// written, its optional color scheme, and each prop's written place and
/// starting value.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPreview {
    /// The component it shows.
    pub component: ComponentId,
    /// The component's name as declared.
    pub component_name: String,
    /// The preview's name as written.
    pub name: String,
    /// The `preview` block: its head line and the use beneath it.
    pub at: Extent,
    /// The preview's quoted name on the head line.
    pub name_at: Extent,
    /// The component use beneath the `preview` line.
    pub use_at: Extent,
    /// The `color-scheme` on the preview's use, when written.
    pub color_scheme: Option<MapScheme>,
    /// Each non-action prop the preview gives, in the component's prop order.
    pub props: Vec<MapPreviewProp>,
}

/// The color scheme a `preview` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapScheme {
    Light,
    Dark,
}

impl MapScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// One evaluated value as the editor map carries it: the machine's
/// [`primer_plan::Value`], with a record's declared shape name and field names
/// when the record is a declared `shape`.
#[derive(Debug, Clone, PartialEq)]
pub enum MapPreviewValue {
    Number(f64),
    Boolean(bool),
    String(String),
    None,
    Some(Box<MapPreviewValue>),
    Record {
        /// The shape's declared name when this record is a declared `shape`
        /// (absent for an anonymous map or router record).
        shape: Option<String>,
        /// The shape's field names in declared order, matching `fields`.
        names: Vec<String>,
        fields: Vec<MapPreviewValue>,
    },
    List(Vec<MapPreviewValue>),
    Duration(i64),
    Moment(i64),
}

impl MapPreviewValue {
    /// The machine's value, or `None` for a non-finite number.
    pub fn to_plan_value(&self) -> Option<primer_plan::Value> {
        Some(match self {
            Self::Number(n) => primer_plan::Value::number(*n)?,
            Self::Boolean(b) => primer_plan::Value::Bool(*b),
            Self::String(s) => primer_plan::Value::Text(s.clone()),
            Self::None => primer_plan::Value::None,
            Self::Some(inner) => primer_plan::Value::Some(Box::new(inner.to_plan_value()?)),
            Self::Record { fields, .. } => {
                primer_plan::Value::Record(fields.iter().map(Self::to_plan_value).collect::<Option<_>>()?)
            }
            Self::List(items) => {
                primer_plan::Value::List(items.iter().map(Self::to_plan_value).collect::<Option<_>>()?)
            }
            Self::Duration(ms) => primer_plan::Value::Duration(*ms),
            Self::Moment(ms) => primer_plan::Value::Moment(*ms),
        })
    }
}

/// One prop value a `preview` gives its component.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPreviewProp {
    /// The prop's position in the component's `props` list.
    pub prop: u32,
    /// The prop's name as declared.
    pub name: String,
    /// The kind of value the prop takes.
    pub ty: ArgumentType,
    /// Where the value is written in the preview.
    pub at: Extent,
    /// Whether the value is written out as a literal (including literal lists,
    /// shapes made by name, `none`, and `some(...)`).
    pub literal: bool,
    /// Whether this prop was omitted on the preview's use and filled from its
    /// declared default or implicit `option<T>` `none`.
    pub omitted: bool,
    /// The starting value evaluated for the machine, with shape and field names.
    pub value: MapPreviewValue,
}

/// A value on a `person`'s `given` line, serializing directly as a
/// `PlayWorld` `WorldValue` JSON value (`null`, boolean, number, or string).
#[derive(Debug, Clone, PartialEq)]
pub enum MapPersonValue {
    None,
    Boolean(bool),
    Number(f64),
    String(String),
}

/// One `given` line of a top-level `person` block: matches `PlayWorld`'s
/// `WorldGiven` (`read`, optional `field`, `value`) plus its source extent.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPersonGiven {
    pub read: String,
    pub field: Option<String>,
    pub value: MapPersonValue,
    pub at: Extent,
}

/// One top-level `person "<Name>"` block from the root file, in source order.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPerson {
    pub name: String,
    /// The whole `person` block (heading line and any `given` lines beneath it).
    pub at: Extent,
    /// The quoted name on the `person` line.
    pub name_at: Extent,
    /// Her `given` lines, in source order (may be empty).
    pub given: Vec<MapPersonGiven>,
}

/// A `keyframes` block: where it is written, its line metadata, and its frames.
#[derive(Debug, Clone, PartialEq)]
pub struct MapKeyframes {
    pub name: String,
    /// The block: its line and its frames.
    pub at: Extent,
    /// Whether its frames are times from its start; else they are percents
    /// of its length.
    pub timed: bool,
    /// `fps=`: frame rate and value extent when written.
    pub fps: Option<MapKeyframesFps>,
    /// `quantize=`: quantize flag and value extent when written.
    pub quantize: Option<MapKeyframesQuantize>,
    /// `work-start=`: work area start mark and value extent when written.
    pub work_start: Option<MapMark>,
    /// `work-end=`: work area end mark and value extent when written.
    pub work_end: Option<MapMark>,
    /// `cue=`: named cue, time, and attribute extent when written on a frame.
    pub cue: Option<MapKeyframesCue>,
    /// Its frames, earliest first; frames written at one time keep the
    /// order written.
    pub frames: Vec<MapFrame>,
    /// Its bare `haptic` sensory track, when written.
    pub haptic: Option<MapHapticTrack>,
}

/// Bare `haptic` track or quoted `haptic "<name>"` reference inside a
/// `keyframes` block in the source map.
#[derive(Debug, Clone, PartialEq)]
pub struct MapHapticTrack {
    /// The `haptic` heading line and all pulse lines beneath it.
    pub at: Extent,
    /// The keyword `haptic`.
    pub word: Extent,
    /// The referenced top-level `haptic <name>` pattern name, when written as `haptic "<name>"`.
    pub reference: Option<String>,
    /// Pulses in strictly increasing `time` order (shared with `Map::haptics`
    /// when referencing a top-level `haptic <name>` pattern).
    pub pulses: std::sync::Arc<[MapHapticPulse]>,
}

/// A top-level `haptic <name>` declaration in the source map.
#[derive(Debug, Clone, PartialEq)]
pub struct MapHaptic {
    pub name: String,
    pub at: Extent,
    pub word: Extent,
    pub kind: MapHapticKind,
}

/// Whether a [`MapHaptic`] is a preset alias or a reusable multi-pulse pattern.
#[derive(Debug, Clone, PartialEq)]
pub enum MapHapticKind {
    Preset {
        preset: String,
        preset_at: Extent,
        intensity: Option<f64>,
        intensity_at: Option<Extent>,
    },
    Pattern {
        timed: bool,
        pulses: std::sync::Arc<[MapHapticPulse]>,
    },
}

/// One pulse of a `keyframes` `haptic` track in the source map.
#[derive(Debug, Clone, PartialEq)]
pub struct MapHapticPulse {
    /// The pulse line.
    pub at: Extent,
    /// Its timestamp head (`450ms`, `100%`, `from`, `to`).
    pub head: Extent,
    /// When it fires: milliseconds in a timed block, else percent (`0..=100`).
    pub time: f64,
    /// Pulse duration in milliseconds (`1..=10_000`).
    pub duration_ms: u32,
    /// Source extent of the `duration=` value.
    pub duration_at: Extent,
    /// Pulse intensity (`0.0..=1.0`, default `0.5`).
    pub intensity: f32,
    /// Source extent of the `intensity=` value when written explicitly.
    pub intensity_at: Option<Extent>,
}

/// `fps=` on a `keyframes` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapKeyframesFps {
    pub value: u32,
    pub at: Extent,
}

/// `quantize=` on a `keyframes` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapKeyframesQuantize {
    pub value: bool,
    pub at: Extent,
}

/// A time (milliseconds, `timed: true`) or percent (`timed: false`) mark with
/// its source extent (`work-start=`, `work-end=`, `exit-time=`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapMark {
    pub value: f64,
    pub timed: bool,
    pub at: Extent,
}

/// A named `cue=` on a frame of a `keyframes` block.
#[derive(Debug, Clone, PartialEq)]
pub struct MapKeyframesCue {
    pub name: String,
    pub time: f64,
    pub at: Extent,
}

/// One frame of a block.
#[derive(Debug, Clone, PartialEq)]
pub struct MapFrame {
    /// In a block of headings, the `id` of the heading this frame sits under;
    /// `None` in a plain block of frames.
    pub heading: Option<String>,
    /// The frame: its line and any lines beneath it.
    pub at: Extent,
    /// Its head, `from`, `to`, `50%` or `300ms`: when it is, as written.
    pub head: Extent,
    /// When it is: milliseconds from the block's start in a block in
    /// times, else a percent of its length.
    pub time: f64,
    /// The value of its `animation-timing-function`, when it writes one.
    pub curve: Option<Extent>,
    /// Each value it keys, in the order written.
    pub keys: Vec<MapKey>,
}

/// One value a frame keys: the property, where its value is written, and
/// whether that value is written out, which an edit replaces whole; one
/// worked out from values written out, such as a call of a `fn`, is not.
#[derive(Debug, Clone, PartialEq)]
pub struct MapKey {
    pub property: String,
    pub value: Extent,
    pub literal: bool,
}

/// The animation an element plays: its block, by its position among
/// [`Map::keyframes`], where its `animation=` value is written, and how it
/// plays, in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct MapAnimation {
    pub keyframes: u32,
    /// In a block of headings, the `id` of the heading whose frames key this
    /// element; `None` for a plain block or a player with no heading of its own.
    pub heading: Option<String>,
    pub value: Extent,
    /// The curve that value writes, when it writes one: each frame that
    /// writes no `animation-timing-function` eases along it, and along
    /// `ease` when none is written.
    pub curve: Option<MapCurve>,
    /// How long one play lasts.
    pub duration: f64,
    /// How long it waits before its first play.
    pub delay: f64,
    pub infinite: bool,
    pub alternate: bool,
}

/// The curve an `animation=` value writes: its name as the value reads,
/// and where that name is in the file. Where is known only when the quoted
/// value holds no escape; `"rise 600ms\nease-out"` still names its curve.
#[derive(Debug, Clone, PartialEq)]
pub struct MapCurve {
    pub name: String,
    pub at: Option<Extent>,
}

/// A color of the theme, where the theme gives it, and its color values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapThemeColor {
    pub name: String,
    pub entry: Option<Extent>,
    /// The color in light, as written: `#16211d`.
    pub light: String,
    /// The color in dark, as written, when it differs from `light`.
    pub dark: Option<String>,
}

/// A shape declared in the build (folder or shipped library) whose type was
/// emitted into the plan: its plan type id, declared name, declaring file in
/// [`Map::files`], field names in declared order, and the folder files in
/// [`Map::files`] where it is in scope by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapShape {
    pub ty: u32,
    pub name: String,
    pub file: u32,
    pub fields: Vec<String>,
    /// Field names that declare an explicit `= <default>` expression (so
    /// omitting them differs from writing explicit `none`).
    pub defaulted_fields: Vec<String>,
    pub in_files: Vec<u32>,
}

/// A file an extent names: its path in the folder with `.pr`, or the
/// path a `use` names a shipped library by, which no folder holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapFile {
    pub path: String,
    pub shipped: bool,
}

/// Where something is written: a file of [`Map::files`], by its
/// position, and its span there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub file: u32,
    pub span: Span,
}

/// The experiment that varies a component presented by the root, and how
/// many cases it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapVersions {
    pub experiment: String,
    pub cases: u32,
}

/// A component with a view.
#[derive(Debug, Clone, PartialEq)]
pub struct MapComponent {
    pub component: ComponentId,
    pub name: String,
    /// Where the component is written.
    pub at: Extent,
    /// Its artboard's position among the artboards of the views' records.
    pub artboard: u32,
    /// Each prop, in the order declared (matching
    /// `Tables::props_of(component)`, so a prop's place here is the key
    /// `component_view`'s `props` takes).
    pub props: Vec<MapProp>,
    /// Each own state slot, in the order declared (matching
    /// `Tables::component_slots_of(component)`, so a slot's place here is the
    /// key `component_view`'s `own` takes).
    pub state: Vec<MapState>,
    /// Each element of its view, at its place ([`ElementKey::element`]).
    pub elements: Vec<MapElement>,
    /// Each `shader-effect` and `shader-paint` tag in this component's view,
    /// carrying its source extent, shader path, and reflected WGSL inputs.
    pub shader_modifiers: Vec<MapShaderModifier>,
    /// Each use of its view in the view's order, then each `for`'s row.
    pub uses: Vec<MapUse>,
    /// Each `if` and `match` region of its view, in view order.
    pub regions: Vec<MapRegion>,
    /// Its `animator` state machine, when the component declares one.
    pub animator: Option<MapAnimator>,
    /// The first experiment whose `assigned(...)` value reaches this component
    /// from the root, when one does.
    pub versions: Option<MapVersions>,
}

/// Whether a [`MapRegion`] is an `if` or a `match`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapRegionKind {
    If,
    Match,
}

impl MapRegionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::If => "if",
            Self::Match => "match",
        }
    }
}

/// One arm header of a [`MapRegion`] (`if <cond>`, `else`, or `case <pat>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapArmHead {
    pub arm: u32,
    pub head: Extent,
}

/// One conditional (`if` or `match`) region of a component's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapRegion {
    pub region: RegionId,
    pub kind: MapRegionKind,
    pub at: Extent,
    pub subject: Extent,
    pub parent: Option<u32>,
    pub arm: Option<Arm>,
    pub arms: Vec<MapArmHead>,
}

/// A component's `animator` block with extents for every layer, state, and move.
#[derive(Debug, Clone, PartialEq)]
pub struct MapAnimator {
    pub at: Extent,
    pub layers: Vec<MapAnimatorLayer>,
}

/// One `layer` of a [`MapAnimator`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapAnimatorLayer {
    pub name: String,
    pub at: Extent,
    pub entry: Vec<MapAnimatorMove>,
    pub any: Vec<MapAnimatorMove>,
    pub states: Vec<MapAnimatorState>,
}

/// One `state` of a [`MapAnimatorLayer`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapAnimatorState {
    pub name: String,
    pub at: Extent,
    pub animation: MapAnimation,
    pub entered: Option<Extent>,
    pub moves: Vec<MapAnimatorMove>,
}

/// One `to <state>` transition inside an `entry`, `any`, or `state` line.
#[derive(Debug, Clone, PartialEq)]
pub struct MapAnimatorMove {
    pub to: String,
    pub to_index: u32,
    pub at: Extent,
    pub when: Option<Extent>,
    pub duration: f64,
    pub duration_at: Option<Extent>,
    pub exit_time: Option<MapMark>,
}

/// A prop of a component, its type, and what each use of the component gives
/// it. A prop's place in [`MapComponent::props`] matches
/// `Tables::props_of(component)` and is the key `component_view`'s `props`
/// takes.
#[derive(Debug, Clone, PartialEq)]
pub struct MapProp {
    pub name: String,
    /// The kind of value the prop takes (`ArgumentType::Action` for an action
    /// prop).
    pub ty: ArgumentType,
    /// The case names, in declared order, for an `enum<...>` prop; empty
    /// otherwise.
    pub cases: Vec<String>,
    /// The argument of each use that gives it, in the order of the views
    /// that hold the uses.
    pub fills: Vec<Fill>,
}

/// One own state slot of a component. A slot's place in
/// [`MapComponent::state`] matches `Tables::component_slots_of(component)` and
/// is the key `component_view`'s `own` takes.
#[derive(Debug, Clone, PartialEq)]
pub struct MapState {
    pub name: String,
    /// The kind of value the state slot holds.
    pub ty: ArgumentType,
    /// The case names, in declared order, for an `enum<...>` state slot;
    /// empty otherwise.
    pub cases: Vec<String>,
    /// Where the `state` line is written.
    pub at: Extent,
}

/// An argument a use gives a prop: where its value is written, and
/// whether the use is a `for`'s row, so one argument gives each row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub value: Extent,
    pub row: bool,
}

/// One element of a view.
#[derive(Debug, Clone, PartialEq)]
pub struct MapElement {
    pub key: ElementKey,
    pub tag: String,
    /// The element's authored `id="..."`, when written as a literal.
    pub id: Option<String>,
    /// The element, its attributes and what it holds.
    pub at: Extent,
    /// The element it is in, by its place; none at the top of the view.
    pub parent: Option<u32>,
    /// The arm of the `if` or `match` nearest around it.
    pub arm: Option<Arm>,
    /// Its object in the plan, when it is one.
    pub object: Option<ObjectId>,
    /// Its box among its component's artboard's records, by local id.
    /// What the records draw for it is beneath this box.
    pub local_id: u32,
    /// The text it shows, written after its tag or as `text=`.
    pub content: Option<Words>,
    /// Each property of its look it writes or its style gives it (and on a
    /// `video`, its own `file`, `poster`, `fit`, `autoplay`, `muted` and
    /// `loop` values; on an `image`, `file`; on a `symbol`, `symbol`), its own
    /// first in the order written, then its style's.
    pub looks: Vec<Look>,
    /// Non-look attributes written on the tag (plus `transition=`), in source
    /// order: `id`, `class`, `press`, `label`, `role`, `disabled`, `checked`,
    /// `color-scheme`, `transition`, `animation`, `-primer-exit-animation`, `fit`,
    /// and `input` / `video` / timeline attributes.
    pub attributes: Vec<MapAttribute>,
    /// Properties left out of [`Self::looks`] because a style's `:checked`
    /// or `:disabled` part can replace them on this element (or a style
    /// shorthand dropped from `looks` because one of its longhands was
    /// parted).
    pub state_looks: Vec<StateLook>,
    /// Parsed `transition=` entries on this element (with extents).
    pub transitions: Vec<MapTransition>,
    /// The animation it plays, when it plays one.
    pub animation: Option<MapAnimation>,
    /// The `-primer-exit-animation=` it plays as it leaves, when it plays one.
    pub exit_animation: Option<MapAnimation>,
    /// The `.wgsl` shader path on a `shader` element; `None` on non-shader
    /// elements and omitted from JSON when `None`.
    pub shader_path: Option<String>,
    /// Reflected WGSL `struct Inputs` fields and Group 1 texture slots on a
    /// `shader` element; empty on non-shader elements and omitted from JSON
    /// when empty.
    pub shader_inputs: Vec<MapShaderInput>,
}

/// Reflected kind of one WGSL `struct Inputs` uniform or Group 1 texture slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapShaderInputKind {
    Float,
    Int,
    Uint,
    Bool,
    Color,
    Vec2,
    Vec3,
    Vec4,
    Texture,
}

impl MapShaderInputKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Int => "int",
            Self::Uint => "uint",
            Self::Bool => "bool",
            Self::Color => "color",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::Texture => "texture",
        }
    }
}

/// Reflected `/// default=` value on one WGSL `struct Inputs` field.
#[derive(Debug, Clone, PartialEq)]
pub enum MapShaderInputDefault {
    Float(f32),
    Int(i64),
    Uint(u64),
    Bool(bool),
    Color(String),
    Vec(Vec<f32>),
}

/// One reflected WGSL `struct Inputs` uniform or Group 1 texture binding on a
/// `shader`, `shader-effect`, or `shader-paint` tag.
#[derive(Debug, Clone, PartialEq)]
pub struct MapShaderInput {
    pub name: String,
    pub kind: MapShaderInputKind,
    pub default: Option<MapShaderInputDefault>,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

/// One `shader-effect` or `shader-paint` tag attached within a component's
/// view, carrying its source extent, shader path, and reflected WGSL inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct MapShaderModifier {
    pub tag: String,
    pub id: Option<String>,
    pub at: Extent,
    pub path: String,
    pub shader_inputs: Vec<MapShaderInput>,
}

/// One non-look attribute written on an element's tag (or `transition=`).
#[derive(Debug, Clone, PartialEq)]
pub struct MapAttribute {
    pub name: String,
    pub value: Extent,
    pub origin: Origin,
}

/// One parsed entry of an element's `transition=` attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct MapTransition {
    pub property: String,
    pub duration: f64,
    pub delay: f64,
    pub ease: MapEase,
    /// Extent of the full `transition=` attribute value.
    pub value: Extent,
    /// Extent of this entry inside the quoted `transition=` string when the
    /// string holds no escapes.
    pub at: Option<Extent>,
}

/// Easing curve of a [`MapTransition`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MapEase {
    Linear,
    Hold,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    Bounce(f32),
    Physics { stiffness: f32, damping: f32, mass: f32 },
}

/// A state or pseudo part of a style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StylePartKind {
    Checked,
    Disabled,
    Active,
    Placeholder,
}

impl StylePartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checked => ":checked",
            Self::Disabled => ":disabled",
            Self::Active => ":active",
            Self::Placeholder => "::placeholder",
        }
    }
}

/// A property of an element's look omitted from [`MapElement::looks`]
/// because a style's `:checked` or `:disabled` part can replace it on
/// this element, or because a style shorthand (`padding`, `margin`,
/// `font`) had one of its longhands parted.
#[derive(Debug, Clone, PartialEq)]
pub struct StateLook {
    pub property: String,
    pub style: String,
    pub member: Extent,
    pub token: Option<Token>,
    pub parts: Vec<StylePartKind>,
    /// What the element's own tag writes for this property, if anything.
    pub own: Option<Look>,
}

/// Where a single property's value comes from on a [`MapElement`]
/// ([`MapElement::origin_of`]), covering exact looks, shorthands
/// (`padding` for `padding-top`, `margin` for `margin-top`, `font` for
/// `font-size` and `font-weight`), and properties a style's `:checked` or
/// `:disabled` part can replace.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyOrigin<'a> {
    /// A look from [`MapElement::looks`], either exact or a shorthand
    /// covering the property.
    Look(&'a Look),
    /// A style property omitted from [`MapElement::looks`] because a
    /// `:checked` or `:disabled` part can replace it on this element.
    State {
        style: &'a str,
        member: Extent,
        token: Option<&'a Token>,
        parts: Vec<StylePartKind>,
        own: Option<&'a Look>,
    },
}

impl MapElement {
    /// Where `property`'s value comes from on this element: an exact look,
    /// a state-parted look, or a shorthand covering `property`.
    pub fn origin_of(&self, property: &str) -> Option<PropertyOrigin<'_>> {
        if let Some(look) = self.looks.iter().find(|look| look.property == property) {
            return Some(PropertyOrigin::Look(look));
        }
        if let Some(state) = self.state_looks.iter().find(|state| state.property == property) {
            return Some(PropertyOrigin::State {
                style: &state.style,
                member: state.member,
                token: state.token.as_ref(),
                parts: self.state_parts_for(property, &state.parts),
                own: state.own.as_ref(),
            });
        }
        if let Some(look) = self.looks.iter().find(|look| touches(property, &look.property)) {
            return Some(PropertyOrigin::Look(look));
        }
        if let Some(state) = self
            .state_looks
            .iter()
            .find(|state| touches(property, &state.property) || touches(&state.property, property))
        {
            return Some(PropertyOrigin::State {
                style: &state.style,
                member: state.member,
                token: state.token.as_ref(),
                parts: self.state_parts_for(property, &state.parts),
                own: state.own.as_ref(),
            });
        }
        None
    }

    fn state_parts_for(&self, property: &str, base: &[StylePartKind]) -> Vec<StylePartKind> {
        let mut checked = base.contains(&StylePartKind::Checked);
        let mut disabled = base.contains(&StylePartKind::Disabled);
        for state in &self.state_looks {
            if touches(&state.property, property) {
                checked |= state.parts.contains(&StylePartKind::Checked);
                disabled |= state.parts.contains(&StylePartKind::Disabled);
            }
        }
        let mut parts = Vec::new();
        if checked {
            parts.push(StylePartKind::Checked);
        }
        if disabled {
            parts.push(StylePartKind::Disabled);
        }
        parts
    }
}

/// The text an element shows: where its value is written, whether it is
/// words written out (which an edit replaces whole), and where it comes
/// from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    pub value: Extent,
    pub literal: bool,
    pub origin: WordsOrigin,
}

/// Where the words a `text` shows come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordsOrigin {
    /// Words written out on the tag: `"Not now"`.
    Literal,
    /// Worked out as the view runs from what the element writes, reading
    /// no prop, or chosen with `if` or `match`.
    Expression,
    /// Worked out from a prop of the component (its first read), which
    /// each use gives as an argument ([`MapComponent::props`]).
    Argument { prop: u32 },
    /// Worked out from a prop every use gives as a `for`'s row.
    Row { prop: u32 },
}

/// A use of a component in a view, or a `for` and its row.
#[derive(Debug, Clone, PartialEq)]
pub struct MapUse {
    /// The component it shows.
    pub component: ComponentId,
    /// The use's authored `id="..."`, when written as a literal.
    pub id: Option<String>,
    /// The use, as written; a `for`'s row use.
    pub at: Extent,
    /// The `for` it is the row of, as written.
    pub rows: Option<Extent>,
    /// Structured `for` loop metadata when this use is a `for` row.
    pub list: Option<MapForList>,
    pub parent: Option<u32>,
    pub arm: Option<Arm>,
    /// Its object in the plan, when it is one: a `for`'s list always is.
    pub object: Option<ObjectId>,
    /// Its host among the artboard's records, or a `for`'s list.
    pub local_id: u32,
    /// Where it is placed, each property as an element's.
    pub looks: Vec<Look>,
    /// Each argument the use writes for a prop of the component it shows,
    /// in the used component's prop order.
    pub arguments: Vec<MapArgument>,
}

/// Structured header of a `for` loop backing a `for` row [`MapUse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapForList {
    pub at: Extent,
    pub item: String,
    pub index: Option<String>,
    pub list: Extent,
    pub key: Option<Extent>,
}

/// One argument a component use gives a prop of the component it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapArgument {
    /// The prop's position in the used component's `props` list.
    pub prop: u32,
    /// The prop's name as declared.
    pub name: String,
    /// The kind of value the prop takes.
    pub ty: ArgumentType,
    /// Where the argument's value is written on the use.
    pub value: Extent,
    /// Where the argument's value comes from.
    pub origin: ArgumentOrigin,
}

/// The kind of value a component's prop takes, as Properties chooses a
/// control for a literal argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentType {
    String,
    Number,
    Boolean,
    Enum,
    Duration,
    Moment,
    Action,
    Other,
}

impl ArgumentType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Enum => "enum",
            Self::Duration => "duration",
            Self::Moment => "moment",
            Self::Action => "action",
            Self::Other => "other",
        }
    }
}

/// Where an argument written on a component use comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentOrigin {
    /// Written out on the use: a string, number, or boolean literal.
    Literal,
    /// Worked out as the view runs from what the use writes, reading no
    /// prop of the enclosing component (including a `for` row's item or
    /// index, state, derives, or a choice).
    Expression,
    /// Worked out from a prop of the enclosing component (its first read).
    Argument { prop: u32 },
    /// Worked out from a prop of the enclosing component that every use
    /// gives as a `for`'s row.
    Row { prop: u32 },
    /// An action, action prop, or request handed to an `action` prop.
    Action,
}

/// An arm of a region of the plan: a side of an `if` or a case of a
/// `match`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arm {
    pub region: RegionId,
    pub arm: u32,
}

/// One property of an element's look: its name as written, where its
/// value is written, and where it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub property: String,
    pub value: Extent,
    pub origin: Origin,
}

/// Where a property's value comes from, which says what an edit of it
/// changes.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    /// Written out on the element: a number, a word, a color, a length.
    Literal,
    /// Worked out as the view runs from what the element writes, reading
    /// no prop.
    Expression,
    /// A color of the theme the element names.
    Theme { token: Token },
    /// Given by the style its `class=` takes: the line of the style that
    /// gives it, and the theme's color it names, if it names one.
    Style { style: String, member: Extent, token: Option<Token> },
    /// Worked out from a prop of the component (its first read), which
    /// each use gives as an argument ([`MapComponent::props`]): one use's
    /// or more.
    Argument { prop: u32 },
    /// Worked out from a prop every use gives as a `for`'s row, so one
    /// argument gives each row.
    Row { prop: u32 },
}

/// A color of the theme, and where the theme gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub name: String,
    pub entry: Option<Extent>,
}


impl Map {
    /// The map as JSON, for a host that sends it to the editor. Each
    /// extent is `{"file", "start": {"line", "column"}, "end": ...}`, its
    /// file a position among `files`; each origin `{"kind", ...}` with its
    /// kind's fields; an id is its number.
    pub fn json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"files\":[");
        for (at, file) in self.files.iter().enumerate() {
            comma(&mut out, at);
            let _ = write!(out, "{{\"path\":{},\"shipped\":{}}}", json_string(&file.path), file.shipped);
        }
        out.push_str("],\"theme\":[");
        for (at, color) in self.theme.iter().enumerate() {
            comma(&mut out, at);
            let _ = write!(out, "{{\"name\":{},\"entry\":", json_string(&color.name));
            optional_extent(&mut out, color.entry.as_ref());
            let _ = write!(out, ",\"light\":{},\"dark\":", json_string(&color.light));
            match &color.dark {
                Some(dark) => out.push_str(&json_string(dark)),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        out.push_str("],\"shapes\":[");
        for (at, shape) in self.shapes.iter().enumerate() {
            comma(&mut out, at);
            let _ = write!(
                out,
                "{{\"type\":{},\"name\":{},\"file\":{},\"fields\":[",
                shape.ty,
                json_string(&shape.name),
                shape.file,
            );
            for (field_at, field) in shape.fields.iter().enumerate() {
                comma(&mut out, field_at);
                out.push_str(&json_string(field));
            }
            out.push_str("],\"inFiles\":[");
            for (file_at, file) in shape.in_files.iter().enumerate() {
                comma(&mut out, file_at);
                let _ = write!(out, "{file}");
            }
            out.push(']');
            if !shape.defaulted_fields.is_empty() {
                out.push_str(",\"defaultedFields\":[");
                for (df_at, field) in shape.defaulted_fields.iter().enumerate() {
                    comma(&mut out, df_at);
                    out.push_str(&json_string(field));
                }
                out.push(']');
            }
            out.push('}');
        }
        out.push_str("],\"components\":[");
        for (at, component) in self.components.iter().enumerate() {
            comma(&mut out, at);
            component.json(&mut out);
        }
        out.push_str("],\"keyframes\":[");
        for (at, block) in self.keyframes.iter().enumerate() {
            comma(&mut out, at);
            block.json(&mut out);
        }
        out.push_str("],\"previews\":[");
        for (at, preview) in self.previews.iter().enumerate() {
            comma(&mut out, at);
            preview.json(&mut out);
        }
        out.push_str("],\"people\":[");
        for (at, person) in self.people.iter().enumerate() {
            comma(&mut out, at);
            person.json(&mut out);
        }
        out.push_str("],\"flow\":");
        self.flow.json(&mut out);
        if !self.styles.is_empty() {
            out.push_str(",\"styles\":[");
            for (at, style) in self.styles.iter().enumerate() {
                comma(&mut out, at);
                style.json(&mut out);
            }
            out.push(']');
        }
        if !self.fonts.is_empty() {
            out.push_str(",\"fonts\":[");
            for (at, font) in self.fonts.iter().enumerate() {
                comma(&mut out, at);
                font.json(&mut out);
            }
            out.push(']');
        }
        if !self.takes.is_empty() {
            out.push_str(",\"takes\":[");
            for (at, take) in self.takes.iter().enumerate() {
                comma(&mut out, at);
                take.json(&mut out);
            }
            out.push(']');
        }
        if !self.haptics.is_empty() {
            out.push_str(",\"haptics\":[");
            for (at, haptic) in self.haptics.iter().enumerate() {
                comma(&mut out, at);
                haptic.json(&mut out);
            }
            out.push(']');
        }
        let _ = write!(out, ",\"hasWebSurface\":{},\"webEntryEvent\":", self.has_web_surface);
        match &self.web_entry_event {
            Some(event) => out.push_str(&json_string(event)),
            None => out.push_str("null"),
        }
        out.push_str(",\"webRoutes\":[");
        for (at, route) in self.web_routes.iter().enumerate() {
            comma(&mut out, at);
            out.push_str(&json_string(route));
        }
        out.push_str("],\"nativeToWebTransitions\":[");
        for (at, route) in self.native_to_web_transitions.iter().enumerate() {
            comma(&mut out, at);
            out.push_str(&json_string(route));
        }
        out.push_str("]}");
        out
    }
}

impl MapStyle {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&self.name));
        extent(out, &self.at);
        if let Some(from) = &self.from {
            let _ = write!(out, ",\"from\":{}", json_string(from));
        }
        out.push_str(",\"members\":");
        looks(out, &self.members);
        if !self.parts.is_empty() {
            out.push_str(",\"parts\":[");
            for (at, part) in self.parts.iter().enumerate() {
                comma(out, at);
                let _ = write!(out, "{{\"kind\":{},\"at\":", json_string(part.kind.as_str()));
                extent(out, &part.at);
                out.push_str(",\"members\":");
                looks(out, &part.members);
                out.push('}');
            }
            out.push(']');
        }
        out.push('}');
    }
}

impl MapFont {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"family\":{},\"at\":", json_string(&self.family));
        extent(out, &self.at);
        out.push_str(",\"faces\":[");
        for (at, face) in self.faces.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"weights\":[{},{}],\"italic\":{},\"file\":{}}}",
                face.weights.0,
                face.weights.1,
                face.italic,
                json_string(&face.file)
            );
        }
        out.push_str("]}");
    }
}

impl MapTake {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&self.name));
        extent(out, &self.at);
        out.push_str(",\"nameAt\":");
        extent(out, &self.name_at);
        out.push_str(",\"steps\":[");
        for (at, step) in self.steps.iter().enumerate() {
            comma(out, at);
            out.push_str("{\"at\":");
            extent(out, &step.at);
            let _ = write!(
                out,
                ",\"kind\":{},\"text\":{}",
                json_string(&step.kind),
                json_string(&step.text)
            );
            if !step.pacing.is_empty() {
                out.push_str(",\"pacing\":[");
                for (p_at, p) in step.pacing.iter().enumerate() {
                    comma(out, p_at);
                    let _ = write!(out, "{{\"word\":{},\"at\":", json_string(&p.word));
                    extent(out, &p.at);
                    out.push('}');
                }
                out.push(']');
            }
            out.push('}');
        }
        out.push_str("]}");
    }
}

fn mark_json(out: &mut String, mark: &MapMark) {
    out.push_str("{\"value\":");
    number(out, mark.value);
    let _ = write!(out, ",\"timed\":{},\"at\":", mark.timed);
    extent(out, &mark.at);
    out.push('}');
}

fn origin_json(out: &mut String, origin: &Origin) {
    match origin {
        Origin::Literal => out.push_str("{\"kind\":\"literal\"}"),
        Origin::Expression => out.push_str("{\"kind\":\"expression\"}"),
        Origin::Theme { token: named } => {
            out.push_str("{\"kind\":\"theme\",\"token\":");
            token(out, named);
            out.push('}');
        }
        Origin::Style { style, member, token: named } => {
            let _ = write!(out, "{{\"kind\":\"style\",\"style\":{},\"member\":", json_string(style));
            extent(out, member);
            out.push_str(",\"token\":");
            match named {
                Some(named) => token(out, named),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        Origin::Argument { prop } => {
            let _ = write!(out, "{{\"kind\":\"argument\",\"prop\":{prop}}}");
        }
        Origin::Row { prop } => {
            let _ = write!(out, "{{\"kind\":\"row\",\"prop\":{prop}}}");
        }
    }
}

fn map_attributes_json(out: &mut String, attrs: &[MapAttribute]) {
    out.push('[');
    for (at, attr) in attrs.iter().enumerate() {
        comma(out, at);
        let _ = write!(out, "{{\"name\":{},\"value\":", json_string(&attr.name));
        extent(out, &attr.value);
        out.push_str(",\"origin\":");
        origin_json(out, &attr.origin);
        out.push('}');
    }
    out.push(']');
}

fn transitions_json(out: &mut String, transitions: &[MapTransition]) {
    out.push('[');
    for (at, tr) in transitions.iter().enumerate() {
        comma(out, at);
        let _ = write!(out, "{{\"property\":{},\"duration\":", json_string(&tr.property));
        number(out, tr.duration);
        out.push_str(",\"delay\":");
        number(out, tr.delay);
        out.push_str(",\"ease\":");
        match tr.ease {
            MapEase::Linear => out.push_str("{\"kind\":\"linear\"}"),
            MapEase::Hold => out.push_str("{\"kind\":\"hold\"}"),
            MapEase::Cubic { x1, y1, x2, y2 } => {
                out.push_str("{\"kind\":\"cubic\",\"x1\":");
                number(out, f64::from(x1));
                out.push_str(",\"y1\":");
                number(out, f64::from(y1));
                out.push_str(",\"x2\":");
                number(out, f64::from(x2));
                out.push_str(",\"y2\":");
                number(out, f64::from(y2));
                out.push('}');
            }
            MapEase::Bounce(bounce) => {
                out.push_str("{\"kind\":\"bounce\",\"bounce\":");
                number(out, f64::from(bounce));
                out.push('}');
            }
            MapEase::Physics { stiffness, damping, mass } => {
                out.push_str("{\"kind\":\"physics\",\"stiffness\":");
                number(out, f64::from(stiffness));
                out.push_str(",\"damping\":");
                number(out, f64::from(damping));
                out.push_str(",\"mass\":");
                number(out, f64::from(mass));
                out.push('}');
            }
        }
        out.push_str(",\"value\":");
        extent(out, &tr.value);
        out.push_str(",\"at\":");
        optional_extent(out, tr.at.as_ref());
        out.push('}');
    }
    out.push(']');
}

impl MapRegion {
    fn json(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{\"region\":{},\"kind\":{},\"at\":",
            self.region.0,
            json_string(self.kind.as_str())
        );
        extent(out, &self.at);
        out.push_str(",\"subject\":");
        extent(out, &self.subject);
        out.push_str(",\"parent\":");
        optional_number(out, self.parent);
        out.push_str(",\"arm\":");
        arm(out, self.arm);
        out.push_str(",\"arms\":[");
        for (at, head) in self.arms.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"arm\":{},\"head\":", head.arm);
            extent(out, &head.head);
            out.push('}');
        }
        out.push_str("]}");
    }
}

impl MapAnimator {
    fn json(&self, out: &mut String) {
        out.push_str("{\"at\":");
        extent(out, &self.at);
        out.push_str(",\"layers\":[");
        for (at, layer) in self.layers.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&layer.name));
            extent(out, &layer.at);
            out.push_str(",\"entry\":");
            animator_moves_json(out, &layer.entry);
            out.push_str(",\"any\":");
            animator_moves_json(out, &layer.any);
            out.push_str(",\"states\":[");
            for (s_at, state) in layer.states.iter().enumerate() {
                comma(out, s_at);
                let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&state.name));
                extent(out, &state.at);
                out.push_str(",\"animation\":");
                animation(out, Some(&state.animation));
                out.push_str(",\"entered\":");
                optional_extent(out, state.entered.as_ref());
                out.push_str(",\"moves\":");
                animator_moves_json(out, &state.moves);
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push_str("]}");
    }
}

fn animator_moves_json(out: &mut String, moves: &[MapAnimatorMove]) {
    out.push('[');
    for (at, mv) in moves.iter().enumerate() {
        comma(out, at);
        let _ = write!(
            out,
            "{{\"to\":{},\"toIndex\":{},\"at\":",
            json_string(&mv.to),
            mv.to_index
        );
        extent(out, &mv.at);
        out.push_str(",\"when\":");
        optional_extent(out, mv.when.as_ref());
        out.push_str(",\"duration\":");
        number(out, mv.duration);
        out.push_str(",\"durationAt\":");
        optional_extent(out, mv.duration_at.as_ref());
        out.push_str(",\"exitTime\":");
        match &mv.exit_time {
            Some(mark) => mark_json(out, mark),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push(']');
}

impl MapPreview {
    fn json(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{\"component\":{},\"componentName\":{},\"name\":{},\"at\":",
            self.component.0,
            json_string(&self.component_name),
            json_string(&self.name)
        );
        extent(out, &self.at);
        out.push_str(",\"nameAt\":");
        extent(out, &self.name_at);
        out.push_str(",\"useAt\":");
        extent(out, &self.use_at);
        out.push_str(",\"colorScheme\":");
        match self.color_scheme {
            Some(scheme) => out.push_str(&json_string(scheme.as_str())),
            None => out.push_str("null"),
        }
        out.push_str(",\"props\":[");
        for (at, prop) in self.props.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"prop\":{},\"name\":{},\"type\":{},\"at\":",
                prop.prop,
                json_string(&prop.name),
                json_string(prop.ty.as_str())
            );
            extent(out, &prop.at);
            let _ = write!(out, ",\"literal\":{}", prop.literal);
            if prop.omitted {
                out.push_str(",\"omitted\":true");
            }
            out.push_str(",\"value\":");
            preview_value_json(out, &prop.value);
            out.push('}');
        }
        out.push_str("]}");
    }
}

impl MapPerson {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&self.name));
        extent(out, &self.at);
        out.push_str(",\"nameAt\":");
        extent(out, &self.name_at);
        out.push_str(",\"given\":[");
        for (at, line) in self.given.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"read\":{}", json_string(&line.read));
            if let Some(field) = &line.field {
                let _ = write!(out, ",\"field\":{}", json_string(field));
            }
            out.push_str(",\"value\":");
            match &line.value {
                MapPersonValue::None => out.push_str("null"),
                MapPersonValue::Boolean(b) => {
                    let _ = write!(out, "{b}");
                }
                MapPersonValue::Number(n) => number(out, *n),
                MapPersonValue::String(s) => out.push_str(&json_string(s)),
            }
            out.push_str(",\"at\":");
            extent(out, &line.at);
            out.push('}');
        }
        out.push_str("]}");
    }
}

fn preview_value_json(out: &mut String, value: &MapPreviewValue) {
    match value {
        MapPreviewValue::Number(n) => {
            out.push_str("{\"kind\":\"number\",\"value\":");
            number(out, *n);
            out.push('}');
        }
        MapPreviewValue::Boolean(b) => {
            let _ = write!(out, "{{\"kind\":\"boolean\",\"value\":{b}}}");
        }
        MapPreviewValue::String(text) => {
            let _ = write!(out, "{{\"kind\":\"string\",\"value\":{}}}", json_string(text));
        }
        MapPreviewValue::None => out.push_str("{\"kind\":\"none\"}"),
        MapPreviewValue::Some(inner) => {
            out.push_str("{\"kind\":\"some\",\"value\":");
            preview_value_json(out, inner);
            out.push('}');
        }
        MapPreviewValue::Record { shape, names, fields } => {
            out.push_str("{\"kind\":\"record\"");
            if let Some(shape) = shape {
                let _ = write!(out, ",\"shape\":{}", json_string(shape));
            }
            if !names.is_empty() {
                out.push_str(",\"names\":[");
                for (at, name) in names.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&json_string(name));
                }
                out.push(']');
            }
            out.push_str(",\"fields\":[");
            for (at, field) in fields.iter().enumerate() {
                comma(out, at);
                preview_value_json(out, field);
            }
            out.push_str("]}");
        }
        MapPreviewValue::List(items) => {
            out.push_str("{\"kind\":\"list\",\"items\":[");
            for (at, item) in items.iter().enumerate() {
                comma(out, at);
                preview_value_json(out, item);
            }
            out.push_str("]}");
        }
        MapPreviewValue::Duration(ms) => {
            let _ = write!(out, "{{\"kind\":\"duration\",\"ms\":{ms}}}");
        }
        MapPreviewValue::Moment(ms) => {
            let _ = write!(out, "{{\"kind\":\"moment\",\"ms\":{ms}}}");
        }
    }
}

/// A number as JSON: every number the checker keeps is finite.
fn number(out: &mut String, number: f64) {
    let _ = write!(out, "{}", if number.is_finite() { number } else { 0.0 });
}

impl MapKeyframes {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&self.name));
        extent(out, &self.at);
        let _ = write!(out, ",\"timed\":{}", self.timed);
        if let Some(fps) = &self.fps {
            let _ = write!(out, ",\"fps\":{{\"value\":{},\"at\":", fps.value);
            extent(out, &fps.at);
            out.push('}');
        }
        if let Some(quantize) = &self.quantize {
            let _ = write!(out, ",\"quantize\":{{\"value\":{},\"at\":", quantize.value);
            extent(out, &quantize.at);
            out.push('}');
        }
        if let Some(work_start) = &self.work_start {
            out.push_str(",\"workStart\":");
            mark_json(out, work_start);
        }
        if let Some(work_end) = &self.work_end {
            out.push_str(",\"workEnd\":");
            mark_json(out, work_end);
        }
        if let Some(cue) = &self.cue {
            let _ = write!(out, ",\"cue\":{{\"name\":{},\"time\":", json_string(&cue.name));
            number(out, cue.time);
            out.push_str(",\"at\":");
            extent(out, &cue.at);
            out.push('}');
        }
        out.push_str(",\"frames\":[");
        for (at, frame) in self.frames.iter().enumerate() {
            comma(out, at);
            out.push('{');
            if let Some(heading) = &frame.heading {
                let _ = write!(out, "\"heading\":{},", json_string(heading));
            }
            out.push_str("\"at\":");
            extent(out, &frame.at);
            out.push_str(",\"head\":");
            extent(out, &frame.head);
            out.push_str(",\"time\":");
            number(out, frame.time);
            out.push_str(",\"curve\":");
            optional_extent(out, frame.curve.as_ref());
            out.push_str(",\"keys\":[");
            for (at, key) in frame.keys.iter().enumerate() {
                comma(out, at);
                let _ = write!(out, "{{\"property\":{},\"value\":", json_string(&key.property));
                extent(out, &key.value);
                let _ = write!(out, ",\"literal\":{}}}", key.literal);
            }
            out.push_str("]}");
        }
        out.push(']');
        if let Some(haptic) = &self.haptic {
            out.push_str(",\"haptic\":{\"at\":");
            extent(out, &haptic.at);
            out.push_str(",\"word\":");
            extent(out, &haptic.word);
            if let Some(reference) = &haptic.reference {
                let _ = write!(out, ",\"reference\":{}", json_string(reference));
            }
            out.push_str(",\"pulses\":[");
            for (idx, pulse) in haptic.pulses.iter().enumerate() {
                comma(out, idx);
                haptic_pulse_json(out, pulse);
            }
            out.push_str("]}");
        }
        out.push('}');
    }
}

fn haptic_pulse_json(out: &mut String, pulse: &MapHapticPulse) {
    out.push_str("{\"at\":");
    extent(out, &pulse.at);
    out.push_str(",\"head\":");
    extent(out, &pulse.head);
    out.push_str(",\"time\":");
    number(out, pulse.time);
    let _ = write!(out, ",\"durationMs\":{},\"durationAt\":", pulse.duration_ms);
    extent(out, &pulse.duration_at);
    out.push_str(",\"intensity\":");
    number(out, f64::from(pulse.intensity));
    out.push_str(",\"intensityAt\":");
    optional_extent(out, pulse.intensity_at.as_ref());
    out.push('}');
}

impl MapHaptic {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&self.name));
        extent(out, &self.at);
        out.push_str(",\"word\":");
        extent(out, &self.word);
        match &self.kind {
            MapHapticKind::Preset { preset, preset_at, intensity, intensity_at } => {
                let _ = write!(out, ",\"kind\":\"preset\",\"preset\":{},\"presetAt\":", json_string(preset));
                extent(out, preset_at);
                out.push_str(",\"intensity\":");
                match intensity {
                    Some(v) => number(out, *v),
                    None => out.push_str("null"),
                }
                out.push_str(",\"intensityAt\":");
                optional_extent(out, intensity_at.as_ref());
            }
            MapHapticKind::Pattern { timed, pulses } => {
                let _ = write!(out, ",\"kind\":\"pattern\",\"timed\":{timed},\"pulses\":[");
                for (idx, pulse) in pulses.iter().enumerate() {
                    comma(out, idx);
                    haptic_pulse_json(out, pulse);
                }
                out.push(']');
            }
        }
        out.push('}');
    }
}

fn animation(out: &mut String, animation: Option<&MapAnimation>) {
    let Some(animation) = animation else {
        out.push_str("null");
        return;
    };
    let _ = write!(out, "{{\"keyframes\":{},", animation.keyframes);
    if let Some(heading) = &animation.heading {
        let _ = write!(out, "\"heading\":{},", json_string(heading));
    }
    out.push_str("\"value\":");
    extent(out, &animation.value);
    out.push_str(",\"curve\":");
    match &animation.curve {
        Some(curve) => {
            let _ = write!(out, "{{\"name\":{},\"at\":", json_string(&curve.name));
            optional_extent(out, curve.at.as_ref());
            out.push('}');
        }
        None => out.push_str("null"),
    }
    out.push_str(",\"duration\":");
    number(out, animation.duration);
    out.push_str(",\"delay\":");
    number(out, animation.delay);
    let _ = write!(out, ",\"infinite\":{},\"alternate\":{}}}", animation.infinite, animation.alternate);
}

fn f32_json(out: &mut String, value: f32) {
    let normalized = if value == 0.0 { 0.0 } else { value };
    if normalized.is_finite() {
        let _ = write!(out, "{normalized}");
    } else {
        out.push('0');
    }
}

fn shader_inputs_json(out: &mut String, inputs: &[MapShaderInput]) {
    out.push('[');
    for (at, input) in inputs.iter().enumerate() {
        comma(out, at);
        let _ = write!(
            out,
            "{{\"name\":{},\"kind\":{}",
            json_string(&input.name),
            json_string(input.kind.as_str())
        );
        if let Some(default) = &input.default {
            out.push_str(",\"default\":");
            match default {
                MapShaderInputDefault::Float(v) => f32_json(out, *v),
                MapShaderInputDefault::Int(v) => {
                    let _ = write!(out, "{v}");
                }
                MapShaderInputDefault::Uint(v) => {
                    let _ = write!(out, "{v}");
                }
                MapShaderInputDefault::Bool(v) => {
                    let _ = write!(out, "{v}");
                }
                MapShaderInputDefault::Color(hex) => out.push_str(&json_string(hex)),
                MapShaderInputDefault::Vec(vals) => {
                    out.push('[');
                    for (i, v) in vals.iter().enumerate() {
                        comma(out, i);
                        f32_json(out, *v);
                    }
                    out.push(']');
                }
            }
        }
        if let Some(min) = input.min {
            out.push_str(",\"min\":");
            f32_json(out, min);
        }
        if let Some(max) = input.max {
            out.push_str(",\"max\":");
            f32_json(out, max);
        }
        out.push('}');
    }
    out.push(']');
}

fn comma(out: &mut String, at: usize) {
    if at > 0 {
        out.push(',');
    }
}

fn extent(out: &mut String, extent: &Extent) {
    let Span { start, end } = extent.span;
    let _ = write!(
        out,
        "{{\"file\":{},\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}}}}",
        extent.file, start.line, start.column, end.line, end.column
    );
}

fn optional_extent(out: &mut String, at: Option<&Extent>) {
    match at {
        Some(at) => extent(out, at),
        None => out.push_str("null"),
    }
}

fn optional_number(out: &mut String, number: Option<u32>) {
    match number {
        Some(number) => {
            let _ = write!(out, "{number}");
        }
        None => out.push_str("null"),
    }
}

fn arm(out: &mut String, arm: Option<Arm>) {
    match arm {
        Some(Arm { region, arm }) => {
            let _ = write!(out, "{{\"region\":{},\"arm\":{arm}}}", region.0);
        }
        None => out.push_str("null"),
    }
}

fn token(out: &mut String, token: &Token) {
    let _ = write!(out, "{{\"name\":{},\"entry\":", json_string(&token.name));
    optional_extent(out, token.entry.as_ref());
    out.push('}');
}

fn write_look(out: &mut String, look: &Look) {
    let _ = write!(out, "{{\"property\":{},\"value\":", json_string(&look.property));
    extent(out, &look.value);
    out.push_str(",\"origin\":");
    match &look.origin {
        Origin::Literal => out.push_str("{\"kind\":\"literal\"}"),
        Origin::Expression => out.push_str("{\"kind\":\"expression\"}"),
        Origin::Theme { token: named } => {
            out.push_str("{\"kind\":\"theme\",\"token\":");
            token(out, named);
            out.push('}');
        }
        Origin::Style { style, member, token: named } => {
            let _ = write!(out, "{{\"kind\":\"style\",\"style\":{},\"member\":", json_string(style));
            extent(out, member);
            out.push_str(",\"token\":");
            match named {
                Some(named) => token(out, named),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        Origin::Argument { prop } => {
            let _ = write!(out, "{{\"kind\":\"argument\",\"prop\":{prop}}}");
        }
        Origin::Row { prop } => {
            let _ = write!(out, "{{\"kind\":\"row\",\"prop\":{prop}}}");
        }
    }
    out.push('}');
}

fn looks(out: &mut String, looks: &[Look]) {
    out.push('[');
    for (at, look) in looks.iter().enumerate() {
        comma(out, at);
        write_look(out, look);
    }
    out.push(']');
}

fn state_looks(out: &mut String, looks: &[StateLook]) {
    out.push('[');
    for (at, look) in looks.iter().enumerate() {
        comma(out, at);
        let _ = write!(out, "{{\"property\":{},\"style\":{},\"member\":", json_string(&look.property), json_string(&look.style));
        extent(out, &look.member);
        out.push_str(",\"token\":");
        match &look.token {
            Some(named) => token(out, named),
            None => out.push_str("null"),
        }
        out.push_str(",\"parts\":[");
        for (at, part) in look.parts.iter().enumerate() {
            comma(out, at);
            out.push_str(&json_string(part.as_str()));
        }
        out.push_str("],\"own\":");
        match &look.own {
            Some(own) => write_look(out, own),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push(']');
}

fn words_origin_json(out: &mut String, origin: WordsOrigin) {
    match origin {
        WordsOrigin::Literal => out.push_str("{\"kind\":\"literal\"}"),
        WordsOrigin::Expression => out.push_str("{\"kind\":\"expression\"}"),
        WordsOrigin::Argument { prop } => {
            let _ = write!(out, "{{\"kind\":\"argument\",\"prop\":{prop}}}");
        }
        WordsOrigin::Row { prop } => {
            let _ = write!(out, "{{\"kind\":\"row\",\"prop\":{prop}}}");
        }
    }
}

fn argument_origin_json(out: &mut String, origin: ArgumentOrigin) {
    match origin {
        ArgumentOrigin::Literal => out.push_str("{\"kind\":\"literal\"}"),
        ArgumentOrigin::Expression => out.push_str("{\"kind\":\"expression\"}"),
        ArgumentOrigin::Argument { prop } => {
            let _ = write!(out, "{{\"kind\":\"argument\",\"prop\":{prop}}}");
        }
        ArgumentOrigin::Row { prop } => {
            let _ = write!(out, "{{\"kind\":\"row\",\"prop\":{prop}}}");
        }
        ArgumentOrigin::Action => out.push_str("{\"kind\":\"action\"}"),
    }
}

fn arguments(out: &mut String, arguments: &[MapArgument]) {
    out.push('[');
    for (at, argument) in arguments.iter().enumerate() {
        comma(out, at);
        let _ = write!(
            out,
            "{{\"prop\":{},\"name\":{},\"type\":{},\"value\":",
            argument.prop,
            json_string(&argument.name),
            json_string(argument.ty.as_str())
        );
        extent(out, &argument.value);
        out.push_str(",\"origin\":");
        argument_origin_json(out, argument.origin);
        out.push('}');
    }
    out.push(']');
}

impl MapComponent {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"component\":{},\"name\":{},\"at\":", self.component.0, json_string(&self.name));
        extent(out, &self.at);
        let _ = write!(out, ",\"artboard\":{},\"props\":[", self.artboard);
        for (at, prop) in self.props.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"name\":{},\"type\":{}",
                json_string(&prop.name),
                json_string(prop.ty.as_str())
            );
            if !prop.cases.is_empty() {
                out.push_str(",\"cases\":[");
                for (at, case) in prop.cases.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&json_string(case));
                }
                out.push(']');
            }
            out.push_str(",\"fills\":[");
            for (at, fill) in prop.fills.iter().enumerate() {
                comma(out, at);
                out.push_str("{\"value\":");
                extent(out, &fill.value);
                let _ = write!(out, ",\"row\":{}}}", fill.row);
            }
            out.push_str("]}");
        }
        out.push_str("],\"state\":[");
        for (at, slot) in self.state.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"name\":{},\"type\":{}",
                json_string(&slot.name),
                json_string(slot.ty.as_str())
            );
            if !slot.cases.is_empty() {
                out.push_str(",\"cases\":[");
                for (at, case) in slot.cases.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&json_string(case));
                }
                out.push(']');
            }
            out.push_str(",\"at\":");
            extent(out, &slot.at);
            out.push('}');
        }
        out.push_str("],\"elements\":[");
        for (at, element) in self.elements.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"element\":{},\"tag\":{},", element.key.element, json_string(&element.tag));
            if let Some(id) = &element.id {
                let _ = write!(out, "\"id\":{},", json_string(id));
            }
            out.push_str("\"at\":");
            extent(out, &element.at);
            out.push_str(",\"parent\":");
            optional_number(out, element.parent);
            out.push_str(",\"arm\":");
            arm(out, element.arm);
            out.push_str(",\"object\":");
            optional_number(out, element.object.map(|object| object.0));
            let _ = write!(out, ",\"localId\":{},\"content\":", element.local_id);
            match &element.content {
                Some(words) => {
                    out.push_str("{\"value\":");
                    extent(out, &words.value);
                    let _ = write!(out, ",\"literal\":{},\"origin\":", words.literal);
                    words_origin_json(out, words.origin);
                    out.push('}');
                }
                None => out.push_str("null"),
            }
            out.push_str(",\"looks\":");
            looks(out, &element.looks);
            if !element.attributes.is_empty() {
                out.push_str(",\"attributes\":");
                map_attributes_json(out, &element.attributes);
            }
            if !element.state_looks.is_empty() {
                out.push_str(",\"stateLooks\":");
                state_looks(out, &element.state_looks);
            }
            if !element.transitions.is_empty() {
                out.push_str(",\"transitions\":");
                transitions_json(out, &element.transitions);
            }
            out.push_str(",\"animation\":");
            animation(out, element.animation.as_ref());
            if let Some(exit) = &element.exit_animation {
                out.push_str(",\"exitAnimation\":");
                animation(out, Some(exit));
            }
            if let Some(shader_path) = &element.shader_path {
                let _ = write!(out, ",\"shaderPath\":{}", json_string(shader_path));
            }
            if !element.shader_inputs.is_empty() {
                out.push_str(",\"shaderInputs\":");
                shader_inputs_json(out, &element.shader_inputs);
            }
            out.push('}');
        }
        if !self.shader_modifiers.is_empty() {
            out.push_str("],\"shaderModifiers\":[");
            for (at, modifier) in self.shader_modifiers.iter().enumerate() {
                comma(out, at);
                let _ = write!(out, "{{\"tag\":{},", json_string(&modifier.tag));
                if let Some(id) = &modifier.id {
                    let _ = write!(out, "\"id\":{},", json_string(id));
                }
                out.push_str("\"at\":");
                extent(out, &modifier.at);
                let _ = write!(out, ",\"path\":{}", json_string(&modifier.path));
                if !modifier.shader_inputs.is_empty() {
                    out.push_str(",\"shaderInputs\":");
                    shader_inputs_json(out, &modifier.shader_inputs);
                }
                out.push('}');
            }
        }
        out.push_str("],\"uses\":[");
        for (at, used) in self.uses.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"component\":{},", used.component.0);
            if let Some(id) = &used.id {
                let _ = write!(out, "\"id\":{},", json_string(id));
            }
            out.push_str("\"at\":");
            extent(out, &used.at);
            out.push_str(",\"rows\":");
            optional_extent(out, used.rows.as_ref());
            if let Some(list) = &used.list {
                out.push_str(",\"list\":{\"at\":");
                extent(out, &list.at);
                let _ = write!(out, ",\"item\":{}", json_string(&list.item));
                if let Some(index) = &list.index {
                    let _ = write!(out, ",\"index\":{}", json_string(index));
                }
                out.push_str(",\"list\":");
                extent(out, &list.list);
                out.push_str(",\"key\":");
                optional_extent(out, list.key.as_ref());
                out.push('}');
            }
            out.push_str(",\"parent\":");
            optional_number(out, used.parent);
            out.push_str(",\"arm\":");
            arm(out, used.arm);
            out.push_str(",\"object\":");
            optional_number(out, used.object.map(|object| object.0));
            let _ = write!(out, ",\"localId\":{},\"looks\":", used.local_id);
            looks(out, &used.looks);
            out.push_str(",\"arguments\":");
            arguments(out, &used.arguments);
            out.push('}');
        }
        out.push(']');
        if !self.regions.is_empty() {
            out.push_str(",\"regions\":[");
            for (at, region) in self.regions.iter().enumerate() {
                comma(out, at);
                region.json(out);
            }
            out.push(']');
        }
        if let Some(animator) = &self.animator {
            out.push_str(",\"animator\":");
            animator.json(out);
        }
        if let Some(versions) = &self.versions {
            let _ = write!(
                out,
                ",\"versions\":{{\"experiment\":{},\"cases\":{}}}",
                json_string(&versions.experiment),
                versions.cases
            );
        }
        out.push('}');
    }
}

impl MapFlowClause {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"words\":{},\"at\":", json_string(&self.words));
        extent(out, &self.at);
        out.push('}');
    }
}

impl MapFlow {
    fn json(&self, out: &mut String) {
        out.push_str("{\"starts\":[");
        for (at, start) in self.starts.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"words\":{},\"once\":{},\"at\":", json_string(&start.words), start.once);
            extent(out, &start.at);
            out.push_str(",\"to\":[");
            for (idx, component) in start.to.iter().enumerate() {
                comma(out, idx);
                let _ = write!(out, "{}", component.0);
            }
            out.push(']');
            if let Some(only_if) = &start.only_if {
                out.push_str(",\"onlyIf\":");
                only_if.json(out);
            }
            if let Some(goal) = &start.goal {
                out.push_str(",\"goal\":");
                goal.json(out);
            }
            out.push('}');
        }
        out.push_str("],\"lines\":[");
        for (at, line) in self.lines.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"board\":{},\"from\":{{\"component\":{},\"element\":{}}},\"to\":{},\"wait\":",
                line.board.0, line.from.component.0, line.from.element, line.to.0
            );
            match &line.wait {
                Some(wait) => {
                    let _ = write!(out, "{{\"words\":{},\"at\":", json_string(&wait.words));
                    extent(out, &wait.at);
                    if let Some(only_if) = &wait.only_if {
                        out.push_str(",\"onlyIf\":");
                        only_if.json(out);
                    }
                    if let Some(give_up) = &wait.give_up {
                        out.push_str(",\"giveUp\":");
                        give_up.json(out);
                    }
                    out.push('}');
                }
                None => out.push_str("null"),
            }
            if let Some(outcome) = &line.outcome {
                let _ = write!(out, ",\"outcome\":{}", json_string(outcome));
            }
            if !line.stays.is_empty() {
                out.push_str(",\"stays\":[");
                for (idx, stay) in line.stays.iter().enumerate() {
                    comma(out, idx);
                    stay.json(out);
                }
                out.push(']');
            }
            out.push_str(",\"at\":[");
            for (idx, item) in line.at.iter().enumerate() {
                comma(out, idx);
                extent(out, item);
            }
            out.push_str("]}");
        }
        out.push_str("],\"ends\":[");
        for (at, end) in self.ends.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"board\":{},\"from\":{{\"component\":{},\"element\":{}}},\"at\":",
                end.board.0, end.from.component.0, end.from.element
            );
            extent(out, &end.at);
            out.push('}');
        }
        out.push_str("],\"backs\":[");
        for (at, back) in self.backs.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"board\":{},\"from\":{{\"component\":{},\"element\":{}}},\"to\":",
                back.board.0, back.from.component.0, back.from.element
            );
            optional_number(out, back.to.map(|component| component.0));
            out.push_str(",\"at\":");
            extent(out, &back.at);
            out.push('}');
        }
        out.push(']');
        if !self.routes.is_empty() {
            out.push_str(",\"routes\":[");
            for (at, route) in self.routes.iter().enumerate() {
                comma(out, at);
                let _ = write!(
                    out,
                    "{{\"name\":{},\"component\":{},\"surface\":{},\"at\":",
                    json_string(&route.name),
                    route.component.0,
                    json_string(route.surface.name()),
                );
                extent(out, &route.at);
                out.push_str(",\"presentation\":");
                optional_extent(out, route.presentation.as_ref());
                out.push_str(",\"detent\":");
                optional_extent(out, route.detent.as_ref());
                out.push_str(",\"swipe\":");
                optional_extent(out, route.swipe.as_ref());
                out.push('}');
            }
            out.push(']');
        }
        out.push('}');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Pos;

    #[test]
    fn json_serializes_haptics_and_web_surface_fields() {
        let span = Span::new(Pos::new(1, 1), Pos::new(1, 10));
        let ext = Extent { file: 0, span };
        let pulse = MapHapticPulse {
            at: ext,
            head: ext,
            time: 0.0,
            duration_ms: 25,
            duration_at: ext,
            intensity: 0.75,
            intensity_at: Some(ext),
        };
        let map = Map {
            files: vec![MapFile { path: "main.pr".to_owned(), shipped: false }],
            keyframes: vec![MapKeyframes {
                name: "celebrate".to_owned(),
                at: ext,
                timed: true,
                fps: None,
                quantize: None,
                work_start: None,
                work_end: None,
                cue: None,
                frames: Vec::new(),
                haptic: Some(MapHapticTrack {
                    at: ext,
                    word: ext,
                    reference: Some("coin_burst".to_owned()),
                    pulses: std::sync::Arc::from([pulse.clone()]),
                }),
            }],
            haptics: vec![MapHaptic {
                name: "coin_burst".to_owned(),
                at: ext,
                word: ext,
                kind: MapHapticKind::Pattern {
                    timed: true,
                    pulses: std::sync::Arc::from([pulse]),
                },
            }],
            flow: MapFlow {
                routes: vec![MapFlowRoute {
                    name: "checkout".to_owned(),
                    component: ComponentId(0),
                    surface: RouteSurface::Web,
                    at: ext,
                    presentation: None,
                    detent: None,
                    swipe: None,
                }],
                ..MapFlow::default()
            },
            has_web_surface: true,
            web_entry_event: Some("web_start".to_owned()),
            web_routes: vec!["checkout".to_owned()],
            native_to_web_transitions: vec!["paywall".to_owned()],
            ..Map::default()
        };

        let json = map.json();
        assert!(json.contains("\"surface\":\"web\""), "{json}");
        assert!(json.contains("\"haptics\":[{\"name\":\"coin_burst\""), "{json}");
        assert!(json.contains("\"reference\":\"coin_burst\""), "{json}");
        assert!(json.contains("\"hasWebSurface\":true"), "{json}");
        assert!(json.contains("\"webEntryEvent\":\"web_start\""), "{json}");
        assert!(json.contains("\"webRoutes\":[\"checkout\"]"), "{json}");
        assert!(json.contains("\"nativeToWebTransitions\":[\"paywall\"]"), "{json}");
        assert_eq!(RouteSurface::Web.plan(), primer_plan::RouteSurface::Web);
        assert_eq!(RouteSurface::Default.plan(), primer_plan::RouteSurface::Default);
    }
}

