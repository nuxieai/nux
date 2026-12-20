//! The editor's map: where each element the views draw is written, so the
//! editor can go from what it draws back to the source (plan format,
//! section 7). The compiler writes it beside the plan and the views in the
//! same run ([`crate::emit_for_host`]); it is no part of the plan, and no
//! device receives it.
//!
//! **Identity.** An element is named by [`ElementKey`]: the plan's row of
//! the component whose view holds it, and its place among that view's
//! elements in the view's order. That order is the one the emitter places
//! and draws elements in: each element before what it holds, each side of
//! an `if` and each case of a `match` in the order written; a use, a
//! `for`, an `svg`'s parts, and a paragraph's runs are not elements of the
//! view that holds them (a row's elements are its component's; an `svg`'s
//! parts draw inside its box; a paragraph's runs draw inside its `TextBase`
//! and have no box of their own). The key names no record of the views, so it
//! holds when the views stop being one file of records.
//!
//! **What a row gives.** For each element: its tag, its file and extent,
//! the element it is in, the arm of the `if` or `match` around it, its
//! object in the plan when it is one, and its box in its component's
//! artboard in the views' records. For its text, when it shows one written
//! after its tag or as `text=`: the extent of the value, and whether it is
//! words written out. For each property of the look ([`words::LOOK`]) it
//! writes or its style gives it, and on a `video` element its own values
//! (`file`, `poster`, `fit`, `autoplay`, `muted`, `loop`): the extent of
//! the value and where it comes from ([`Origin`]). Each use and `for` of a
//! view has a row too: its
//! extent, its host or list in the records, and where it is placed. Each
//! prop of a component lists the argument each use gives it. An element
//! that plays an animation names its `keyframes` block, and each block of
//! the program has a row: where it is written, and for each frame, earliest
//! first, where it is written, its head and its time, the extent of its
//! curve when it writes one, and the extent of each value it keys and
//! whether that value is written out ([`MapKeyframes`]).
//!
//! **Extents.** Every extent is one the reader gave ([`crate::syntax`]):
//! the map reads each file again and finds each place by the span the
//! checked program keeps. A line and a column count from one, a column in
//! characters.
//!
//! **Styles.** A look a style gives names the line that shows, as the
//! checker chose it: the checker works out each value a style gives with
//! the line of the style it shows ([`crate::checked::StyleLines`]), and
//! the map reads that line ([`AttributeDecl::shown_line`]); it works out
//! nothing of its own about which style or part shows. A value that
//! chooses as the view runs, by a `class=` choice, names no line: no one
//! line shows. A property a style's `:checked` or `:disabled` part can
//! replace on the element, whole or by a side, has no look at all, its
//! origin on the tag or its line ([`AttributeDecl::parted`]).
//!
//! **Cost.** The pass reads each file once more and indexes, once, each
//! line of a style by its file and span, each theme color by its name and
//! each value written after a tag by its span ([`Index`]); every look then
//! finds its line and its color in the index, so the pass is linear in
//! the text read and in the rows the emitter wrote. It charges no work meter: the map is written after the
//! plan, for the editor only, and the meter's budget is the device build's,
//! which work done only for the editor must neither spend into a
//! `limit.work` refusal nor cut short.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use primer_plan::{ComponentId, ObjectId, RegionId};

use crate::checked::{
    Animation, AnimatorDecl, AttributeDecl, AttributeFrom, Checked, ComponentDecl, Content, Curve, Ease, ElementDecl, Expr, ExprKind, ForDecl, HapticDecl, HapticDeclBody, KeyframesDecl, LayerDecl, Mark, MoveDecl, PersonDecl, PersonValue, Press, PreviewDecl, Read, ReadDecl, Scheme, Shown, Ty, UseDecl, ViewNode,
};
use crate::syntax::{self as syn, Span};
use crate::words;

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

/// The editor's map of one build ([`crate::map`]).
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
    pub surface: syn::RouteSurface,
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
            Self::Light => words::LIGHT,
            Self::Dark => words::DARK,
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
    /// Builds a typed preview value from the machine's `value` and its checked
    /// type `ty`, attaching each declared shape's name and field names.
    pub(crate) fn from_plan(program: &Checked, ty: &Ty, value: &primer_plan::Value) -> Self {
        Self::from_plan_depth(program, ty, value, 0)
    }

    fn from_plan_depth(program: &Checked, ty: &Ty, value: &primer_plan::Value, depth: usize) -> Self {
        const MAX_DEPTH: usize = 32;
        if depth >= MAX_DEPTH {
            return Self::None;
        }
        let next = depth.saturating_add(1);
        match value {
            primer_plan::Value::Number(n) => Self::Number(n.get()),
            primer_plan::Value::Bool(b) => Self::Boolean(*b),
            primer_plan::Value::Text(s) => Self::String(s.clone()),
            primer_plan::Value::None => Self::None,
            primer_plan::Value::Some(inner) => {
                let inner_ty = match ty {
                    Ty::Optional(inner_ty) => inner_ty.as_ref(),
                    _ => &Ty::Refused,
                };
                Self::Some(Box::new(Self::from_plan_depth(program, inner_ty, inner, next)))
            }
            primer_plan::Value::Record(fields) => {
                if let Ty::Shape(shape_id) = ty
                    && let Some(decl) = program.shapes.get(shape_id.0)
                    && decl.fields.len() == fields.len()
                {
                    let names = decl.fields.iter().map(|f| f.name.text.clone()).collect();
                    let values = decl
                        .fields
                        .iter()
                        .zip(fields)
                        .map(|(f, v)| Self::from_plan_depth(program, &f.ty, v, next))
                        .collect();
                    Self::Record {
                        shape: Some(decl.name.text.clone()),
                        names,
                        fields: values,
                    }
                } else {
                    let field_ty = match ty {
                        Ty::Map { value: val_ty, .. } => val_ty.as_ref(),
                        _ => &Ty::Refused,
                    };
                    Self::Record {
                        shape: None,
                        names: Vec::new(),
                        fields: fields.iter().map(|v| Self::from_plan_depth(program, field_ty, v, next)).collect(),
                    }
                }
            }
            primer_plan::Value::List(items) => {
                let item_ty = match ty {
                    Ty::List(item_ty) => item_ty.as_ref(),
                    _ => &Ty::Refused,
                };
                Self::List(items.iter().map(|v| Self::from_plan_depth(program, item_ty, v, next)).collect())
            }
            primer_plan::Value::Duration(ms) => Self::Duration(*ms),
            primer_plan::Value::Moment(ms) => Self::Moment(*ms),
        }
    }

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

/// Where an element, a use or a `for` sits in its view, as the emitter
/// placed it: the element it is in, by its place, the arm around it, and
/// its object.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sits {
    pub(crate) parent: Option<u32>,
    pub(crate) arm: Option<Arm>,
    pub(crate) object: Option<ObjectId>,
}

/// Which source arms a split or whole conditional region covers (`UNIV-8385`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegionArms {
    All,
    IfThenOnly,
    IfElseOnly,
    /// Single case of a `match` (or `else if` chain) split around a `children`
    /// branch, identified by its checked `ShownCase.span`.
    MatchCase(Span),
}

/// Where an `if` or `match` region sits in its view, as the emitter placed it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RegionPlace {
    pub(crate) region: RegionId,
    pub(crate) span: Span,
    pub(crate) parent: Option<u32>,
    pub(crate) arm: Option<Arm>,
    pub(crate) arms: RegionArms,
}

/// Where each element, use, `for`, and conditional region of a view sits, each
/// in the view's order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Places {
    pub(crate) elements: Vec<Sits>,
    pub(crate) uses: Vec<Sits>,
    pub(crate) fors: Vec<Sits>,
    pub(crate) regions: Vec<RegionPlace>,
}

/// The box of each element, the host of each use and the list of each
/// `for` of a view, by local id in its artboard, each in the view's order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawn {
    pub(crate) elements: Vec<u32>,
    pub(crate) uses: Vec<u32>,
    pub(crate) fors: Vec<u32>,
}

/// One artboard as the emitter wrote it: its component, where each node of
/// its view sits, and where each is drawn.
pub(crate) struct Mapped<'p> {
    pub(crate) component: ComponentId,
    pub(crate) decl: &'p ComponentDecl,
    pub(crate) artboard: u32,
    pub(crate) places: Places,
    pub(crate) drawn: Drawn,
}

/// The nodes of a view, each in the view's order: the order the emitter
/// places them in ([`crate::emit`]'s view walk).
#[derive(Default)]
struct Nodes<'p> {
    elements: Vec<&'p ElementDecl>,
    uses: Vec<&'p UseDecl>,
    fors: Vec<&'p ForDecl>,
}

/// Each node of `nodes` and what it holds, in the view's order.
fn walk<'p>(nodes: &'p [ViewNode], found: &mut Nodes<'p>) {
    for node in nodes {
        match node {
            ViewNode::Element(element) => {
                if !element.run {
                    found.elements.push(element);
                    if !element.paragraph() {
                        walk(&element.children, found);
                    }
                }
            }
            ViewNode::Use(used) => found.uses.push(used),
            ViewNode::For(rows) => found.fors.push(rows),
            ViewNode::If { then, otherwise, .. } => {
                walk(std::slice::from_ref(then.as_ref()), found);
                if let Some(otherwise) = otherwise {
                    walk(std::slice::from_ref(otherwise.as_ref()), found);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in cases {
                    walk(std::slice::from_ref(case.shows.as_ref()), found);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

/// Each authored use in an unlowered view, descending into passed
/// `used.children`, `for` row `children`, and inline `for` `body` so prop
/// fills inside slots and inline loops are never dropped. Each pair records
/// `(use_decl, in_for)`.
fn walk_unlowered_uses<'p>(nodes: &'p [ViewNode], in_for: bool, out: &mut Vec<(&'p UseDecl, bool)>) {
    for node in nodes {
        match node {
            ViewNode::Element(element) => {
                if !element.run && !element.paragraph() {
                    walk_unlowered_uses(&element.children, in_for, out);
                }
            }
            ViewNode::Use(used) => {
                out.push((used, in_for));
                walk_unlowered_uses(&used.children, in_for, out);
            }
            ViewNode::For(rows) => {
                if rows.inline {
                    walk_unlowered_uses(&rows.body, true, out);
                } else {
                    out.push((&rows.row, true));
                    walk_unlowered_uses(&rows.row.children, true, out);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                walk_unlowered_uses(std::slice::from_ref(then.as_ref()), in_for, out);
                if let Some(otherwise) = otherwise {
                    walk_unlowered_uses(std::slice::from_ref(otherwise.as_ref()), in_for, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in cases {
                    walk_unlowered_uses(std::slice::from_ref(case.shows.as_ref()), in_for, out);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

/// One file as read again: its elements and uses by their spans, its
/// styles, fonts, takes, theme colors, keyframes, regions, loops, and animators.
#[derive(Default)]
struct Source<'s> {
    elements: HashMap<Span, &'s syn::Element>,
    /// Each component use inside a top-level `preview` block, by its span.
    previews: HashMap<Span, &'s syn::Element>,
    styles: Vec<&'s syn::Style>,
    fonts: Vec<&'s syn::Font>,
    takes: Vec<&'s syn::Take>,
    tokens: Vec<&'s syn::ThemeToken>,
    /// Each `keyframes` block, by its span.
    keyframes: HashMap<Span, &'s syn::Keyframes>,
    /// Each frame of each `keyframes` block, by its span.
    frames: HashMap<Span, &'s syn::Frame>,
    /// Each `if` and `match` node in a component's view, by its span.
    regions: HashMap<Span, &'s syn::Node>,
    /// Each `for` node in a component's view, by its span.
    fors: HashMap<Span, &'s syn::Node>,
    /// Each `animator` block in a component, by its span.
    animators: HashMap<Span, &'s syn::Animator>,
    /// Each `component` declaration, by its span.
    components: HashMap<Span, &'s syn::Component>,
}

/// Indexes elements, conditional regions, and `for` loops in `nodes` by span.
fn index_view_nodes<'s>(nodes: &'s [syn::Node], source: &mut Source<'s>) {
    for node in nodes {
        match node {
            syn::Node::Element(element) => {
                source.elements.insert(element.span, element);
                index_view_nodes(&element.children, source);
            }
            syn::Node::If { span, then, otherwise, .. } => {
                source.regions.insert(*span, node);
                index_view_nodes(then, source);
                if let Some(otherwise) = otherwise {
                    index_view_nodes(&otherwise.nodes, source);
                }
            }
            syn::Node::For { span, body, .. } => {
                source.fors.insert(*span, node);
                index_view_nodes(body, source);
            }
            syn::Node::Match { span, cases, .. } => {
                source.regions.insert(*span, node);
                for case in cases {
                    index_view_nodes(&case.nodes, source);
                }
            }
        }
    }
}

impl<'s> Source<'s> {
    fn of(file: &'s syn::File) -> Self {
        let mut source = Source::default();
        for declaration in &file.declarations {
            match declaration {
                syn::Declaration::Component(component) => {
                    source.components.insert(component.span, component);
                    for member in &component.members {
                        match member {
                            syn::Member::View { nodes, .. } => index_view_nodes(nodes, &mut source),
                            syn::Member::Animator(animator) => {
                                source.animators.insert(animator.span, animator);
                            }
                            _ => {}
                        }
                    }
                }
                syn::Declaration::Style(style) => source.styles.push(style),
                syn::Declaration::Font(font) => source.fonts.push(font),
                syn::Declaration::Theme(theme) => source.tokens.extend(theme.tokens.iter()),
                syn::Declaration::Keyframes(keyframes) => {
                    source.keyframes.insert(keyframes.span, keyframes);
                    let plain = keyframes.frames.iter();
                    let headed = keyframes.headings.iter().flat_map(|heading| heading.frames.iter());
                    source.frames.extend(plain.chain(headed).map(|frame| (frame.span, frame)));
                }
                _ => {}
            }
        }
        source.takes.extend(file.takes.iter());
        for preview in &file.previews {
            for node in &preview.nodes {
                if let syn::Node::Element(element) = node {
                    source.previews.insert(element.span, element);
                }
            }
        }
        source
    }
}

/// What the map is made from: the program, each file read again, and each
/// prop's arguments.
struct Maker<'p, 's, 't> {
    program: &'p Checked,
    unlowered: &'p Checked,
    texts: &'t [&'t str],
    sources: Vec<Source<'s>>,
    /// Each component's row in the plan, by the checker's id.
    rows: HashMap<usize, ComponentId>,
    index: Index<'s>,
    /// Static WGSL reflection for every `.wgsl` file handed into the build.
    shader_analyses: HashMap<&'t str, crate::wgsl::WgslAnalysis>,
}

/// One line of a style as read again: the style that holds it, and the
/// part it is written in, if any.
#[derive(Clone, Copy)]
struct StyleText<'s> {
    style: &'s syn::Style,
    part: Option<&'s syn::StylePart>,
    line: &'s syn::Attribute,
}

/// Whether the checker's attribute `name` is the property `property` or a
/// part of it: one of its sides, or the size or weight a `font` fills.
fn touches(name: &str, property: &str) -> bool {
    name == property
        || words::longhands(property).is_some_and(|sides| sides.contains(&name))
        || (property == words::FONT && [words::FONT_SIZE, words::FONT_WEIGHT].contains(&name))
}

/// The property a line named `name` gives, in a style or in an element's
/// part: a color in `::placeholder` is the placeholder's color, as the
/// checker names it.
fn property_of(part: Option<&syn::StylePart>, name: &str) -> String {
    match part {
        Some(part) if part.doubled && part.name.text == words::PLACEHOLDER => words::PLACEHOLDER_COLOR.to_owned(),
        Some(part) if !part.doubled && part.name.text == words::ACTIVE => match name {
            "background-color" => words::ACTIVE_BACKGROUND_COLOR.to_owned(),
            "opacity" => words::ACTIVE_OPACITY.to_owned(),
            words::PRESS_SCALE => words::ACTIVE_PRESS_SCALE.to_owned(),
            _ => name.to_owned(),
        },
        _ => name.to_owned(),
    }
}

/// What every look looks up, built once for the pass and dropped with it.
#[derive(Default)]
struct Index<'s> {
    /// Each line of a style, its own or a part's, by its file and span.
    lines: HashMap<(usize, Span), StyleText<'s>>,
    /// Each theme color of the program, by its name.
    tokens: HashMap<String, usize>,
    /// The first theme line that gives each color, in the order of the
    /// files.
    colors: HashMap<&'s str, Extent>,
    /// Each component's place among the checker's, by its declaration.
    checked: HashMap<*const ComponentDecl, usize>,
    /// Each value written after the tag of an element or a use in a view,
    /// as an attribute or an argument, by its file and span.
    values: HashSet<(usize, Span)>,
}

impl<'s> Index<'s> {
    fn of(program: &Checked, sources: &[Source<'s>]) -> Self {
        let mut index = Index::default();
        for (file, source) in sources.iter().enumerate() {
            for style in source.styles.iter().copied() {
                let own = style.attributes.iter().map(|line| (None, line));
                let parts = style.parts.iter().flat_map(|part| part.attributes.iter().map(move |line| (Some(part), line)));
                for (part, line) in own.chain(parts) {
                    index.lines.insert((file, line.span), StyleText { style, part, line });
                }
            }
            for token in source.tokens.iter().copied() {
                index.colors.entry(token.name.text.as_str()).or_insert_with(|| at(file, token.span));
            }
            for element in source.elements.values() {
                index.values.extend(element.attributes.iter().map(|attribute| (file, attribute.value.span)));
                index.values.extend(element.arguments.iter().flatten().map(|argument| (file, argument.value.span)));
            }
        }
        for (token, named) in program.tokens.iter().enumerate() {
            index.tokens.entry(named.name.text.clone()).or_insert(token);
        }
        for (checked, component) in program.components.iter().enumerate() {
            index.checked.insert(std::ptr::from_ref(component), checked);
        }
        index
    }
}

fn at(file: usize, span: Span) -> Extent {
    Extent { file: u32::try_from(file).unwrap_or(u32::MAX), span }
}

/// The map of `program`, from the artboards the emitter wrote (`mapped`) and
/// the evaluated prop values of each `preview` (`preview_values`). `files` are
/// the texts the program was checked from.
pub(crate) fn of(
    program: &Checked,
    unlowered: &Checked,
    tables: &primer_plan::Tables,
    files: &[(&str, &str)],
    mapped: &[Mapped<'_>],
    preview_values: &[Vec<(usize, primer_plan::Value)>],
    shape_types: &[Option<primer_plan::TypeId>],
) -> Map {
    let has_web_surface = tables.has_web_surface();
    let web_entry_event = tables.web_entry_event().map(str::to_owned);
    let web_routes: Vec<String> = tables.web_routes().into_iter().map(str::to_owned).collect();
    let native_to_web_transitions: Vec<String> = tables.native_to_web_transitions().into_iter().map(str::to_owned).collect();
    let haptics: Vec<MapHaptic> = program.haptics.iter().map(map_haptic).collect();
    if mapped.is_empty() {
        let map_files = if haptics.is_empty() {
            Vec::new()
        } else {
            build_map_files(program, files)
        };
        return Map {
            files: map_files,
            haptics,
            has_web_surface,
            web_entry_event,
            web_routes,
            native_to_web_transitions,
            ..Map::default()
        };
    }
    let texts: Vec<&str> = program
        .files
        .iter()
        .map(|file| {
            if file.shipped {
                crate::library::library(&file.path).unwrap_or_default()
            } else if file.external
                || file.path.ends_with(words::SCRIPT_EXTENSION)
                || file.path.ends_with(words::SHADER_EXTENSION)
            {
                ""
            } else {
                files.get(file.handed).map_or("", |(_, text)| *text)
            }
        })
        .collect();
    let read: Vec<syn::Parsed> = texts.iter().map(|text| crate::read(text)).collect();
    let map_files = build_map_files(program, files);
    let sources: Vec<Source<'_>> = read.iter().map(|parsed| Source::of(&parsed.file)).collect();
    let index = Index::of(program, &sources);
    let mut rows = HashMap::new();
    for one in mapped {
        if let Some(checked) = index.checked.get(&std::ptr::from_ref(one.decl)) {
            rows.insert(*checked, one.component);
        }
    }
    let shader_analyses: HashMap<&str, crate::wgsl::WgslAnalysis> = files
        .iter()
        .filter(|(path, _)| path.ends_with(words::SHADER_EXTENSION))
        .map(|(path, text)| (*path, crate::wgsl::analyze(text)))
        .collect();
    let maker = Maker { program, unlowered, texts: &texts, sources, rows, index, shader_analyses };
    let fills = maker.fills();
    let versions = maker.versions();
    let theme = program
        .tokens
        .iter()
        .map(|token| MapThemeColor {
            name: token.name.text.clone(),
            entry: maker.index.colors.get(token.name.text.as_str()).copied(),
            light: token.colors.light.clone(),
            dark: token.colors.dark.clone(),
        })
        .collect();
    let shapes = map_shapes(program, &read, shape_types);
    let components = mapped.iter().map(|one| maker.component(one, &fills, &versions)).collect();
    let haptic_patterns: HashMap<&str, std::sync::Arc<[MapHapticPulse]>> = haptics
        .iter()
        .filter_map(|h| match &h.kind {
            MapHapticKind::Pattern { pulses, .. } => Some((h.name.as_str(), std::sync::Arc::clone(pulses))),
            MapHapticKind::Preset { .. } => None,
        })
        .collect();
    let keyframes = program.keyframes.iter().map(|block| maker.keyframes(block, &haptic_patterns)).collect();
    let previews = program
        .previews
        .iter()
        .enumerate()
        .filter_map(|(index, preview)| {
            let values = preview_values.get(index).map_or(&[][..], Vec::as_slice);
            maker.preview_row(preview, values)
        })
        .collect();
    let people = program.people.iter().map(map_person).collect();
    let mut flow = flow::of(program, &texts, &maker.rows);
    flow.routes = maker.flow_routes();
    let styles = maker.styles();
    let fonts = maker.fonts();
    let takes = maker.takes();
    Map {
        files: map_files,
        theme,
        shapes,
        components,
        keyframes,
        haptics,
        previews,
        people,
        flow,
        styles,
        fonts,
        takes,
        has_web_surface,
        web_entry_event,
        web_routes,
        native_to_web_transitions,
    }
}

fn build_map_files(program: &Checked, files: &[(&str, &str)]) -> Vec<MapFile> {
    program
        .files
        .iter()
        .map(|file| MapFile {
            path: if file.is_library() {
                file.path.clone()
            } else {
                files.get(file.handed).map_or_else(
                    || {
                        if file.path.ends_with(words::SCRIPT_EXTENSION)
                            || file.path.ends_with(words::SHADER_EXTENSION)
                        {
                            file.path.clone()
                        } else {
                            format!("{}{}", file.path, words::SOURCE_EXTENSION)
                        }
                    },
                    |(path, _)| (*path).to_owned(),
                )
            },
            shipped: file.is_library(),
        })
        .collect()
}

impl<'p, 's, 't> Maker<'p, 's, 't> {
    /// The syntax of the element or use written at `span` in `file`.
    fn element(&self, file: usize, span: Span) -> Option<&syn::Element> {
        self.sources.get(file)?.elements.get(&span).copied()
    }

    /// The row of a top-level `preview` block, or `None` if its component has
    /// no artboard in the map.
    fn preview_row(&self, preview: &PreviewDecl, values: &[(usize, primer_plan::Value)]) -> Option<MapPreview> {
        let component = *self.rows.get(&preview.component.0)?;
        let target = self.program.components.get(preview.component.0)?;
        let file = preview.file.0;
        let written = self.sources.get(file).and_then(|source| source.previews.get(&preview.use_span).copied());
        let written_exprs: HashMap<Span, &syn::Expr> = written
            .map(|element| {
                element
                    .arguments
                    .iter()
                    .flatten()
                    .map(|argument| (argument.value.span, &argument.value))
                    .chain(element.attributes.iter().map(|attribute| (attribute.value.span, &attribute.value)))
                    .collect()
            })
            .unwrap_or_default();
        let evaluated: HashMap<usize, &primer_plan::Value> = values.iter().map(|(prop, value)| (*prop, value)).collect();
        let mut props = Vec::new();
        for prop_decl in &preview.props {
            let Some(field) = target.props.get(prop_decl.prop) else { continue };
            let Some(value) = evaluated.get(&prop_decl.prop) else { continue };
            let is_literal = written_exprs
                .get(&prop_decl.value.span)
                .is_some_and(|expr| preview_literal(self.program, expr, &prop_decl.value));
            props.push(MapPreviewProp {
                prop: u32::try_from(prop_decl.prop).unwrap_or(u32::MAX),
                name: field.name.text.clone(),
                ty: argument_type(&field.ty),
                at: at(file, prop_decl.value.span),
                literal: is_literal,
                value: MapPreviewValue::from_plan(self.program, &field.ty, value),
            });
        }
        let color_scheme = preview.scheme.map(|scheme| match scheme {
            Scheme::Light => MapScheme::Light,
            Scheme::Dark => MapScheme::Dark,
        });
        Some(MapPreview {
            component,
            component_name: target.name.text.clone(),
            name: preview.name.text.clone(),
            at: at(file, preview.span),
            name_at: at(file, preview.name.span),
            use_at: at(file, preview.use_span),
            color_scheme,
            props,
        })
    }

    /// Each value each use, each `for`'s row and each route of the root's
    /// table gives each prop, by the used component's checker id and the
    /// prop's position.
    fn fills(&self) -> HashMap<(usize, usize), Vec<Fill>> {
        let mut fills: HashMap<(usize, usize), Vec<Fill>> = HashMap::new();
        for component in &self.unlowered.components {
            let file = component.file.0;
            let mut uses = Vec::new();
            walk_unlowered_uses(&component.view, false, &mut uses);
            for (used, row) in uses {
                self.give(&mut fills, file, used.component.0, &used.fills, row);
            }
            for route in component.router.iter().flat_map(|router| router.routes.iter()) {
                self.give(&mut fills, file, route.component.0, &route.fills, false);
            }
        }
        fills
    }

    /// Records `given`, what one use written in `file` gives each prop of
    /// `target`. A prop the use leaves to its default is given nowhere in
    /// `file`, so only a value written after a tag there is recorded.
    fn give(&self, fills: &mut HashMap<(usize, usize), Vec<Fill>>, file: usize, target: usize, given: &[crate::checked::Fill], row: bool) {
        for (prop, fill) in given.iter().enumerate() {
            let span = match fill {
                crate::checked::Fill::Value(expr) => expr.span,
                crate::checked::Fill::Action { span, .. } | crate::checked::Fill::Prop { span, .. } | crate::checked::Fill::Request { span, .. } => *span,
            };
            if self.index.values.contains(&(file, span)) {
                fills.entry((target, prop)).or_default().push(Fill { value: at(file, span), row });
            }
        }
    }

    /// For each component the root presents, the first experiment whose
    /// `assigned(...)` resource reaches one of its route prop fills.
    fn versions(&self) -> HashMap<usize, MapVersions> {
        let mut versions = HashMap::new();
        let Some(root) = self.program.components.get(self.program.root.0) else {
            return versions;
        };
        for route in root.router.iter().flat_map(|router| router.routes.iter()) {
            if versions.contains_key(&route.component.0) {
                continue;
            }
            for fill in &route.fills {
                let crate::checked::Fill::Value(expr) = fill else {
                    continue;
                };
                let mut seen_derives = HashSet::new();
                let mut seen_reads = HashSet::new();
                let mut seen_matched = HashSet::new();
                if let Some(found) = expr_experiment(
                    self.program,
                    root,
                    expr,
                    &mut seen_derives,
                    &mut seen_reads,
                    &mut seen_matched,
                ) {
                    versions.insert(route.component.0, found);
                    break;
                }
            }
        }
        versions
    }

    fn component(
        &self,
        one: &Mapped<'_>,
        fills: &HashMap<(usize, usize), Vec<Fill>>,
        versions: &HashMap<usize, MapVersions>,
    ) -> MapComponent {
        let decl = one.decl;
        let file = decl.file.0;
        let checked = self.index.checked.get(&std::ptr::from_ref(decl)).copied().unwrap_or(usize::MAX);
        let props: Vec<MapProp> = decl
            .props
            .iter()
            .enumerate()
            .map(|(prop, field)| MapProp {
                name: field.name.text.clone(),
                ty: argument_type(&field.ty),
                cases: enum_cases(self.program, &field.ty),
                fills: fills.get(&(checked, prop)).cloned().unwrap_or_default(),
            })
            .collect();
        let state: Vec<MapState> = decl
            .states
            .iter()
            .map(|slot| MapState {
                name: slot.name.text.clone(),
                ty: argument_type(&slot.ty),
                cases: enum_cases(self.program, &slot.ty),
                at: at(file, slot.span),
            })
            .collect();
        let mut found = Nodes::default();
        walk(&decl.view, &mut found);
        let mut elements = Vec::new();
        let mut shader_modifiers = Vec::new();
        for (place, ((element, sits), local_id)) in found.elements.iter().zip(&one.places.elements).zip(&one.drawn.elements).enumerate() {
            let key = ElementKey { component: one.component, element: u32::try_from(place).unwrap_or(u32::MAX) };
            elements.push(self.element_row(key, file, element, *sits, *local_id, &props));
            for effect in &element.shader_effects {
                shader_modifiers.push(MapShaderModifier {
                    tag: crate::library::SHADER_EFFECT.to_owned(),
                    id: effect.id.as_ref().map(|id| id.text.clone()),
                    at: at(file, effect.span),
                    path: effect.path.clone(),
                    shader_inputs: self.shader_inputs_for(crate::library::SHADER_EFFECT, &effect.path),
                });
            }
            if let Some(paint) = &element.shader_paint {
                shader_modifiers.push(MapShaderModifier {
                    tag: crate::library::SHADER_PAINT.to_owned(),
                    id: paint.id.as_ref().map(|id| id.text.clone()),
                    at: at(file, paint.span),
                    path: paint.path.clone(),
                    shader_inputs: self.shader_inputs_for(crate::library::SHADER_PAINT, &paint.path),
                });
            }
        }
        shader_modifiers.sort_by_key(|m| (m.at.file, m.at.span.start.line, m.at.span.start.column));
        let mut authored_uses: HashMap<Span, &UseDecl> = HashMap::new();
        if let Some(u_decl) = self.unlowered.components.get(checked) {
            let mut u_uses = Vec::new();
            walk_unlowered_uses(&u_decl.view, false, &mut u_uses);
            for (u, _) in u_uses {
                authored_uses.insert(u.span, u);
            }
        }
        let uses = found.uses.iter().zip(&one.places.uses).zip(&one.drawn.uses).map(|((used, sits), local_id)| (*used, None, *sits, *local_id));
        let rows = found.fors.iter().zip(&one.places.fors).zip(&one.drawn.fors).map(|((rows, sits), local_id)| (&rows.row, Some(rows.span), *sits, *local_id));
        let uses = uses
            .chain(rows)
            .filter_map(|(used, rows, sits, local_id)| {
                let authored = authored_uses.get(&used.span).copied();
                self.use_row(file, used, authored, rows, sits, local_id, &props)
            })
            .collect();
        let regions = one.places.regions.iter().filter_map(|place| self.region_row(file, *place)).collect();
        let animator = decl.animator.as_ref().map(|anim| self.animator_row(file, anim));
        MapComponent {
            component: one.component,
            name: decl.name.text.clone(),
            at: at(file, decl.span),
            artboard: one.artboard,
            props,
            state,
            elements,
            shader_modifiers,
            uses,
            regions,
            animator,
            versions: versions.get(&checked).cloned(),
        }
    }

    /// One conditional (`if` or `match`) region of a component's view.
    fn region_row(&self, file: usize, place: RegionPlace) -> Option<MapRegion> {
        let written = self.sources.get(file)?.regions.get(&place.span).copied()?;
        match written {
            syn::Node::If { span, condition, otherwise, .. } => {
                let then_head = at(file, Span::new(span.start, condition.span.end));
                let arms = match place.arms {
                    RegionArms::All => {
                        let mut out = vec![MapArmHead { arm: 0, head: then_head }];
                        if let Some(otherwise) = otherwise {
                            out.push(MapArmHead { arm: 1, head: at(file, otherwise.span) });
                        }
                        out
                    }
                    RegionArms::IfThenOnly => vec![MapArmHead { arm: 0, head: then_head }],
                    RegionArms::IfElseOnly => otherwise
                        .as_ref()
                        .map(|otherwise| vec![MapArmHead { arm: 0, head: at(file, otherwise.span) }])
                        .unwrap_or_default(),
                    RegionArms::MatchCase(case_span) => vec![MapArmHead { arm: 0, head: at(file, case_span) }],
                };
                Some(MapRegion {
                    region: place.region,
                    kind: MapRegionKind::If,
                    at: at(file, *span),
                    subject: at(file, condition.span),
                    parent: place.parent,
                    arm: place.arm,
                    arms,
                })
            }
            syn::Node::Match { span, value, cases, .. } => {
                let arms = match place.arms {
                    RegionArms::MatchCase(case_span) => cases
                        .iter()
                        .find(|case| case.span == case_span)
                        .map(|case| vec![MapArmHead { arm: 0, head: at(file, case.at) }])
                        .unwrap_or_default(),
                    _ => cases
                        .iter()
                        .enumerate()
                        .map(|(idx, case)| MapArmHead {
                            arm: u32::try_from(idx).unwrap_or(u32::MAX),
                            head: at(file, case.at),
                        })
                        .collect(),
                };
                Some(MapRegion {
                    region: place.region,
                    kind: MapRegionKind::Match,
                    at: at(file, *span),
                    subject: at(file, value.span),
                    parent: place.parent,
                    arm: place.arm,
                    arms,
                })
            }
            _ => None,
        }
    }

    /// The component's `animator` block with extents for every layer, state,
    /// and move.
    fn animator_row(&self, file: usize, animator: &AnimatorDecl) -> MapAnimator {
        let syn_anim = self.sources.get(file).and_then(|s| s.animators.get(&animator.span).copied());
        let layers = animator
            .layers
            .iter()
            .map(|layer| {
                let syn_layer = syn_anim.and_then(|a| a.layers.iter().find(|l| l.span == layer.span));
                self.animator_layer_row(file, layer, syn_layer)
            })
            .collect();
        MapAnimator { at: at(file, animator.span), layers }
    }

    fn animator_layer_row(&self, file: usize, layer: &LayerDecl, syn_layer: Option<&syn::Layer>) -> MapAnimatorLayer {
        let syn_moves: HashMap<Span, &syn::Move> = syn_layer
            .into_iter()
            .flat_map(|l| l.lines.iter())
            .flat_map(|line| line.moves.iter())
            .map(|m| (m.span, m))
            .collect();
        let syn_states: HashMap<Span, &syn::AnimatorLine> = syn_layer
            .into_iter()
            .flat_map(|l| l.lines.iter())
            .filter(|line| matches!(line.kind, syn::AnimatorLineKind::State(_) | syn::AnimatorLineKind::Blend(_) | syn::AnimatorLineKind::Mix(_)))
            .map(|line| (line.span, line))
            .collect();
        let map_move = |mv: &MoveDecl| -> MapAnimatorMove {
            let syn_mv = syn_moves.get(&mv.span).copied();
            let to = layer.states.get(mv.to).map_or_else(String::new, |s| s.name.text.clone());
            let when = mv.when.as_ref().map(|e| at(file, e.span)).or_else(|| {
                syn_mv.and_then(|m| {
                    m.attributes.iter().rev().find(|a| a.name.text == words::MOVE_WHEN).map(|a| at(file, a.value.span))
                })
            });
            let duration_at = syn_mv.and_then(|m| {
                m.attributes.iter().rev().find(|a| a.name.text == words::MOVE_DURATION).map(|a| at(file, a.value.span))
            });
            let exit_time = mv.exit_time.and_then(|mark| {
                syn_mv
                    .and_then(|m| m.attributes.iter().rev().find(|a| a.name.text == words::EXIT_TIME))
                    .map(|a| map_mark(file, mark, a.value.span))
            });
            MapAnimatorMove {
                to,
                to_index: u32::try_from(mv.to).unwrap_or(u32::MAX),
                at: at(file, mv.span),
                when,
                duration: mv.duration,
                duration_at,
                exit_time,
            }
        };
        let entry = layer.entry.iter().map(map_move).collect();
        let any = layer.any.iter().map(map_move).collect();
        let states = layer
            .states
            .iter()
            .map(|state| {
                let syn_state = syn_states.get(&state.span).copied();
                let entered = syn_state.and_then(|line| {
                    line.attributes.iter().rev().find(|a| a.name.text == words::STATE_ACTION).map(|a| at(file, a.value.span))
                });
                let animation = state
                    .animations()
                    .into_iter()
                    .next()
                    .map(|a| animation_row(file, a, &self.program.keyframes))
                    .unwrap_or_else(|| MapAnimation {
                        keyframes: u32::MAX,
                        heading: None,
                        value: at(file, state.span),
                        curve: None,
                        duration: 0.0,
                        delay: 0.0,
                        infinite: false,
                        alternate: false,
                    });
                MapAnimatorState {
                    name: state.name.text.clone(),
                    at: at(file, state.span),
                    animation,
                    entered,
                    moves: state.moves.iter().map(map_move).collect(),
                }
            })
            .collect();
        MapAnimatorLayer { name: layer.name.text.clone(), at: at(file, layer.span), entry, any, states }
    }

    /// Each `style` declaration across non-shipped files, in file and source order.
    fn styles(&self) -> Vec<MapStyle> {
        let mut out = Vec::new();
        for (file, source) in self.sources.iter().enumerate() {
            if self.program.files.get(file).is_none_or(|f| f.is_library()) {
                continue;
            }
            for style in source.styles.iter().copied() {
                let members = style
                    .attributes
                    .iter()
                    .filter(|line| words::LOOK.iter().any(|(look, _)| *look == line.name.text))
                    .map(|line| {
                        let token = self.named_token(&line.name.text, &line.value);
                        Look {
                            property: line.name.text.clone(),
                            value: at(file, line.value.span),
                            origin: Origin::Style { style: style.name.text.clone(), member: at(file, line.span), token },
                        }
                    })
                    .collect();
                let parts = style
                    .parts
                    .iter()
                    .filter_map(|part| {
                        let kind = match (part.doubled, part.name.text.as_str()) {
                            (false, words::CHECKED) => StylePartKind::Checked,
                            (false, words::DISABLED) => StylePartKind::Disabled,
                            (false, words::ACTIVE) => StylePartKind::Active,
                            (true, words::PLACEHOLDER) => StylePartKind::Placeholder,
                            _ => return None,
                        };
                        let part_members = part
                            .attributes
                            .iter()
                            .filter(|line| words::LOOK.iter().any(|(look, _)| *look == line.name.text))
                            .map(|line| {
                                let token = self.named_token(&line.name.text, &line.value);
                                Look {
                                    property: line.name.text.clone(),
                                    value: at(file, line.value.span),
                                    origin: Origin::Style { style: style.name.text.clone(), member: at(file, line.span), token },
                                }
                            })
                            .collect();
                        Some(MapStylePart { kind, at: at(file, part.span), members: part_members })
                    })
                    .collect();
                out.push(MapStyle {
                    name: style.name.text.clone(),
                    at: at(file, style.span),
                    from: style.from.as_ref().map(|base| base.text.clone()),
                    members,
                    parts,
                });
            }
        }
        out
    }

    /// Each `font` declaration across non-shipped files, in file and source order.
    fn fonts(&self) -> Vec<MapFont> {
        let mut out = Vec::new();
        for (file, source) in self.sources.iter().enumerate() {
            if self.program.files.get(file).is_none_or(|f| f.is_library()) {
                continue;
            }
            for font in source.fonts.iter().copied() {
                let faces = font
                    .faces
                    .iter()
                    .map(|face| {
                        let weights = match face.weights {
                            Some((lo, hi)) => (
                                lo.round().clamp(1.0, 1000.0) as u16,
                                hi.round().clamp(1.0, 1000.0) as u16,
                            ),
                            None => (1, 1000),
                        };
                        MapFontFace { weights, italic: face.italic, file: face.path.text.clone() }
                    })
                    .collect();
                out.push(MapFont { family: font.name.text.clone(), at: at(file, font.span), faces });
            }
        }
        out
    }

    /// Each `take` block across non-shipped files, in file and source order.
    fn takes(&self) -> Vec<MapTake> {
        let mut out = Vec::new();
        for (file, source) in self.sources.iter().enumerate() {
            if self.program.files.get(file).is_none_or(|f| f.is_library()) {
                continue;
            }
            let src = self.texts.get(file).copied().unwrap_or("");
            for take in source.takes.iter().copied() {
                let steps = take
                    .steps
                    .iter()
                    .map(|step| {
                        let text = crate::byte_range(src, step.span)
                            .and_then(|(start, end)| src.get(start..end))
                            .unwrap_or("")
                            .to_owned();
                        let pacing = step
                            .pacing
                            .iter()
                            .map(|p| MapTakePacing { word: p.kind.word().to_owned(), at: at(file, p.span) })
                            .collect();
                        MapTakeStep {
                            at: at(file, step.span),
                            kind: take_step_kind(&step.does).to_owned(),
                            text,
                            pacing,
                        }
                    })
                    .collect();
                out.push(MapTake {
                    name: take.name.text.clone(),
                    at: at(file, take.span),
                    name_at: at(file, take.name.span),
                    steps,
                });
            }
        }
        out
    }

    /// Stack route row uses in the root component's view, with value extents
    /// of `presentation=`, `detent=`, and `swipe=` when written.
    fn flow_routes(&self) -> Vec<MapFlowRoute> {
        let Some(root) = self.program.components.get(self.program.root.0) else {
            return Vec::new();
        };
        let Some(router) = root.router.as_ref() else {
            return Vec::new();
        };
        let root_file = root.file.0;
        let Some(syn_root) = self.sources.get(root_file).and_then(|s| s.components.get(&root.span).copied()) else {
            return Vec::new();
        };
        let Some(view_nodes) = syn_root.members.iter().find_map(|member| match member {
            syn::Member::View { nodes, .. } => Some(nodes.as_slice()),
            _ => None,
        }) else {
            return Vec::new();
        };
        let Some((item_name, body)) = find_stack_for(view_nodes) else {
            return Vec::new();
        };
        let mut by_route: HashMap<&str, &syn::Element> = HashMap::new();
        collect_stack_route_elements(body, item_name, &mut by_route);
        let single_fallback = if by_route.is_empty() && router.routes.len() == 1 {
            match body {
                [syn::Node::Element(el)] => Some(el),
                _ => None,
            }
        } else {
            None
        };
        let mut out = Vec::new();
        for route in &router.routes {
            let Some(&component) = self.rows.get(&route.component.0) else {
                continue;
            };
            let Some(el) = by_route.get(route.name.text.as_str()).copied().or(single_fallback) else {
                continue;
            };
            let attr_extent = |name: &str| {
                el.attributes
                    .iter()
                    .rev()
                    .find(|a| a.name.text == name)
                    .map(|a| at(root_file, a.value.span))
            };
            out.push(MapFlowRoute {
                name: route.name.text.clone(),
                component,
                surface: route.surface,
                at: at(root_file, el.span),
                presentation: attr_extent(words::PRESENTATION),
                detent: attr_extent(words::DETENT),
                swipe: attr_extent(words::SWIPE),
            });
        }
        out
    }

    fn element_row(&self, key: ElementKey, file: usize, element: &ElementDecl, sits: Sits, local_id: u32, props: &[MapProp]) -> MapElement {
        let written = self.element(file, element.span);
        let content = element.content.as_ref().and_then(|content| {
            let written = written?;
            let given = written.attributes.iter().find(|attribute| attribute.name.text == words::CONTENT_KEY).map(|attribute| &attribute.value);
            let value = written.content.as_ref().or(given)?;
            let origin = words_origin(value, content, props);
            let literal = origin == WordsOrigin::Literal;
            Some(Words { value: at(file, value.span), literal, origin })
        });
        // The checker takes the face's family and slant out of the
        // attributes and keeps them apart.
        let attributes: Vec<&AttributeDecl> = element.attributes.iter().chain(&element.face_from).collect();
        let mut looks = Vec::new();
        let mut tag_attributes = Vec::new();
        let mut state_looks = Vec::new();
        if let Some(written) = written {
            let own = self.own_looks(file, written, Some(element), &attributes, props, element.disabled.as_ref(), element.video.is_some());
            let styled = self.style_looks(element, &attributes);
            // A property a style's `:checked` or `:disabled` part can
            // replace, whole or by a side, or by the `font` that fills it,
            // names no origin and no line in `looks` (UNIV-7919); its style
            // and state parts are recorded in `state_looks`.
            let parted: Vec<&str> = attributes.iter().filter(|attribute| attribute.parted(element.disabled.as_ref())).map(|attribute| attribute.name.text.as_str()).collect();
            state_looks = self.state_looks(element, &attributes, &own, &styled, &parted);
            looks = own;
            looks.extend(styled);
            looks.retain(|look| !parted.iter().any(|name| touches(name, &look.property)));
            tag_attributes = self.element_attributes(file, written, element, &attributes, props);
        }
        let transitions = self.element_transitions(file, element, &attributes);
        let animation = element
            .animation
            .as_ref()
            .or_else(|| element.joins.iter().find(|join| join.state.is_none()))
            .or_else(|| element.joins.first())
            .map(|animation| animation_row(file, animation, &self.program.keyframes));
        let exit_animation = element
            .exit_animation
            .as_ref()
            .or_else(|| element.exit_joins.first())
            .map(|animation| animation_row(file, animation, &self.program.keyframes));
        let id = element.id.as_ref().map(|id| id.text.clone());
        let shader_path = element.shader.as_ref().map(|shader| shader.path.clone());
        let shader_inputs = element
            .shader
            .as_ref()
            .map(|shader| self.shader_inputs_for(&element.tag.text, &shader.path))
            .unwrap_or_default();
        MapElement {
            key,
            tag: element.tag.text.clone(),
            id,
            at: at(file, element.span),
            parent: sits.parent,
            arm: sits.arm,
            object: sits.object,
            local_id,
            content,
            looks,
            attributes: tag_attributes,
            state_looks,
            transitions,
            animation,
            exit_animation,
            shader_path,
            shader_inputs,
        }
    }

    /// Reflected WGSL `struct Inputs` fields and Group 1 textures for `path` on
    /// `tag`, omitting any name intercepted by a built-in attribute on `tag`.
    fn shader_inputs_for(&self, tag: &str, path: &str) -> Vec<MapShaderInput> {
        let Some(analysis) = self.shader_analyses.get(path) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for field in &analysis.inputs {
            if is_builtin_shader_attr(tag, &field.name) || !seen.insert(field.name.as_str()) {
                continue;
            }
            let (kind, default) = match field.kind {
                crate::wgsl::WgslInputKind::F32 => (
                    MapShaderInputKind::Float,
                    field.default.map(|v| MapShaderInputDefault::Float(v[0])),
                ),
                crate::wgsl::WgslInputKind::I32 => (
                    MapShaderInputKind::Int,
                    field.default.map(|v| MapShaderInputDefault::Int(v[0].round() as i64)),
                ),
                crate::wgsl::WgslInputKind::U32 => (
                    MapShaderInputKind::Uint,
                    field.default.map(|v| MapShaderInputDefault::Uint(v[0].max(0.0).round() as u64)),
                ),
                crate::wgsl::WgslInputKind::Bool => (
                    MapShaderInputKind::Bool,
                    field.default.map(|v| MapShaderInputDefault::Bool(v[0] != 0.0)),
                ),
                crate::wgsl::WgslInputKind::Color => (
                    MapShaderInputKind::Color,
                    field.default.map(|v| MapShaderInputDefault::Color(rgba_to_hex(v))),
                ),
                crate::wgsl::WgslInputKind::Vec2 => (
                    MapShaderInputKind::Vec2,
                    field.default.map(|v| MapShaderInputDefault::Vec(vec![v[0], v[1]])),
                ),
                crate::wgsl::WgslInputKind::Vec3 => (
                    MapShaderInputKind::Vec3,
                    field.default.map(|v| MapShaderInputDefault::Vec(vec![v[0], v[1], v[2]])),
                ),
                crate::wgsl::WgslInputKind::Vec4 => (
                    MapShaderInputKind::Vec4,
                    field.default.map(|v| MapShaderInputDefault::Vec(vec![v[0], v[1], v[2], v[3]])),
                ),
            };
            let (min, max) = match field.range {
                Some((lo, hi)) => (Some(lo), Some(hi)),
                None => (None, None),
            };
            out.push(MapShaderInput {
                name: field.name.clone(),
                kind,
                default,
                min,
                max,
            });
        }
        for tex in &analysis.textures {
            if is_builtin_shader_attr(tag, &tex.name) || !seen.insert(tex.name.as_str()) {
                continue;
            }
            out.push(MapShaderInput {
                name: tex.name.clone(),
                kind: MapShaderInputKind::Texture,
                default: None,
                min: None,
                max: None,
            });
        }
        out
    }

    /// Non-look attributes written on `written` (plus `transition=`), with
    /// their value extents and origins.
    fn element_attributes(
        &self,
        file: usize,
        written: &syn::Element,
        element: &ElementDecl,
        checked_attrs: &[&AttributeDecl],
        props: &[MapProp],
    ) -> Vec<MapAttribute> {
        let mut out = Vec::new();
        for attr in &written.attributes {
            let name = attr.name.text.as_str();
            if name == words::CONTENT_KEY {
                continue;
            }
            let is_shader_input = element
                .shader
                .as_ref()
                .is_some_and(|shader| shader.inputs.iter().any(|input| input.name.text == name));
            let is_look = words::LOOK.iter().any(|(look, _)| *look == name);
            if is_look && name != words::TRANSITION && !is_shader_input {
                continue;
            }
            let origin = self.attribute_origin(name, attr, element, checked_attrs, props);
            out.push(MapAttribute { name: attr.name.text.clone(), value: at(file, attr.value.span), origin });
        }
        out
    }

    /// Origin of a non-look tag attribute (or `transition=`) written on an element.
    fn attribute_origin(
        &self,
        name: &str,
        attr: &syn::Attribute,
        element: &ElementDecl,
        checked_attrs: &[&AttributeDecl],
        props: &[MapProp],
    ) -> Origin {
        if name == words::CLASS {
            if matches!(attr.value.kind, syn::ExprKind::Name(_)) {
                return Origin::Literal;
            }
            return Origin::Expression;
        }
        if matches!(attr.value.kind, syn::ExprKind::If { .. } | syn::ExprKind::Match { .. }) {
            return Origin::Expression;
        }
        if literal(&attr.value) {
            return Origin::Literal;
        }
        let press = match name {
            words::PRESS => element.press.as_ref(),
            words::SWIPERIGHT => element.swiperight.as_ref(),
            words::SWIPELEFT => element.swipeleft.as_ref(),
            words::ANIMATIONEND => element.animationend.as_ref(),
            words::ANIMATIONCUE => element.animationcue.as_ref(),
            primer_plan::property::words::CHANGE => element.input.as_ref().and_then(|input| input.change.as_ref()),
            primer_plan::property::words::SUBMIT => element.input.as_ref().and_then(|input| input.submit.as_ref()),
            _ => None,
        };
        if let Some(press) = press {
            return press_origin(press, props);
        }
        if name == words::DISABLED
            && let Some(disabled) = element.disabled.as_ref()
        {
            return self.written_origin(name, &attr.value, &[disabled], props);
        }
        if name == primer_plan::property::words::VALUE
            && let Some(input) = element.input.as_ref()
        {
            return expr_origin(input.value.expr(), props);
        }
        if name == words::PLACEHOLDER
            && let Some(placeholder) = element.input.as_ref().and_then(|input| input.placeholder.as_ref())
        {
            return expr_origin(placeholder.expr(), props);
        }
        let shown: Vec<&Shown> = checked_attrs
            .iter()
            .filter(|checked| checked.from == AttributeFrom::Element && checked.span == attr.span)
            .map(|checked| checked.held(element.disabled.as_ref()).0)
            .collect();
        if !shown.is_empty() {
            return self.written_origin(name, &attr.value, &shown, props);
        }
        Origin::Expression
    }

    /// Parsed `transition=` entries on `element`, with whole value and
    /// per-entry extents when written without escapes.
    fn element_transitions(&self, file: usize, element: &ElementDecl, checked_attrs: &[&AttributeDecl]) -> Vec<MapTransition> {
        let Some(attr) = checked_attrs.iter().find(|attr| attr.name.text == words::TRANSITION) else {
            return Vec::new();
        };
        let (shown, _) = attr.held(element.disabled.as_ref());
        let Shown::Transition(entries) = shown else {
            return Vec::new();
        };
        if entries.is_empty() {
            return Vec::new();
        }
        let value_extent = if let Some(line) = attr.shown_line(element.disabled.as_ref()) {
            self.index
                .lines
                .get(&(line.file, line.span))
                .map_or_else(|| at(file, attr.span), |text| at(line.file, text.line.value.span))
        } else if let Some(written) = self.element(file, element.span) {
            written
                .attributes
                .iter()
                .rev()
                .find(|a| a.name.text == words::TRANSITION)
                .map_or_else(|| at(file, attr.span), |a| at(file, a.value.span))
        } else {
            at(file, attr.span)
        };
        let src = self.texts.get(value_extent.file as usize).copied().unwrap_or("");
        let entry_spans = split_transition_extents(src, value_extent, entries.len());
        entries
            .iter()
            .enumerate()
            .map(|(idx, eased)| MapTransition {
                property: eased.property.clone(),
                duration: eased.duration,
                delay: eased.delay,
                ease: map_ease(eased.ease),
                value: value_extent,
                at: entry_spans.as_ref().and_then(|spans| spans.get(idx).copied()),
            })
            .collect()
    }

    /// One frame of a `keyframes` block, plain or under `heading`.
    fn frame_row(&self, file: usize, frame: &crate::checked::FrameDecl, heading: Option<&str>) -> Option<MapFrame> {
        let written = self.sources.get(file)?.frames.get(&frame.span).copied()?;
        // The last one written is the one the frame eases along.
        let curve = written.attributes.iter().rev().find(|attribute| attribute.name.text == words::TIMING_FUNCTION).map(|attribute| at(file, attribute.value.span));
        let keys = frame
            .keys
            .iter()
            .filter_map(|key| {
                let attribute = written.attributes.iter().find(|attribute| attribute.span == key.span)?;
                Some(MapKey { property: key.property.clone(), value: at(file, attribute.value.span), literal: literal(&attribute.value) })
            })
            .collect();
        Some(MapFrame { heading: heading.map(str::to_owned), at: at(file, frame.span), head: at(file, written.head), time: frame.at, curve, keys })
    }

    /// The row of a checked `keyframes` block: each frame (plain, or under
    /// each heading in declaration order), earliest first within its group,
    /// with its head, its curve and its keys where the file writes them, plus
    /// its line metadata (`fps`, `quantize`, `work-start`, `work-end`, `cue`).
    fn keyframes(&self, block: &KeyframesDecl, haptic_patterns: &HashMap<&str, std::sync::Arc<[MapHapticPulse]>>) -> MapKeyframes {
        let file = block.file.0;
        let written = self.sources.get(file).and_then(|source| source.keyframes.get(&block.span).copied());
        let attr_span = |name: &str| {
            written.and_then(|w| w.attributes.iter().rev().find(|a| a.name.text == name).map(|a| a.value.span))
        };
        let fps = block.fps.and_then(|value| attr_span(words::FPS).map(|span| MapKeyframesFps { value, at: at(file, span) }));
        let quantize = attr_span(words::QUANTIZE).map(|span| MapKeyframesQuantize { value: block.quantize, at: at(file, span) });
        let work_start = block
            .work_start
            .and_then(|mark| attr_span(words::WORK_START).map(|span| map_mark(file, mark, span)));
        let work_end = block
            .work_end
            .and_then(|mark| attr_span(words::WORK_END).map(|span| map_mark(file, mark, span)));
        let cue = block.cue.as_ref().map(|cue| MapKeyframesCue {
            name: cue.name.clone(),
            time: cue.at,
            at: at(file, cue.span),
        });
        let plain = block.frames.iter().filter_map(|frame| self.frame_row(file, frame, None));
        let headed = block.headings.iter().flat_map(|heading| {
            let id = heading.id.text.as_str();
            heading.frames.iter().filter_map(move |frame| self.frame_row(file, frame, Some(id)))
        });
        let frames = plain.chain(headed).collect();
        let haptic = block.haptic.as_ref().map(|track| {
            let pulses = track
                .reference
                .as_ref()
                .and_then(|r| haptic_patterns.get(r.text.as_str()))
                .map(std::sync::Arc::clone)
                .unwrap_or_else(|| map_haptic_pulses(track.pulses_file.0, &track.pulses));
            MapHapticTrack {
                at: at(file, track.span),
                word: at(file, track.word),
                reference: track.reference.as_ref().map(|r| r.text.clone()),
                pulses,
            }
        });
        MapKeyframes { name: block.name.text.clone(), at: at(file, block.span), timed: block.timed, fps, quantize, work_start, work_end, cue, frames, haptic }
    }

    fn use_row(&self, file: usize, used: &UseDecl, authored: Option<&UseDecl>, rows: Option<Span>, sits: Sits, local_id: u32, props: &[MapProp]) -> Option<MapUse> {
        let component = *self.rows.get(&used.component.0)?;
        let authored_used = authored.unwrap_or(used);
        let attributes: Vec<&AttributeDecl> = authored_used.attributes.iter().collect();
        let written = self.element(file, used.span);
        let looks = written.map(|written| self.own_looks(file, written, None, &attributes, props, None, false)).unwrap_or_default();
        let arguments = self.use_arguments(file, authored_used, authored.is_some(), written, props);
        let id = authored_used.id.as_ref().map(|id| id.text.clone());
        let list = rows.and_then(|for_span| self.for_list(file, for_span));
        Some(MapUse {
            component,
            id,
            at: at(file, used.span),
            rows: rows.map(|span| at(file, span)),
            list,
            parent: sits.parent,
            arm: sits.arm,
            object: sits.object,
            local_id,
            looks,
            arguments,
        })
    }

    /// Structured header of a `for` loop at `for_span` in `file`.
    fn for_list(&self, file: usize, for_span: Span) -> Option<MapForList> {
        let syn::Node::For { span, item, index, list, attributes, .. } = self.sources.get(file)?.fors.get(&for_span).copied()? else {
            return None;
        };
        let key = attributes
            .iter()
            .rev()
            .find(|attr| attr.name.text == words::KEY)
            .map(|attr| at(file, attr.value.span));
        Some(MapForList {
            at: at(file, *span),
            item: item.text.clone(),
            index: index.as_ref().map(|n| n.text.clone()),
            list: at(file, list.span),
            key,
        })
    }

    /// Each argument `used` writes for a prop of the component it shows, in
    /// the used component's prop order.
    fn use_arguments(&self, file: usize, used: &UseDecl, use_unlowered: bool, written: Option<&syn::Element>, props: &[MapProp]) -> Vec<MapArgument> {
        let Some(written) = written else { return Vec::new() };
        let source = if use_unlowered { self.unlowered } else { self.program };
        let Some(target) = source.components.get(used.component.0) else { return Vec::new() };
        let mut out = Vec::new();
        for (prop, (fill, decl)) in used.fills.iter().zip(&target.props).enumerate() {
            if decl.name.text.starts_with('$') {
                continue;
            }
            let span = match fill {
                crate::checked::Fill::Value(expr) => expr.span,
                crate::checked::Fill::Action { span, .. } | crate::checked::Fill::Prop { span, .. } | crate::checked::Fill::Request { span, .. } => *span,
            };
            let Some(written_value) = written
                .arguments
                .iter()
                .flatten()
                .map(|argument| &argument.value)
                .chain(written.attributes.iter().map(|attribute| &attribute.value))
                .find(|value| value.span == span)
            else {
                continue;
            };
            let origin = match fill {
                crate::checked::Fill::Value(expr) => argument_origin(written_value, expr, props),
                crate::checked::Fill::Action { .. } | crate::checked::Fill::Prop { .. } | crate::checked::Fill::Request { .. } => ArgumentOrigin::Action,
            };
            out.push(MapArgument {
                prop: u32::try_from(prop).unwrap_or(u32::MAX),
                name: decl.name.text.clone(),
                ty: argument_type(&decl.ty),
                value: at(file, span),
                origin,
            });
        }
        out
    }

    /// Each property of the look `written` writes itself, on its tag, as
    /// an argument or in a part beneath it, in the order written (plus a
    /// `video`'s quoted `file` and its own `poster`, `fit`, `autoplay`,
    /// `muted` and `loop` attributes when `is_video` is true):
    /// `attributes` are what the checker gave it, and `disabled` the
    /// element's `disabled=`. A property the checker keeps no attribute of
    /// gives nothing: one given again later, a `font` whose size and
    /// weight are both given, and on a use a value that fills a prop.
    fn own_looks(
        &self,
        file: usize,
        written: &syn::Element,
        element: Option<&ElementDecl>,
        attributes: &[&AttributeDecl],
        props: &[MapProp],
        disabled: Option<&Shown>,
        is_video: bool,
    ) -> Vec<Look> {
        let arguments = written.arguments.iter().flatten().filter_map(|argument| Some((argument.span, None, argument.name.as_ref()?, &argument.value)));
        let on_tag = written.attributes.iter().map(|attribute| (attribute.span, None, &attribute.name, &attribute.value));
        let parts = written.parts.iter().flat_map(|part| part.attributes.iter().map(move |line| (line.span, Some(part), &line.name, &line.value)));
        let mut looks = Vec::new();
        if is_video {
            if let Some(content) = &written.content {
                let origin = self.written_origin(words::VIDEO_FILE, content, &[], props);
                looks.push(Look { property: words::VIDEO_FILE.to_owned(), value: at(file, content.span), origin });
            }
        } else if let Some(el) = element
            && (el.picture.is_some() || el.picture_placeholder || el.picture_choices.is_some() || el.runtime_picture.is_some())
            && let Some(content) = &written.content
        {
            let origin = if literal(content) {
                Origin::Literal
            } else if let Some(runtime) = &el.runtime_picture {
                expr_origin(&runtime.expr, props)
            } else if let Some(choices) = &el.picture_choices {
                expr_origin(&choices.expr, props)
            } else {
                self.written_origin(words::VIDEO_FILE, content, &[], props)
            };
            looks.push(Look { property: words::VIDEO_FILE.to_owned(), value: at(file, content.span), origin });
        } else if let Some(el) = element
            && el.symbol.is_some()
            && let Some(content) = &written.content
        {
            let origin = self.written_origin(words::SYMBOL, content, &[], props);
            looks.push(Look { property: words::SYMBOL.to_owned(), value: at(file, content.span), origin });
        }
        for (span, part, name, value) in arguments.chain(on_tag).chain(parts) {
            if is_video && part.is_none() && words::VIDEO_ATTRIBUTES.contains(&name.text.as_str()) {
                let origin = self.written_origin(&name.text, value, &[], props);
                looks.push(Look { property: name.text.clone(), value: at(file, value.span), origin });
                continue;
            }
            if !words::LOOK.iter().any(|(look, _)| *look == name.text) {
                continue;
            }
            // What shows of it: one attribute, or one for each side of a
            // property of sides, each as the element's `disabled=` holds it.
            let shown: Vec<&Shown> =
                attributes.iter().filter(|attribute| attribute.from == AttributeFrom::Element && attribute.span == span).map(|attribute| attribute.held(disabled).0).collect();
            // A part's line the checker folds into its look on the tag has
            // no attribute of its own either.
            if shown.is_empty() {
                continue;
            }
            let origin = self.written_origin(&name.text, value, &shown, props);
            looks.push(Look { property: property_of(part, &name.text), value: at(file, value.span), origin });
        }
        looks
    }

    /// Where the value `value` written on a tag for the property `name`
    /// comes from, read from what is written: a choice written there is
    /// worked out there, whatever it chooses between; a value written out
    /// is a literal, or the theme's color it names; anything else reads a
    /// prop when what shows of it (`shown`, a value for each side of a
    /// property of sides) holds the tag's own expression and it reads one,
    /// and is worked out on the tag otherwise. The checker's value alone
    /// does not say it: a `:checked` or `:disabled` part chooses over it,
    /// and a constant condition leaves only the part's.
    fn written_origin(&self, name: &str, value: &syn::Expr, shown: &[&Shown], props: &[MapProp]) -> Origin {
        if matches!(value.kind, syn::ExprKind::If { .. } | syn::ExprKind::Match { .. }) {
            return Origin::Expression;
        }
        if literal(value) {
            return match self.named_token(name, value) {
                Some(token) => Origin::Theme { token },
                None => Origin::Literal,
            };
        }
        let Some(own) = shown.iter().find_map(|shown| own_expr(shown, value.span)) else { return Origin::Expression };
        match first_prop(own) {
            Some(prop) => {
                let all_rows = props.get(prop).is_some_and(|prop| !prop.fills.is_empty() && prop.fills.iter().all(|fill| fill.row));
                let prop = u32::try_from(prop).unwrap_or(u32::MAX);
                if all_rows { Origin::Row { prop } } else { Origin::Argument { prop } }
            }
            None => Origin::Expression,
        }
    }

    /// The theme's color at `token` among the program's, and where the
    /// theme gives it.
    fn token(&self, token: usize) -> Token {
        let name = self.program.tokens.get(token).map_or_else(String::new, |token| token.name.text.clone());
        let entry = self.index.colors.get(name.as_str()).copied();
        Token { name, entry }
    }

    /// The theme's color the written `value` names for the property
    /// `name`, as the checker reads it: a property that takes a color, and
    /// words in quotes that are a token's name. What the element shows does
    /// not say it: a part chosen always may show another color.
    fn named_token(&self, name: &str, value: &syn::Expr) -> Option<Token> {
        if !words::LOOK.iter().any(|(look, takes)| *look == name && matches!(takes, words::Takes::Color | words::Takes::BorderColors)) {
            return None;
        }
        let syn::ExprKind::Text(text) = &value.kind else { return None };
        let token = *self.index.tokens.get(text.as_str())?;
        Some(self.token(token))
    }

    /// Each property of the look the styles give `element` (`attributes`,
    /// its checked ones), once for each line that shows: the line the
    /// checker chose with the value ([`AttributeDecl::shown_line`]).
    fn style_looks(&self, element: &ElementDecl, attributes: &[&AttributeDecl]) -> Vec<Look> {
        let mut seen: HashSet<(usize, Span)> = HashSet::new();
        let mut looks = Vec::new();
        for attribute in attributes {
            let Some(shown) = attribute.shown_line(element.disabled.as_ref()) else { continue };
            let Some(StyleText { style, part, line }) = self.index.lines.get(&(shown.file, shown.span)).copied() else { continue };
            if !words::LOOK.iter().any(|(look, _)| *look == line.name.text) || !seen.insert((shown.file, shown.span)) {
                continue;
            }
            let token = self.named_token(&line.name.text, &line.value);
            let origin = Origin::Style { style: style.name.text.clone(), member: at(shown.file, line.span), token };
            looks.push(Look { property: property_of(part, &line.name.text), value: at(shown.file, line.value.span), origin });
        }
        looks
    }

    /// Each property of `element` omitted from [`MapElement::looks`] because
    /// a style's `:checked` or `:disabled` part can replace it (and any
    /// base style shorthand dropped from `looks` because one of its
    /// longhands was parted).
    fn state_looks(&self, element: &ElementDecl, attributes: &[&AttributeDecl], own: &[Look], styled: &[Look], parted: &[&str]) -> Vec<StateLook> {
        let mut out: Vec<StateLook> = Vec::new();
        let disabled = element.disabled.as_ref();
        let mut font_checked = false;
        let mut font_disabled = false;
        let mut font_origin: Option<(String, Extent)> = None;
        for attribute in attributes {
            if !attribute.parted(disabled) || !words::LOOK.iter().any(|(look, _)| *look == attribute.name.text) {
                continue;
            }
            let checked_active = attribute.lines.checked;
            let disabled_active = attribute.disabled_parted(disabled);
            let font_filled = [words::FONT_SIZE, words::FONT_WEIGHT].contains(&attribute.name.text.as_str());
            let from_font = |line: Option<crate::checked::StyleLine>| {
                font_filled
                    && line
                        .and_then(|one| self.index.lines.get(&(one.file, one.span)))
                        .is_some_and(|text| text.line.name.text == words::FONT)
            };
            let checked_from_font = checked_active && from_font(attribute.lines.checked_line);
            let disabled_from_font = disabled_active && from_font(attribute.lines.disabled);
            font_checked |= checked_from_font;
            font_disabled |= disabled_from_font;
            // In `check/look.rs::text_style`, an explicit `font-size` or
            // `font-weight` on the element's own tag wins in every state over a
            // style part's `font=`, so a part coming from `font=` does not still
            // apply once `font-size` or `font-weight` is written on the tag.
            let mut parts = Vec::new();
            if checked_active && !checked_from_font {
                parts.push(StylePartKind::Checked);
            }
            if disabled_active && !disabled_from_font {
                parts.push(StylePartKind::Disabled);
            }
            let primary = attribute
                .lines
                .base
                .or_else(|| checked_active.then_some(attribute.lines.checked_line).flatten())
                .or_else(|| disabled_active.then_some(attribute.lines.disabled).flatten());
            let Some(primary) = primary else { continue };
            let Some(StyleText { style, line, .. }) = self.index.lines.get(&(primary.file, primary.span)).copied() else { continue };
            if (checked_from_font || disabled_from_font) && font_origin.is_none() {
                font_origin = Some((style.name.text.clone(), at(primary.file, line.span)));
            }
            let token = self.named_token(&line.name.text, &line.value);
            // Prefer the exact property written on the tag before falling back
            // to a covering shorthand (e.g. `padding=10 padding-top=20`).
            let own_look = own
                .iter()
                .find(|look| look.property == attribute.name.text)
                .or_else(|| own.iter().find(|look| touches(&attribute.name.text, &look.property)))
                .cloned();
            if let Some(existing) = out.iter_mut().find(|state| state.property == attribute.name.text) {
                for part in parts {
                    if !existing.parts.contains(&part) {
                        existing.parts.push(part);
                    }
                }
                continue;
            }
            out.push(StateLook {
                property: attribute.name.text.clone(),
                style: style.name.text.clone(),
                member: at(primary.file, line.span),
                token,
                parts,
                own: own_look,
            });
        }
        if let Some((style, member)) = font_origin {
            if !out.iter().any(|state| state.property == words::FONT) {
                let mut parts = Vec::new();
                if font_checked {
                    parts.push(StylePartKind::Checked);
                }
                if font_disabled {
                    parts.push(StylePartKind::Disabled);
                }
                let own_font = own.iter().find(|look| look.property == words::FONT).cloned();
                out.push(StateLook {
                    property: words::FONT.to_owned(),
                    style,
                    member,
                    token: None,
                    parts,
                    own: own_font,
                });
            }
        }
        for look in styled {
            if !parted.iter().any(|name| touches(name, &look.property)) {
                continue;
            }
            if let Origin::Style { style, member, token } = &look.origin {
                if !out.iter().any(|state| state.property == look.property) {
                    let own_look = own
                        .iter()
                        .find(|entry| entry.property == look.property)
                        .cloned();
                    out.push(StateLook {
                        property: look.property.clone(),
                        style: style.clone(),
                        member: *member,
                        token: token.clone(),
                        parts: Vec::new(),
                        own: own_look,
                    });
                }
            }
        }
        out
    }
}

/// The expression of the checker's value `shown` written at `span` and
/// read as the view runs, the tag's own, on any side of a choice. Only
/// such a value reads a prop; a fixed one may be a style's, from another
/// file, at the same place.
fn own_expr(shown: &Shown, span: Span) -> Option<&Expr> {
    match shown {
        Shown::Bound(expr) if expr.span.start >= span.start && expr.span.end <= span.end => Some(expr),
        Shown::Chosen { then, otherwise, .. } => own_expr(otherwise, span).or_else(|| own_expr(then, span)),
        Shown::Apart(sides) => sides.iter().find_map(|side| own_expr(side, span)),
        _ => None,
    }
}

/// Converts a checked [`Mark`] and its source value span into a [`MapMark`].
fn map_mark(file: usize, mark: Mark, span: Span) -> MapMark {
    match mark {
        Mark::Time(ms) => MapMark { value: ms, timed: true, at: at(file, span) },
        Mark::Percent(pct) => MapMark { value: pct, timed: false, at: at(file, span) },
    }
}

/// Converts a checked [`Ease`] into a [`MapEase`].
fn map_ease(ease: Ease) -> MapEase {
    match ease {
        Ease::Curve(Curve::Linear) => MapEase::Linear,
        Ease::Curve(Curve::Hold) => MapEase::Hold,
        Ease::Curve(Curve::Cubic { x1, y1, x2, y2 }) => MapEase::Cubic { x1, y1, x2, y2 },
        Ease::Curve(Curve::SpringBounce(bounce)) | Ease::Bounce(bounce) => MapEase::Bounce(bounce),
        Ease::Physics { stiffness, damping, mass } => MapEase::Physics { stiffness, damping, mass },
    }
}

/// Computes per-entry extents for a quoted `transition="..."` value when the
/// quoted source contains no escapes and splits cleanly on top-level commas.
fn split_transition_extents(source: &str, value: Extent, expected: usize) -> Option<Vec<Extent>> {
    let (start_byte, end_byte) = crate::byte_range(source, value.span)?;
    let raw = source.get(start_byte..end_byte)?;
    if !raw.starts_with(words::QUOTE) || !raw.ends_with(words::QUOTE) || raw.len() < 2 || raw.contains(words::ESCAPE) {
        return None;
    }
    let inner = raw.get(1..raw.len().saturating_sub(1))?;
    let mut line = value.span.start.line;
    let mut col = value.span.start.column.saturating_add(1);
    let mut depth: u32 = 0;
    let mut entries: Vec<Extent> = Vec::new();
    let mut seg_start: Option<syn::Pos> = None;
    let mut seg_end: Option<syn::Pos> = None;
    for ch in inner.chars() {
        let pos = syn::Pos::new(line, col);
        if ch == '\n' {
            line = line.saturating_add(1);
            col = 1;
            continue;
        }
        let next_pos = syn::Pos::new(line, col.saturating_add(1));
        if ch == '(' {
            depth = depth.saturating_add(1);
        } else if ch == ')' {
            depth = depth.saturating_sub(1);
        }
        if ch == ',' && depth == 0 {
            if let (Some(s), Some(e)) = (seg_start.take(), seg_end.take()) {
                entries.push(Extent { file: value.file, span: Span::new(s, e) });
            }
        } else if !ch.is_whitespace() {
            if seg_start.is_none() {
                seg_start = Some(pos);
            }
            seg_end = Some(next_pos);
        }
        col = col.saturating_add(1);
    }
    if let (Some(s), Some(e)) = (seg_start, seg_end) {
        entries.push(Extent { file: value.file, span: Span::new(s, e) });
    }
    (entries.len() == expected).then_some(entries)
}

/// Origin of a checked [`Press`] action attribute.
fn press_origin(press: &Press, props: &[MapProp]) -> Origin {
    match press {
        Press::Prop { prop, .. } => prop_origin(*prop, props),
        Press::Action { arguments, .. } => arguments
            .iter()
            .find_map(first_prop)
            .map_or(Origin::Expression, |prop| prop_origin(prop, props)),
    }
}

/// Origin of a checked [`Expr`] relative to the enclosing component's `props`.
fn expr_origin(expr: &Expr, props: &[MapProp]) -> Origin {
    first_prop(expr).map_or(Origin::Expression, |prop| prop_origin(prop, props))
}

fn prop_origin(prop: usize, props: &[MapProp]) -> Origin {
    let all_rows = props.get(prop).is_some_and(|p| !p.fills.is_empty() && p.fills.iter().all(|fill| fill.row));
    let prop = u32::try_from(prop).unwrap_or(u32::MAX);
    if all_rows { Origin::Row { prop } } else { Origin::Argument { prop } }
}

/// Short kind verb for a [`syn::Does`] step inside a `take`.
fn take_step_kind(does: &syn::Does) -> &'static str {
    match does {
        syn::Does::Given { .. } => "given",
        syn::Does::ClockTo(_) | syn::Does::ClockBy(_) => "clock",
        syn::Does::Heard { .. } => "event",
        syn::Does::Wait(_) => "wait",
        syn::Does::Tap { .. } => "tap",
        syn::Does::Press(_) => "press",
        syn::Does::Type { .. } => "type",
        syn::Does::Slide { .. } => "slide",
        syn::Does::Select { .. } => "select",
        syn::Does::Swipe | syn::Does::SwipeBack | syn::Does::SwipeElement { .. } => "swipe",
        syn::Does::Flick { .. } => "flick",
        syn::Does::Scroll { .. } => "scroll",
        syn::Does::Drag { .. } => "drag",
        syn::Does::PullSheet { .. } => "pull",
        syn::Does::Back => "back",
        syn::Does::Navigate { .. } => "navigate",
        syn::Does::AppCloses | syn::Does::AppOpens => "app",
        syn::Does::ExpectRoute(_)
        | syn::Does::ExpectOwed(_)
        | syn::Does::ExpectHeld(_)
        | syn::Does::ExpectEnded
        | syn::Does::ExpectState { .. }
        | syn::Does::ExpectSaved { .. }
        | syn::Does::ExpectAsked { .. }
        | syn::Does::ExpectText { .. }
        | syn::Does::ExpectHas(_)
        | syn::Does::ExpectMissing(_)
        | syn::Does::ExpectSent { .. }
        | syn::Does::ExpectNotSent(_)
        | syn::Does::ExpectCalled { .. }
        | syn::Does::ExpectNotCalled(_)
        | syn::Does::ExpectHaptic { .. }
        | syn::Does::ExpectNotHaptic(_) => "expect",
        syn::Does::Offline => "offline",
        syn::Does::Online => "online",
        syn::Does::Answers { .. } => "answers",
        syn::Does::Fails { .. } => "fails",
        syn::Does::On(_) => "on",
        syn::Does::Call { .. } => "call",
        syn::Does::Size { .. } => "size",
        syn::Does::Prefer(_) => "prefer",
        syn::Does::TextSize(_) => "text-size",
    }
}

/// Finds the `for <item> in stack(<nav>)` loop inside the root's view.
fn find_stack_for<'s>(nodes: &'s [syn::Node]) -> Option<(&'s str, &'s [syn::Node])> {
    for node in nodes {
        match node {
            syn::Node::For { item, list, body, .. }
                if matches!(&list.kind, syn::ExprKind::Call { name, .. } if name.text == words::STACK) =>
            {
                return Some((item.text.as_str(), body.as_slice()));
            }
            syn::Node::Element(el) => {
                if let Some(found) = find_stack_for(&el.children) {
                    return Some(found);
                }
            }
            syn::Node::If { then, otherwise, .. } => {
                if let Some(found) = find_stack_for(then) {
                    return Some(found);
                }
                if let Some(otherwise) = otherwise
                    && let Some(found) = find_stack_for(&otherwise.nodes)
                {
                    return Some(found);
                }
            }
            syn::Node::Match { cases, .. } => {
                for case in cases {
                    if let Some(found) = find_stack_for(&case.nodes) {
                        return Some(found);
                    }
                }
            }
            syn::Node::For { .. } => {}
        }
    }
    None
}

/// Collects each `if <item>.name == "<route>"` row element from the stack loop body.
fn collect_stack_route_elements<'s>(nodes: &'s [syn::Node], item: &str, out: &mut HashMap<&'s str, &'s syn::Element>) {
    for node in nodes {
        if let syn::Node::If { condition, then, otherwise, .. } = node {
            if let Some(route_name) = stack_if_route_name(condition, item)
                && let [syn::Node::Element(el)] = then.as_slice()
            {
                out.entry(route_name).or_insert(el);
            }
            if let Some(otherwise) = otherwise {
                collect_stack_route_elements(&otherwise.nodes, item, out);
            }
        }
    }
}

/// Matches `<item>.name == "<route>"` or `"<route>" == <item>.name`.
fn stack_if_route_name<'s>(condition: &'s syn::Expr, item: &str) -> Option<&'s str> {
    let syn::ExprKind::Binary { operator: syn::Operator::Equal, left, right } = &condition.kind else {
        return None;
    };
    let check = |field_side: &'s syn::Expr, text_side: &'s syn::Expr| -> Option<&'s str> {
        let syn::ExprKind::Field { of, name, optional: false } = &field_side.kind else { return None };
        if !matches!(&of.kind, syn::ExprKind::Name(n) if n == item) || name.text != words::ENTRY_NAME {
            return None;
        }
        match &text_side.kind {
            syn::ExprKind::Text(route) => Some(route.as_str()),
            _ => None,
        }
    };
    check(left, right).or_else(|| check(right, left))
}

/// The row of the animation an element written in `file` plays.
fn animation_row(file: usize, animation: &Animation, keyframes: &[KeyframesDecl]) -> MapAnimation {
    let heading = animation
        .heading
        .and_then(|at| keyframes.get(animation.keyframes)?.headings.get(at))
        .map(|heading| heading.id.text.clone());
    MapAnimation {
        keyframes: u32::try_from(animation.keyframes).unwrap_or(u32::MAX),
        heading,
        value: at(file, animation.span),
        curve: animation.curve_written.as_ref().map(|curve| MapCurve { name: curve.name.clone(), at: curve.at.map(|span| at(file, span)) }),
        duration: animation.duration,
        delay: animation.delay,
        infinite: animation.infinite,
        alternate: animation.alternate,
    }
}

/// Whether a value is written out: a number, a word, a color, a length.
fn literal(value: &syn::Expr) -> bool {
    match &value.kind {
        syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::Rem(_) | syn::ExprKind::Text(_) | syn::ExprKind::Color(_) | syn::ExprKind::Boolean(_) => true,
        syn::ExprKind::Negative(inner) => literal(inner),
        _ => false,
    }
}

/// Whether a preview prop's value is written out as a literal expression the
/// editor can write back: scalars, `none`, `some(<literal>)`, literal lists,
/// and shapes made by name with literal field arguments.
fn preview_literal(program: &Checked, written: &syn::Expr, checked: &Expr) -> bool {
    preview_literal_depth(program, written, checked, 0)
}

fn preview_literal_depth(program: &Checked, written: &syn::Expr, checked: &Expr, depth: usize) -> bool {
    const MAX_DEPTH: usize = 32;
    if depth >= MAX_DEPTH {
        return false;
    }
    if literal(written) {
        return true;
    }
    let next = depth.saturating_add(1);
    match &written.kind {
        syn::ExprKind::None => matches!(checked.kind, ExprKind::None),
        syn::ExprKind::List(items) => {
            let ExprKind::List(checked_items) = &checked.kind else { return false };
            items.len() == checked_items.len()
                && items
                    .iter()
                    .zip(checked_items)
                    .all(|(w, c)| preview_literal_depth(program, w, c, next))
        }
        syn::ExprKind::Call { name, arguments } if name.text == words::SOME => {
            let ([arg], ExprKind::As(inner)) = (arguments.as_slice(), &checked.kind) else { return false };
            arg.name.is_none() && preview_literal_depth(program, &arg.value, inner, next)
        }
        syn::ExprKind::Call { arguments, .. } => {
            let ExprKind::Call(crate::checked::Call::Shape { shape, fields }) = &checked.kind else { return false };
            let Some(decl) = program.shapes.get(shape.0) else { return false };
            arguments.iter().all(|arg| {
                let Some(arg_name) = &arg.name else { return false };
                let Some(idx) = decl.fields.iter().position(|f| f.name.text == arg_name.text) else { return false };
                fields.get(idx).is_some_and(|checked_field| preview_literal_depth(program, &arg.value, checked_field, next))
            })
        }
        _ => false,
    }
}

/// The top-level name declared by `decl`, if any (used to detect shadowing of
/// built-in shapes such as `Failure`).
fn declaration_name(decl: &syn::Declaration) -> Option<&str> {
    match decl {
        syn::Declaration::Shape(d) => Some(d.name.text.as_str()),
        syn::Declaration::Component(d) => Some(d.name.text.as_str()),
        syn::Declaration::Function(d) => Some(d.name.text.as_str()),
        syn::Declaration::Resource(d) => Some(d.name.text.as_str()),
        syn::Declaration::Send(d) => Some(d.name.text.as_str()),
        syn::Declaration::Derive(d) => Some(d.name.text.as_str()),
        syn::Declaration::Event(d) => Some(d.name.text.as_str()),
        syn::Declaration::Style(d) => Some(d.name.text.as_str()),
        syn::Declaration::Keyframes(d) => Some(d.name.text.as_str()),
        syn::Declaration::Tag(d) => Some(d.name.text.as_str()),
        syn::Declaration::Theme(_) | syn::Declaration::Font(_) | syn::Declaration::Haptic(_) => None,
    }
}

/// Every shape emitted into the plan, with its plan type id, declared name,
/// declaring file, field names, and the folder files where it is in scope by
/// name. Pre-indexes per-file imports and top-level declarations once so each
/// emitted shape populates `in_files` without rescanning `program.files`.
fn map_shapes(program: &Checked, read: &[syn::Parsed], shape_types: &[Option<primer_plan::TypeId>]) -> Vec<MapShape> {
    let mut user_files: Vec<u32> = Vec::new();
    let mut importers: HashMap<(&str, &str), Vec<u32>> = HashMap::new();
    let mut declared_in: HashMap<&str, HashSet<u32>> = HashMap::new();

    for (file_index, file_info) in program.files.iter().enumerate() {
        if file_info.is_library() {
            continue;
        }
        let fi = u32::try_from(file_index).unwrap_or(u32::MAX);
        user_files.push(fi);
        if let Some(parsed) = read.get(file_index) {
            for used in &parsed.file.uses {
                let from = used.from.text.as_str();
                for name in &used.names {
                    let list = importers.entry((from, name.text.as_str())).or_default();
                    if list.last().copied() != Some(fi) {
                        list.push(fi);
                    }
                }
            }
            for decl in &parsed.file.declarations {
                if let Some(name) = declaration_name(decl) {
                    declared_in.entry(name).or_default().insert(fi);
                }
            }
        }
    }

    let mut out = Vec::new();
    for (shape_index, decl) in program.shapes.iter().enumerate() {
        let Some(Some(plan_ty)) = shape_types.get(shape_index) else { continue };
        let decl_file = decl.file.0;
        let decl_file_u32 = u32::try_from(decl_file).unwrap_or(u32::MAX);
        let decl_info = program.files.get(decl_file);
        let decl_path = decl_info.map_or("", |f| f.path.as_str());
        let decl_shipped = decl_info.is_none_or(|f| f.is_library());
        let built_in = decl_path == "nux/built_in";
        let in_files = if built_in {
            let explicit = importers.get(&(decl_path, decl.name.text.as_str()));
            let shadowed = declared_in.get(decl.name.text.as_str());
            user_files
                .iter()
                .copied()
                .filter(|fi| {
                    explicit.is_some_and(|list| list.binary_search(fi).is_ok())
                        || !shadowed.is_some_and(|set| set.contains(fi))
                })
                .collect()
        } else {
            let mut files = importers.get(&(decl_path, decl.name.text.as_str())).cloned().unwrap_or_default();
            if !decl_shipped
                && let Err(pos) = files.binary_search(&decl_file_u32)
            {
                files.insert(pos, decl_file_u32);
            }
            files
        };
        out.push(MapShape {
            ty: plan_ty.0,
            name: decl.name.text.clone(),
            file: decl_file_u32,
            fields: decl.fields.iter().map(|f| f.name.text.clone()).collect(),
            in_files,
        });
    }
    out
}

/// The first prop `expr` reads, by position, in the order written.
fn first_prop(expr: &Expr) -> Option<usize> {
    let mut waiting = vec![expr];
    while let Some(expr) = waiting.pop() {
        if let ExprKind::Read(Read::Prop(prop)) = expr.kind {
            return Some(prop);
        }
        let mut parts = Vec::new();
        expr.each_part(&mut |part| parts.push(part));
        waiting.extend(parts.into_iter().rev());
    }
    None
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
            let _ = write!(out, "{{\"path\":{},\"shipped\":{}}}", crate::json_string(&file.path), file.shipped);
        }
        out.push_str("],\"theme\":[");
        for (at, color) in self.theme.iter().enumerate() {
            comma(&mut out, at);
            let _ = write!(out, "{{\"name\":{},\"entry\":", crate::json_string(&color.name));
            optional_extent(&mut out, color.entry.as_ref());
            let _ = write!(out, ",\"light\":{},\"dark\":", crate::json_string(&color.light));
            match &color.dark {
                Some(dark) => out.push_str(&crate::json_string(dark)),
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
                crate::json_string(&shape.name),
                shape.file,
            );
            for (field_at, field) in shape.fields.iter().enumerate() {
                comma(&mut out, field_at);
                out.push_str(&crate::json_string(field));
            }
            out.push_str("],\"inFiles\":[");
            for (file_at, file) in shape.in_files.iter().enumerate() {
                comma(&mut out, file_at);
                let _ = write!(out, "{file}");
            }
            out.push_str("]}");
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
            Some(event) => out.push_str(&crate::json_string(event)),
            None => out.push_str("null"),
        }
        out.push_str(",\"webRoutes\":[");
        for (at, route) in self.web_routes.iter().enumerate() {
            comma(&mut out, at);
            out.push_str(&crate::json_string(route));
        }
        out.push_str("],\"nativeToWebTransitions\":[");
        for (at, route) in self.native_to_web_transitions.iter().enumerate() {
            comma(&mut out, at);
            out.push_str(&crate::json_string(route));
        }
        out.push_str("]}");
        out
    }
}

impl MapStyle {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&self.name));
        extent(out, &self.at);
        if let Some(from) = &self.from {
            let _ = write!(out, ",\"from\":{}", crate::json_string(from));
        }
        out.push_str(",\"members\":");
        looks(out, &self.members);
        if !self.parts.is_empty() {
            out.push_str(",\"parts\":[");
            for (at, part) in self.parts.iter().enumerate() {
                comma(out, at);
                let _ = write!(out, "{{\"kind\":{},\"at\":", crate::json_string(part.kind.as_str()));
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
        let _ = write!(out, "{{\"family\":{},\"at\":", crate::json_string(&self.family));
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
                crate::json_string(&face.file)
            );
        }
        out.push_str("]}");
    }
}

impl MapTake {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&self.name));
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
                crate::json_string(&step.kind),
                crate::json_string(&step.text)
            );
            if !step.pacing.is_empty() {
                out.push_str(",\"pacing\":[");
                for (p_at, p) in step.pacing.iter().enumerate() {
                    comma(out, p_at);
                    let _ = write!(out, "{{\"word\":{},\"at\":", crate::json_string(&p.word));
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
            let _ = write!(out, "{{\"kind\":\"style\",\"style\":{},\"member\":", crate::json_string(style));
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
        let _ = write!(out, "{{\"name\":{},\"value\":", crate::json_string(&attr.name));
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
        let _ = write!(out, "{{\"property\":{},\"duration\":", crate::json_string(&tr.property));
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
            crate::json_string(self.kind.as_str())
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
            let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&layer.name));
            extent(out, &layer.at);
            out.push_str(",\"entry\":");
            animator_moves_json(out, &layer.entry);
            out.push_str(",\"any\":");
            animator_moves_json(out, &layer.any);
            out.push_str(",\"states\":[");
            for (s_at, state) in layer.states.iter().enumerate() {
                comma(out, s_at);
                let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&state.name));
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
            crate::json_string(&mv.to),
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
            crate::json_string(&self.component_name),
            crate::json_string(&self.name)
        );
        extent(out, &self.at);
        out.push_str(",\"nameAt\":");
        extent(out, &self.name_at);
        out.push_str(",\"useAt\":");
        extent(out, &self.use_at);
        out.push_str(",\"colorScheme\":");
        match self.color_scheme {
            Some(scheme) => out.push_str(&crate::json_string(scheme.as_str())),
            None => out.push_str("null"),
        }
        out.push_str(",\"props\":[");
        for (at, prop) in self.props.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"prop\":{},\"name\":{},\"type\":{},\"at\":",
                prop.prop,
                crate::json_string(&prop.name),
                crate::json_string(prop.ty.as_str())
            );
            extent(out, &prop.at);
            let _ = write!(out, ",\"literal\":{},\"value\":", prop.literal);
            preview_value_json(out, &prop.value);
            out.push('}');
        }
        out.push_str("]}");
    }
}

fn map_person(person: &PersonDecl) -> MapPerson {
    let file = u32::try_from(person.file.0).unwrap_or(0);
    MapPerson {
        name: person.name.text.clone(),
        at: Extent { file, span: person.span },
        name_at: Extent { file, span: person.name.span },
        given: person
            .given
            .iter()
            .map(|line| MapPersonGiven {
                read: line.read.clone(),
                field: line.field.clone(),
                value: match &line.value {
                    PersonValue::None => MapPersonValue::None,
                    PersonValue::Boolean(b) => MapPersonValue::Boolean(*b),
                    PersonValue::Number(n) => MapPersonValue::Number(*n),
                    PersonValue::String(s) => MapPersonValue::String(s.clone()),
                },
                at: Extent { file, span: line.span },
            })
            .collect(),
    }
}

impl MapPerson {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&self.name));
        extent(out, &self.at);
        out.push_str(",\"nameAt\":");
        extent(out, &self.name_at);
        out.push_str(",\"given\":[");
        for (at, line) in self.given.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"read\":{}", crate::json_string(&line.read));
            if let Some(field) = &line.field {
                let _ = write!(out, ",\"field\":{}", crate::json_string(field));
            }
            out.push_str(",\"value\":");
            match &line.value {
                MapPersonValue::None => out.push_str("null"),
                MapPersonValue::Boolean(b) => {
                    let _ = write!(out, "{b}");
                }
                MapPersonValue::Number(n) => number(out, *n),
                MapPersonValue::String(s) => out.push_str(&crate::json_string(s)),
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
            let _ = write!(out, "{{\"kind\":\"string\",\"value\":{}}}", crate::json_string(text));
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
                let _ = write!(out, ",\"shape\":{}", crate::json_string(shape));
            }
            if !names.is_empty() {
                out.push_str(",\"names\":[");
                for (at, name) in names.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&crate::json_string(name));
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
        let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&self.name));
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
            let _ = write!(out, ",\"cue\":{{\"name\":{},\"time\":", crate::json_string(&cue.name));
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
                let _ = write!(out, "\"heading\":{},", crate::json_string(heading));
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
                let _ = write!(out, "{{\"property\":{},\"value\":", crate::json_string(&key.property));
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
                let _ = write!(out, ",\"reference\":{}", crate::json_string(reference));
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

fn map_haptic_pulses(file: usize, pulses: &[crate::checked::HapticPulseDecl]) -> std::sync::Arc<[MapHapticPulse]> {
    pulses
        .iter()
        .map(|pulse| MapHapticPulse {
            at: at(file, pulse.span),
            head: at(file, pulse.head),
            time: pulse.at,
            duration_ms: pulse.duration_ms,
            duration_at: at(file, pulse.duration_span),
            intensity: pulse.intensity,
            intensity_at: pulse.intensity_span.map(|span| at(file, span)),
        })
        .collect()
}

fn map_haptic(decl: &HapticDecl) -> MapHaptic {
    let file = decl.file.0;
    let kind = match &decl.body {
        HapticDeclBody::Preset { preset, preset_span, intensity, intensity_span } => MapHapticKind::Preset {
            preset: preset.clone(),
            preset_at: at(file, *preset_span),
            intensity: *intensity,
            intensity_at: intensity_span.map(|span| at(file, span)),
        },
        HapticDeclBody::Pattern { timed, pulses } => MapHapticKind::Pattern {
            timed: *timed,
            pulses: map_haptic_pulses(file, pulses),
        },
    };
    MapHaptic {
        name: decl.name.text.clone(),
        at: at(file, decl.span),
        word: at(file, decl.word),
        kind,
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
        let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&self.name));
        extent(out, &self.at);
        out.push_str(",\"word\":");
        extent(out, &self.word);
        match &self.kind {
            MapHapticKind::Preset { preset, preset_at, intensity, intensity_at } => {
                let _ = write!(out, ",\"kind\":\"preset\",\"preset\":{},\"presetAt\":", crate::json_string(preset));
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
        let _ = write!(out, "\"heading\":{},", crate::json_string(heading));
    }
    out.push_str("\"value\":");
    extent(out, &animation.value);
    out.push_str(",\"curve\":");
    match &animation.curve {
        Some(curve) => {
            let _ = write!(out, "{{\"name\":{},\"at\":", crate::json_string(&curve.name));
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

fn is_builtin_shader_attr(tag: &str, name: &str) -> bool {
    match tag {
        // Matches the exact attribute checks evaluated before `lookup_shader_input`
        // in `check::view::element` (`check/view.rs`). CSS looks (`words::LOOK`)
        // are checked *after* `lookup_shader_input`, so a WGSL uniform named e.g.
        // `width` or `scale` resolves as a shader input on `shader`.
        crate::library::SHADER => {
            matches!(
                name,
                words::ID
                    | words::PRESS
                    | words::SWIPERIGHT
                    | words::SWIPELEFT
                    | words::SWIPEUP
                    | words::SWIPEDOWN
                    | words::APPEARANCE
                    | words::CLASS
                    | words::DISABLED
                    | words::ROLE
                    | words::CHECKED
                    | words::ANIMATION
                    | words::ENTER_ANIMATION
                    | words::EXIT_ANIMATION
                    | words::ANIMATIONEND
                    | words::ANIMATIONCUE
                    | words::TRANSITIONEND
                    | words::SCROLL_TIMELINE
                    | words::DRAG_TIMELINE
                    | words::ANIMATION_TIMELINE
                    | words::ANIMATION_RANGE
                    | words::COLOR_SCHEME
                    | words::SHADER_GEOMETRY
                    | words::SHADER_COLUMNS
                    | words::SHADER_ROWS
                    | words::SHADER_INSTANCES
                    | words::SHADER_VERTICES
                    | words::PAUSED
                    | words::SHADER_TIME_SCALE
                    | words::SHADER_FEEDBACK
                    | words::SHADER_DEPTH_BUFFER
                    | words::SHADER_RESOLUTION_SCALE
            ) || words::INPUT_EVENTS.contains(&name)
                || words::OTHER_EVENTS.contains(&name)
                || words::VIDEO_EVENTS.contains(&name)
        }
        crate::library::SHADER_EFFECT => matches!(
            name,
            words::ID
                | words::SHADER_TARGET
                | words::SHADER_ENABLED
                | words::SHADER_PAD
                | words::SHADER_MAX_SAMPLE_OFFSET
                | words::SHADER_GEOMETRY
                | words::SHADER_COLUMNS
                | words::SHADER_ROWS
                | words::PAUSED
                | words::SHADER_TIME_SCALE
                | words::SHADER_RESOLUTION_SCALE
        ),
        crate::library::SHADER_PAINT => matches!(
            name,
            words::ID
                | words::SHADER_TARGET
                | "opacity"
                | words::PAUSED
                | words::SHADER_TIME_SCALE
        ),
        _ => false,
    }
}

fn rgba_to_hex(rgba: [f32; 4]) -> String {
    let ch = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let (r, g, b, a) = (ch(rgba[0]), ch(rgba[1]), ch(rgba[2]), ch(rgba[3]));
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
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
            crate::json_string(&input.name),
            crate::json_string(input.kind.as_str())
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
                MapShaderInputDefault::Color(hex) => out.push_str(&crate::json_string(hex)),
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
    let _ = write!(out, "{{\"name\":{},\"entry\":", crate::json_string(&token.name));
    optional_extent(out, token.entry.as_ref());
    out.push('}');
}

fn write_look(out: &mut String, look: &Look) {
    let _ = write!(out, "{{\"property\":{},\"value\":", crate::json_string(&look.property));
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
            let _ = write!(out, "{{\"kind\":\"style\",\"style\":{},\"member\":", crate::json_string(style));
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
        let _ = write!(out, "{{\"property\":{},\"style\":{},\"member\":", crate::json_string(&look.property), crate::json_string(&look.style));
        extent(out, &look.member);
        out.push_str(",\"token\":");
        match &look.token {
            Some(named) => token(out, named),
            None => out.push_str("null"),
        }
        out.push_str(",\"parts\":[");
        for (at, part) in look.parts.iter().enumerate() {
            comma(out, at);
            out.push_str(&crate::json_string(part.as_str()));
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

/// Where the words a `text` shows come from: written out on the tag,
/// reading a prop of the component (given by uses or only by `for` rows),
/// or worked out on the tag.
fn words_origin(value: &syn::Expr, content: &Content, props: &[MapProp]) -> WordsOrigin {
    if matches!(value.kind, syn::ExprKind::If { .. } | syn::ExprKind::Match { .. }) {
        return WordsOrigin::Expression;
    }
    if matches!(content, Content::Fixed(Expr { kind: ExprKind::Text(_), .. })) {
        return WordsOrigin::Literal;
    }
    match first_prop(content.expr()) {
        Some(prop) => {
            let all_rows = props.get(prop).is_some_and(|prop| !prop.fills.is_empty() && prop.fills.iter().all(|fill| fill.row));
            let prop = u32::try_from(prop).unwrap_or(u32::MAX);
            if all_rows { WordsOrigin::Row { prop } } else { WordsOrigin::Argument { prop } }
        }
        None => WordsOrigin::Expression,
    }
}

/// Where an argument's value on a use comes from, read against the
/// enclosing component's `props`.
fn argument_origin(value: &syn::Expr, expr: &Expr, props: &[MapProp]) -> ArgumentOrigin {
    if matches!(value.kind, syn::ExprKind::If { .. } | syn::ExprKind::Match { .. }) {
        return ArgumentOrigin::Expression;
    }
    if literal(value) {
        return ArgumentOrigin::Literal;
    }
    match first_prop(expr) {
        Some(prop) => {
            let all_rows = props.get(prop).is_some_and(|prop| !prop.fills.is_empty() && prop.fills.iter().all(|fill| fill.row));
            let prop = u32::try_from(prop).unwrap_or(u32::MAX);
            if all_rows { ArgumentOrigin::Row { prop } } else { ArgumentOrigin::Argument { prop } }
        }
        None => ArgumentOrigin::Expression,
    }
}

fn argument_type(ty: &Ty) -> ArgumentType {
    match ty {
        Ty::Text => ArgumentType::String,
        Ty::Number => ArgumentType::Number,
        Ty::Boolean => ArgumentType::Boolean,
        Ty::Enum(_) => ArgumentType::Enum,
        Ty::Duration => ArgumentType::Duration,
        Ty::Moment => ArgumentType::Moment,
        Ty::Action(_) => ArgumentType::Action,
        Ty::Shape(_) | Ty::List(_) | Ty::Optional(_) | Ty::Map { .. } | Ty::Router | Ty::Place | Ty::Entry | Ty::Params | Ty::Stated | Ty::Refused => ArgumentType::Other,
    }
}

fn enum_cases(program: &Checked, ty: &Ty) -> Vec<String> {
    match ty {
        Ty::Enum(of) => program.written(*of).to_vec(),
        _ => Vec::new(),
    }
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
            crate::json_string(&argument.name),
            crate::json_string(argument.ty.as_str())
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
        let _ = write!(out, "{{\"component\":{},\"name\":{},\"at\":", self.component.0, crate::json_string(&self.name));
        extent(out, &self.at);
        let _ = write!(out, ",\"artboard\":{},\"props\":[", self.artboard);
        for (at, prop) in self.props.iter().enumerate() {
            comma(out, at);
            let _ = write!(
                out,
                "{{\"name\":{},\"type\":{}",
                crate::json_string(&prop.name),
                crate::json_string(prop.ty.as_str())
            );
            if !prop.cases.is_empty() {
                out.push_str(",\"cases\":[");
                for (at, case) in prop.cases.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&crate::json_string(case));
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
                crate::json_string(&slot.name),
                crate::json_string(slot.ty.as_str())
            );
            if !slot.cases.is_empty() {
                out.push_str(",\"cases\":[");
                for (at, case) in slot.cases.iter().enumerate() {
                    comma(out, at);
                    out.push_str(&crate::json_string(case));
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
            let _ = write!(out, "{{\"element\":{},\"tag\":{},", element.key.element, crate::json_string(&element.tag));
            if let Some(id) = &element.id {
                let _ = write!(out, "\"id\":{},", crate::json_string(id));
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
                let _ = write!(out, ",\"shaderPath\":{}", crate::json_string(shader_path));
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
                let _ = write!(out, "{{\"tag\":{},", crate::json_string(&modifier.tag));
                if let Some(id) = &modifier.id {
                    let _ = write!(out, "\"id\":{},", crate::json_string(id));
                }
                out.push_str("\"at\":");
                extent(out, &modifier.at);
                let _ = write!(out, ",\"path\":{}", crate::json_string(&modifier.path));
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
                let _ = write!(out, "\"id\":{},", crate::json_string(id));
            }
            out.push_str("\"at\":");
            extent(out, &used.at);
            out.push_str(",\"rows\":");
            optional_extent(out, used.rows.as_ref());
            if let Some(list) = &used.list {
                out.push_str(",\"list\":{\"at\":");
                extent(out, &list.at);
                let _ = write!(out, ",\"item\":{}", crate::json_string(&list.item));
                if let Some(index) = &list.index {
                    let _ = write!(out, ",\"index\":{}", crate::json_string(index));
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
                crate::json_string(&versions.experiment),
                versions.cases
            );
        }
        out.push('}');
    }
}

/// If `read` asks `assigned(...)` from the shipped `nuxie/experiments` library
/// with a literal experiment name and an enum answer of at least two cases,
/// return its experiment name and case count.
fn assigned_experiment(program: &Checked, read: &ReadDecl) -> Option<MapVersions> {
    let source = program.externs.get(read.source.0)?;
    if !source.source || source.name.text != "assigned" {
        return None;
    }
    let file = program.files.get(source.file.0)?;
    if !file.shipped || file.path != "nuxie/experiments" {
        return None;
    }
    let experiment = match &read.arguments.first()?.value.kind {
        ExprKind::Text(name) if !name.is_empty() => name.clone(),
        _ => return None,
    };
    let Ty::Enum(enum_id) = read.ty else {
        return None;
    };
    let cases = u32::try_from(program.members(enum_id).len()).ok()?;
    if cases < 2 {
        return None;
    }
    Some(MapVersions { experiment, cases })
}

/// Walk `expr` in evaluation order, following root `derive`s, `resource`s and
/// `match` bindings, and return the first `assigned(...)` experiment it
/// depends on.
fn expr_experiment(
    program: &Checked,
    root: &ComponentDecl,
    expr: &Expr,
    seen_derives: &mut HashSet<usize>,
    seen_reads: &mut HashSet<usize>,
    seen_matched: &mut HashSet<usize>,
) -> Option<MapVersions> {
    let mut waiting = vec![expr];
    while let Some(current) = waiting.pop() {
        if let ExprKind::Read(read) = &current.kind {
            match *read {
                Read::Asked(index) => {
                    if let Some(decl) = root.reads.get(index) {
                        if let Some(found) = assigned_experiment(program, decl) {
                            return Some(found);
                        }
                        if seen_reads.insert(index) {
                            for argument in &decl.arguments {
                                if let Some(found) = expr_experiment(
                                    program,
                                    root,
                                    &argument.value,
                                    seen_derives,
                                    seen_reads,
                                    seen_matched,
                                ) {
                                    return Some(found);
                                }
                            }
                            if let Some(when) = &decl.when {
                                if let Some(found) = expr_experiment(
                                    program,
                                    root,
                                    when,
                                    seen_derives,
                                    seen_reads,
                                    seen_matched,
                                ) {
                                    return Some(found);
                                }
                            }
                        }
                    }
                }
                Read::Derive(index) => {
                    if seen_derives.insert(index) {
                        if let Some(derive) = root.derives.get(index) {
                            if let Some(found) = expr_experiment(
                                program,
                                root,
                                &derive.value,
                                seen_derives,
                                seen_reads,
                                seen_matched,
                            ) {
                                return Some(found);
                            }
                        }
                    }
                }
                Read::Matched(id) => {
                    if seen_matched.insert(id) {
                        if let Some(subject) = program.matched_subject(id) {
                            if let Some(found) = expr_experiment(
                                program,
                                root,
                                subject,
                                seen_derives,
                                seen_reads,
                                seen_matched,
                            ) {
                                return Some(found);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut parts = Vec::new();
        current.each_part(&mut |part| parts.push(part));
        waiting.extend(parts.into_iter().rev());
    }
    None
}

impl MapFlowClause {
    fn json(&self, out: &mut String) {
        let _ = write!(out, "{{\"words\":{},\"at\":", crate::json_string(&self.words));
        extent(out, &self.at);
        out.push('}');
    }
}

impl MapFlow {
    fn json(&self, out: &mut String) {
        out.push_str("{\"starts\":[");
        for (at, start) in self.starts.iter().enumerate() {
            comma(out, at);
            let _ = write!(out, "{{\"words\":{},\"once\":{},\"at\":", crate::json_string(&start.words), start.once);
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
                    let _ = write!(out, "{{\"words\":{},\"at\":", crate::json_string(&wait.words));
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
                let _ = write!(out, ",\"outcome\":{}", crate::json_string(outcome));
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
                    crate::json_string(&route.name),
                    route.component.0,
                    crate::json_string(route.surface.name()),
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

/// Derives the canvas flow (`starts`, `lines`, `ends`, `backs`) from the
/// checked program (`specs/journey-canvas-from-nux-build-spec.md`, "Deriving
/// the marks from the source").
///
/// Every traversal runs under its own work meter derived from `program.bytes`
/// so adversarial programs stay bounded without spending the device build's
/// meter; if the budget runs out, an empty [`MapFlow`] is returned rather than
/// a silently truncated graph.
mod flow {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;

    use primer_plan::ComponentId;

    use super::{
        ElementKey, Extent, MapFlow, MapFlowBack, MapFlowClause, MapFlowEnd, MapFlowLine, MapFlowStart, MapFlowWait, at,
    };
    use crate::check::meter::{self, Meter};
    use crate::checked::{
        Call, Change, Checked, ComponentDecl, Expr, ExprKind, ExternId, Field, Fill, Frequency, FunctionDecl, Pattern,
        Press, Read, Request, RouterCall, RouterDecl, Schedule, Step, TaskDecl, To, ViewNode,
    };
    use crate::syntax::{Duration, Operator, Span, TimeOfDay, Unit};

    /// Maximum distinct branch write maps tracked per action walk before
    /// lossless single-slot grouping and correlation-preserving compaction.
    const MAX_BRANCHES: usize = 32;

    /// Maximum concrete values tracked per state slot in a [`ValSet`] before
    /// recording overflow explicitly.
    const MAX_VAL_SET: usize = 4;

    /// Maximum disjunctive atom witnesses tracked per [`EvalVal`] during
    /// collapsed-branch evaluation before conservatively dropping correlation
    /// filtering for that sub-expression.
    const MAX_WITNESSES: usize = 16;

    /// Maximum co-occurrence pairs kept on a single collapsed branch.
    const MAX_CO_PAIRS: usize = 2048;

    pub(super) fn of(program: &Checked, texts: &[&str], rows: &HashMap<usize, ComponentId>) -> MapFlow {
        let Some(root) = program.components.get(program.root.0) else {
            return MapFlow::default();
        };
        let Some(router) = root.router.as_ref() else {
            return MapFlow::default();
        };
        let root_text = texts.get(root.file.0).copied().unwrap_or("");
        let line_starts = compute_line_starts(root_text);
        let mut builder = FlowBuilder {
            program,
            root,
            router,
            root_text,
            line_starts,
            rows,
            meter: Meter::new(meter::budget(program.bytes)),
            interner: RefCell::new(TextInterner::default()),
            relevant_states: HashSet::new(),
            task_empty_true: Vec::new(),
            task_initial_false: Vec::new(),
            wait_exits_only_cache: RefCell::new(HashMap::new()),
        };
        let flow = builder.build();
        if builder.meter.out() {
            return MapFlow::default();
        }
        flow
    }

    fn compute_line_starts(text: &str) -> Vec<usize> {
        let mut starts = vec![0usize];
        for (idx, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(idx.saturating_add(1));
            }
        }
        starts
    }

    /// Interns borrowed `&'p str` literals and outcome labels to `u32` IDs so
    /// every subsequent equality check and hash on [`StaticVal`] / [`ValKey`]
    /// is O(1).
    #[derive(Default)]
    struct TextInterner<'p> {
        ptr_ids: HashMap<(usize, usize), u32>,
        str_ids: HashMap<&'p str, u32>,
        owned_ids: HashMap<String, u32>,
        label_raw_ids: HashMap<(usize, usize), u32>,
        guard_span_ids: HashMap<(u32, u32, u32, u32, bool), (u32, bool, bool)>,
        label_by_id: HashMap<u32, String>,
        next_id: u32,
    }

    /// A concrete static scalar value with interned text IDs (zero string
    /// clones or unmetered string comparisons).
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum StaticVal {
        Bool(bool),
        Number(f64),
        Text(u32),
        Enum(usize),
        None,
    }

    /// Hashable cache key form of [`StaticVal`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum ValKey {
        Bool(bool),
        Number(u64),
        Text(u32),
        Enum(usize),
        None,
    }

    /// One slot value witness used in collapsed-branch co-occurrence checks.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub(super) enum ValAtom {
        Exact(u8, u64),
        Any,
    }

    type CoPair = ((usize, ValAtom), (usize, ValAtom));

    /// Pairwise slot-value co-occurrences kept on a collapsed branch, with an
    /// explicit `overflow` flag so capping at [`MAX_CO_PAIRS`] never turns into
    /// false cross-slot rejections.
    #[derive(Debug, Clone, Default)]
    pub(super) struct CoPairs {
        pairs: HashSet<CoPair>,
        pub(super) overflow: bool,
    }

    impl CoPairs {
        pub(super) fn insert(&mut self, pair: CoPair) {
            if self.overflow || self.pairs.contains(&pair) {
                return;
            }
            if self.pairs.len() < MAX_CO_PAIRS {
                self.pairs.insert(pair);
            } else {
                self.overflow = true;
            }
        }
    }

    impl StaticVal {
        fn key(self) -> ValKey {
            match self {
                Self::Bool(b) => ValKey::Bool(b),
                Self::Number(n) => ValKey::Number(n.to_bits()),
                Self::Text(id) => ValKey::Text(id),
                Self::Enum(e) => ValKey::Enum(e),
                Self::None => ValKey::None,
            }
        }

        fn atom(self) -> ValAtom {
            match self {
                Self::Bool(b) => ValAtom::Exact(0, u64::from(b)),
                Self::Number(n) => ValAtom::Exact(1, n.to_bits()),
                Self::Text(id) => ValAtom::Exact(2, u64::from(id)),
                Self::Enum(e) => ValAtom::Exact(3, e as u64),
                Self::None => ValAtom::Exact(4, 0),
            }
        }
    }

    fn ordered_pair(a: (usize, ValAtom), b: (usize, ValAtom)) -> CoPair {
        if a.0 <= b.0 { (a, b) } else { (b, a) }
    }

    /// A small set of concrete values a state slot or expression may take.
    /// Empty with `!overflow` means unknown; `overflow == true` records that
    /// more than [`MAX_VAL_SET`] distinct values were observed so comparisons
    /// never treat the kept prefix as exhaustive.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct ValSet {
        vals: Vec<StaticVal>,
        overflow: bool,
    }

    impl ValSet {
        fn unknown() -> Self {
            Self { vals: Vec::new(), overflow: false }
        }

        fn one(val: StaticVal) -> Self {
            Self { vals: vec![val], overflow: false }
        }

        fn is_unknown(&self) -> bool {
            self.vals.is_empty() && !self.overflow
        }

        fn can_be_true(&self) -> bool {
            self.vals.contains(&StaticVal::Bool(true)) || self.overflow
        }

        fn can_be_false(&self) -> bool {
            self.vals.contains(&StaticVal::Bool(false)) || self.overflow
        }

        fn is_definitely_true(&self) -> bool {
            !self.overflow && self.vals.as_slice() == [StaticVal::Bool(true)]
        }

        fn is_definitely_false(&self) -> bool {
            !self.overflow && self.vals.as_slice() == [StaticVal::Bool(false)]
        }

        fn insert(&mut self, val: StaticVal) {
            if self.vals.contains(&val) {
                return;
            }
            if self.vals.len() < MAX_VAL_SET {
                self.vals.push(val);
            } else {
                self.overflow = true;
            }
        }

        fn union_with(&mut self, other: &Self) {
            self.overflow |= other.overflow;
            for &val in &other.vals {
                self.insert(val);
            }
        }

        fn key(&self) -> (Vec<ValKey>, bool) {
            (self.vals.iter().map(|v| v.key()).collect(), self.overflow)
        }
    }

    /// Bounded set of conjunctive `(state, ValAtom)` witnesses for one concrete
    /// value, recording explicit `overflow` when more than [`MAX_WITNESSES`]
    /// distinct conjunctions are observed so truncated prefixes never falsely
    /// reject a valid combination.
    #[derive(Debug, Clone, Default)]
    struct WitnessSet {
        conjs: Vec<Vec<(usize, ValAtom)>>,
        overflow: bool,
    }

    impl WitnessSet {
        fn one(conj: Vec<(usize, ValAtom)>) -> Self {
            Self { conjs: vec![conj], overflow: false }
        }

        fn push(&mut self, conj: Vec<(usize, ValAtom)>) {
            if self.overflow || self.conjs.contains(&conj) {
                return;
            }
            if self.conjs.len() < MAX_WITNESSES {
                self.conjs.push(conj);
            } else {
                self.overflow = true;
            }
        }
    }

    /// Evaluated value inside `eval_expr`, carrying optional per-value slot
    /// witnesses only when evaluating against a collapsed branch (`co_pairs`).
    #[derive(Debug, Clone, Default)]
    struct EvalVal {
        set: ValSet,
        /// For each concrete value in `set.vals`, a set of possible
        /// conjunctive `(state, ValAtom)` witnesses that produced it.
        /// `None` means untracked (exact branch or untracked expression).
        witnesses: Option<Vec<(StaticVal, WitnessSet)>>,
    }

    impl EvalVal {
        fn plain(set: ValSet) -> Self {
            Self { set, witnesses: None }
        }

        fn one_plain(val: StaticVal) -> Self {
            Self::plain(ValSet::one(val))
        }

        fn witnesses_for(&self, target: StaticVal) -> Option<&WitnessSet> {
            let entries = self.witnesses.as_ref()?;
            entries.iter().find(|(val, _)| *val == target).map(|(_, ws)| ws)
        }
    }

    /// Evaluated value of an action parameter or `let` local: scalar values,
    /// `Location` route indices, `Router` changes, and mutation alias.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct ArgVal {
        val: ValSet,
        routes: Vec<usize>,
        router_changes: Vec<(Change, Option<usize>, bool)>,
        direct_nav_alias: bool,
        mutation_alias: Option<usize>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct ArgKey {
        val: (Vec<ValKey>, bool),
        routes: Vec<usize>,
        router_changes: Vec<(u8, Option<usize>, bool)>,
        direct_nav_alias: bool,
    }

    fn change_tag(change: Change) -> u8 {
        match change {
            Change::Push => 0,
            Change::Replace => 1,
            Change::Go => 2,
            Change::Back => 3,
            Change::Empty => 4,
            Change::Open => 5,
        }
    }

    impl ArgVal {
        fn key(&self) -> ArgKey {
            ArgKey {
                val: self.val.key(),
                routes: self.routes.clone(),
                router_changes: self.router_changes.iter().map(|(c, r, d)| (change_tag(*c), *r, *d)).collect(),
                direct_nav_alias: self.direct_nav_alias,
            }
        }
    }

    type StateMap = HashMap<usize, ValSet>;

    #[derive(Debug, Clone)]
    struct WriteState {
        states: StateMap,
        spans: Vec<Extent>,
        co_pairs: Option<Rc<CoPairs>>,
    }

    #[derive(Debug, Clone)]
    enum RootTarget {
        Action { action: usize, spans: Vec<Extent>, args: Vec<ArgVal> },
        Exit { spans: Vec<Extent> },
    }

    #[derive(Debug, Clone)]
    struct ButtonWork {
        board: ComponentId,
        from: ElementKey,
        press_at: Extent,
        targets: Vec<RootTarget>,
    }

    /// Interned start-guard clause (`Copy`: zero string clones when attached to
    /// many `NavHit`s or branches). Carries `has_top_level_or` straight from
    /// the typed AST so precedence never relies on re-lexing formatted text.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct GuardClauseId {
        text_id: u32,
        at: Extent,
        has_top_level_or: bool,
        plain: bool,
    }

    /// Outcome label state carried through mutation `then` actions and
    /// immediate `change` tasks. Distinguishing [`OutcomeLabel::Ambiguous`]
    /// from [`OutcomeLabel::Unset`] ensures compacting multiple differing
    /// non-success statuses never falls back to the mutation's success name.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    enum OutcomeLabel {
        #[default]
        Unset,
        Exact(u32),
        Ambiguous,
    }

    /// Extracted `mutation.<field> == <word>` test used both for outcome
    /// labeling and for keeping mutually exclusive sibling status branches
    /// separate.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct OutcomeCheck {
        mutation: usize,
        field_index: usize,
        raw_word_id: u32,
        label_id: u32,
    }

    #[derive(Debug, Clone)]
    struct NavHit {
        to: ComponentId,
        change: Change,
        direct_nav: bool,
        from_async: bool,
        mutation: Option<usize>,
        outcome: Option<u32>,
        at: Vec<Extent>,
        guards: Vec<GuardClauseId>,
    }

    #[derive(Debug, Clone, Copy)]
    struct BackHit {
        direct_nav: bool,
        from_async: bool,
        at: Extent,
    }

    const MAX_STATUS_GUARDS: usize = 8;

    /// Guard state for a single `(mutation, field_index)` along a branch.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum FieldGuard {
        /// Committed to one exact interned status word.
        Exact(u32),
        /// Compacted across multiple distinct values (or guarded + unguarded paths).
        Mixed,
    }

    /// Conjunctive set of mutation field guards carried by a branch (sorted by
    /// `(mutation, field_index)`), capped at [`MAX_STATUS_GUARDS`] entries.
    /// - Sequential composition (`Step::If`, `compose_deltas`) combines guards
    ///   conjunctively (`AND`), preserving exact constraints across distinct
    ///   fields (e.g. `r.code == "group"` AND `r.status == "completed"`) and
    ///   rejecting contradictory exact values on the same field.
    /// - Branch compaction (`compact_deltas`) combines alternative branches
    ///   disjunctively (`OR`), keeping shared exact guards and marking
    ///   diverging fields `Mixed`.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    struct StatusGuards {
        entries: Vec<(usize, usize, FieldGuard)>,
        last_exact: Option<(usize, usize)>,
        overflow: bool,
    }

    impl StatusGuards {
        fn field_guard(&self, mutation: usize, field_index: usize) -> Option<FieldGuard> {
            self.entries
                .binary_search_by_key(&(mutation, field_index), |&(m, f, _)| (m, f))
                .ok()
                .and_then(|idx| self.entries.get(idx).map(|&(_, _, g)| g))
        }

        fn compatible_with_then(&self, mutation: usize, field_index: usize, raw_word_id: u32) -> bool {
            !matches!(self.field_guard(mutation, field_index), Some(FieldGuard::Exact(w)) if w != raw_word_id)
        }

        fn compatible_with_else(&self, mutation: usize, field_index: usize, raw_word_id: u32) -> bool {
            !matches!(self.field_guard(mutation, field_index), Some(FieldGuard::Exact(w)) if w == raw_word_id)
        }

        fn can_refine_label(&self, mutation: usize, field_index: usize) -> bool {
            !self.overflow && !matches!(self.field_guard(mutation, field_index), Some(FieldGuard::Mixed))
        }

        fn add_exact(&mut self, mutation: usize, field_index: usize, raw_word_id: u32) -> bool {
            match self.entries.binary_search_by_key(&(mutation, field_index), |&(m, f, _)| (m, f)) {
                Ok(idx) => {
                    if let Some(slot) = self.entries.get_mut(idx) {
                        *slot = (mutation, field_index, FieldGuard::Exact(raw_word_id));
                    }
                    self.last_exact = Some((mutation, field_index));
                    true
                }
                Err(idx) => {
                    if self.entries.len() < MAX_STATUS_GUARDS {
                        self.entries.insert(idx, (mutation, field_index, FieldGuard::Exact(raw_word_id)));
                        self.last_exact = Some((mutation, field_index));
                        true
                    } else {
                        self.overflow = true;
                        self.last_exact = None;
                        false
                    }
                }
            }
        }

        /// Conjunctive composition (`self AND other`) for sequential calls.
        /// Returns `None` when both sides assert contradictory exact values for
        /// the same `(mutation, field_index)`.
        fn and_with(&self, other: &Self) -> Option<Self> {
            if other.entries.is_empty() && !other.overflow {
                return Some(self.clone());
            }
            if self.entries.is_empty() && !self.overflow {
                return Some(other.clone());
            }
            let mut entries = Vec::new();
            let mut overflow = self.overflow || other.overflow;
            let mut i = 0usize;
            let mut j = 0usize;
            while i < self.entries.len() || j < other.entries.len() {
                let next = match (self.entries.get(i), other.entries.get(j)) {
                    (Some(&(m1, f1, g1)), Some(&(m2, f2, g2))) if (m1, f1) == (m2, f2) => {
                        i = i.saturating_add(1);
                        j = j.saturating_add(1);
                        let merged = match (g1, g2) {
                            (FieldGuard::Exact(w1), FieldGuard::Exact(w2)) => {
                                if w1 == w2 {
                                    FieldGuard::Exact(w1)
                                } else {
                                    return None;
                                }
                            }
                            _ => FieldGuard::Mixed,
                        };
                        (m1, f1, merged)
                    }
                    (Some(&e1), Some(&e2)) if (e1.0, e1.1) < (e2.0, e2.1) => {
                        i = i.saturating_add(1);
                        e1
                    }
                    (Some(&e1), None) => {
                        i = i.saturating_add(1);
                        e1
                    }
                    (_, Some(&e2)) => {
                        j = j.saturating_add(1);
                        e2
                    }
                    (None, None) => break,
                };
                if entries.len() < MAX_STATUS_GUARDS {
                    entries.push(next);
                } else {
                    overflow = true;
                    break;
                }
            }
            let last_exact = other.last_exact.or(self.last_exact).filter(|&(lm, lf)| {
                entries
                    .iter()
                    .any(|&(m, f, g)| (m, f) == (lm, lf) && matches!(g, FieldGuard::Exact(_)))
            });
            Some(Self { entries, last_exact, overflow })
        }

        /// Disjunctive merge (`self OR other`) for branch compaction.
        fn or_with(&self, other: &Self) -> Self {
            if self == other {
                return self.clone();
            }
            let mut entries = Vec::new();
            let mut overflow = self.overflow || other.overflow;
            let mut i = 0usize;
            let mut j = 0usize;
            while i < self.entries.len() || j < other.entries.len() {
                let next = match (self.entries.get(i), other.entries.get(j)) {
                    (Some(&(m1, f1, g1)), Some(&(m2, f2, g2))) if (m1, f1) == (m2, f2) => {
                        i = i.saturating_add(1);
                        j = j.saturating_add(1);
                        let merged = match (g1, g2) {
                            (FieldGuard::Exact(w1), FieldGuard::Exact(w2)) if w1 == w2 => FieldGuard::Exact(w1),
                            _ => FieldGuard::Mixed,
                        };
                        (m1, f1, merged)
                    }
                    (Some(&(m1, f1, _)), Some(&(m2, f2, _))) if (m1, f1) < (m2, f2) => {
                        i = i.saturating_add(1);
                        (m1, f1, FieldGuard::Mixed)
                    }
                    (Some(&(m1, f1, _)), None) => {
                        i = i.saturating_add(1);
                        (m1, f1, FieldGuard::Mixed)
                    }
                    (_, Some(&(m2, f2, _))) => {
                        j = j.saturating_add(1);
                        (m2, f2, FieldGuard::Mixed)
                    }
                    (None, None) => break,
                };
                if entries.len() < MAX_STATUS_GUARDS {
                    entries.push(next);
                } else {
                    overflow = true;
                    break;
                }
            }
            let last_exact = match (self.last_exact, other.last_exact) {
                (Some(a), Some(b)) if a == b => entries
                    .iter()
                    .any(|&(m, f, g)| (m, f) == a && matches!(g, FieldGuard::Exact(_)))
                    .then_some(a),
                _ => None,
            };
            Self { entries, last_exact, overflow }
        }
    }

    /// Pending writes accumulated within a single root action transaction
    /// (relative to its read-only pre-action `snapshot`).
    #[derive(Debug, Clone)]
    struct DeltaBranch {
        pending: StateMap,
        spans: Vec<Extent>,
        sends: Vec<(usize, usize, ExternId, Extent)>,
        exited: bool,
        co_pairs: Option<Rc<CoPairs>>,
        active_mutation: Option<usize>,
        active_send_ext: Option<ExternId>,
        outcome_label: OutcomeLabel,
        /// Conjunctive mutation field guards carried by this branch so mutually
        /// exclusive sibling status `if`s stay separated across nested calls
        /// and compaction.
        status_guard: StatusGuards,
        pending_guards: Vec<GuardClauseId>,
    }

    /// Memoized summary of one synchronous root action call.
    #[derive(Debug, Clone)]
    struct ActionSummary {
        deltas: Vec<DeltaBranch>,
        nav_hits: usize,
        back_hits: usize,
    }

    /// A committed state branch between actions / immediate `change` tasks.
    #[derive(Debug, Clone)]
    struct CommittedBranch {
        committed: StateMap,
        spans: Vec<Extent>,
        fired_tasks: HashSet<usize>,
        skipped_tasks: HashSet<usize>,
        co_pairs: Option<Rc<CoPairs>>,
        active_mutation: Option<usize>,
        active_send_ext: Option<ExternId>,
        outcome_label: OutcomeLabel,
        pending_guards: Vec<GuardClauseId>,
    }

    #[derive(Default)]
    struct ActionOutcome {
        navs: Vec<NavHit>,
        backs: Vec<BackHit>,
        empties: Vec<Extent>,
        exits: Vec<Extent>,
        /// Stays-here outcomes scoped by their originating mutation index.
        stays: HashMap<usize, Vec<(u32, Extent)>>,
        /// `(mutation, label_id)` outcomes that navigated, backed, emptied, or
        /// exited (including through immediate `change` tasks) so they are
        /// excluded from sibling `stays`.
        non_stay_outcomes: HashSet<(usize, u32)>,
        /// Total navigation hits (including repeated memoized calls), used to
        /// avoid false `single_push` Back proofs.
        total_nav_hits: usize,
        /// Total back hits (including repeated memoized calls).
        total_back_hits: usize,
        /// Set when a second mutation `send` targeted an already-queued `then`
        /// action.
        duplicate_then: bool,
        /// Non-exiting writes surviving after immediate `change` tasks settle.
        non_exiting_writes: Vec<WriteState>,
        /// Intermediate non-exiting committed writes before `change` tasks run
        /// (needed so wait-chain give-up tasks like `when ready and not here`
        /// still see `ready = true` before `when ready and here` clears it).
        intermediate_writes: Vec<WriteState>,
        /// Merged state values from branches that exited during later
        /// settlement waves or remained unsettled when `max_waves` was hit
        /// (bounded to one `ValSet` per state slot, zero per-branch clones);
        /// used only to preserve button wait-task ownership so standalone
        /// starts never reclaim a button-owned wait.
        unsettled_states: StateMap,
        /// Bounded pairwise co-occurrences recorded alongside `unsettled_states`
        /// so mutually exclusive unsettled branches (e.g. `(a=true, b=false)` vs
        /// `(a=false, b=true)`) do not falsely satisfy `a and b` when checking
        /// button wait-task ownership.
        unsettled_co_pairs: CoPairs,
        /// Mutations whose outcome-label provenance degraded to `Ambiguous`
        /// (via `StatusGuards` overflow or branch compaction) so downstream
        /// `change`-task navigations can no longer remove specific labels from
        /// `non_stay_outcomes`. Suppresses `stays` claims for those mutations.
        ambiguous_mutations: HashSet<usize>,
        /// Whether this trace records guarding `if` conditions on start hits.
        capture_guard: bool,
    }

    struct PendingBack {
        board: ComponentId,
        from: ElementKey,
        at: Extent,
        single_back: bool,
    }

    #[derive(Debug, Clone, Copy)]
    struct IncomingWay {
        from_board: ComponentId,
        is_wait: bool,
        single_push: bool,
    }

    /// Read-only evaluation environment for iterative expression evaluation.
    struct EvalEnv<'a, 'p> {
        snapshot: &'a StateMap,
        co_pairs: Option<&'a CoPairs>,
        lets: &'a HashMap<usize, ArgVal>,
        params: &'a [ArgVal],
        allow_holdoffs: bool,
        is_wait: bool,
        derives_of: Option<&'p ComponentDecl>,
    }

    /// Context for walking root action steps (async origin + store-call outcome).
    #[derive(Debug, Clone, Copy)]
    struct WalkCtx {
        from_async: bool,
        active_mutation: Option<usize>,
        active_send_ext: Option<ExternId>,
        outcome_label: OutcomeLabel,
    }

    impl WalkCtx {
        fn sync() -> Self {
            Self {
                from_async: false,
                active_mutation: None,
                active_send_ext: None,
                outcome_label: OutcomeLabel::Unset,
            }
        }

        fn async_for(mutation: usize, send_ext: ExternId) -> Self {
            Self {
                from_async: true,
                active_mutation: Some(mutation),
                active_send_ext: Some(send_ext),
                outcome_label: OutcomeLabel::Unset,
            }
        }
    }

    /// Dependency node for backward task-relevance pruning across root states
    /// and root action parameters.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum DepNode {
        State(usize),
        ActionParam(usize, usize),
    }

    /// Explicit-stack work item for iterative expression evaluation (zero Rust
    /// call-stack recursion over `Read::Derive` chains or nested expressions).
    enum EvalTask<'p> {
        Expr(&'p Expr),
        FinishDerive(usize),
        FinishNegative,
        FinishNot,
        FinishGiven(bool),
        FinishAndRhs(&'p Expr),
        FinishAndCombine(EvalVal),
        FinishOrRhs(&'p Expr),
        FinishOrCombine(EvalVal),
        FinishBinary(Operator),
        FinishIf(&'p Expr, &'p Expr),
        FinishIfCombine,
    }

    /// Result of iterative router / location evaluation.
    #[derive(Debug, Clone, Default)]
    struct NavEval {
        routes: Vec<usize>,
        router_changes: Vec<(Change, Option<usize>, bool)>,
        direct_nav_alias: bool,
    }

    /// Explicit-stack work item for iterative Router/Location evaluation
    /// (handles arbitrarily deep helper function chains with cycle guards and
    /// zero Rust call-stack recursion).
    enum NavWork<'p> {
        Eval {
            expr: &'p Expr,
            comp: Option<&'p ComponentDecl>,
            params: Rc<Vec<ArgVal>>,
            use_lets: bool,
            seen_fns: Rc<Vec<usize>>,
            seen_derives: Rc<Vec<usize>>,
        },
        FinishRouterChange {
            change: Change,
            direct_nav: bool,
        },
        FinishCallFn {
            func: &'p FunctionDecl,
            fn_id: usize,
            arg_targets: Vec<usize>,
            caller_seen_fns: Rc<Vec<usize>>,
        },
        Merge(usize),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct ActionCacheKey {
        action: usize,
        params: Vec<ArgKey>,
        from_async: bool,
        active_mutation: Option<usize>,
        active_send_ext: Option<ExternId>,
        outcome_label: OutcomeLabel,
    }

    pub(super) struct FlowBuilder<'p, 'r> {
        program: &'p Checked,
        root: &'p ComponentDecl,
        router: &'p RouterDecl,
        root_text: &'p str,
        line_starts: Vec<usize>,
        rows: &'r HashMap<usize, ComponentId>,
        meter: Meter,
        interner: RefCell<TextInterner<'p>>,
        relevant_states: HashSet<usize>,
        task_empty_true: Vec<bool>,
        task_initial_false: Vec<bool>,
        wait_exits_only_cache: RefCell<HashMap<usize, bool>>,
    }

    impl<'p, 'r> FlowBuilder<'p, 'r> {
        fn intern_str(&self, text: &'p str) -> u32 {
            let mut interner = self.interner.borrow_mut();
            let ptr_key = (text.as_ptr() as usize, text.len());
            if let Some(&id) = interner.ptr_ids.get(&ptr_key) {
                return id;
            }
            self.meter.charge(text.len().max(1));
            if let Some(&id) = interner.str_ids.get(text) {
                interner.ptr_ids.insert(ptr_key, id);
                return id;
            }
            let id = interner.next_id;
            interner.next_id = interner.next_id.saturating_add(1);
            interner.str_ids.insert(text, id);
            interner.ptr_ids.insert(ptr_key, id);
            id
        }

        fn intern_owned(&self, text: &str) -> u32 {
            self.meter.charge(text.len().max(1));
            let mut interner = self.interner.borrow_mut();
            if let Some(&id) = interner.owned_ids.get(text) {
                return id;
            }
            let id = interner.next_id;
            interner.next_id = interner.next_id.saturating_add(1);
            interner.owned_ids.insert(text.to_owned(), id);
            id
        }

        fn intern_outcome_label(&self, raw: &'p str) -> u32 {
            let mut interner = self.interner.borrow_mut();
            let ptr_key = (raw.as_ptr() as usize, raw.len());
            if let Some(&id) = interner.label_raw_ids.get(&ptr_key) {
                return id;
            }
            self.meter.charge(raw.len().max(1));
            let formatted = sentence_case(raw);
            if let Some(&id) = interner.owned_ids.get(&formatted) {
                interner.label_by_id.entry(id).or_insert(formatted);
                interner.label_raw_ids.insert(ptr_key, id);
                return id;
            }
            let id = interner.next_id;
            interner.next_id = interner.next_id.saturating_add(1);
            interner.owned_ids.insert(formatted.clone(), id);
            interner.label_by_id.insert(id, formatted);
            interner.label_raw_ids.insert(ptr_key, id);
            id
        }

        fn intern_text_resolved(&self, text: String) -> u32 {
            self.meter.charge(text.len().max(1));
            let mut interner = self.interner.borrow_mut();
            if let Some(&id) = interner.owned_ids.get(&text) {
                interner.label_by_id.entry(id).or_insert(text);
                return id;
            }
            let id = interner.next_id;
            interner.next_id = interner.next_id.saturating_add(1);
            interner.owned_ids.insert(text.clone(), id);
            interner.label_by_id.insert(id, text);
            id
        }

        fn resolve_label(&self, id: u32) -> String {
            let interner = self.interner.borrow();
            if let Some(text) = interner.label_by_id.get(&id) {
                self.meter.charge(text.len().max(1));
                text.clone()
            } else {
                String::new()
            }
        }

        fn raw_stays_for_nav(
            &self,
            outcome: &ActionOutcome,
            mutation: Option<usize>,
            has_outcome: bool,
        ) -> Vec<(u32, Extent)> {
            if !has_outcome {
                return Vec::new();
            }
            let Some(mutation_idx) = mutation else {
                return Vec::new();
            };
            if outcome.ambiguous_mutations.contains(&mutation_idx) {
                return Vec::new();
            }
            let Some(entries) = outcome.stays.get(&mutation_idx) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for &(label_id, stay_at) in self.meter.each(entries) {
                if !outcome.non_stay_outcomes.contains(&(mutation_idx, label_id)) {
                    out.push((label_id, stay_at));
                }
            }
            out
        }

        fn resolve_stays(&self, raw: &[(u32, Extent)]) -> Vec<MapFlowClause> {
            let mut out = Vec::with_capacity(raw.len());
            for &(label_id, stay_at) in self.meter.each(raw) {
                out.push(MapFlowClause {
                    words: self.resolve_label(label_id),
                    at: stay_at,
                });
            }
            out
        }

        fn build(&mut self) -> MapFlow {
            let root_file = self.root.file.0;
            self.compute_relevant_states();
            if self.meter.out() {
                return MapFlow::default();
            }

            let empty_states: StateMap = HashMap::new();
            let empty_lets: HashMap<usize, ArgVal> = HashMap::new();
            let mut initial_states: StateMap = HashMap::new();
            let mut init_derive_cache: HashMap<usize, EvalVal> = HashMap::new();
            for (index, state) in self.meter.each(self.root.states.iter().enumerate()) {
                let env = EvalEnv {
                    snapshot: &empty_states,
                    co_pairs: None,
                    lets: &empty_lets,
                    params: &[],
                    allow_holdoffs: false,
                    is_wait: false,
                    derives_of: Some(self.root),
                };
                let val = self.eval_expr(&state.value, &env, &mut init_derive_cache).set;
                if !val.is_unknown() {
                    initial_states.insert(index, val);
                }
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            let mut empty_when_cache_wait: HashMap<usize, EvalVal> = HashMap::new();
            let mut empty_when_cache_now: HashMap<usize, EvalVal> = HashMap::new();
            let mut init_when_cache_wait: HashMap<usize, EvalVal> = HashMap::new();
            let mut init_when_cache_now: HashMap<usize, EvalVal> = HashMap::new();
            for task in self.meter.each(&self.root.tasks) {
                let is_wait = matches!(task.schedule, Schedule::After(_) | Schedule::AfterNext(_) | Schedule::Every(_));
                let empty_cache = if is_wait { &mut empty_when_cache_wait } else { &mut empty_when_cache_now };
                let empty_val = self.eval_when_cached(task, &empty_states, None, is_wait, empty_cache);
                self.task_empty_true.push(empty_val.can_be_true());
                let init_cache = if is_wait { &mut init_when_cache_wait } else { &mut init_when_cache_now };
                let init_val = self.eval_when_cached(task, &initial_states, None, is_wait, init_cache);
                self.task_initial_false.push(init_val.is_definitely_false());
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            let experience_goal = self.goal_clause(root_file);

            // 1. Collect every button on every component the root's routes present
            //    (and inside components they use, including `for` rows).
            let mut buttons: Vec<ButtonWork> = Vec::new();
            for route in self.meter.each(&self.router.routes) {
                let Some(&board) = self.rows.get(&route.component.0) else {
                    continue;
                };
                let prop_env = self.root_route_env(root_file, &route.fills);
                let mut seen_components = vec![route.component.0];
                self.collect_component_buttons(board, route.component.0, &prop_env, &mut seen_components, &mut buttons);
                if self.meter.out() {
                    return MapFlow::default();
                }
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            // 2. Follow each button's root targets to lines, wait lines, ends, and pending backs.
            let mut lines: Vec<MapFlowLine> = Vec::new();
            let mut seen_lines: HashSet<(ComponentId, ElementKey, ComponentId, Option<u32>, Option<u32>)> = HashSet::new();
            let mut ends: Vec<MapFlowEnd> = Vec::new();
            let mut seen_ends: HashSet<(ComponentId, ElementKey)> = HashSet::new();
            let mut pending_backs: Vec<PendingBack> = Vec::new();
            let mut seen_backs: HashSet<(ComponentId, ElementKey)> = HashSet::new();
            let mut incoming_by_target: HashMap<ComponentId, Vec<IncomingWay>> = HashMap::new();
            let mut button_armed_waits: HashSet<usize> = HashSet::new();
            let mut triggered_change_tasks: HashSet<usize> = HashSet::new();

            for button in self.meter.each(&buttons) {
                if button.targets.is_empty() {
                    continue;
                }
                let outcome = self.trace_root_targets(&button.targets, button.press_at, false, &mut triggered_change_tasks);
                if self.meter.out() {
                    return MapFlow::default();
                }

                // Wait tasks armed by branches that remain non-exiting after immediate tasks settle.
                let mut wait_hits: Vec<(ComponentId, MapFlowWait, Option<u32>, Vec<(u32, Extent)>, Vec<Extent>)> = Vec::new();
                if !outcome.non_exiting_writes.is_empty() {
                    for (task_idx, task) in self.meter.each(self.root.tasks.iter().enumerate()) {
                        let Some((words, time_at)) = wait_schedule_info(root_file, task.schedule) else {
                            continue;
                        };
                        if self.task_empty_true.get(task_idx).copied().unwrap_or(true) {
                            continue;
                        }
                        let mut matched_spans: Option<Vec<Extent>> = None;
                        for ws in self.meter.each(&outcome.non_exiting_writes) {
                            if !ws.states.is_empty() && self.eval_when(task, &ws.states, ws.co_pairs.as_deref(), true).can_be_true() {
                                matched_spans = Some(ws.spans.clone());
                                break;
                            }
                        }
                        let Some(mut chain_spans) = matched_spans else {
                            continue;
                        };
                        self.push_unique_span(&mut chain_spans, at(root_file, task.span));
                        let wait_target = [RootTarget::Action {
                            action: task.action,
                            spans: chain_spans,
                            args: Vec::new(),
                        }];
                        let wait_outcome = self.trace_root_targets(&wait_target, button.press_at, false, &mut triggered_change_tasks);
                        if self.meter.out() {
                            return MapFlow::default();
                        }
                        if !wait_outcome.navs.is_empty() {
                            button_armed_waits.insert(task_idx);
                            let only_if = self.wait_only_if_clause(root_file, &task.when);
                            let give_up = self.find_wait_give_up(
                                root_file,
                                task_idx,
                                &outcome.non_exiting_writes,
                                &wait_outcome.intermediate_writes,
                                &wait_outcome.non_exiting_writes,
                            );
                            let wait = MapFlowWait { words, at: time_at, only_if, give_up };
                            for nav in self.meter.each(&wait_outcome.navs) {
                                let stays = self.raw_stays_for_nav(&wait_outcome, nav.mutation, nav.outcome.is_some());
                                wait_hits.push((nav.to, wait.clone(), nav.outcome, stays, nav.at.clone()));
                            }
                        }
                    }
                }
                // Preserve button ownership of wait tasks whose `when` became
                // satisfiable on pre-settlement button writes or unsettled
                // wave-exhaustion/exited frontier branches so the standalone
                // unowned-wait pass never promotes a cancelled/unverified
                // button wait into a Start tab.
                if !outcome.intermediate_writes.is_empty() || !outcome.unsettled_states.is_empty() {
                    for (task_idx, task) in self.meter.each(self.root.tasks.iter().enumerate()) {
                        if button_armed_waits.contains(&task_idx)
                            || !matches!(task.schedule, Schedule::After(_) | Schedule::AfterNext(_) | Schedule::Every(_))
                            || self.task_empty_true.get(task_idx).copied().unwrap_or(true)
                        {
                            continue;
                        }
                        let owned = (!outcome.unsettled_states.is_empty()
                            && self
                                .eval_when(task, &outcome.unsettled_states, Some(&outcome.unsettled_co_pairs), true)
                                .can_be_true())
                            || outcome.intermediate_writes.iter().any(|ws| {
                                self.meter.charge(1)
                                    && !ws.states.is_empty()
                                    && self.eval_when(task, &ws.states, ws.co_pairs.as_deref(), true).can_be_true()
                            });
                        if owned {
                            button_armed_waits.insert(task_idx);
                        }
                    }
                }
                if self.meter.out() {
                    return MapFlow::default();
                }

                let has_wait_line = !wait_hits.is_empty();
                let single_push = outcome.total_nav_hits == 1
                    && outcome.navs.len() == 1
                    && outcome.navs.first().is_some_and(|nav| nav.change == Change::Push && nav.direct_nav && !nav.from_async)
                    && outcome.total_back_hits == 0
                    && outcome.empties.is_empty()
                    && outcome.exits.is_empty()
                    && !outcome.duplicate_then
                    && !has_wait_line;

                for nav in self.meter.each(&outcome.navs) {
                    incoming_by_target.entry(nav.to).or_default().push(IncomingWay {
                        from_board: button.board,
                        is_wait: false,
                        single_push,
                    });
                    if seen_lines.insert((button.board, button.from, nav.to, None, nav.outcome)) {
                        let raw_stays = self.raw_stays_for_nav(&outcome, nav.mutation, nav.outcome.is_some());
                        let stays = self.resolve_stays(&raw_stays);
                        let resolved_outcome = nav.outcome.map(|id| self.resolve_label(id));
                        lines.push(MapFlowLine {
                            board: button.board,
                            from: button.from,
                            to: nav.to,
                            wait: None,
                            outcome: resolved_outcome,
                            stays,
                            at: nav.at.clone(),
                        });
                    }
                }
                for (to, wait, nav_outcome, raw_stays, at_spans) in self.meter.each(wait_hits) {
                    incoming_by_target.entry(to).or_default().push(IncomingWay {
                        from_board: button.board,
                        is_wait: true,
                        single_push: false,
                    });
                    let wait_words_id = self.intern_owned(&wait.words);
                    if seen_lines.insert((button.board, button.from, to, Some(wait_words_id), nav_outcome)) {
                        let resolved_outcome = nav_outcome.map(|id| self.resolve_label(id));
                        let stays = self.resolve_stays(&raw_stays);
                        lines.push(MapFlowLine {
                            board: button.board,
                            from: button.from,
                            to,
                            wait: Some(wait),
                            outcome: resolved_outcome,
                            stays,
                            at: at_spans,
                        });
                    }
                }

                if let Some(&exit_at) = outcome.exits.first() {
                    if seen_ends.insert((button.board, button.from)) {
                        ends.push(MapFlowEnd { board: button.board, from: button.from, at: exit_at });
                    }
                } else if !has_wait_line
                    && let Some(&empty_at) = outcome.empties.first()
                    && seen_ends.insert((button.board, button.from))
                {
                    ends.push(MapFlowEnd { board: button.board, from: button.from, at: empty_at });
                }

                if let Some(back) = outcome.backs.first() {
                    let single_back = outcome.total_back_hits == 1
                        && outcome.backs.len() == 1
                        && back.direct_nav
                        && !back.from_async
                        && outcome.total_nav_hits == 0
                        && outcome.empties.is_empty()
                        && outcome.exits.is_empty()
                        && !outcome.duplicate_then
                        && !has_wait_line;
                    if seen_backs.insert((button.board, button.from)) {
                        pending_backs.push(PendingBack {
                            board: button.board,
                            from: button.from,
                            at: back.at,
                            single_back,
                        });
                    }
                }
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            // 3. Starts: root `on` lines (excluding opened-link `navigate`),
            //    unowned wait tasks (`after`, `after(next ...)`, `every`) that
            //    open a route component, and standalone starting `change(...)` tasks.
            let mut starts: Vec<MapFlowStart> = Vec::new();
            let mut start_targets: HashSet<ComponentId> = HashSet::new();

            for hearing in self.meter.each(&self.root.hearings) {
                if hearing.navigate {
                    continue;
                }
                let once = matches!(hearing.limit, Frequency::Once);
                let words = start_words(&hearing.host, &hearing.event.text, once);
                let hearing_at = at(root_file, hearing.span);
                let target = [RootTarget::Action {
                    action: hearing.action,
                    spans: vec![hearing_at],
                    args: Vec::new(),
                }];
                let outcome = self.trace_root_targets(&target, hearing_at, true, &mut triggered_change_tasks);
                if self.meter.out() {
                    return MapFlow::default();
                }
                let to = self.unique_targets(&outcome.navs, &mut start_targets);
                let only_if = self.combine_start_guards(&outcome.navs);
                starts.push(MapFlowStart {
                    words,
                    once,
                    at: hearing_at,
                    to,
                    only_if,
                    goal: experience_goal.clone(),
                });
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            for (task_idx, task) in self.meter.each(self.root.tasks.iter().enumerate()) {
                match task.schedule {
                    Schedule::After(_) | Schedule::AfterNext(_) | Schedule::Every(_) => {
                        if button_armed_waits.contains(&task_idx) {
                            continue;
                        }
                        let Some((words, _)) = wait_schedule_info(root_file, task.schedule) else {
                            continue;
                        };
                        let task_at = at(root_file, task.span);
                        let target = [RootTarget::Action {
                            action: task.action,
                            spans: vec![task_at],
                            args: Vec::new(),
                        }];
                        let outcome = self.trace_root_targets(&target, task_at, true, &mut triggered_change_tasks);
                        if self.meter.out() {
                            return MapFlow::default();
                        }
                        let to = self.unique_targets(&outcome.navs, &mut start_targets);
                        if !to.is_empty() {
                            let only_if = self
                                .wait_only_if_clause(root_file, &task.when)
                                .or_else(|| self.combine_start_guards(&outcome.navs));
                            starts.push(MapFlowStart {
                                words,
                                once: task.once,
                                at: task_at,
                                to,
                                only_if,
                                goal: experience_goal.clone(),
                            });
                        }
                    }
                    Schedule::Change => {
                        if task.starts.is_none()
                            || triggered_change_tasks.contains(&task_idx)
                            || self.task_initial_false.get(task_idx).copied().unwrap_or(true)
                        {
                            continue;
                        }
                        let task_at = at(root_file, task.span);
                        let target = [RootTarget::Action {
                            action: task.action,
                            spans: vec![task_at],
                            args: Vec::new(),
                        }];
                        let outcome = self.trace_root_targets(&target, task_at, true, &mut triggered_change_tasks);
                        if self.meter.out() {
                            return MapFlow::default();
                        }
                        let to = self.unique_targets(&outcome.navs, &mut start_targets);
                        if !to.is_empty() {
                            let words = self.change_start_words(task);
                            let only_if = self
                                .wait_only_if_clause(root_file, &task.when)
                                .or_else(|| self.combine_start_guards(&outcome.navs));
                            starts.push(MapFlowStart {
                                words,
                                once: task.once,
                                at: task_at,
                                to,
                                only_if,
                                goal: experience_goal.clone(),
                            });
                        }
                    }
                }
            }
            if self.meter.out() {
                return MapFlow::default();
            }

            // 4. Resolve each `back(nav)` button: name its destination only
            //    when the component's single way in is a single-push tap and
            //    the back action makes no other change.
            let mut backs: Vec<MapFlowBack> = Vec::new();
            for back in self.meter.each(pending_backs) {
                let to = if back.single_back && !start_targets.contains(&back.board) {
                    match incoming_by_target.get(&back.board) {
                        Some(ways) if ways.len() == 1 => {
                            ways.first().and_then(|way| (!way.is_wait && way.single_push).then_some(way.from_board))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                backs.push(MapFlowBack { board: back.board, from: back.from, to, at: back.at });
            }

            MapFlow { starts, lines, ends, backs, routes: Vec::new() }
        }

        /// Computes the set of root state slots that can influence any task
        /// `when` condition (transitively through root derives, assignments,
        /// lets, and `Step::Action` parameter passing) so writes to
        /// task-irrelevant UI states never multiply branches.
        fn compute_relevant_states(&mut self) {
            let mut derive_reads: HashMap<usize, HashSet<usize>> = HashMap::new();
            let mut seed: HashSet<usize> = HashSet::new();
            let empty_lets: HashMap<usize, HashSet<DepNode>> = HashMap::new();
            for task in self.meter.each(&self.root.tasks) {
                let mut nodes = HashSet::new();
                self.collect_expr_dep_nodes(&task.when, None, &empty_lets, &mut derive_reads, &mut nodes);
                for node in nodes {
                    if let DepNode::State(state) = node {
                        seed.insert(state);
                    }
                }
            }
            // Fixed-point backward closure through root action assignments,
            // lets, derives, and `Step::Action` argument-to-parameter edges.
            let mut deps: HashMap<DepNode, HashSet<DepNode>> = HashMap::new();
            for (action_idx, action) in self.meter.each(self.root.actions.iter().enumerate()) {
                let mut let_deps: HashMap<usize, HashSet<DepNode>> = HashMap::new();
                self.collect_action_state_deps(action_idx, &action.steps, &mut derive_reads, &mut let_deps, &mut deps);
            }
            let mut visited: HashSet<DepNode> = seed.iter().map(|&s| DepNode::State(s)).collect();
            let mut queue: Vec<DepNode> = visited.iter().copied().collect();
            while let Some(node) = queue.pop() {
                if !self.meter.charge(1) {
                    break;
                }
                if let DepNode::State(state) = node {
                    seed.insert(state);
                }
                if let Some(readers) = deps.get(&node) {
                    for &dep in self.meter.each(readers) {
                        if visited.insert(dep) {
                            queue.push(dep);
                        }
                    }
                }
            }
            self.relevant_states = seed;
        }

        /// Memoizes the transitive set of root state slots read by root derive
        /// `start` using an explicit-stack post-order walk (no shared
        /// `seen_derives` drop across callers and zero Rust stack recursion).
        fn resolve_derive_states(&self, start: usize, cache: &mut HashMap<usize, HashSet<usize>>) {
            if cache.contains_key(&start) {
                return;
            }
            enum Work {
                Enter(usize),
                Exit(usize),
            }
            let mut in_progress: HashSet<usize> = HashSet::new();
            let mut local_reads: HashMap<usize, HashSet<usize>> = HashMap::new();
            let mut child_links: HashMap<usize, Vec<usize>> = HashMap::new();
            let mut stack = vec![Work::Enter(start)];
            while let Some(item) = stack.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                match item {
                    Work::Enter(idx) => {
                        if cache.contains_key(&idx) || !in_progress.insert(idx) {
                            continue;
                        }
                        let Some(derive) = self.root.derives.get(idx) else {
                            in_progress.remove(&idx);
                            cache.insert(idx, HashSet::new());
                            continue;
                        };
                        let mut direct_states = HashSet::new();
                        let mut direct_derives = Vec::new();
                        let mut expr_work = vec![&derive.value];
                        while let Some(expr) = expr_work.pop() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            match &expr.kind {
                                ExprKind::Read(Read::State(s)) => {
                                    direct_states.insert(*s);
                                }
                                ExprKind::Read(Read::Derive(child)) => {
                                    direct_derives.push(*child);
                                }
                                _ => {
                                    expr.each_part(&mut |part| expr_work.push(part));
                                }
                            }
                        }
                        local_reads.insert(idx, direct_states);
                        stack.push(Work::Exit(idx));
                        for &child in self.meter.each(&direct_derives) {
                            if !cache.contains_key(&child) && !in_progress.contains(&child) {
                                stack.push(Work::Enter(child));
                            }
                        }
                        child_links.insert(idx, direct_derives);
                    }
                    Work::Exit(idx) => {
                        in_progress.remove(&idx);
                        let mut states = local_reads.remove(&idx).unwrap_or_default();
                        if let Some(children) = child_links.remove(&idx) {
                            for child in self.meter.each(children) {
                                if let Some(child_states) = cache.get(&child) {
                                    for &s in self.meter.each(child_states) {
                                        states.insert(s);
                                    }
                                }
                            }
                        }
                        cache.insert(idx, states);
                    }
                }
            }
        }

        fn collect_action_state_deps(
            &self,
            action_idx: usize,
            steps: &'p [Step],
            derive_reads: &mut HashMap<usize, HashSet<usize>>,
            let_deps: &mut HashMap<usize, HashSet<DepNode>>,
            deps: &mut HashMap<DepNode, HashSet<DepNode>>,
        ) {
            let mut stack = vec![steps];
            while let Some(slice) = stack.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                for step in self.meter.each(slice) {
                    match step {
                        Step::Let { local, value, .. } => {
                            let mut reads = HashSet::new();
                            self.collect_expr_dep_nodes(value, Some(action_idx), let_deps, derive_reads, &mut reads);
                            let_deps.insert(*local, reads);
                        }
                        Step::Assign { state, value, .. } => {
                            let mut reads = HashSet::new();
                            self.collect_expr_dep_nodes(value, Some(action_idx), let_deps, derive_reads, &mut reads);
                            if !reads.is_empty() {
                                deps.entry(DepNode::State(*state)).or_default().extend(reads);
                            }
                        }
                        Step::Action { action: callee, arguments, .. } => {
                            for (param_idx, arg_expr) in self.meter.each(arguments.iter().enumerate()) {
                                let mut reads = HashSet::new();
                                self.collect_expr_dep_nodes(arg_expr, Some(action_idx), let_deps, derive_reads, &mut reads);
                                if !reads.is_empty() {
                                    deps.entry(DepNode::ActionParam(*callee, param_idx)).or_default().extend(reads);
                                }
                            }
                        }
                        Step::If { then, otherwise, .. } => {
                            if let Some(otherwise) = otherwise {
                                stack.push(otherwise);
                            }
                            stack.push(then);
                        }
                        Step::Match { cases, .. } => {
                            for case in self.meter.each(cases.iter().rev()) {
                                stack.push(&case.steps);
                            }
                        }
                        Step::Prop { .. }
                        | Step::Request { .. }
                        | Step::SendInto { .. }
                        | Step::Clear { .. }
                        | Step::Send { .. }
                        | Step::Refresh { .. } | Step::Fire { .. } | Step::Haptic { .. } => {}
                    }
                }
            }
        }

        fn collect_expr_dep_nodes(
            &self,
            expr: &'p Expr,
            action_idx: Option<usize>,
            let_deps: &HashMap<usize, HashSet<DepNode>>,
            derive_reads: &mut HashMap<usize, HashSet<usize>>,
            out: &mut HashSet<DepNode>,
        ) {
            let mut work = vec![expr];
            let mut seen_matched: HashSet<usize> = HashSet::new();
            while let Some(current) = work.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                match &current.kind {
                    ExprKind::Read(Read::State(state)) => {
                        out.insert(DepNode::State(*state));
                    }
                    ExprKind::Read(Read::Parameter(param)) => {
                        if let Some(action) = action_idx {
                            out.insert(DepNode::ActionParam(action, *param));
                        }
                    }
                    ExprKind::Read(Read::Let(local)) => {
                        if let Some(reads) = let_deps.get(local) {
                            for &node in self.meter.each(reads) {
                                out.insert(node);
                            }
                        }
                    }
                    ExprKind::Read(Read::Matched(id)) => {
                        if seen_matched.insert(*id)
                            && let Some(subject) = self.program.matched_subject(*id)
                        {
                            work.push(subject);
                        }
                    }
                    ExprKind::Read(Read::Derive(idx)) => {
                        self.resolve_derive_states(*idx, derive_reads);
                        if let Some(states) = derive_reads.get(idx) {
                            for &s in self.meter.each(states) {
                                out.insert(DepNode::State(s));
                            }
                        }
                    }
                    _ => {
                        current.each_part(&mut |part| work.push(part));
                    }
                }
            }
        }

        fn slice_span(&self, span: Span) -> Option<String> {
            let start_line = usize::try_from(span.start.line.checked_sub(1)?).ok()?;
            let end_line = usize::try_from(span.end.line.checked_sub(1)?).ok()?;
            let start_base = *self.line_starts.get(start_line)?;
            let end_base = *self.line_starts.get(end_line)?;
            let start_col = usize::try_from(span.start.column.checked_sub(1)?).ok()?;
            let end_col = usize::try_from(span.end.column.checked_sub(1)?).ok()?;
            let start_byte = self.char_offset_from(start_base, start_col)?;
            let end_byte = self.char_offset_from(end_base, end_col)?;
            if end_byte < start_byte {
                return None;
            }
            self.meter.charge(end_byte.saturating_sub(start_byte));
            let sliced = self.root_text.get(start_byte..end_byte)?.trim();
            (!sliced.is_empty()).then(|| sliced.to_owned())
        }

        fn char_offset_from(&self, base: usize, char_col: usize) -> Option<usize> {
            let tail = self.root_text.get(base..)?;
            if char_col == 0 {
                return Some(base);
            }
            let mut count = 0usize;
            for (rel, ch) in tail.char_indices() {
                if !self.meter.charge(1) {
                    return None;
                }
                if count == char_col {
                    return Some(base.saturating_add(rel));
                }
                count = count.saturating_add(1);
                if count == char_col {
                    return Some(base.saturating_add(rel).saturating_add(ch.len_utf8()));
                }
            }
            (count == char_col).then_some(self.root_text.len())
        }

        fn goal_clause(&self, root_file: usize) -> Option<MapFlowClause> {
            let goal = self.program.goal.as_ref()?;
            let words = self
                .slice_span(goal.span)
                .map(|raw| raw.strip_prefix("goal").map(str::trim).unwrap_or(&raw).to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("\"{}\" within {}", goal.event, ms_duration_words(goal.within_ms)));
            Some(MapFlowClause {
                words,
                at: at(root_file, goal.span),
            })
        }

        fn wait_only_if_clause(&self, root_file: usize, expr: &'p Expr) -> Option<MapFlowClause> {
            if matches!(expr.kind, ExprKind::Boolean(true)) {
                return None;
            }
            let words = self
                .word_condition(expr, false)
                .map(|(text, _)| capitalize_first(&text))
                .or_else(|| self.slice_span(expr.span))?;
            Some(MapFlowClause {
                words,
                at: at(root_file, expr.span),
            })
        }

        fn guard_clause_id(&self, root_file: usize, expr: &'p Expr, negated: bool) -> Option<GuardClauseId> {
            let span_key = (
                expr.span.start.line,
                expr.span.start.column,
                expr.span.end.line,
                expr.span.end.column,
                negated,
            );
            if let Some(&(text_id, has_top_level_or, plain)) = self.interner.borrow().guard_span_ids.get(&span_key) {
                return Some(GuardClauseId {
                    text_id,
                    at: at(root_file, expr.span),
                    has_top_level_or,
                    plain,
                });
            }
            let (words, has_top_level_or, plain) = if let Some((plain_words, needs_or_group)) = self.word_condition(expr, negated) {
                (plain_words, needs_or_group, true)
            } else {
                let raw = self.slice_span(expr.span)?;
                let has_or = !negated && expr_has_top_level_or(expr);
                let words = if negated {
                    self.meter.charge(raw.len().saturating_add(6));
                    format!("not ({raw})")
                } else {
                    raw
                };
                (words, has_or, false)
            };
            let text_id = self.intern_text_resolved(words);
            self.interner
                .borrow_mut()
                .guard_span_ids
                .insert(span_key, (text_id, has_top_level_or, plain));
            Some(GuardClauseId {
                text_id,
                at: at(root_file, expr.span),
                has_top_level_or,
                plain,
            })
        }

        fn word_condition(&self, expr: &'p Expr, negated: bool) -> Option<(String, bool)> {
            let mut out = String::new();
            let kind = self.word_condition_into(expr, negated, &mut out)?;
            Some((out, kind == CondKind::Or))
        }

        fn word_condition_into(&self, expr: &'p Expr, negated: bool, out: &mut String) -> Option<CondKind> {
            if !self.meter.charge(1) {
                return None;
            }
            let expr = unwrap_transparent_expr(expr);
            match &expr.kind {
                ExprKind::Not(inner) => self.word_condition_into(inner, !negated, out),
                ExprKind::Given { value, equal } => {
                    let subject = self.word_subject(value)?;
                    let is_none = if negated { !*equal } else { *equal };
                    let before = out.len();
                    out.push_str(&subject);
                    out.push_str(if is_none { " is unset" } else { " is set" });
                    if !self.meter.charge(out.len().saturating_sub(before)) {
                        return None;
                    }
                    Some(CondKind::Atom)
                }
                ExprKind::Binary { operator: Operator::And, left, right } => {
                    if negated {
                        return None;
                    }
                    let left_start = out.len();
                    let l_kind = self.word_condition_into(left, false, out)?;
                    let sep = match l_kind {
                        CondKind::Or => {
                            out.insert_str(left_start, "either ");
                            ", and "
                        }
                        CondKind::AndTrailingOr => ", and ",
                        CondKind::Atom | CondKind::And => " and ",
                    };
                    let extra = if l_kind == CondKind::Or { 7 } else { 0 } + sep.len();
                    if !self.meter.charge(extra) {
                        return None;
                    }
                    out.push_str(sep);
                    let right_start = out.len();
                    let r_kind = self.word_condition_into(right, false, out)?;
                    if r_kind == CondKind::Or {
                        if !self.meter.charge(7) {
                            return None;
                        }
                        out.insert_str(right_start, "either ");
                        Some(CondKind::AndTrailingOr)
                    } else {
                        Some(CondKind::And)
                    }
                }
                ExprKind::Binary { operator: Operator::Or, left, right } => {
                    if let Some(collapsed) = self.word_same_subject_or(expr, negated) {
                        if !self.meter.charge(collapsed.len()) {
                            return None;
                        }
                        out.push_str(&collapsed);
                        return Some(CondKind::Atom);
                    }
                    if negated {
                        return None;
                    }
                    let l_kind = self.word_condition_into(left, false, out)?;
                    if matches!(l_kind, CondKind::And | CondKind::AndTrailingOr) {
                        return None;
                    }
                    if !self.meter.charge(4) {
                        return None;
                    }
                    out.push_str(" or ");
                    let r_kind = self.word_condition_into(right, false, out)?;
                    if matches!(r_kind, CondKind::And | CondKind::AndTrailingOr) {
                        return None;
                    }
                    Some(CondKind::Or)
                }
                ExprKind::Binary { operator, left, right }
                    if matches!(
                        operator,
                        Operator::Equal
                            | Operator::NotEqual
                            | Operator::Less
                            | Operator::AtMost
                            | Operator::Greater
                            | Operator::AtLeast
                    ) =>
                {
                    let op = if negated { invert_cmp(*operator) } else { *operator };
                    let l = unwrap_transparent_expr(left);
                    let r = unwrap_transparent_expr(right);
                    if matches!(op, Operator::Equal | Operator::NotEqual) {
                        if matches!(r.kind, ExprKind::None) {
                            let subject = self.word_subject(l)?;
                            let before = out.len();
                            out.push_str(&subject);
                            out.push_str(if op == Operator::Equal { " is unset" } else { " is set" });
                            if !self.meter.charge(out.len().saturating_sub(before)) {
                                return None;
                            }
                            return Some(CondKind::Atom);
                        }
                        if matches!(l.kind, ExprKind::None) {
                            let subject = self.word_subject(r)?;
                            let before = out.len();
                            out.push_str(&subject);
                            out.push_str(if op == Operator::Equal { " is unset" } else { " is set" });
                            if !self.meter.charge(out.len().saturating_sub(before)) {
                                return None;
                            }
                            return Some(CondKind::Atom);
                        }
                    }
                    let (subject, value, effective_op) = if let (Some(s), Some(v)) = (self.word_subject(l), self.word_value(r)) {
                        (s, v, op)
                    } else if let (Some(v), Some(s)) = (self.word_value(l), self.word_subject(r)) {
                        (s, v, flip_cmp(op))
                    } else {
                        return None;
                    };
                    let verb = match effective_op {
                        Operator::Equal => " is ",
                        Operator::NotEqual => " is not ",
                        Operator::Greater => " is over ",
                        Operator::AtLeast => " is at least ",
                        Operator::Less => " is under ",
                        Operator::AtMost => " is at most ",
                        _ => return None,
                    };
                    let before = out.len();
                    out.push_str(&subject);
                    out.push_str(verb);
                    out.push_str(&value);
                    if !self.meter.charge(out.len().saturating_sub(before)) {
                        return None;
                    }
                    Some(CondKind::Atom)
                }
                ExprKind::Read(Read::Asked(idx)) => {
                    if let Some((path, ext_name, first_text)) = self.asked_source_info(*idx)
                        && path == "nuxie/person"
                        && ext_name == "access"
                        && let Some(entitlement) = first_text
                        && is_plain_word_text(entitlement)
                    {
                        let name = humanize_ident(entitlement);
                        let before = out.len();
                        out.push_str(if negated { "no " } else { "has " });
                        out.push_str(&name);
                        out.push_str(" access");
                        if !self.meter.charge(out.len().saturating_sub(before)) {
                            return None;
                        }
                        return Some(CondKind::Atom);
                    }
                    let subject = self.word_subject(expr)?;
                    let before = out.len();
                    if negated {
                        out.push_str("not ");
                    }
                    out.push_str(&subject);
                    if !self.meter.charge(out.len().saturating_sub(before)) {
                        return None;
                    }
                    Some(CondKind::Atom)
                }
                ExprKind::Read(_) | ExprKind::Field { .. } => {
                    let subject = self.word_subject(expr)?;
                    let before = out.len();
                    if negated {
                        out.push_str("not ");
                    }
                    out.push_str(&subject);
                    if !self.meter.charge(out.len().saturating_sub(before)) {
                        return None;
                    }
                    Some(CondKind::Atom)
                }
                _ => None,
            }
        }

        fn word_same_subject_or(&self, expr: &'p Expr, negated: bool) -> Option<String> {
            let mut arms = Vec::new();
            collect_or_arms(expr, &mut arms, &self.meter);
            if arms.len() < 2 {
                return None;
            }
            let mut common_subject: Option<String> = None;
            let mut seen: HashSet<String> = HashSet::with_capacity(arms.len());
            let mut values: Vec<String> = Vec::with_capacity(arms.len());
            for arm in self.meter.each(&arms) {
                let arm = unwrap_transparent_expr(arm);
                let (subject, value) = match &arm.kind {
                    ExprKind::Given { value, equal: true } => (self.word_subject(value)?, "unset".to_owned()),
                    ExprKind::Binary { operator: Operator::Equal, left, right } => {
                        let l = unwrap_transparent_expr(left);
                        let r = unwrap_transparent_expr(right);
                        if let (Some(s), Some(v)) = (self.word_subject(l), self.word_value(r)) {
                            (s, v)
                        } else if let (Some(v), Some(s)) = (self.word_value(l), self.word_subject(r)) {
                            (s, v)
                        } else {
                            return None;
                        }
                    }
                    _ => return None,
                };
                if let Some(prev) = &common_subject {
                    if prev != &subject {
                        return None;
                    }
                } else {
                    common_subject = Some(subject);
                }
                if !self.meter.charge(value.len().max(1)) {
                    return None;
                }
                if seen.insert(value.clone()) {
                    values.push(value);
                }
            }
            let subject = common_subject?;
            let verb = if negated { "is not" } else { "is" };
            Some(format!("{subject} {verb} {}", values.join(" or ")))
        }

        fn asked_source_info(&self, idx: usize) -> Option<(&'p str, &'p str, Option<&'p str>)> {
            let decl = self.root.reads.get(idx)?;
            let ext = self.program.externs.get(decl.source.0)?;
            let path = self.program.files.get(ext.file.0)?.path.as_str();
            let first_text = decl.arguments.first().and_then(|arg| match &unwrap_transparent_expr(&arg.value).kind {
                ExprKind::Text(text) => Some(text.as_str()),
                _ => None,
            });
            Some((path, ext.name.text.as_str(), first_text))
        }

        fn word_subject(&self, expr: &'p Expr) -> Option<String> {
            if !self.meter.charge(1) {
                return None;
            }
            match &unwrap_transparent_expr(expr).kind {
                ExprKind::Read(Read::State(idx)) => self
                    .root
                    .states
                    .get(*idx)
                    .map(|s| humanize_ident(&s.name.text)),
                ExprKind::Read(Read::Derive(idx)) => self
                    .root
                    .derives
                    .get(*idx)
                    .map(|d| humanize_ident(&d.name.text)),
                ExprKind::Read(Read::Here) => Some("here".to_owned()),
                ExprKind::Read(Read::Resource(id)) => self
                    .program
                    .resources
                    .get(id.0)
                    .map(|r| humanize_ident(&r.name.text)),
                ExprKind::Read(Read::Fact(id)) => self
                    .program
                    .facts
                    .get(id.0)
                    .map(|f| humanize_ident(&f.name.text)),
                ExprKind::Read(Read::Asked(idx)) => {
                    if let Some((path, ext_name, first_text)) = self.asked_source_info(*idx) {
                        if (path, ext_name) == crate::library::CUSTOMER {
                            return Some("customer".to_owned());
                        }
                        if (path, ext_name) == crate::library::COUNT
                            && let Some(event) = first_text
                            && is_plain_word_text(event)
                        {
                            let within_arg = self
                                .root
                                .reads
                                .get(*idx)
                                .and_then(|decl| decl.arguments.get(1))
                                .map(|arg| unwrap_transparent_expr(&arg.value));
                            match within_arg.map(|expr| &expr.kind) {
                                None | Some(ExprKind::None) => {
                                    return Some(format!("{} count", humanize_ident(event)));
                                }
                                Some(ExprKind::Duration(d)) => {
                                    return Some(format!(
                                        "{} count in the last {}",
                                        humanize_ident(event),
                                        duration_words(*d),
                                    ));
                                }
                                Some(_) => {}
                            }
                        }
                    }
                    self.root
                        .reads
                        .get(*idx)
                        .map(|r| humanize_ident(&r.name.text))
                }
                ExprKind::Field { of, field: Field::Shape { shape, index } } => {
                    let base = self.word_subject(of)?;
                    let field_name = &self.program.shapes.get(shape.0)?.fields.get(*index)?.name.text;
                    Some(format!("{base} {}", humanize_ident(field_name)))
                }
                _ => None,
            }
        }

        fn word_value(&self, expr: &'p Expr) -> Option<String> {
            match &unwrap_transparent_expr(expr).kind {
                ExprKind::None => Some("unset".to_owned()),
                ExprKind::Boolean(b) => Some(if *b { "true".to_owned() } else { "false".to_owned() }),
                ExprKind::Number(n) => {
                    if !n.is_finite() {
                        return None;
                    }
                    if n.fract() == 0.0 && n.abs() < 1e15 {
                        Some(format!("{}", *n as i64))
                    } else {
                        Some(format!("{n}"))
                    }
                }
                ExprKind::Text(text) => {
                    if text.is_empty() {
                        Some("empty".to_owned())
                    } else if is_plain_literal_text(text) {
                        Some(text.clone())
                    } else {
                        None
                    }
                }
                ExprKind::Read(Read::Value { of, value }) => {
                    let member = self.program.members(*of).get(*value)?;
                    is_plain_literal_text(member).then(|| humanize_ident(member))
                }
                ExprKind::Duration(d) => Some(duration_words(*d)),
                _ => None,
            }
        }

        fn combine_start_guards(&self, navs: &[NavHit]) -> Option<MapFlowClause> {
            if navs.is_empty() || navs.iter().any(|nav| nav.guards.is_empty()) {
                return None;
            }
            let mut seen_seqs: HashSet<Vec<(u32, bool, bool)>> = HashSet::new();
            let mut seen_words: HashSet<String> = HashSet::new();
            let mut per_nav: Vec<(MapFlowClause, bool)> = Vec::new();
            for nav in self.meter.each(navs) {
                // `nav.guards` accumulate inner-to-outer; reverse to outer-to-inner.
                let mut seq: Vec<(u32, bool, bool)> = Vec::new();
                let mut seen_ids: HashSet<u32> = HashSet::new();
                let mut first_at: Option<Extent> = None;
                for &clause in self.meter.each(nav.guards.iter().rev()) {
                    if first_at.is_none() {
                        first_at = Some(clause.at);
                    }
                    if seen_ids.insert(clause.text_id) {
                        seq.push((clause.text_id, clause.has_top_level_or, clause.plain));
                    }
                }
                let Some(at_span) = first_at else {
                    continue;
                };
                self.meter.charge(seq.len().max(1));
                if !seen_seqs.insert(seq.clone()) {
                    continue;
                }
                let all_plain = seq.iter().all(|&(_, _, plain)| plain);
                let combined = if seq.len() == 1 {
                    seq.first().map(|&(id, _, _)| self.resolve_label(id)).unwrap_or_default()
                } else {
                    let mut pieces: Vec<String> = Vec::with_capacity(seq.len());
                    let last_idx = seq.len().saturating_sub(1);
                    for (idx, (id, has_top_level_or, _)) in self.meter.each(seq.into_iter().enumerate()) {
                        let text = self.resolve_label(id);
                        if has_top_level_or {
                            self.meter.charge(text.len().saturating_add(9));
                            if all_plain {
                                if idx < last_idx {
                                    pieces.push(format!("either {text},"));
                                } else {
                                    pieces.push(format!("either {text}"));
                                }
                            } else {
                                pieces.push(format!("({text})"));
                            }
                        } else {
                            pieces.push(text);
                        }
                    }
                    pieces.join(" and ")
                };
                self.meter.charge(combined.len());
                if seen_words.insert(combined.clone()) {
                    per_nav.push((MapFlowClause { words: combined, at: at_span }, all_plain));
                }
            }
            match per_nav.len() {
                0 => None,
                1 => {
                    let (mut clause, all_plain) = per_nav.into_iter().next()?;
                    if all_plain {
                        clause.words = capitalize_first(&clause.words);
                    }
                    Some(clause)
                }
                _ => {
                    let first_at = per_nav.first().map(|(c, _)| c.at)?;
                    let all_plain = per_nav.iter().all(|(_, plain)| *plain);
                    let raw_words = per_nav
                        .iter()
                        .map(|(c, _)| c.words.as_str())
                        .collect::<Vec<_>>()
                        .join(" or ");
                    let words = if all_plain {
                        capitalize_first(&raw_words)
                    } else {
                        raw_words
                    };
                    self.meter.charge(words.len());
                    Some(MapFlowClause { words, at: first_at })
                }
            }
        }

        fn find_wait_give_up(
            &self,
            root_file: usize,
            wait_task_idx: usize,
            button_writes: &[WriteState],
            wait_intermediate: &[WriteState],
            wait_final: &[WriteState],
        ) -> Option<MapFlowClause> {
            let mut scratch_triggered = HashSet::new();
            for (other_idx, other) in self.meter.each(self.root.tasks.iter().enumerate()) {
                if other_idx == wait_task_idx {
                    continue;
                }
                let Some(give_up_text) = give_up_schedule_words(other.schedule) else {
                    continue;
                };
                if self.task_empty_true.get(other_idx).copied().unwrap_or(true) {
                    continue;
                }
                let armed = wait_intermediate
                    .iter()
                    .chain(wait_final.iter())
                    .chain(button_writes.iter())
                    .any(|ws| {
                        self.meter.charge(1)
                            && !ws.states.is_empty()
                            && self.eval_when(other, &ws.states, ws.co_pairs.as_deref(), true).can_be_true()
                    });
                if !armed {
                    continue;
                }
                let task_at = at(root_file, other.span);
                let exits_only = if let Some(&cached) = self.wait_exits_only_cache.borrow().get(&other.action) {
                    cached
                } else {
                    let target = [RootTarget::Action {
                        action: other.action,
                        spans: vec![task_at],
                        args: Vec::new(),
                    }];
                    let other_outcome = self.trace_root_targets(&target, task_at, false, &mut scratch_triggered);
                    if self.meter.out() {
                        return None;
                    }
                    let result = !other_outcome.exits.is_empty() && other_outcome.navs.is_empty();
                    self.wait_exits_only_cache.borrow_mut().insert(other.action, result);
                    result
                };
                if exits_only {
                    return Some(MapFlowClause {
                        words: give_up_text,
                        at: task_at,
                    });
                }
            }
            None
        }

        fn unique_targets(&self, navs: &[NavHit], all_targets: &mut HashSet<ComponentId>) -> Vec<ComponentId> {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for nav in self.meter.each(navs) {
                if seen.insert(nav.to) {
                    all_targets.insert(nav.to);
                    out.push(nav.to);
                }
            }
            out
        }

        fn eval_root_arg(
            &self,
            expr: &'p Expr,
            snapshot: &StateMap,
            lets: &HashMap<usize, ArgVal>,
            params: &[ArgVal],
        ) -> ArgVal {
            let env = EvalEnv {
                snapshot,
                co_pairs: None,
                lets,
                params,
                allow_holdoffs: false,
                is_wait: false,
                derives_of: Some(self.root),
            };
            let mut derive_cache = HashMap::new();
            let val = self.eval_expr(expr, &env, &mut derive_cache).set;
            let nav = self.eval_nav_expr(expr, Some(self.root), Some(lets), params);
            let mutation_alias = self.mutation_alias_of(expr, lets);
            ArgVal {
                val,
                routes: nav.routes,
                router_changes: nav.router_changes,
                direct_nav_alias: nav.direct_nav_alias,
                mutation_alias,
            }
        }

        fn mutation_alias_of(&self, expr: &'p Expr, lets: &HashMap<usize, ArgVal>) -> Option<usize> {
            let inner = match &expr.kind {
                ExprKind::Unwrap(inner) => inner.as_ref(),
                _ => expr,
            };
            match &inner.kind {
                ExprKind::Read(Read::Mutation(m)) => Some(*m),
                ExprKind::Read(Read::Let(local)) => lets.get(local).and_then(|arg| arg.mutation_alias),
                ExprKind::Read(Read::Matched(id)) => self.program.matched_subject(*id).and_then(|subj| match &subj.kind {
                    ExprKind::Read(Read::Mutation(m)) => Some(*m),
                    _ => None,
                }),
                _ => None,
            }
        }

        fn eval_component_arg(
            &self,
            comp: &'p ComponentDecl,
            expr: &'p Expr,
            lets: &HashMap<usize, ArgVal>,
            params: &[ArgVal],
        ) -> ArgVal {
            let empty_states = HashMap::new();
            let env = EvalEnv {
                snapshot: &empty_states,
                co_pairs: None,
                lets,
                params,
                allow_holdoffs: false,
                is_wait: false,
                derives_of: Some(comp),
            };
            let mut derive_cache = HashMap::new();
            let val = self.eval_expr(expr, &env, &mut derive_cache).set;
            let nav = self.eval_nav_expr(expr, Some(comp), Some(lets), params);
            ArgVal {
                val,
                routes: nav.routes,
                router_changes: nav.router_changes,
                direct_nav_alias: nav.direct_nav_alias,
                mutation_alias: None,
            }
        }

        fn root_route_env(&self, root_file: usize, fills: &'p [Fill]) -> HashMap<usize, Vec<RootTarget>> {
            let empty_states = HashMap::new();
            let empty_lets = HashMap::new();
            let mut env: HashMap<usize, Vec<RootTarget>> = HashMap::new();
            for (prop, fill) in self.meter.each(fills.iter().enumerate()) {
                match fill {
                    Fill::Action { span, action, leading } => {
                        let mut args = Vec::new();
                        for expr in self.meter.each(leading) {
                            args.push(self.eval_root_arg(expr, &empty_states, &empty_lets, &[]));
                        }
                        env.insert(
                            prop,
                            vec![RootTarget::Action { action: *action, spans: vec![at(root_file, *span)], args }],
                        );
                    }
                    Fill::Request { span, request: Request::Exit } => {
                        env.insert(prop, vec![RootTarget::Exit { spans: vec![at(root_file, *span)] }]);
                    }
                    Fill::Value(_) | Fill::Prop { .. } => {}
                }
            }
            env
        }

        fn child_use_env(
            &self,
            caller: &'p ComponentDecl,
            caller_env: &HashMap<usize, Vec<RootTarget>>,
            fills: &'p [Fill],
        ) -> HashMap<usize, Vec<RootTarget>> {
            let caller_file = caller.file.0;
            let empty_lets = HashMap::new();
            let mut env: HashMap<usize, Vec<RootTarget>> = HashMap::new();
            for (prop, fill) in self.meter.each(fills.iter().enumerate()) {
                let mut resolved = Vec::new();
                match fill {
                    Fill::Prop { span, prop: parent_prop, leading } => {
                        let mut extra = Vec::new();
                        for expr in self.meter.each(leading) {
                            extra.push(self.eval_component_arg(caller, expr, &empty_lets, &[]));
                        }
                        if let Some(targets) = caller_env.get(parent_prop) {
                            for target in self.meter.each(targets) {
                                resolved.push(self.extend_target(target, at(caller_file, *span), &extra));
                            }
                        }
                    }
                    Fill::Action { span, action, leading } => {
                        let mut call_args = Vec::new();
                        for expr in self.meter.each(leading) {
                            call_args.push(self.eval_component_arg(caller, expr, &empty_lets, &[]));
                        }
                        let mut seen_calls = HashSet::new();
                        let targets = self.resolve_component_action(caller, *action, &call_args, caller_env, &mut seen_calls);
                        for target in self.meter.each(&targets) {
                            resolved.push(self.extend_target(target, at(caller_file, *span), &[]));
                        }
                    }
                    Fill::Request { span, request: Request::Exit } => {
                        resolved.push(RootTarget::Exit { spans: vec![at(caller_file, *span)] });
                    }
                    Fill::Value(_) => {}
                }
                if !resolved.is_empty() {
                    env.insert(prop, resolved);
                }
            }
            env
        }

        fn extend_target(&self, target: &RootTarget, first: Extent, extra_args: &[ArgVal]) -> RootTarget {
            let mut spans = vec![first];
            let tail = match target {
                RootTarget::Action { spans, .. } | RootTarget::Exit { spans } => spans,
            };
            for &s in self.meter.each(tail) {
                self.meter.charge(spans.len());
                if !spans.contains(&s) {
                    spans.push(s);
                }
            }
            match target {
                RootTarget::Action { action, args, .. } => {
                    self.meter.charge(args.len().saturating_add(extra_args.len()));
                    let mut combined = args.clone();
                    combined.extend(extra_args.iter().cloned());
                    RootTarget::Action { action: *action, spans, args: combined }
                }
                RootTarget::Exit { .. } => RootTarget::Exit { spans },
            }
        }

        fn charge_arg_keys(&self, params: &[ArgVal]) -> Vec<ArgKey> {
            let mut keys = Vec::new();
            for param in self.meter.each(params) {
                self.meter.charge(
                    param
                        .val
                        .vals
                        .len()
                        .saturating_add(param.routes.len())
                        .saturating_add(param.router_changes.len())
                        .saturating_add(1),
                );
                keys.push(param.key());
            }
            keys
        }

        fn resolve_component_action(
            &self,
            comp: &'p ComponentDecl,
            action_idx: usize,
            params: &[ArgVal],
            prop_env: &HashMap<usize, Vec<RootTarget>>,
            seen_calls: &mut HashSet<(usize, Vec<ArgKey>)>,
        ) -> Vec<RootTarget> {
            let param_keys = self.charge_arg_keys(params);
            if !self.meter.charge(1) || !seen_calls.insert((action_idx, param_keys)) {
                return Vec::new();
            }
            let Some(action) = comp.actions.get(action_idx) else {
                return Vec::new();
            };
            let action_at = at(comp.file.0, action.span);
            let mut lets = HashMap::new();
            let mut raw = Vec::new();
            self.collect_component_step_targets(comp, &action.steps, params, &mut lets, prop_env, seen_calls, &mut raw);
            let mut out = Vec::new();
            for target in self.meter.each(&raw) {
                out.push(self.extend_target(target, action_at, &[]));
            }
            out
        }

        #[allow(clippy::too_many_arguments)]
        fn collect_component_step_targets(
            &self,
            comp: &'p ComponentDecl,
            steps: &'p [Step],
            params: &[ArgVal],
            lets: &mut HashMap<usize, ArgVal>,
            prop_env: &HashMap<usize, Vec<RootTarget>>,
            seen_calls: &mut HashSet<(usize, Vec<ArgKey>)>,
            out: &mut Vec<RootTarget>,
        ) {
            if !self.meter.charge(1) {
                return;
            }
            for step in self.meter.each(steps) {
                match step {
                    Step::Let { local, value, .. } => {
                        let evaluated = self.eval_component_arg(comp, value, lets, params);
                        lets.insert(*local, evaluated);
                    }
                    Step::Prop { span, prop, arguments } => {
                        let mut extra = Vec::new();
                        for expr in self.meter.each(arguments) {
                            extra.push(self.eval_component_arg(comp, expr, lets, params));
                        }
                        if let Some(targets) = prop_env.get(prop) {
                            for target in self.meter.each(targets) {
                                out.push(self.extend_target(target, at(comp.file.0, *span), &extra));
                            }
                        }
                    }
                    Step::Action { action, arguments, .. } => {
                        let mut call_args = Vec::new();
                        for expr in self.meter.each(arguments) {
                            call_args.push(self.eval_component_arg(comp, expr, lets, params));
                        }
                        let nested = self.resolve_component_action(comp, *action, &call_args, prop_env, seen_calls);
                        for target in self.meter.each(nested) {
                            out.push(target);
                        }
                    }
                    Step::If { then, otherwise, .. } => {
                        self.collect_component_step_targets(comp, then, params, lets, prop_env, seen_calls, out);
                        if let Some(otherwise) = otherwise {
                            self.collect_component_step_targets(comp, otherwise, params, lets, prop_env, seen_calls, out);
                        }
                    }
                    Step::Match { cases, .. } => {
                        for case in self.meter.each(cases) {
                            self.collect_component_step_targets(comp, &case.steps, params, lets, prop_env, seen_calls, out);
                        }
                    }
                    Step::Assign { .. }
                    | Step::Request { .. }
                    | Step::SendInto { .. }
                    | Step::Clear { .. }
                    | Step::Send { .. }
                    | Step::Refresh { .. } | Step::Fire { .. } | Step::Haptic { .. } => {}
                }
            }
        }

        fn resolve_press(
            &self,
            comp: &'p ComponentDecl,
            press: &'p Press,
            prop_env: &HashMap<usize, Vec<RootTarget>>,
        ) -> (Extent, Vec<RootTarget>) {
            let empty_lets = HashMap::new();
            match press {
                Press::Prop { span, prop, arguments } => {
                    let press_at = at(comp.file.0, *span);
                    let mut extra = Vec::new();
                    for expr in self.meter.each(arguments) {
                        extra.push(self.eval_component_arg(comp, expr, &empty_lets, &[]));
                    }
                    let mut targets = Vec::new();
                    if let Some(bound) = prop_env.get(prop) {
                        for target in self.meter.each(bound) {
                            targets.push(self.extend_target(target, press_at, &extra));
                        }
                    }
                    (press_at, targets)
                }
                Press::Action { span, action, arguments } => {
                    let press_at = at(comp.file.0, *span);
                    let mut call_args = Vec::new();
                    for expr in self.meter.each(arguments) {
                        call_args.push(self.eval_component_arg(comp, expr, &empty_lets, &[]));
                    }
                    let mut seen_calls = HashSet::new();
                    let targets = self.resolve_component_action(comp, *action, &call_args, prop_env, &mut seen_calls);
                    (press_at, targets)
                }
            }
        }

        fn collect_component_buttons(
            &self,
            board: ComponentId,
            comp_idx: usize,
            prop_env: &HashMap<usize, Vec<RootTarget>>,
            seen_components: &mut Vec<usize>,
            out: &mut Vec<ButtonWork>,
        ) {
            if !self.meter.charge(1) {
                return;
            }
            let Some(comp) = self.program.components.get(comp_idx) else {
                return;
            };
            let Some(&comp_id) = self.rows.get(&comp_idx) else {
                return;
            };
            let mut element_index: u32 = 0;
            self.walk_view_buttons(board, comp, comp_id, &comp.view, prop_env, seen_components, &mut element_index, out);
        }

        #[allow(clippy::too_many_arguments)]
        fn walk_view_buttons(
            &self,
            board: ComponentId,
            comp: &'p ComponentDecl,
            comp_id: ComponentId,
            nodes: &'p [ViewNode],
            prop_env: &HashMap<usize, Vec<RootTarget>>,
            seen_components: &mut Vec<usize>,
            element_index: &mut u32,
            out: &mut Vec<ButtonWork>,
        ) {
            if !self.meter.charge(1) {
                return;
            }
            for node in self.meter.each(nodes) {
                match node {
                    ViewNode::Element(element) => {
                        if !element.run {
                            let idx = *element_index;
                            *element_index = element_index.saturating_add(1);
                            let key = ElementKey { component: comp_id, element: idx };
                            if let Some(press) = &element.press {
                                let (press_at, targets) = self.resolve_press(comp, press, prop_env);
                                if !targets.is_empty() {
                                    out.push(ButtonWork { board, from: key, press_at, targets });
                                }
                            }
                            if element.paragraph() {
                                for child in self.meter.each(&element.children) {
                                    if let ViewNode::Element(run) = child
                                        && let Some(press) = &run.press
                                    {
                                        let (press_at, targets) = self.resolve_press(comp, press, prop_env);
                                        if !targets.is_empty() {
                                            out.push(ButtonWork { board, from: key, press_at, targets });
                                        }
                                    }
                                }
                            } else {
                                self.walk_view_buttons(
                                    board,
                                    comp,
                                    comp_id,
                                    &element.children,
                                    prop_env,
                                    seen_components,
                                    element_index,
                                    out,
                                );
                            }
                        }
                    }
                    ViewNode::Use(used) => {
                        self.meter.charge(seen_components.len());
                        if !seen_components.contains(&used.component.0) {
                            let child_env = self.child_use_env(comp, prop_env, &used.fills);
                            seen_components.push(used.component.0);
                            self.collect_component_buttons(board, used.component.0, &child_env, seen_components, out);
                            seen_components.pop();
                        }
                        if let Some((slot_comp, slot_fills)) = &used.slot_fill
                            && !seen_components.contains(&slot_comp.0)
                        {
                            let slot_env = self.child_use_env(comp, prop_env, slot_fills);
                            seen_components.push(slot_comp.0);
                            self.collect_component_buttons(board, slot_comp.0, &slot_env, seen_components, out);
                            seen_components.pop();
                        }
                        if !used.children.is_empty() {
                            self.walk_view_buttons(board, comp, comp_id, &used.children, prop_env, seen_components, element_index, out);
                        }
                    }
                    ViewNode::For(rows) => {
                        self.meter.charge(seen_components.len());
                        if !seen_components.contains(&rows.row.component.0) {
                            let child_env = self.child_use_env(comp, prop_env, &rows.row.fills);
                            seen_components.push(rows.row.component.0);
                            self.collect_component_buttons(board, rows.row.component.0, &child_env, seen_components, out);
                            seen_components.pop();
                        }
                        if let Some((slot_comp, slot_fills)) = &rows.row.slot_fill
                            && !seen_components.contains(&slot_comp.0)
                        {
                            let slot_env = self.child_use_env(comp, prop_env, slot_fills);
                            seen_components.push(slot_comp.0);
                            self.collect_component_buttons(board, slot_comp.0, &slot_env, seen_components, out);
                            seen_components.pop();
                        }
                        if !rows.row.children.is_empty() {
                            self.walk_view_buttons(board, comp, comp_id, &rows.row.children, prop_env, seen_components, element_index, out);
                        }
                    }
                    ViewNode::If { then, otherwise, .. } => {
                        self.walk_view_buttons(
                            board,
                            comp,
                            comp_id,
                            std::slice::from_ref(then.as_ref()),
                            prop_env,
                            seen_components,
                            element_index,
                            out,
                        );
                        if let Some(otherwise) = otherwise {
                            self.walk_view_buttons(
                                board,
                                comp,
                                comp_id,
                                std::slice::from_ref(otherwise.as_ref()),
                                prop_env,
                                seen_components,
                                element_index,
                                out,
                            );
                        }
                    }
                    ViewNode::Match { cases, .. } => {
                        for case in self.meter.each(cases) {
                            self.walk_view_buttons(
                                board,
                                comp,
                                comp_id,
                                std::slice::from_ref(case.shows.as_ref()),
                                prop_env,
                                seen_components,
                                element_index,
                                out,
                            );
                        }
                    }
                    ViewNode::Children { .. } => {}
                }
            }
        }

        fn trace_root_targets(
            &self,
            targets: &[RootTarget],
            first_at: Extent,
            capture_guard: bool,
            triggered_change_tasks: &mut HashSet<usize>,
        ) -> ActionOutcome {
            let mut outcome = ActionOutcome {
                capture_guard,
                ..ActionOutcome::default()
            };
            let mut visited_then_actions: HashSet<(usize, usize, ExternId)> = HashSet::new();
            let mut pending_then_queue: Vec<(usize, usize, ExternId, Vec<Extent>)> = Vec::new();
            let empty_snapshot: StateMap = HashMap::new();

            for target in self.meter.each(targets) {
                match target {
                    RootTarget::Exit { spans } => {
                        let exit_at = spans.last().copied().unwrap_or(first_at);
                        outcome.exits.push(exit_at);
                    }
                    RootTarget::Action { action, spans, args } => {
                        let mut chain_spans = vec![first_at];
                        for &s in self.meter.each(spans) {
                            self.push_unique_span(&mut chain_spans, s);
                        }
                        let committed = self.run_root_transaction(
                            *action,
                            &empty_snapshot,
                            None,
                            args,
                            &chain_spans,
                            &HashSet::new(),
                            &WalkCtx::sync(),
                            &mut outcome,
                            &mut visited_then_actions,
                            &mut pending_then_queue,
                        );
                        for branch in self.meter.each(&committed) {
                            if !branch.committed.is_empty() {
                                outcome.intermediate_writes.push(WriteState {
                                    states: branch.committed.clone(),
                                    spans: branch.spans.clone(),
                                    co_pairs: branch.co_pairs.clone(),
                                });
                            }
                        }
                        self.settle_immediate_tasks(
                            committed,
                            false,
                            &mut outcome,
                            triggered_change_tasks,
                            &mut visited_then_actions,
                            &mut pending_then_queue,
                        );
                    }
                }
            }

            // Expand async mutation `then` continuations (each `(mutation, then, send_ext)` visited once).
            let mut cursor = 0usize;
            while cursor < pending_then_queue.len() {
                if !self.meter.charge(1) {
                    break;
                }
                let Some((mutation_idx, then_action, send_ext, then_spans)) = pending_then_queue.get(cursor).cloned() else {
                    break;
                };
                cursor = cursor.saturating_add(1);
                let committed = self.run_root_transaction(
                    then_action,
                    &empty_snapshot,
                    None,
                    &[],
                    &then_spans,
                    &HashSet::new(),
                    &WalkCtx::async_for(mutation_idx, send_ext),
                    &mut outcome,
                    &mut visited_then_actions,
                    &mut pending_then_queue,
                );
                for branch in self.meter.each(&committed) {
                    if !branch.committed.is_empty() {
                        outcome.intermediate_writes.push(WriteState {
                            states: branch.committed.clone(),
                            spans: branch.spans.clone(),
                            co_pairs: branch.co_pairs.clone(),
                        });
                    }
                }
                self.settle_immediate_tasks(
                    committed,
                    true,
                    &mut outcome,
                    triggered_change_tasks,
                    &mut visited_then_actions,
                    &mut pending_then_queue,
                );
            }

            outcome
        }

        /// Runs one root action transaction against a read-only `snapshot`,
        /// commits its non-exiting pending writes onto `snapshot`, enqueues
        /// async `send` continuations from non-exiting branches, and returns
        /// the surviving committed branches.
        #[allow(clippy::too_many_arguments)]
        fn run_root_transaction(
            &self,
            action_idx: usize,
            snapshot: &StateMap,
            snapshot_co: Option<&CoPairs>,
            params: &[ArgVal],
            base_spans: &[Extent],
            fired_tasks: &HashSet<usize>,
            ctx: &WalkCtx,
            outcome: &mut ActionOutcome,
            visited_then_actions: &mut HashSet<(usize, usize, ExternId)>,
            pending_then_queue: &mut Vec<(usize, usize, ExternId, Vec<Extent>)>,
        ) -> Vec<CommittedBranch> {
            let mut seen_actions: HashSet<usize> = HashSet::new();
            let mut action_cache: HashMap<ActionCacheKey, ActionSummary> = HashMap::new();
            let deltas = self.walk_root_action_summary(
                action_idx,
                snapshot,
                snapshot_co,
                params,
                base_spans,
                ctx,
                &mut seen_actions,
                &mut action_cache,
                outcome,
            );
            let mut out = Vec::new();
            for delta in self.meter.each(deltas) {
                if delta.exited {
                    continue;
                }
                if (delta.outcome_label == OutcomeLabel::Ambiguous || delta.status_guard.overflow)
                    && let Some(m) = delta.active_mutation
                {
                    outcome.ambiguous_mutations.insert(m);
                }
                for (mutation_idx, then_action, send_ext, send_at) in self.meter.each(delta.sends) {
                    if visited_then_actions.insert((mutation_idx, then_action, send_ext)) {
                        let mut then_spans = delta.spans.clone();
                        self.push_unique_span(&mut then_spans, send_at);
                        pending_then_queue.push((mutation_idx, then_action, send_ext, then_spans));
                    } else {
                        outcome.duplicate_then = true;
                    }
                }
                let (committed, co_pairs) = self.commit_writes(snapshot, snapshot_co, &delta.pending, delta.co_pairs.as_deref());
                if !committed.is_empty() {
                    out.push(CommittedBranch {
                        committed,
                        spans: delta.spans,
                        fired_tasks: fired_tasks.clone(),
                        skipped_tasks: HashSet::new(),
                        co_pairs,
                        active_mutation: delta.active_mutation,
                        active_send_ext: delta.active_send_ext,
                        outcome_label: delta.outcome_label,
                        pending_guards: delta.pending_guards,
                    });
                }
            }
            out
        }

        /// Settles immediate `Schedule::Change` tasks wave by wave, compacting
        /// the ENTIRE frontier at the end of every wave so branching over many
        /// uncertain tasks stays bounded, rescanning tasks in declaration order
        /// after EVERY commit (matching runtime `tasks::pass`), and dropping
        /// branches whose immediate task exits so cancelled waits never emit.
        fn settle_immediate_tasks(
            &self,
            initial: Vec<CommittedBranch>,
            from_async: bool,
            outcome: &mut ActionOutcome,
            triggered_change_tasks: &mut HashSet<usize>,
            visited_then_actions: &mut HashSet<(usize, usize, ExternId)>,
            pending_then_queue: &mut Vec<(usize, usize, ExternId, Vec<Extent>)>,
        ) {
            let root_file = self.root.file.0;
            let mut frontier = self.compact_committed_branches(initial);
            let mut settled: Vec<CommittedBranch> = Vec::new();
            let max_waves = self.root.tasks.len().saturating_mul(2).saturating_add(16);
            let mut wave = 0usize;

            while !frontier.is_empty() && wave < max_waves {
                if !self.meter.charge(1) {
                    break;
                }
                wave = wave.saturating_add(1);
                let mut next_frontier: Vec<CommittedBranch> = Vec::new();

                for branch in self.meter.each(frontier) {
                    // Scan tasks in declaration order for the FIRST eligible `Change`
                    // task on the current committed state.
                    let mut first_match: Option<(usize, usize, Extent, bool)> = None;
                    for (task_idx, task) in self.meter.each(self.root.tasks.iter().enumerate()) {
                        if task.schedule != Schedule::Change
                            || branch.fired_tasks.contains(&task_idx)
                            || branch.skipped_tasks.contains(&task_idx)
                        {
                            continue;
                        }
                        if self.task_empty_true.get(task_idx).copied().unwrap_or(true) {
                            continue;
                        }
                        let when_val = self.eval_when(task, &branch.committed, branch.co_pairs.as_deref(), false);
                        if when_val.can_be_true() {
                            first_match = Some((task_idx, task.action, at(root_file, task.span), when_val.is_definitely_true()));
                            break;
                        }
                    }

                    let Some((task_idx, task_action, task_at, definitely_true)) = first_match else {
                        if !branch.committed.is_empty() {
                            settled.push(branch);
                        }
                        continue;
                    };

                    triggered_change_tasks.insert(task_idx);

                    // Branch where `task_idx` fires and commits, then rescans all tasks from 0.
                    let mut next_spans = branch.spans.clone();
                    self.push_unique_span(&mut next_spans, task_at);
                    let mut next_fired = branch.fired_tasks.clone();
                    next_fired.insert(task_idx);
                    let mut seen_actions = HashSet::new();
                    let mut action_cache = HashMap::new();
                    let task_ctx = WalkCtx {
                        from_async,
                        active_mutation: branch.active_mutation,
                        active_send_ext: branch.active_send_ext,
                        outcome_label: branch.outcome_label,
                    };
                    let nav_idx_before = outcome.navs.len();
                    let deltas = self.walk_root_action_summary(
                        task_action,
                        &branch.committed,
                        branch.co_pairs.as_deref(),
                        &[],
                        &next_spans,
                        &task_ctx,
                        &mut seen_actions,
                        &mut action_cache,
                        outcome,
                    );
                    if outcome.capture_guard && !branch.pending_guards.is_empty()
                        && let Some(new_navs) = outcome.navs.get_mut(nav_idx_before..)
                    {
                        for nav in self.meter.each(new_navs) {
                            for &clause in self.meter.each(&branch.pending_guards) {
                                nav.guards.push(clause);
                            }
                        }
                    }
                    let mut recorded_exit = false;
                    for delta in self.meter.each(deltas) {
                        if delta.exited {
                            if !recorded_exit && !branch.fired_tasks.is_empty() && !branch.committed.is_empty() {
                                recorded_exit = true;
                                self.record_unsettled_states(
                                    &mut outcome.unsettled_states,
                                    &mut outcome.unsettled_co_pairs,
                                    &branch.committed,
                                    branch.co_pairs.as_deref(),
                                );
                            }
                            continue;
                        }
                        for (mutation_idx, then_action, send_ext, send_at) in self.meter.each(delta.sends) {
                            if visited_then_actions.insert((mutation_idx, then_action, send_ext)) {
                                let mut then_spans = delta.spans.clone();
                                self.push_unique_span(&mut then_spans, send_at);
                                pending_then_queue.push((mutation_idx, then_action, send_ext, then_spans));
                            } else {
                                outcome.duplicate_then = true;
                            }
                        }
                        let (next_committed, next_co) = self.commit_writes(
                            &branch.committed,
                            branch.co_pairs.as_deref(),
                            &delta.pending,
                            delta.co_pairs.as_deref(),
                        );
                        let mut next_guards = delta.pending_guards;
                        for &clause in self.meter.each(&branch.pending_guards) {
                            self.meter.charge(next_guards.len());
                            if !next_guards.iter().any(|existing| existing.text_id == clause.text_id) {
                                next_guards.push(clause);
                            }
                        }
                        let next_outcome = match delta.outcome_label {
                            OutcomeLabel::Unset => branch.outcome_label,
                            other => other,
                        };
                        next_frontier.push(CommittedBranch {
                            committed: next_committed,
                            spans: delta.spans,
                            fired_tasks: next_fired.clone(),
                            skipped_tasks: HashSet::new(),
                            co_pairs: next_co,
                            active_mutation: delta.active_mutation.or(branch.active_mutation),
                            active_send_ext: delta.active_send_ext.or(branch.active_send_ext),
                            outcome_label: next_outcome,
                            pending_guards: next_guards,
                        });
                    }

                    // If `when` was uncertain (not definitely true), also explore skipping it.
                    if !definitely_true {
                        let mut skipped = branch.skipped_tasks.clone();
                        skipped.insert(task_idx);
                        next_frontier.push(CommittedBranch {
                            committed: branch.committed,
                            spans: branch.spans,
                            fired_tasks: branch.fired_tasks,
                            skipped_tasks: skipped,
                            co_pairs: branch.co_pairs,
                            active_mutation: branch.active_mutation,
                            active_send_ext: branch.active_send_ext,
                            outcome_label: branch.outcome_label,
                            pending_guards: branch.pending_guards,
                        });
                    }
                }

                frontier = self.compact_committed_branches(next_frontier);
            }

            // Branches remaining in `frontier` when `max_waves` or the meter is
            // exhausted have unresolved immediate `Change` tasks (which may
            // exit and cancel waits), so do NOT emit `non_exiting_writes` for
            // them — only union their written slots into `unsettled_states`
            // (bounded to O(|states|) total memory) so button wait ownership
            // is preserved and standalone starts never reclaim those waits.
            for branch in self.meter.each(frontier) {
                if !branch.committed.is_empty() {
                    self.record_unsettled_states(
                        &mut outcome.unsettled_states,
                        &mut outcome.unsettled_co_pairs,
                        &branch.committed,
                        branch.co_pairs.as_deref(),
                    );
                }
            }
            for branch in self.meter.each(self.compact_committed_branches(settled)) {
                if !branch.committed.is_empty() {
                    outcome.non_exiting_writes.push(WriteState {
                        states: branch.committed,
                        spans: branch.spans,
                        co_pairs: branch.co_pairs,
                    });
                }
            }
        }

        fn record_unsettled_states(
            &self,
            out: &mut StateMap,
            out_co: &mut CoPairs,
            states: &StateMap,
            existing_co: Option<&CoPairs>,
        ) {
            self.add_map_co_pairs(states, existing_co, out_co);
            if !out.is_empty() && !out_co.overflow {
                let any = ValSet { vals: Vec::new(), overflow: true };
                for (&old_slot, old_val) in self.meter.each(out.iter()) {
                    if out_co.overflow {
                        break;
                    }
                    if states.get(&old_slot).is_none_or(ValSet::is_unknown) {
                        for (&new_slot, new_val) in self.meter.each(states) {
                            if out_co.overflow {
                                break;
                            }
                            if old_slot != new_slot && !new_val.is_unknown() {
                                self.add_cross_atoms(old_slot, &any, new_slot, new_val, out_co);
                            }
                        }
                    }
                    if !old_val.is_unknown() {
                        for (&new_slot, new_val) in self.meter.each(states) {
                            if out_co.overflow {
                                break;
                            }
                            if old_slot != new_slot && !new_val.is_unknown() && !out.contains_key(&new_slot) {
                                self.add_cross_atoms(old_slot, old_val, new_slot, &any, out_co);
                            }
                        }
                    }
                }
            }
            for (&slot, val) in self.meter.each(states) {
                if !val.is_unknown() {
                    out.entry(slot).or_default().union_with(val);
                }
            }
        }

        fn charge_state_map_eq(&self, a: &StateMap, b: &StateMap) -> bool {
            self.meter.charge(a.len().min(b.len()).saturating_add(1))
        }

        fn commit_writes(
            &self,
            snapshot: &StateMap,
            snapshot_co: Option<&CoPairs>,
            pending: &StateMap,
            pending_co: Option<&CoPairs>,
        ) -> (StateMap, Option<Rc<CoPairs>>) {
            self.meter.charge(snapshot.len().saturating_add(pending.len()));
            let mut committed = snapshot.clone();
            for (&state, val) in self.meter.each(pending) {
                if val.is_unknown() {
                    committed.remove(&state);
                } else {
                    committed.insert(state, val.clone());
                }
            }
            let co_pairs = self.merge_co_pairs_for_override(snapshot, snapshot_co, pending, pending_co, &committed);
            (committed, co_pairs)
        }

        fn merge_co_pairs_for_override(
            &self,
            base_map: &StateMap,
            base_co: Option<&CoPairs>,
            overlay_map: &StateMap,
            overlay_co: Option<&CoPairs>,
            combined: &StateMap,
        ) -> Option<Rc<CoPairs>> {
            if base_co.is_none() && overlay_co.is_none() {
                return None;
            }
            let mut pairs = CoPairs::default();
            // Keep existing base pairs whose slots were not overwritten by overlay.
            if let Some(base) = base_co {
                if base.overflow {
                    pairs.overflow = true;
                } else {
                    self.meter.charge(base.pairs.len());
                    for &pair in self.meter.each(&base.pairs) {
                        if !overlay_map.contains_key(&pair.0.0) && !overlay_map.contains_key(&pair.1.0) {
                            pairs.insert(pair);
                            if pairs.overflow {
                                break;
                            }
                        }
                    }
                }
            } else {
                // Base was exact: all non-overwritten base slots co-occurred together.
                let kept_base: Vec<(usize, &ValSet)> = base_map
                    .iter()
                    .filter(|(s, _)| !overlay_map.contains_key(s))
                    .map(|(&s, v)| (s, v))
                    .collect();
                self.add_state_slice_pairs(&kept_base, &mut pairs);
            }
            // Keep overlay pairs directly if overlay was collapsed, else all overlay slots co-occurred.
            if !pairs.overflow {
                if let Some(ov) = overlay_co {
                    if ov.overflow {
                        pairs.overflow = true;
                    } else {
                        self.meter.charge(ov.pairs.len());
                        for &pair in self.meter.each(&ov.pairs) {
                            pairs.insert(pair);
                            if pairs.overflow {
                                break;
                            }
                        }
                    }
                } else {
                    let ov_entries: Vec<(usize, &ValSet)> = overlay_map
                        .iter()
                        .filter(|(_, v)| !v.is_unknown())
                        .map(|(&s, v)| (s, v))
                        .collect();
                    self.add_state_slice_pairs(&ov_entries, &mut pairs);
                }
            }
            // Cross-pairs between surviving base slots and overlay slots.
            if !pairs.overflow {
                for (&s1, v1) in self.meter.each(combined) {
                    if pairs.overflow {
                        break;
                    }
                    if overlay_map.contains_key(&s1) {
                        continue;
                    }
                    for (&s2, v2) in self.meter.each(overlay_map) {
                        if pairs.overflow {
                            break;
                        }
                        if v2.is_unknown() || s1 == s2 {
                            continue;
                        }
                        self.add_cross_atoms(s1, v1, s2, v2, &mut pairs);
                    }
                }
            }
            Some(Rc::new(pairs))
        }

        fn atoms_of(val: &ValSet) -> Vec<ValAtom> {
            let mut out: Vec<ValAtom> = val.vals.iter().map(|v| v.atom()).collect();
            if val.overflow {
                out.push(ValAtom::Any);
            }
            out
        }

        fn add_cross_atoms(&self, s1: usize, v1: &ValSet, s2: usize, v2: &ValSet, pairs: &mut CoPairs) {
            if pairs.overflow {
                return;
            }
            let a1 = Self::atoms_of(v1);
            let a2 = Self::atoms_of(v2);
            for &x in self.meter.each(&a1) {
                for &y in self.meter.each(&a2) {
                    pairs.insert(ordered_pair((s1, x), (s2, y)));
                    if pairs.overflow {
                        return;
                    }
                }
            }
        }

        fn add_state_slice_pairs(&self, entries: &[(usize, &ValSet)], pairs: &mut CoPairs) {
            for (i, &(s1, v1)) in self.meter.each(entries.iter().enumerate()) {
                if pairs.overflow {
                    return;
                }
                for &(s2, v2) in self.meter.each(entries.get(i.saturating_add(1)..).unwrap_or(&[])) {
                    if pairs.overflow {
                        return;
                    }
                    if s1 != s2 {
                        self.add_cross_atoms(s1, v1, s2, v2, pairs);
                    }
                }
            }
        }

        fn add_map_co_pairs(&self, map: &StateMap, existing_co: Option<&CoPairs>, pairs: &mut CoPairs) {
            if pairs.overflow {
                return;
            }
            if let Some(co) = existing_co {
                if co.overflow {
                    pairs.overflow = true;
                    return;
                }
                self.meter.charge(co.pairs.len());
                for &pair in self.meter.each(&co.pairs) {
                    pairs.insert(pair);
                    if pairs.overflow {
                        return;
                    }
                }
                return;
            }
            let entries: Vec<(usize, &ValSet)> = map
                .iter()
                .filter(|(_, v)| !v.is_unknown())
                .map(|(&s, v)| (s, v))
                .collect();
            self.add_state_slice_pairs(&entries, pairs);
        }

        /// Losslessly merges branches whose written state maps differ in at
        /// most one slot (preserving 100% of cross-slot correlations — e.g.
        /// a 17-arm `match` setting `selected = 0..16` collapses to 1 branch).
        fn can_merge_single_slot(&self, a: &StateMap, b: &StateMap) -> Option<Option<usize>> {
            if a.len() != b.len() {
                return None;
            }
            self.meter.charge(a.len().saturating_add(1));
            let mut diff_slot: Option<usize> = None;
            for (&k, va) in a {
                let vb = b.get(&k)?;
                if va != vb {
                    if diff_slot.is_some() {
                        return None;
                    }
                    diff_slot = Some(k);
                }
            }
            Some(diff_slot)
        }

        fn compact_committed_branches(&self, branches: Vec<CommittedBranch>) -> Vec<CommittedBranch> {
            let mut deduped: Vec<CommittedBranch> = Vec::new();
            for branch in self.meter.each(branches) {
                self.meter.charge(deduped.len());
                let exists = deduped.iter().any(|kept| {
                    self.charge_state_map_eq(&kept.committed, &branch.committed)
                        && self.meter.charge(kept.pending_guards.len().min(branch.pending_guards.len()).saturating_add(1))
                        && kept.committed == branch.committed
                        && kept.fired_tasks == branch.fired_tasks
                        && kept.skipped_tasks == branch.skipped_tasks
                        && kept.active_mutation == branch.active_mutation
                        && kept.active_send_ext == branch.active_send_ext
                        && kept.outcome_label == branch.outcome_label
                        && kept.pending_guards == branch.pending_guards
                        && kept.co_pairs.is_some() == branch.co_pairs.is_some()
                        && kept.co_pairs.as_deref().is_some_and(|c| c.overflow)
                            == branch.co_pairs.as_deref().is_some_and(|c| c.overflow)
                });
                if !exists {
                    deduped.push(branch);
                }
            }
            if deduped.len() <= MAX_BRANCHES {
                return deduped;
            }
            // Pass 1: lossless single-slot grouping for exact branches with matching task sets.
            let mut grouped: Vec<CommittedBranch> = Vec::new();
            for branch in self.meter.each(deduped) {
                self.meter.charge(grouped.len());
                let mut merged_into = false;
                if branch.co_pairs.is_none() {
                    for kept in &mut grouped {
                        if kept.co_pairs.is_none()
                            && kept.fired_tasks == branch.fired_tasks
                            && kept.skipped_tasks == branch.skipped_tasks
                            && kept.active_mutation == branch.active_mutation
                            && kept.active_send_ext == branch.active_send_ext
                            && kept.outcome_label == branch.outcome_label
                            && kept.pending_guards == branch.pending_guards
                            && let Some(diff) = self.can_merge_single_slot(&kept.committed, &branch.committed)
                        {
                            if let Some(slot) = diff
                                && let Some(val) = branch.committed.get(&slot)
                            {
                                kept.committed.entry(slot).or_default().union_with(val);
                            }
                            for &s in self.meter.each(&branch.spans) {
                                self.push_unique_span(&mut kept.spans, s);
                            }
                            merged_into = true;
                            break;
                        }
                    }
                }
                if !merged_into {
                    grouped.push(branch);
                }
            }
            if grouped.len() <= MAX_BRANCHES {
                return grouped;
            }
            // Pass 2: collapse with recorded pairwise co-occurrences so unreachable
            // cross-slot conjunctions cannot fire.
            let mut co_pairs = CoPairs::default();
            for branch in self.meter.each(&grouped) {
                self.add_map_co_pairs(&branch.committed, branch.co_pairs.as_deref(), &mut co_pairs);
            }
            let mut iter = grouped.into_iter();
            let Some(mut merged) = iter.next() else {
                return Vec::new();
            };
            for other in self.meter.each(iter) {
                for (state, val) in self.meter.each(other.committed) {
                    if !val.is_unknown() {
                        merged.committed.entry(state).or_default().union_with(&val);
                    }
                }
                for &s in self.meter.each(&other.spans) {
                    self.push_unique_span(&mut merged.spans, s);
                }
                for task_idx in self.meter.each(other.fired_tasks) {
                    merged.fired_tasks.insert(task_idx);
                }
                merged.skipped_tasks.retain(|t| other.skipped_tasks.contains(t));
                if merged.active_mutation != other.active_mutation {
                    merged.active_mutation = None;
                }
                if merged.active_send_ext != other.active_send_ext {
                    merged.active_send_ext = None;
                }
                if merged.outcome_label != other.outcome_label {
                    merged.outcome_label = OutcomeLabel::Ambiguous;
                }
                if merged.pending_guards != other.pending_guards {
                    merged.pending_guards.clear();
                }
            }
            merged.co_pairs = Some(Rc::new(co_pairs));
            vec![merged]
        }

        /// Evaluates one root action against read-only `snapshot` and `params`,
        /// memoizing its delta branches and stack-change counts by
        /// `(action_idx, param_keys, ctx)` so synchronous call diamonds run in
        /// linear time while preserving push/back multiplicity.
        #[allow(clippy::too_many_arguments)]
        fn walk_root_action_summary(
            &self,
            action_idx: usize,
            snapshot: &StateMap,
            snapshot_co: Option<&CoPairs>,
            params: &[ArgVal],
            base_spans: &[Extent],
            ctx: &WalkCtx,
            seen_actions: &mut HashSet<usize>,
            action_cache: &mut HashMap<ActionCacheKey, ActionSummary>,
            outcome: &mut ActionOutcome,
        ) -> Vec<DeltaBranch> {
            if !self.meter.charge(1) {
                return Vec::new();
            }
            let param_keys = self.charge_arg_keys(params);
            let cache_key = ActionCacheKey {
                action: action_idx,
                params: param_keys,
                from_async: ctx.from_async,
                active_mutation: ctx.active_mutation,
                active_send_ext: ctx.active_send_ext,
                outcome_label: ctx.outcome_label,
            };
            if let Some(cached) = action_cache.get(&cache_key) {
                outcome.total_nav_hits = outcome.total_nav_hits.saturating_add(cached.nav_hits);
                outcome.total_back_hits = outcome.total_back_hits.saturating_add(cached.back_hits);
                self.charge_deltas_clone(&cached.deltas);
                return cached.deltas.clone();
            }
            if !seen_actions.insert(action_idx) {
                return vec![DeltaBranch {
                    pending: HashMap::new(),
                    spans: base_spans.to_vec(),
                    sends: Vec::new(),
                    exited: false,
                    co_pairs: None,
                    active_mutation: ctx.active_mutation,
                    active_send_ext: ctx.active_send_ext,
                    outcome_label: ctx.outcome_label,
                    status_guard: StatusGuards::default(),
                    pending_guards: Vec::new(),
                }];
            }
            let Some(action) = self.root.actions.get(action_idx) else {
                seen_actions.remove(&action_idx);
                return Vec::new();
            };
            let mut spans = base_spans.to_vec();
            self.push_unique_span(&mut spans, at(self.root.file.0, action.span));
            let start = vec![DeltaBranch {
                pending: HashMap::new(),
                spans,
                sends: Vec::new(),
                exited: false,
                co_pairs: None,
                active_mutation: ctx.active_mutation,
                active_send_ext: ctx.active_send_ext,
                outcome_label: ctx.outcome_label,
                status_guard: StatusGuards::default(),
                pending_guards: Vec::new(),
            }];
            let navs_before = outcome.total_nav_hits;
            let backs_before = outcome.total_back_hits;
            let mut lets: HashMap<usize, ArgVal> = HashMap::new();
            let result = self.walk_root_steps(
                &action.steps,
                snapshot,
                snapshot_co,
                params,
                start,
                &mut lets,
                ctx,
                seen_actions,
                action_cache,
                outcome,
            );
            seen_actions.remove(&action_idx);
            self.charge_deltas_clone(&result);
            let summary = ActionSummary {
                deltas: result.clone(),
                nav_hits: outcome.total_nav_hits.saturating_sub(navs_before),
                back_hits: outcome.total_back_hits.saturating_sub(backs_before),
            };
            action_cache.insert(cache_key, summary);
            result
        }

        #[allow(clippy::too_many_arguments)]
        fn walk_root_steps(
            &self,
            steps: &'p [Step],
            snapshot: &StateMap,
            snapshot_co: Option<&CoPairs>,
            params: &[ArgVal],
            mut branches: Vec<DeltaBranch>,
            lets: &mut HashMap<usize, ArgVal>,
            ctx: &WalkCtx,
            seen_actions: &mut HashSet<usize>,
            action_cache: &mut HashMap<ActionCacheKey, ActionSummary>,
            outcome: &mut ActionOutcome,
        ) -> Vec<DeltaBranch> {
            if !self.meter.charge(1) {
                return branches;
            }
            let root_file = self.root.file.0;
            for step in self.meter.each(steps) {
                self.meter.charge(branches.len());
                if branches.iter().all(|branch| branch.exited) {
                    break;
                }
                match step {
                    Step::Let { local, value, .. } => {
                        let evaluated = self.eval_root_arg(value, snapshot, lets, params);
                        lets.insert(*local, evaluated);
                    }
                    Step::Assign { span, state, value } => {
                        if *state == self.router.state {
                            let assign_at = at(root_file, *span);
                            let nav_eval = self.eval_nav_expr(value, Some(self.root), Some(lets), params);
                            self.meter.charge(branches.len());
                            let base_spans = branches
                                .iter()
                                .find(|branch| !branch.exited)
                                .map(|branch| branch.spans.clone())
                                .unwrap_or_default();
                            let hit_outcome = match ctx.outcome_label {
                                OutcomeLabel::Exact(id) => Some(id),
                                OutcomeLabel::Ambiguous => None,
                                OutcomeLabel::Unset => ctx
                                    .active_mutation
                                    .and_then(|m| self.mutation_name_label(m)),
                            };
                            for (change, route, direct_nav) in self.meter.each(nav_eval.router_changes) {
                                match change {
                                    Change::Push | Change::Replace | Change::Go | Change::Open => {
                                        if let Some(route_idx) = route
                                            && let Some(route_decl) = self.router.routes.get(route_idx)
                                            && let Some(&to) = self.rows.get(&route_decl.component.0)
                                        {
                                            let mut hit_spans = base_spans.clone();
                                            self.push_unique_span(&mut hit_spans, assign_at);
                                            if let Some(m) = ctx.active_mutation {
                                                if let Some(label_id) = hit_outcome {
                                                    outcome.non_stay_outcomes.insert((m, label_id));
                                                } else if ctx.outcome_label == OutcomeLabel::Ambiguous {
                                                    outcome.ambiguous_mutations.insert(m);
                                                }
                                            }
                                            outcome.total_nav_hits = outcome.total_nav_hits.saturating_add(1);
                                            outcome.navs.push(NavHit {
                                                to,
                                                change,
                                                direct_nav,
                                                from_async: ctx.from_async,
                                                mutation: ctx.active_mutation,
                                                outcome: hit_outcome,
                                                at: hit_spans,
                                                guards: Vec::new(),
                                            });
                                        }
                                    }
                                    Change::Back => {
                                        if let Some(m) = ctx.active_mutation {
                                            match ctx.outcome_label {
                                                OutcomeLabel::Exact(label_id) => {
                                                    outcome.non_stay_outcomes.insert((m, label_id));
                                                }
                                                OutcomeLabel::Ambiguous => {
                                                    outcome.ambiguous_mutations.insert(m);
                                                }
                                                OutcomeLabel::Unset => {}
                                            }
                                        }
                                        outcome.total_back_hits = outcome.total_back_hits.saturating_add(1);
                                        outcome.backs.push(BackHit {
                                            direct_nav,
                                            from_async: ctx.from_async,
                                            at: assign_at,
                                        });
                                    }
                                    Change::Empty => {
                                        if let Some(m) = ctx.active_mutation {
                                            match ctx.outcome_label {
                                                OutcomeLabel::Exact(label_id) => {
                                                    outcome.non_stay_outcomes.insert((m, label_id));
                                                }
                                                OutcomeLabel::Ambiguous => {
                                                    outcome.ambiguous_mutations.insert(m);
                                                }
                                                OutcomeLabel::Unset => {}
                                            }
                                        }
                                        outcome.empties.push(assign_at);
                                    }
                                }
                            }
                        } else if self.relevant_states.contains(state) {
                            // Nux snapshot semantics: RHS reads pre-action `snapshot`,
                            // `lets`, and `params`, never pending writes from earlier
                            // lines of the same action.
                            let env = EvalEnv {
                                snapshot,
                                co_pairs: snapshot_co,
                                lets,
                                params,
                                allow_holdoffs: false,
                                is_wait: false,
                                derives_of: Some(self.root),
                            };
                            let mut derive_cache = HashMap::new();
                            let val = self.eval_expr(value, &env, &mut derive_cache).set;
                            for branch in self.meter.each(&mut branches) {
                                if !branch.exited {
                                    // Preserve an existing `Exact` or `Ambiguous`
                                    // outcome label across ordinary state writes
                                    // (including follow-up writes inside an outer
                                    // outcome `if`); only inherit `ctx.outcome_label`
                                    // when entering a new mutation or when the
                                    // branch's label is still `Unset`.
                                    if branch.active_mutation != ctx.active_mutation {
                                        branch.active_mutation = ctx.active_mutation;
                                        branch.outcome_label = ctx.outcome_label;
                                    } else if branch.outcome_label == OutcomeLabel::Unset
                                        && ctx.outcome_label != OutcomeLabel::Unset
                                    {
                                        branch.outcome_label = ctx.outcome_label;
                                    }
                                    if let Some(co) = branch.co_pairs.as_deref() {
                                        let mut one_overlay = HashMap::new();
                                        one_overlay.insert(*state, val.clone());
                                        let mut updated = branch.pending.clone();
                                        updated.insert(*state, val.clone());
                                        branch.co_pairs = self.merge_co_pairs_for_override(
                                            &branch.pending,
                                            Some(co),
                                            &one_overlay,
                                            None,
                                            &updated,
                                        );
                                        branch.pending = updated;
                                    } else {
                                        branch.pending.insert(*state, val.clone());
                                    }
                                }
                            }
                        }
                    }
                    Step::Request { span, request: Request::Exit } => {
                        if let Some(m) = ctx.active_mutation {
                            match ctx.outcome_label {
                                OutcomeLabel::Exact(label_id) => {
                                    outcome.non_stay_outcomes.insert((m, label_id));
                                }
                                OutcomeLabel::Ambiguous => {
                                    outcome.ambiguous_mutations.insert(m);
                                }
                                OutcomeLabel::Unset => {}
                            }
                        }
                        outcome.exits.push(at(root_file, *span));
                        for branch in self.meter.each(&mut branches) {
                            branch.exited = true;
                        }
                    }
                    Step::Action { action, arguments, .. } => {
                        let mut call_args = Vec::new();
                        for expr in self.meter.each(arguments) {
                            call_args.push(self.eval_root_arg(expr, snapshot, lets, params));
                        }
                        self.meter.charge(branches.len());
                        let base_spans = branches
                            .iter()
                            .find(|branch| !branch.exited)
                            .map(|branch| branch.spans.clone())
                            .unwrap_or_default();
                        let callee_deltas = self.walk_root_action_summary(
                            *action,
                            snapshot,
                            snapshot_co,
                            &call_args,
                            &base_spans,
                            ctx,
                            seen_actions,
                            action_cache,
                            outcome,
                        );
                        branches = self.compose_deltas(branches, &callee_deltas);
                    }
                    Step::SendInto { span, mutation, ext, .. } => {
                        if let Some(decl) = self.root.mutations.get(*mutation)
                            && let Some(then_action) = decl.then
                        {
                            let send_at = at(root_file, *span);
                            for branch in self.meter.each(&mut branches) {
                                if !branch.exited {
                                    branch.sends.push((*mutation, then_action, *ext, send_at));
                                }
                            }
                        }
                    }
                    Step::If { span, condition, then, otherwise } => {
                        let outcome_check = ctx
                            .active_mutation
                            .and_then(|m| self.mutation_outcome_check(m, ctx.active_send_ext, condition, lets));
                        let then_ctx = match outcome_check {
                            Some(check) => WalkCtx {
                                from_async: ctx.from_async,
                                active_mutation: ctx.active_mutation,
                                active_send_ext: ctx.active_send_ext,
                                outcome_label: OutcomeLabel::Exact(check.label_id),
                            },
                            None => *ctx,
                        };
                        let navs_before_then = outcome.total_nav_hits;
                        let nav_idx_before_then = outcome.navs.len();
                        let backs_before_then = outcome.total_back_hits;
                        let empties_before_then = outcome.empties.len();
                        let exits_before_then = outcome.exits.len();

                        // When this `if` tests a mutation status field (e.g.
                        // `r.status == "failed"`), filter out incoming branches
                        // already committed to a mutually exclusive status on
                        // the same field, and do NOT relabel a compacted branch
                        // that already mixes writes from that same field.
                        let (then_input, else_input) = if let Some(check) = outcome_check {
                            self.charge_deltas_clone(&branches);
                            let mut for_then = Vec::new();
                            let mut for_else = Vec::new();
                            for branch in self.meter.each(branches) {
                                let compatible_with_then = branch
                                    .status_guard
                                    .compatible_with_then(check.mutation, check.field_index, check.raw_word_id);
                                let can_refine_label = branch
                                    .status_guard
                                    .can_refine_label(check.mutation, check.field_index);
                                let compatible_with_else = branch
                                    .status_guard
                                    .compatible_with_else(check.mutation, check.field_index, check.raw_word_id);
                                if compatible_with_then {
                                    let mut stamped = branch.clone();
                                    if can_refine_label {
                                        stamped.active_mutation = Some(check.mutation);
                                        if stamped.status_guard.add_exact(
                                            check.mutation,
                                            check.field_index,
                                            check.raw_word_id,
                                        ) {
                                            stamped.outcome_label = OutcomeLabel::Exact(check.label_id);
                                        } else {
                                            stamped.outcome_label = OutcomeLabel::Ambiguous;
                                            outcome.ambiguous_mutations.insert(check.mutation);
                                        }
                                    }
                                    for_then.push(stamped);
                                }
                                if compatible_with_else {
                                    for_else.push(branch);
                                }
                            }
                            (for_then, for_else)
                        } else {
                            self.charge_deltas_clone(&branches);
                            (branches.clone(), branches)
                        };

                        let mut then_branches = if then_input.is_empty() {
                            Vec::new()
                        } else {
                            self.walk_root_steps(
                                then,
                                snapshot,
                                snapshot_co,
                                params,
                                then_input,
                                lets,
                                &then_ctx,
                                seen_actions,
                                action_cache,
                                outcome,
                            )
                        };
                        let nav_idx_after_then = outcome.navs.len();
                        let then_navs = outcome.total_nav_hits.saturating_sub(navs_before_then);
                        let then_backs = outcome.total_back_hits.saturating_sub(backs_before_then);
                        let then_empties = outcome.empties.len().saturating_sub(empties_before_then);
                        let then_exits = outcome.exits.len().saturating_sub(exits_before_then);
                        if let Some(check) = outcome_check
                            && !then.is_empty()
                            && !then_branches.is_empty()
                            && then_navs == 0
                            && then_backs == 0
                            && then_empties == 0
                            && then_exits == 0
                            && !outcome.ambiguous_mutations.contains(&check.mutation)
                            && !then_branches
                                .iter()
                                .any(|b| !b.exited && (b.status_guard.overflow || b.outcome_label == OutcomeLabel::Ambiguous))
                        {
                            let list = outcome.stays.entry(check.mutation).or_default();
                            if !list.iter().any(|(existing_id, _)| *existing_id == check.label_id) {
                                list.push((check.label_id, at(root_file, *span)));
                            }
                        }

                        let navs_before_else = outcome.total_nav_hits;
                        let nav_idx_before_else = outcome.navs.len();
                        let exits_before_else = outcome.exits.len();
                        let mut else_branches = if else_input.is_empty() {
                            Vec::new()
                        } else {
                            match otherwise {
                                Some(otherwise_steps) => self.walk_root_steps(
                                    otherwise_steps,
                                    snapshot,
                                    snapshot_co,
                                    params,
                                    else_input,
                                    lets,
                                    ctx,
                                    seen_actions,
                                    action_cache,
                                    outcome,
                                ),
                                None => else_input,
                            }
                        };
                        let nav_idx_after_else = outcome.navs.len();
                        let else_navs = outcome.total_nav_hits.saturating_sub(navs_before_else);
                        let else_exits = outcome.exits.len().saturating_sub(exits_before_else);
                        if outcome.capture_guard {
                            let else_all_guarded = else_navs > 0
                                && outcome
                                    .navs
                                    .get(nav_idx_before_else..nav_idx_after_else)
                                    .is_some_and(|slice| !slice.is_empty() && slice.iter().all(|nav| !nav.guards.is_empty()));
                            let then_guard_needed = then_navs > 0
                                && ((else_navs == 0 && (otherwise.is_none() || else_exits > 0)) || else_all_guarded);
                            let else_guard_needed = !then_guard_needed && else_navs > 0 && then_navs == 0 && then_exits > 0;
                            let then_pending_guard = (otherwise.is_none() || else_exits > 0)
                                && then_branches.iter().any(|b| !b.exited && (!b.pending.is_empty() || !b.sends.is_empty()));
                            let else_pending_guard = then_exits > 0
                                && else_branches.iter().any(|b| !b.exited && (!b.pending.is_empty() || !b.sends.is_empty()));

                            if (then_guard_needed || then_pending_guard)
                                && let Some(clause) = self.guard_clause_id(root_file, condition, false)
                            {
                                if then_guard_needed
                                    && let Some(slice) = outcome.navs.get_mut(nav_idx_before_then..nav_idx_after_then)
                                {
                                    for nav in self.meter.each(slice) {
                                        nav.guards.push(clause);
                                    }
                                }
                                if then_pending_guard {
                                    for branch in self.meter.each(&mut then_branches) {
                                        if !branch.exited
                                            && (!branch.pending.is_empty() || !branch.sends.is_empty())
                                            && !branch.pending_guards.iter().any(|g| g.text_id == clause.text_id)
                                        {
                                            branch.pending_guards.push(clause);
                                        }
                                    }
                                }
                            }
                            if (else_guard_needed || else_pending_guard)
                                && let Some(clause) = self.guard_clause_id(root_file, condition, true)
                            {
                                if else_guard_needed
                                    && let Some(slice) = outcome.navs.get_mut(nav_idx_before_else..nav_idx_after_else)
                                {
                                    for nav in self.meter.each(slice) {
                                        nav.guards.push(clause);
                                    }
                                }
                                if else_pending_guard {
                                    for branch in self.meter.each(&mut else_branches) {
                                        if !branch.exited
                                            && (!branch.pending.is_empty() || !branch.sends.is_empty())
                                            && !branch.pending_guards.iter().any(|g| g.text_id == clause.text_id)
                                        {
                                            branch.pending_guards.push(clause);
                                        }
                                    }
                                }
                            }
                        }
                        branches = self.merge_deltas(then_branches, else_branches);
                    }
                    Step::Match { subject, cases, .. } => {
                        let matched_mutation = match &subject.kind {
                            ExprKind::Read(Read::Mutation(m)) if ctx.active_mutation == Some(*m) => Some(*m),
                            _ => None,
                        };
                        let mut combined: Vec<DeltaBranch> = Vec::new();
                        for case in self.meter.each(cases) {
                            if matched_mutation.is_some()
                                && matches!(case.pattern, Pattern::None | Pattern::NotGiven)
                                && case.steps.is_empty()
                            {
                                continue;
                            }
                            self.charge_deltas_clone(&branches);
                            let one = self.walk_root_steps(
                                &case.steps,
                                snapshot,
                                snapshot_co,
                                params,
                                branches.clone(),
                                lets,
                                ctx,
                                seen_actions,
                                action_cache,
                                outcome,
                            );
                            combined = self.merge_deltas(combined, one);
                        }
                        branches = combined;
                    }
                    Step::Clear { .. } | Step::Send { .. } | Step::Prop { .. } | Step::Refresh { .. } | Step::Fire { .. } | Step::Haptic { .. } => {}
                }
            }
            branches
        }

        /// Words the success outcome of `mutation_idx`, preferring the store
        /// call (`nux/store`'s `purchase` -> `"Bought"`, `restore` ->
        /// `"Restored"`) over the shared mutation's name (UNIV-8638).
        fn mutation_name_label(&self, mutation_idx: usize) -> Option<u32> {
            self.root
                .mutations
                .get(mutation_idx)
                .map(|decl| self.intern_outcome_label(&decl.name.text))
        }

        fn mutation_success_label(
            &self,
            mutation_idx: usize,
            send_ext: Option<ExternId>,
        ) -> Option<u32> {
            if let Some(ext) = send_ext
                && let Some(ext_decl) = self.program.externs.get(ext.0)
                && let Some(path) = self.program.files.get(ext_decl.file.0).map(|f| f.path.as_str())
                && path == "nux/store"
            {
                match ext_decl.name.text.as_str() {
                    "purchase" => return Some(self.intern_outcome_label("Bought")),
                    "restore" => return Some(self.intern_outcome_label("Restored")),
                    _ => {}
                }
            }
            self.mutation_name_label(mutation_idx)
        }

        /// Extracts an interned store-call outcome check when `condition` tests
        /// a field (such as `.status`) of `mutation_idx` against a status word.
        fn mutation_outcome_check(
            &self,
            mutation_idx: usize,
            send_ext: Option<ExternId>,
            condition: &'p Expr,
            lets: &HashMap<usize, ArgVal>,
        ) -> Option<OutcomeCheck> {
            let ExprKind::Binary { operator: Operator::Equal, left, right } = &condition.kind else {
                return None;
            };
            let (field_index, word) = if let Some(idx) = self.expr_mutation_field_index(left, lets, mutation_idx) {
                (idx, self.expr_status_word(right)?)
            } else if let Some(idx) = self.expr_mutation_field_index(right, lets, mutation_idx) {
                (idx, self.expr_status_word(left)?)
            } else {
                return None;
            };
            let raw_word_id = self.intern_str(word);
            let label_id = match word {
                "completed" | "succeeded" | "success" | "ok" => {
                    self.mutation_success_label(mutation_idx, send_ext)?
                }
                other => self.intern_outcome_label(other),
            };
            Some(OutcomeCheck {
                mutation: mutation_idx,
                field_index,
                raw_word_id,
                label_id,
            })
        }

        fn expr_mutation_field_index(
            &self,
            expr: &'p Expr,
            lets: &HashMap<usize, ArgVal>,
            mutation_idx: usize,
        ) -> Option<usize> {
            let ExprKind::Field { of, field: Field::Shape { index, .. } } = &expr.kind else {
                return None;
            };
            (self.mutation_alias_of(of, lets) == Some(mutation_idx)).then_some(*index)
        }

        fn expr_status_word(&self, expr: &'p Expr) -> Option<&'p str> {
            let inner = match &expr.kind {
                ExprKind::As(inner) => inner.as_ref(),
                _ => expr,
            };
            match &inner.kind {
                ExprKind::Text(text) => Some(text.as_str()),
                ExprKind::Read(Read::Value { of, value }) => self.program.members(*of).get(*value).map(String::as_str),
                _ => None,
            }
        }

        fn compose_deltas(&self, caller: Vec<DeltaBranch>, callee: &[DeltaBranch]) -> Vec<DeltaBranch> {
            let mut out = Vec::new();
            for base in self.meter.each(caller) {
                if base.exited {
                    out.push(base);
                    continue;
                }
                for sub in self.meter.each(callee) {
                    let (active_mutation, outcome_label, status_guard) =
                        if sub.active_mutation.is_some() && sub.active_mutation != base.active_mutation {
                            (sub.active_mutation, sub.outcome_label, sub.status_guard.clone())
                        } else {
                            let Some(guard) = base.status_guard.and_with(&sub.status_guard) else {
                                // Contradictory exact status guards on the same field: path is unreachable.
                                continue;
                            };
                            let label = if sub.outcome_label == OutcomeLabel::Ambiguous
                                || (guard.overflow
                                    && (base.outcome_label != OutcomeLabel::Unset
                                        || sub.outcome_label != OutcomeLabel::Unset))
                            {
                                OutcomeLabel::Ambiguous
                            } else if base.outcome_label == OutcomeLabel::Unset {
                                sub.outcome_label
                            } else if sub.outcome_label != OutcomeLabel::Unset
                                && let Some((sm, sf)) = sub.status_guard.last_exact
                                && base.status_guard.can_refine_label(sm, sf)
                            {
                                sub.outcome_label
                            } else {
                                base.outcome_label
                            };
                            (sub.active_mutation.or(base.active_mutation), label, guard)
                        };
                    self.meter.charge(base.pending.len().saturating_add(sub.pending.len()));
                    let mut pending = base.pending.clone();
                    for (&state, val) in self.meter.each(&sub.pending) {
                        pending.insert(state, val.clone());
                    }
                    let mut spans = base.spans.clone();
                    for &s in self.meter.each(&sub.spans) {
                        self.push_unique_span(&mut spans, s);
                    }
                    let mut sends = base.sends.clone();
                    for &send in self.meter.each(&sub.sends) {
                        sends.push(send);
                    }
                    let mut pending_guards = sub.pending_guards.clone();
                    for &clause in self.meter.each(&base.pending_guards) {
                        self.meter.charge(pending_guards.len());
                        if !pending_guards.iter().any(|existing| existing.text_id == clause.text_id) {
                            pending_guards.push(clause);
                        }
                    }
                    let co_pairs = self.merge_co_pairs_for_override(
                        &base.pending,
                        base.co_pairs.as_deref(),
                        &sub.pending,
                        sub.co_pairs.as_deref(),
                        &pending,
                    );
                    let active_send_ext = if sub.active_mutation.is_some() && sub.active_mutation != base.active_mutation {
                        sub.active_send_ext
                    } else {
                        sub.active_send_ext.or(base.active_send_ext)
                    };
                    out.push(DeltaBranch {
                        pending,
                        spans,
                        sends,
                        exited: sub.exited,
                        co_pairs,
                        active_mutation,
                        active_send_ext,
                        outcome_label,
                        status_guard,
                        pending_guards,
                    });
                }
            }
            self.compact_deltas(out)
        }

        fn charge_deltas_clone(&self, branches: &[DeltaBranch]) {
            let mut cost = branches.len();
            for branch in self.meter.each(branches) {
                cost = cost
                    .saturating_add(branch.pending.len())
                    .saturating_add(branch.spans.len())
                    .saturating_add(branch.sends.len())
                    .saturating_add(branch.status_guard.entries.len())
                    .saturating_add(branch.pending_guards.len());
            }
            self.meter.charge(cost);
        }

        fn merge_deltas(&self, mut first: Vec<DeltaBranch>, second: Vec<DeltaBranch>) -> Vec<DeltaBranch> {
            self.meter.charge(first.len().saturating_add(second.len()));
            first.extend(second);
            self.compact_deltas(first)
        }

        /// Deduplicates identical branches, merges branches differing in at
        /// most one slot losslessly, and if more than [`MAX_BRANCHES`] distinct
        /// non-exiting branches remain, collapses them with pairwise
        /// co-occurrence tracking so cross-slot correlations are preserved.
        fn compact_deltas(&self, branches: Vec<DeltaBranch>) -> Vec<DeltaBranch> {
            let mut deduped: Vec<DeltaBranch> = Vec::new();
            for branch in self.meter.each(branches) {
                self.meter.charge(deduped.len());
                let exists = deduped.iter().any(|kept| {
                    self.charge_state_map_eq(&kept.pending, &branch.pending)
                        && self.meter.charge(kept.sends.len().min(branch.sends.len()).saturating_add(1))
                        && self.meter.charge(kept.pending_guards.len().min(branch.pending_guards.len()).saturating_add(1))
                        && kept.exited == branch.exited
                        && kept.pending == branch.pending
                        && kept.sends == branch.sends
                        && kept.active_mutation == branch.active_mutation
                        && kept.active_send_ext == branch.active_send_ext
                        && kept.outcome_label == branch.outcome_label
                        && kept.status_guard == branch.status_guard
                        && kept.pending_guards == branch.pending_guards
                        && kept.co_pairs.is_some() == branch.co_pairs.is_some()
                        && kept.co_pairs.as_deref().is_some_and(|c| c.overflow)
                            == branch.co_pairs.as_deref().is_some_and(|c| c.overflow)
                });
                if !exists {
                    deduped.push(branch);
                }
            }
            if deduped.len() <= MAX_BRANCHES {
                return deduped;
            }
            // Pass 1: lossless single-slot merge for non-exiting exact branches with matching sends.
            let mut grouped: Vec<DeltaBranch> = Vec::new();
            for branch in self.meter.each(deduped) {
                self.meter.charge(grouped.len());
                let mut merged_into = false;
                if !branch.exited && branch.co_pairs.is_none() {
                    for kept in &mut grouped {
                        if !kept.exited
                            && kept.co_pairs.is_none()
                            && kept.sends == branch.sends
                            && kept.active_mutation == branch.active_mutation
                            && kept.active_send_ext == branch.active_send_ext
                            && kept.outcome_label == branch.outcome_label
                            && kept.status_guard == branch.status_guard
                            && kept.pending_guards == branch.pending_guards
                            && let Some(diff) = self.can_merge_single_slot(&kept.pending, &branch.pending)
                        {
                            if let Some(slot) = diff
                                && let Some(val) = branch.pending.get(&slot)
                            {
                                kept.pending.entry(slot).or_default().union_with(val);
                            }
                            for &s in self.meter.each(&branch.spans) {
                                self.push_unique_span(&mut kept.spans, s);
                            }
                            merged_into = true;
                            break;
                        }
                    }
                }
                if !merged_into {
                    grouped.push(branch);
                }
            }
            if grouped.len() <= MAX_BRANCHES {
                return grouped;
            }
            // Pass 2: collapse non-exiting branches while recording pairwise co-occurrences.
            let non_exiting: Vec<DeltaBranch> = grouped.into_iter().filter(|branch| !branch.exited).collect();
            if non_exiting.is_empty() {
                return vec![DeltaBranch {
                    pending: HashMap::new(),
                    spans: Vec::new(),
                    sends: Vec::new(),
                    exited: true,
                    co_pairs: None,
                    active_mutation: None,
                    active_send_ext: None,
                    outcome_label: OutcomeLabel::Unset,
                    status_guard: StatusGuards::default(),
                    pending_guards: Vec::new(),
                }];
            }
            let mut co_pairs = CoPairs::default();
            for branch in self.meter.each(&non_exiting) {
                self.add_map_co_pairs(&branch.pending, branch.co_pairs.as_deref(), &mut co_pairs);
            }
            let mut iter = non_exiting.into_iter();
            let Some(mut merged) = iter.next() else {
                return Vec::new();
            };
            merged.pending.retain(|_, val| !val.is_unknown());
            for other in self.meter.each(iter) {
                for (state, val) in self.meter.each(other.pending) {
                    if !val.is_unknown() {
                        merged.pending.entry(state).or_default().union_with(&val);
                    }
                }
                for &s in self.meter.each(&other.spans) {
                    self.push_unique_span(&mut merged.spans, s);
                }
                for send in self.meter.each(other.sends) {
                    self.meter.charge(merged.sends.len());
                    if !merged.sends.contains(&send) {
                        merged.sends.push(send);
                    }
                }
                if merged.active_mutation != other.active_mutation {
                    merged.active_mutation = None;
                }
                if merged.active_send_ext != other.active_send_ext {
                    merged.active_send_ext = None;
                }
                if merged.outcome_label != other.outcome_label {
                    merged.outcome_label = OutcomeLabel::Ambiguous;
                }
                merged.status_guard = merged.status_guard.or_with(&other.status_guard);
                if merged.status_guard.overflow && merged.outcome_label != OutcomeLabel::Unset {
                    merged.outcome_label = OutcomeLabel::Ambiguous;
                }
                if merged.pending_guards != other.pending_guards {
                    merged.pending_guards.clear();
                }
            }
            merged.co_pairs = Some(Rc::new(co_pairs));
            vec![merged]
        }

        fn is_direct_router_state(
            &self,
            expr: &'p Expr,
            comp: Option<&'p ComponentDecl>,
            lets: Option<&HashMap<usize, ArgVal>>,
            params: &[ArgVal],
        ) -> bool {
            let is_root = comp.is_some_and(|c| std::ptr::eq(c, self.root));
            match &expr.kind {
                ExprKind::Read(Read::State(state)) => is_root && *state == self.router.state,
                ExprKind::Read(Read::Let(local)) => lets.and_then(|map| map.get(local)).is_some_and(|arg| arg.direct_nav_alias),
                ExprKind::Read(Read::Parameter(param)) => params.get(*param).is_some_and(|arg| arg.direct_nav_alias),
                _ => false,
            }
        }

        /// Fully iterative, metered evaluator for `Location` routes and `Router`
        /// changes across `If`, `Match`, `Read::Let`, `Read::Parameter`,
        /// `Read::Derive`, and arbitrarily deep `Call::Function` chains (cycle-
        /// guarded by `seen_fns`, with zero Rust call-stack recursion).
        fn eval_nav_expr(
            &self,
            root_expr: &'p Expr,
            comp: Option<&'p ComponentDecl>,
            lets: Option<&HashMap<usize, ArgVal>>,
            params: &[ArgVal],
        ) -> NavEval {
            let mut work = vec![NavWork::Eval {
                expr: root_expr,
                comp,
                params: Rc::new(params.to_vec()),
                use_lets: lets.is_some(),
                seen_fns: Rc::new(Vec::new()),
                seen_derives: Rc::new(Vec::new()),
            }];
            let mut results: Vec<NavEval> = Vec::new();

            while let Some(item) = work.pop() {
                if !self.meter.charge(1) {
                    return NavEval::default();
                }
                match item {
                    NavWork::Eval {
                        expr,
                        comp,
                        params,
                        use_lets,
                        seen_fns,
                        seen_derives,
                    } => {
                        let frame_lets = if use_lets { lets } else { None };
                        match &expr.kind {
                            ExprKind::Call(Call::Router(RouterCall::Path { route, .. })) => {
                                results.push(NavEval {
                                    routes: vec![*route],
                                    router_changes: Vec::new(),
                                    direct_nav_alias: false,
                                });
                            }
                            ExprKind::Call(Call::Router(RouterCall::Change { change, router, place })) => {
                                let direct_nav = self.is_direct_router_state(router, comp, frame_lets, &params);
                                match change {
                                    Change::Push | Change::Replace | Change::Go | Change::Open => {
                                        if let Some(place) = place {
                                            work.push(NavWork::FinishRouterChange {
                                                change: *change,
                                                direct_nav,
                                            });
                                            work.push(NavWork::Eval {
                                                expr: place,
                                                comp,
                                                params,
                                                use_lets,
                                                seen_fns,
                                                seen_derives,
                                            });
                                        } else {
                                            results.push(NavEval::default());
                                        }
                                    }
                                    Change::Back | Change::Empty => {
                                        results.push(NavEval {
                                            routes: Vec::new(),
                                            router_changes: vec![(*change, None, direct_nav)],
                                            direct_nav_alias: false,
                                        });
                                    }
                                }
                            }
                            ExprKind::If { then, otherwise, .. } => {
                                work.push(NavWork::Merge(2));
                                work.push(NavWork::Eval {
                                    expr: otherwise,
                                    comp,
                                    params: Rc::clone(&params),
                                    use_lets,
                                    seen_fns: Rc::clone(&seen_fns),
                                    seen_derives: Rc::clone(&seen_derives),
                                });
                                work.push(NavWork::Eval {
                                    expr: then,
                                    comp,
                                    params,
                                    use_lets,
                                    seen_fns,
                                    seen_derives,
                                });
                            }
                            ExprKind::Match { cases, .. } => {
                                if cases.is_empty() {
                                    results.push(NavEval::default());
                                } else {
                                    work.push(NavWork::Merge(cases.len()));
                                    for case in self.meter.each(cases.iter().rev()) {
                                        work.push(NavWork::Eval {
                                            expr: &case.value,
                                            comp,
                                            params: Rc::clone(&params),
                                            use_lets,
                                            seen_fns: Rc::clone(&seen_fns),
                                            seen_derives: Rc::clone(&seen_derives),
                                        });
                                    }
                                }
                            }
                            ExprKind::Read(Read::State(state)) => {
                                let is_root = comp.is_some_and(|c| std::ptr::eq(c, self.root));
                                results.push(NavEval {
                                    routes: Vec::new(),
                                    router_changes: Vec::new(),
                                    direct_nav_alias: is_root && *state == self.router.state,
                                });
                            }
                            ExprKind::Read(Read::Let(local)) => {
                                if let Some(bound) = frame_lets.and_then(|map| map.get(local)) {
                                    self.meter.charge(bound.routes.len().saturating_add(bound.router_changes.len()));
                                    results.push(NavEval {
                                        routes: bound.routes.clone(),
                                        router_changes: bound.router_changes.clone(),
                                        direct_nav_alias: bound.direct_nav_alias,
                                    });
                                } else {
                                    results.push(NavEval::default());
                                }
                            }
                            ExprKind::Read(Read::Parameter(param)) => {
                                if let Some(bound) = params.get(*param) {
                                    self.meter.charge(bound.routes.len().saturating_add(bound.router_changes.len()));
                                    results.push(NavEval {
                                        routes: bound.routes.clone(),
                                        router_changes: bound.router_changes.clone(),
                                        direct_nav_alias: bound.direct_nav_alias,
                                    });
                                } else {
                                    results.push(NavEval::default());
                                }
                            }
                            ExprKind::Read(Read::Derive(index)) => {
                                self.meter.charge(seen_derives.len());
                                if !seen_derives.contains(index)
                                    && let Some(owner) = comp
                                    && let Some(derive) = owner.derives.get(*index)
                                {
                                    let mut next_derives = (*seen_derives).clone();
                                    next_derives.push(*index);
                                    work.push(NavWork::Eval {
                                        expr: &derive.value,
                                        comp: Some(owner),
                                        params: Rc::new(Vec::new()),
                                        use_lets: false,
                                        seen_fns,
                                        seen_derives: Rc::new(next_derives),
                                    });
                                } else {
                                    results.push(NavEval::default());
                                }
                            }
                            ExprKind::Call(Call::Function { function, arguments }) => {
                                self.meter.charge(seen_fns.len());
                                if !seen_fns.contains(&function.0)
                                    && let Some(func) = self.program.functions.get(function.0)
                                {
                                    let mut arg_targets = Vec::with_capacity(arguments.len());
                                    for arg in self.meter.each(arguments) {
                                        let To::Parameter(idx) = arg.to;
                                        arg_targets.push(idx);
                                    }
                                    work.push(NavWork::FinishCallFn {
                                        func,
                                        fn_id: function.0,
                                        arg_targets,
                                        caller_seen_fns: Rc::clone(&seen_fns),
                                    });
                                    for arg in self.meter.each(arguments.iter().rev()) {
                                        work.push(NavWork::Eval {
                                            expr: &arg.value,
                                            comp,
                                            params: Rc::clone(&params),
                                            use_lets,
                                            seen_fns: Rc::clone(&seen_fns),
                                            seen_derives: Rc::clone(&seen_derives),
                                        });
                                    }
                                } else {
                                    results.push(NavEval::default());
                                }
                            }
                            _ => results.push(NavEval::default()),
                        }
                    }
                    NavWork::FinishRouterChange { change, direct_nav } => {
                        let place_eval = results.pop().unwrap_or_default();
                        let mut router_changes = Vec::with_capacity(place_eval.routes.len());
                        for route in self.meter.each(place_eval.routes) {
                            router_changes.push((change, Some(route), direct_nav));
                        }
                        results.push(NavEval {
                            routes: Vec::new(),
                            router_changes,
                            direct_nav_alias: false,
                        });
                    }
                    NavWork::FinishCallFn {
                        func,
                        fn_id,
                        arg_targets,
                        caller_seen_fns,
                    } => {
                        let count = arg_targets.len();
                        let start = results.len().saturating_sub(count);
                        let arg_evals: Vec<NavEval> = results.drain(start..).collect();
                        self.meter.charge(func.parameters.len());
                        let mut fn_params = vec![ArgVal::default(); func.parameters.len()];
                        for (idx, eval) in arg_targets.into_iter().zip(arg_evals) {
                            if let Some(slot) = fn_params.get_mut(idx) {
                                *slot = ArgVal {
                                    val: ValSet::unknown(),
                                    routes: eval.routes,
                                    router_changes: eval.router_changes,
                                    direct_nav_alias: eval.direct_nav_alias,
                                    mutation_alias: None,
                                };
                            }
                        }
                        let mut next_fns = (*caller_seen_fns).clone();
                        next_fns.push(fn_id);
                        work.push(NavWork::Eval {
                            expr: &func.body,
                            comp: None,
                            params: Rc::new(fn_params),
                            use_lets: false,
                            seen_fns: Rc::new(next_fns),
                            seen_derives: Rc::new(Vec::new()),
                        });
                    }
                    NavWork::Merge(count) => {
                        let start = results.len().saturating_sub(count);
                        let items: Vec<NavEval> = results.drain(start..).collect();
                        let mut merged = NavEval {
                            routes: Vec::new(),
                            router_changes: Vec::new(),
                            direct_nav_alias: !items.is_empty(),
                        };
                        for item in self.meter.each(items) {
                            for route in self.meter.each(item.routes) {
                                self.meter.charge(merged.routes.len());
                                if !merged.routes.contains(&route) {
                                    merged.routes.push(route);
                                }
                            }
                            for change in self.meter.each(item.router_changes) {
                                merged.router_changes.push(change);
                            }
                            merged.direct_nav_alias &= item.direct_nav_alias;
                        }
                        results.push(merged);
                    }
                }
            }

            results.pop().unwrap_or_default()
        }

        fn eval_when(&self, task: &'p TaskDecl, writes: &StateMap, co_pairs: Option<&CoPairs>, is_wait: bool) -> ValSet {
            let mut derive_cache = HashMap::new();
            self.eval_when_cached(task, writes, co_pairs, is_wait, &mut derive_cache)
        }

        fn eval_when_cached(
            &self,
            task: &'p TaskDecl,
            writes: &StateMap,
            co_pairs: Option<&CoPairs>,
            is_wait: bool,
            derive_cache: &mut HashMap<usize, EvalVal>,
        ) -> ValSet {
            let empty_lets = HashMap::new();
            let env = EvalEnv {
                snapshot: writes,
                co_pairs,
                lets: &empty_lets,
                params: &[],
                allow_holdoffs: true,
                is_wait,
                derives_of: Some(self.root),
            };
            self.eval_expr(&task.when, &env, derive_cache).set
        }

        pub(super) fn witnesses_compatible(co: &CoPairs, a: &[(usize, ValAtom)], b: &[(usize, ValAtom)]) -> bool {
            for &(s1, atom1) in a {
                for &(s2, atom2) in b {
                    if s1 == s2 {
                        if atom1 != ValAtom::Any && atom2 != ValAtom::Any && atom1 != atom2 {
                            return false;
                        }
                        continue;
                    }
                    if co.overflow {
                        continue;
                    }
                    let exact = co.pairs.contains(&ordered_pair((s1, atom1), (s2, atom2)));
                    let any1 = atom1 != ValAtom::Any && co.pairs.contains(&ordered_pair((s1, ValAtom::Any), (s2, atom2)));
                    let any2 = atom2 != ValAtom::Any && co.pairs.contains(&ordered_pair((s1, atom1), (s2, ValAtom::Any)));
                    let any_both = co.pairs.contains(&ordered_pair((s1, ValAtom::Any), (s2, ValAtom::Any)));
                    if !(exact || any1 || any2 || any_both) {
                        return false;
                    }
                }
            }
            true
        }

        fn merge_witness_conj(a: &[(usize, ValAtom)], b: &[(usize, ValAtom)]) -> Vec<(usize, ValAtom)> {
            let mut out = a.to_vec();
            for &entry in b {
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
            out
        }

        fn push_witness_entry(
            list: &mut Vec<(StaticVal, WitnessSet)>,
            val: StaticVal,
            conj: Vec<(usize, ValAtom)>,
        ) {
            if let Some((_, ws)) = list.iter_mut().find(|(v, _)| *v == val) {
                ws.push(conj);
            } else {
                list.push((val, WitnessSet::one(conj)));
            }
        }

        fn mark_witness_overflow(list: &mut Vec<(StaticVal, WitnessSet)>, val: StaticVal) {
            if let Some((_, ws)) = list.iter_mut().find(|(v, _)| *v == val) {
                ws.overflow = true;
            } else {
                list.push((val, WitnessSet { conjs: Vec::new(), overflow: true }));
            }
        }

        /// Explicit-stack iterative evaluator over expressions and derives.
        /// Never recurses on the Rust call stack, interns text literals into
        /// O(1) `u32` IDs, tracks `ValSet::overflow`, and enforces pairwise
        /// co-occurrence witnesses when evaluating against a collapsed branch.
        fn eval_expr(
            &self,
            root_expr: &'p Expr,
            env: &EvalEnv<'_, 'p>,
            derive_cache: &mut HashMap<usize, EvalVal>,
        ) -> EvalVal {
            let mut seen_derives: HashSet<usize> = HashSet::new();
            let mut tasks: Vec<EvalTask<'p>> = vec![EvalTask::Expr(root_expr)];
            let mut values: Vec<EvalVal> = Vec::new();
            let track_co = env.co_pairs.is_some();

            while let Some(task) = tasks.pop() {
                if !self.meter.charge(1) {
                    return EvalVal::default();
                }
                match task {
                    EvalTask::Expr(expr) => match &expr.kind {
                        ExprKind::Boolean(b) => {
                            let val = StaticVal::Bool(*b);
                            let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                            values.push(EvalVal { set: ValSet::one(val), witnesses });
                        }
                        ExprKind::Number(n) => {
                            let val = StaticVal::Number(*n);
                            let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                            values.push(EvalVal { set: ValSet::one(val), witnesses });
                        }
                        ExprKind::Text(text) => {
                            let id = self.intern_str(text.as_str());
                            let val = StaticVal::Text(id);
                            let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                            values.push(EvalVal { set: ValSet::one(val), witnesses });
                        }
                        ExprKind::None => {
                            let val = StaticVal::None;
                            let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                            values.push(EvalVal { set: ValSet::one(val), witnesses });
                        }
                        ExprKind::Negative(inner) => {
                            tasks.push(EvalTask::FinishNegative);
                            tasks.push(EvalTask::Expr(inner));
                        }
                        ExprKind::As(inner) => tasks.push(EvalTask::Expr(inner)),
                        ExprKind::Read(read) => match read {
                            Read::State(state) => {
                                let set = env.snapshot.get(state).cloned().unwrap_or_default();
                                let witnesses = if track_co && !set.is_unknown() && !set.overflow {
                                    Some(
                                        set.vals
                                            .iter()
                                            .map(|&v| (v, WitnessSet::one(vec![(*state, v.atom())])))
                                            .collect(),
                                    )
                                } else {
                                    None
                                };
                                values.push(EvalVal { set, witnesses });
                            }
                            Read::Let(local) => {
                                values.push(EvalVal::plain(
                                    env.lets.get(local).map(|arg| arg.val.clone()).unwrap_or_default(),
                                ));
                            }
                            Read::Parameter(param) => {
                                values.push(EvalVal::plain(
                                    env.params.get(*param).map(|arg| arg.val.clone()).unwrap_or_default(),
                                ));
                            }
                            Read::Value { value, .. } => {
                                let val = StaticVal::Enum(*value);
                                let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                                values.push(EvalVal { set: ValSet::one(val), witnesses });
                            }
                            Read::Here if env.allow_holdoffs => {
                                let val = StaticVal::Bool(true);
                                let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                                values.push(EvalVal { set: ValSet::one(val), witnesses });
                            }
                            Read::Derive(index) => {
                                if let Some(owner) = env.derives_of {
                                    if let Some(cached) = derive_cache.get(index) {
                                        values.push(cached.clone());
                                    } else if !seen_derives.insert(*index) {
                                        values.push(EvalVal::default());
                                    } else if let Some(derive) = owner.derives.get(*index) {
                                        tasks.push(EvalTask::FinishDerive(*index));
                                        tasks.push(EvalTask::Expr(&derive.value));
                                    } else {
                                        seen_derives.remove(index);
                                        values.push(EvalVal::default());
                                    }
                                } else {
                                    values.push(EvalVal::default());
                                }
                            }
                            _ => values.push(EvalVal::default()),
                        },
                        ExprKind::Not(inner) => {
                            if env.allow_holdoffs {
                                match &inner.kind {
                                    ExprKind::Call(Call::ReadPending(_) | Call::Pending(_)) => {
                                        let val = StaticVal::Bool(true);
                                        let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                                        values.push(EvalVal { set: ValSet::one(val), witnesses });
                                        continue;
                                    }
                                    ExprKind::Read(Read::Here) => {
                                        if env.is_wait {
                                            let val = StaticVal::Bool(true);
                                            let witnesses = track_co.then(|| vec![(val, WitnessSet::one(Vec::new()))]);
                                            values.push(EvalVal { set: ValSet::one(val), witnesses });
                                        } else {
                                            values.push(EvalVal::default());
                                        }
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                            tasks.push(EvalTask::FinishNot);
                            tasks.push(EvalTask::Expr(inner));
                        }
                        ExprKind::Given { value, equal } => {
                            tasks.push(EvalTask::FinishGiven(*equal));
                            tasks.push(EvalTask::Expr(value));
                        }
                        ExprKind::Binary { operator: Operator::And, left, right } => {
                            tasks.push(EvalTask::FinishAndRhs(right));
                            tasks.push(EvalTask::Expr(left));
                        }
                        ExprKind::Binary { operator: Operator::Or, left, right } => {
                            tasks.push(EvalTask::FinishOrRhs(right));
                            tasks.push(EvalTask::Expr(left));
                        }
                        ExprKind::Binary {
                            operator:
                                op @ (Operator::Equal
                                | Operator::NotEqual
                                | Operator::Less
                                | Operator::AtMost
                                | Operator::Greater
                                | Operator::AtLeast),
                            left,
                            right,
                        } => {
                            tasks.push(EvalTask::FinishBinary(*op));
                            tasks.push(EvalTask::Expr(right));
                            tasks.push(EvalTask::Expr(left));
                        }
                        ExprKind::If { condition, then, otherwise } => {
                            tasks.push(EvalTask::FinishIf(then, otherwise));
                            tasks.push(EvalTask::Expr(condition));
                        }
                        _ => values.push(EvalVal::default()),
                    },
                    EvalTask::FinishDerive(index) => {
                        seen_derives.remove(&index);
                        let val = values.last().cloned().unwrap_or_default();
                        derive_cache.insert(index, val);
                    }
                    EvalTask::FinishNegative => {
                        let inner = values.pop().unwrap_or_default();
                        let mut out = ValSet { vals: Vec::new(), overflow: inner.set.overflow };
                        for val in inner.set.vals {
                            if let StaticVal::Number(n) = val {
                                out.insert(StaticVal::Number(-n));
                            }
                        }
                        values.push(EvalVal::plain(out));
                    }
                    EvalTask::FinishNot => {
                        let inner = values.pop().unwrap_or_default();
                        let mut out = ValSet::unknown();
                        let mut out_w: Option<Vec<(StaticVal, WitnessSet)>> =
                            inner.witnesses.as_ref().map(|_| Vec::new());
                        if inner.set.overflow {
                            out.insert(StaticVal::Bool(true));
                            out.insert(StaticVal::Bool(false));
                            out_w = None;
                        } else {
                            for &val in &inner.set.vals {
                                if let StaticVal::Bool(b) = val {
                                    let flipped = StaticVal::Bool(!b);
                                    out.insert(flipped);
                                    if let Some(ref mut w_list) = out_w {
                                        if let Some(ws) = inner.witnesses_for(val) {
                                            if ws.overflow {
                                                Self::mark_witness_overflow(w_list, flipped);
                                            } else {
                                                for c in &ws.conjs {
                                                    Self::push_witness_entry(w_list, flipped, c.clone());
                                                }
                                            }
                                        } else {
                                            Self::mark_witness_overflow(w_list, flipped);
                                        }
                                    }
                                }
                            }
                        }
                        values.push(EvalVal { set: out, witnesses: out_w });
                    }
                    EvalTask::FinishGiven(equal) => {
                        let inner = values.pop().unwrap_or_default();
                        let mut out = ValSet::unknown();
                        if inner.set.overflow {
                            out.insert(StaticVal::Bool(true));
                            out.insert(StaticVal::Bool(false));
                        } else {
                            for val in inner.set.vals {
                                let is_none = matches!(val, StaticVal::None);
                                out.insert(StaticVal::Bool(if equal { is_none } else { !is_none }));
                            }
                        }
                        values.push(EvalVal::plain(out));
                    }
                    EvalTask::FinishAndRhs(right) => {
                        let lhs = values.pop().unwrap_or_default();
                        if lhs.set.is_definitely_false() {
                            values.push(EvalVal::one_plain(StaticVal::Bool(false)));
                        } else {
                            tasks.push(EvalTask::FinishAndCombine(lhs));
                            tasks.push(EvalTask::Expr(right));
                        }
                    }
                    EvalTask::FinishAndCombine(lhs) => {
                        let rhs = values.pop().unwrap_or_default();
                        let mut out = ValSet::unknown();
                        if lhs.set.can_be_false() || rhs.set.can_be_false() {
                            out.insert(StaticVal::Bool(false));
                        }
                        let mut out_w: Option<Vec<(StaticVal, WitnessSet)>> = None;
                        if lhs.set.can_be_true() && rhs.set.can_be_true() {
                            if let (Some(co), Some(lw), Some(rw)) = (
                                env.co_pairs,
                                lhs.witnesses_for(StaticVal::Bool(true)),
                                rhs.witnesses_for(StaticVal::Bool(true)),
                            ) {
                                if lw.overflow || rw.overflow {
                                    out.insert(StaticVal::Bool(true));
                                    out_w = Some(vec![(
                                        StaticVal::Bool(true),
                                        WitnessSet { conjs: Vec::new(), overflow: true },
                                    )]);
                                } else {
                                    let mut combined_true = WitnessSet::default();
                                    for a in self.meter.each(&lw.conjs) {
                                        for b in self.meter.each(&rw.conjs) {
                                            if Self::witnesses_compatible(co, a, b) {
                                                combined_true.push(Self::merge_witness_conj(a, b));
                                                if combined_true.overflow {
                                                    break;
                                                }
                                            }
                                        }
                                        if combined_true.overflow {
                                            break;
                                        }
                                    }
                                    if !combined_true.conjs.is_empty() || combined_true.overflow {
                                        out.insert(StaticVal::Bool(true));
                                        out_w = Some(vec![(StaticVal::Bool(true), combined_true)]);
                                    }
                                }
                            } else {
                                out.insert(StaticVal::Bool(true));
                            }
                        }
                        values.push(EvalVal { set: out, witnesses: out_w });
                    }
                    EvalTask::FinishOrRhs(right) => {
                        let lhs = values.pop().unwrap_or_default();
                        if lhs.set.is_definitely_true() {
                            values.push(lhs);
                        } else {
                            tasks.push(EvalTask::FinishOrCombine(lhs));
                            tasks.push(EvalTask::Expr(right));
                        }
                    }
                    EvalTask::FinishOrCombine(lhs) => {
                        let rhs = values.pop().unwrap_or_default();
                        let mut out = ValSet::unknown();
                        let mut out_w: Option<Vec<(StaticVal, WitnessSet)>> =
                            if lhs.witnesses.is_some() && rhs.witnesses.is_some() {
                                Some(Vec::new())
                            } else {
                                None
                            };
                        if lhs.set.can_be_true() || rhs.set.can_be_true() {
                            out.insert(StaticVal::Bool(true));
                            if let Some(ref mut w_list) = out_w {
                                if let Some(lw) = lhs.witnesses_for(StaticVal::Bool(true)) {
                                    if lw.overflow {
                                        Self::mark_witness_overflow(w_list, StaticVal::Bool(true));
                                    } else {
                                        for c in &lw.conjs {
                                            Self::push_witness_entry(w_list, StaticVal::Bool(true), c.clone());
                                        }
                                    }
                                } else if lhs.set.can_be_true() {
                                    Self::mark_witness_overflow(w_list, StaticVal::Bool(true));
                                }
                                if let Some(rw) = rhs.witnesses_for(StaticVal::Bool(true)) {
                                    if rw.overflow {
                                        Self::mark_witness_overflow(w_list, StaticVal::Bool(true));
                                    } else {
                                        for c in &rw.conjs {
                                            Self::push_witness_entry(w_list, StaticVal::Bool(true), c.clone());
                                        }
                                    }
                                } else if rhs.set.can_be_true() {
                                    Self::mark_witness_overflow(w_list, StaticVal::Bool(true));
                                }
                            }
                        }
                        if lhs.set.can_be_false() && rhs.set.can_be_false() {
                            out.insert(StaticVal::Bool(false));
                        }
                        values.push(EvalVal { set: out, witnesses: out_w });
                    }
                    EvalTask::FinishBinary(op) => {
                        let rhs = values.pop().unwrap_or_default();
                        let lhs = values.pop().unwrap_or_default();
                        let mut out = ValSet::unknown();
                        if lhs.set.overflow || rhs.set.overflow {
                            out.insert(StaticVal::Bool(true));
                            out.insert(StaticVal::Bool(false));
                            values.push(EvalVal::plain(out));
                            continue;
                        }
                        let mut out_w: Option<Vec<(StaticVal, WitnessSet)>> =
                            if lhs.witnesses.is_some() && rhs.witnesses.is_some() {
                                Some(Vec::new())
                            } else {
                                None
                            };
                        for &a in self.meter.each(&lhs.set.vals) {
                            for &b in self.meter.each(&rhs.set.vals) {
                                let res = match op {
                                    Operator::Equal => Some(a == b),
                                    Operator::NotEqual => Some(a != b),
                                    Operator::Less | Operator::AtMost | Operator::Greater | Operator::AtLeast => {
                                        if let (StaticVal::Number(na), StaticVal::Number(nb)) = (a, b) {
                                            Some(match op {
                                                Operator::Less => na < nb,
                                                Operator::AtMost => na <= nb,
                                                Operator::Greater => na > nb,
                                                Operator::AtLeast => na >= nb,
                                                _ => false,
                                            })
                                        } else {
                                            None
                                        }
                                    }
                                    _ => None,
                                };
                                if let Some(flag) = res {
                                    let bval = StaticVal::Bool(flag);
                                    if let (Some(co), Some(lw), Some(rw)) =
                                        (env.co_pairs, lhs.witnesses_for(a), rhs.witnesses_for(b))
                                    {
                                        if lw.overflow || rw.overflow {
                                            out.insert(bval);
                                            if let Some(ref mut w_list) = out_w {
                                                Self::mark_witness_overflow(w_list, bval);
                                            }
                                        } else {
                                            let mut any_ok = false;
                                            for la in self.meter.each(&lw.conjs) {
                                                for rb in self.meter.each(&rw.conjs) {
                                                    if Self::witnesses_compatible(co, la, rb) {
                                                        any_ok = true;
                                                        if let Some(ref mut w_list) = out_w {
                                                            Self::push_witness_entry(
                                                                w_list,
                                                                bval,
                                                                Self::merge_witness_conj(la, rb),
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                            if any_ok {
                                                out.insert(bval);
                                            }
                                        }
                                    } else {
                                        out.insert(bval);
                                        if let Some(ref mut w_list) = out_w {
                                            Self::mark_witness_overflow(w_list, bval);
                                        }
                                    }
                                }
                            }
                        }
                        values.push(EvalVal { set: out, witnesses: out_w });
                    }
                    EvalTask::FinishIf(then, otherwise) => {
                        let cond = values.pop().unwrap_or_default();
                        let want_then = cond.set.can_be_true();
                        let want_else = cond.set.can_be_false();
                        match (want_then, want_else) {
                            (true, false) => tasks.push(EvalTask::Expr(then)),
                            (false, true) => tasks.push(EvalTask::Expr(otherwise)),
                            (true, true) => {
                                tasks.push(EvalTask::FinishIfCombine);
                                tasks.push(EvalTask::Expr(otherwise));
                                tasks.push(EvalTask::Expr(then));
                            }
                            (false, false) => values.push(EvalVal::default()),
                        }
                    }
                    EvalTask::FinishIfCombine => {
                        let else_val = values.pop().unwrap_or_default();
                        let mut then_val = values.pop().unwrap_or_default();
                        then_val.set.union_with(&else_val.set);
                        then_val.witnesses = None;
                        values.push(then_val);
                    }
                }
            }

            values.pop().unwrap_or_default()
        }

        fn push_unique_span(&self, spans: &mut Vec<Extent>, extent: Extent) {
            self.meter.charge(spans.len());
            if !spans.contains(&extent) {
                spans.push(extent);
            }
        }

        fn change_start_words(&self, task: &TaskDecl) -> String {
            if let Some(duration) = self.first_duration(&task.when) {
                return duration_words(duration);
            }
            sentence_case(&task.name.text)
        }

        fn first_duration(&self, expr: &Expr) -> Option<Duration> {
            let mut waiting = vec![expr];
            while let Some(current) = waiting.pop() {
                if !self.meter.charge(1) {
                    return None;
                }
                if let ExprKind::Duration(duration) = current.kind {
                    return Some(duration);
                }
                let mut parts = Vec::new();
                current.each_part(&mut |part| parts.push(part));
                for part in self.meter.each(parts.into_iter().rev()) {
                    waiting.push(part);
                }
            }
            None
        }
    }

    fn expr_has_top_level_or(mut expr: &Expr) -> bool {
        loop {
            match &expr.kind {
                ExprKind::As(inner) => expr = inner,
                ExprKind::Binary { operator: Operator::Or, .. } | ExprKind::If { .. } => return true,
                _ => return false,
            }
        }
    }

    fn wait_schedule_info(root_file: usize, schedule: Schedule) -> Option<(String, Extent)> {
        match schedule {
            Schedule::After(duration) => Some((duration_words(duration), at(root_file, duration.span))),
            Schedule::AfterNext(time) => Some((time_of_day_words(time), at(root_file, time.span))),
            Schedule::Every(duration) => Some((every_words(duration), at(root_file, duration.span))),
            Schedule::Change => None,
        }
    }

    fn give_up_schedule_words(schedule: Schedule) -> Option<String> {
        match schedule {
            Schedule::After(duration) => Some(format!("After {}, end", duration_words(duration))),
            Schedule::AfterNext(time) => Some(format!("At {}, end", time_of_day_words(time))),
            Schedule::Every(duration) => Some(format!("{}, end", every_words(duration))),
            Schedule::Change => None,
        }
    }

    fn every_words(duration: Duration) -> String {
        if duration.count == 1 {
            match duration.unit {
                Unit::Milliseconds => "Every 1 ms".to_owned(),
                Unit::Seconds => "Every second".to_owned(),
                Unit::Minutes => "Every minute".to_owned(),
                Unit::Hours => "Every hour".to_owned(),
                Unit::Days => "Every day".to_owned(),
            }
        } else {
            let unit = match duration.unit {
                Unit::Milliseconds => "ms",
                Unit::Seconds => "s",
                Unit::Minutes => "min",
                Unit::Hours => "h",
                Unit::Days => "d",
            };
            format!("Every {} {unit}", duration.count)
        }
    }

    fn ms_duration_words(ms: i64) -> String {
        const DAY_MS: i64 = 86_400_000;
        const HOUR_MS: i64 = 3_600_000;
        const MIN_MS: i64 = 60_000;
        if ms >= DAY_MS && ms.checked_rem(DAY_MS) == Some(0) {
            format!("{}d", ms.saturating_div(DAY_MS))
        } else if ms >= HOUR_MS && ms.checked_rem(HOUR_MS) == Some(0) {
            format!("{}h", ms.saturating_div(HOUR_MS))
        } else if ms >= MIN_MS && ms.checked_rem(MIN_MS) == Some(0) {
            format!("{}m", ms.saturating_div(MIN_MS))
        } else {
            format!("{ms}ms")
        }
    }

    fn duration_words(duration: Duration) -> String {
        let unit = match duration.unit {
            Unit::Milliseconds => "ms",
            Unit::Seconds => "s",
            Unit::Minutes => "m",
            Unit::Hours => "h",
            Unit::Days => "d",
        };
        format!("{} {unit}", duration.count)
    }

    fn time_of_day_words(time: TimeOfDay) -> String {
        let am_pm = if time.hour < 12 { "am" } else { "pm" };
        let h12 = if time.hour == 0 || time.hour == 12 {
            12
        } else if time.hour > 12 {
            time.hour.saturating_sub(12)
        } else {
            time.hour
        };
        if time.minute == 0 {
            format!("{h12} {am_pm}")
        } else {
            format!("{h12}:{:02} {am_pm}", time.minute)
        }
    }

    fn start_words(host: &str, event: &str, once: bool) -> String {
        let bare = host.strip_prefix('$').unwrap_or(event);
        if once && bare == "app_opened" {
            return "First open".to_owned();
        }
        sentence_case(bare)
    }

    fn unwrap_transparent_expr(mut expr: &Expr) -> &Expr {
        loop {
            match &expr.kind {
                ExprKind::As(inner) | ExprKind::Unwrap(inner) => expr = inner,
                _ => return expr,
            }
        }
    }

    fn collect_or_arms<'p>(expr: &'p Expr, out: &mut Vec<&'p Expr>, meter: &Meter) {
        if !meter.charge(1) {
            return;
        }
        match &unwrap_transparent_expr(expr).kind {
            ExprKind::Binary { operator: Operator::Or, left, right } => {
                collect_or_arms(left, out, meter);
                collect_or_arms(right, out, meter);
            }
            _ => out.push(expr),
        }
    }

    fn invert_cmp(op: Operator) -> Operator {
        match op {
            Operator::Equal => Operator::NotEqual,
            Operator::NotEqual => Operator::Equal,
            Operator::Less => Operator::AtLeast,
            Operator::AtMost => Operator::Greater,
            Operator::Greater => Operator::AtMost,
            Operator::AtLeast => Operator::Less,
            other => other,
        }
    }

    fn flip_cmp(op: Operator) -> Operator {
        match op {
            Operator::Less => Operator::Greater,
            Operator::AtMost => Operator::AtLeast,
            Operator::Greater => Operator::Less,
            Operator::AtLeast => Operator::AtMost,
            other => other,
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum CondKind {
        Atom,
        And,
        AndTrailingOr,
        Or,
    }

    fn is_plain_word_text(text: &str) -> bool {
        !text.bytes().any(|b| {
            matches!(b, b'(' | b')' | b'=' | b'.' | b'"' | b'<' | b'>' | b'!' | b'[' | b']' | b'\n' | b'\r')
        })
    }

    fn is_plain_literal_text(text: &str) -> bool {
        if text.is_empty() || !is_plain_word_text(text) || text.bytes().any(|b| b.is_ascii_whitespace()) {
            return false;
        }
        !matches!(
            text.to_ascii_lowercase().as_str(),
            "unset" | "set" | "empty" | "true" | "false" | "not" | "and" | "or" | "either" | "none"
        )
    }

    fn humanize_ident(name: &str) -> String {
        name.trim_start_matches('$').replace('_', " ")
    }

    fn capitalize_first(text: &str) -> String {
        let mut chars = text.chars();
        match chars.next() {
            Some(first) => {
                let mut out = String::with_capacity(text.len());
                for upper in first.to_uppercase() {
                    out.push(upper);
                }
                out.push_str(chars.as_str());
                out
            }
            None => String::new(),
        }
    }

    fn sentence_case(name: &str) -> String {
        let spaced = name.trim_start_matches('$').replace(['_', '-'], " ");
        let mut chars = spaced.chars();
        match chars.next() {
            Some(first) => {
                let mut out = String::with_capacity(spaced.len());
                for upper in first.to_uppercase() {
                    out.push(upper);
                }
                for rest in chars {
                    for lower in rest.to_lowercase() {
                        out.push(lower);
                    }
                }
                out
            }
            None => String::new(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::{Header, check, emit_for_host};

    /// A `:checked` or `:disabled` part that sets `font` marks only the
    /// size or weight it fills as parted: an explicit `font-size` or
    /// `font-weight` on the tag stays in the map at its line.
    #[test]
    fn explicit_font_size_or_weight_is_not_parted_by_parted_font() {
        let source = "\
routes nav
  thing \"/\"

event client opened()

style CheckedFont
  font=\"body\"
  :checked
    font=\"title1\"

style DisabledFont
  font=\"body\"
  :disabled
    font=\"title1\"

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"thing\"))

  view
    for e in stack(nav) key=e.id
      Thing

component Thing
  state on = false
  state busy = false
  state email = \"\"

  action flip
    on = true

  action keep(text: string)
    email = text

  view
    column
      button \"Size\" role=\"radio\" checked=on font-size=20 class=CheckedFont press=flip
      button \"Weight\" role=\"radio\" checked=on font-weight=700 class=CheckedFont press=flip
      input id=\"size\" value=email change=keep label=\"Size\" disabled=busy font-size=20 class=DisabledFont
      input id=\"weight\" value=email change=keep label=\"Weight\" disabled=busy font-weight=700 class=DisabledFont
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let thing = host.map.components.iter().find(|component| component.name == "Thing").expect("Thing");
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
        let at = |needle: &str| {
            let line = line_of(needle);
            thing.elements.iter().find(|element| element.at.span.start.line == line).expect("the element")
        };

        for (needle, prop) in [
            ("button \"Size\"", "font-size"),
            ("button \"Weight\"", "font-weight"),
            ("input id=\"size\"", "font-size"),
            ("input id=\"weight\"", "font-weight"),
        ] {
            let element = at(needle);
            let line = line_of(needle);
            assert_eq!(element.looks.len(), 1, "{needle}: {:?}", element.looks);
            assert_eq!(element.looks[0].property, prop, "{needle}");
            assert_eq!(element.looks[0].origin, Origin::Literal, "{needle}");
            assert_eq!(element.looks[0].value.span.start.line, line, "{needle}");
        }
    }

    /// The map resolves style origins for properties a `:checked` or
    /// `:disabled` part can replace (leaving `looks` unchanged), and for
    /// longhands covered by a style shorthand such as `padding`, while
    /// returning none for a property no style gives.
    #[test]
    fn state_part_and_shorthand_origins_are_resolved_by_the_map() {
        let source = "\
routes nav
  thing \"/\"

event client opened()

style Card
  background-color=#111111
  :checked
    background-color=#222222

style CheckedOnly
  :checked
    background-color=#222222

style Buy
  background-color=#111111
  :disabled
    background-color=#444444

style Padded
  padding=\"0 20\"

style MixedPad
  padding=\"0 20\"
  :checked
    padding-top=8

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"thing\"))

  view
    for e in stack(nav) key=e.id
      Thing

component Thing
  state on = false
  state busy = false

  action flip
    on = true

  view
    column
      button \"Card\" role=\"radio\" checked=on class=Card press=flip
      button \"Only\" role=\"radio\" checked=on class=CheckedOnly press=flip
      button \"Buy\" disabled=busy class=Buy press=flip
      box class=Padded
      button \"Mixed\" role=\"radio\" checked=on class=MixedPad press=flip
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let thing = host.map.components.iter().find(|component| component.name == "Thing").expect("Thing");
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
        let at = |needle: &str| {
            let line = line_of(needle);
            thing.elements.iter().find(|element| element.at.span.start.line == line).expect("the element")
        };

        // Base + `:checked` background-color: omitted from `looks`, resolved via `state_looks`.
        let card = at("button \"Card\"");
        assert!(card.looks.is_empty(), "{:?}", card.looks);
        assert_eq!(
            card.origin_of("background-color"),
            Some(PropertyOrigin::State {
                style: "Card",
                member: Extent { file: 0, span: card.state_looks[0].member.span },
                token: None,
                parts: vec![StylePartKind::Checked],
                own: None,
            })
        );
        assert_eq!(card.state_looks[0].member.span.start.line, line_of("background-color=#111111"));
        // Control: property no style gives has no origin.
        assert_eq!(card.origin_of("height"), None);

        // `:checked`-only background-color (no base line in style).
        let only = at("button \"Only\"");
        assert!(only.looks.is_empty(), "{:?}", only.looks);
        match only.origin_of("background-color") {
            Some(PropertyOrigin::State { style, member, parts, own, .. }) => {
                assert_eq!(style, "CheckedOnly");
                assert_eq!(member.span.start.line, line_of("style CheckedOnly") + 2);
                assert_eq!(parts, vec![StylePartKind::Checked]);
                assert!(own.is_none());
            }
            other => panic!("expected CheckedOnly state origin, got {other:?}"),
        }

        // Base + `:disabled` background-color.
        let buy = at("button \"Buy\"");
        assert!(buy.looks.is_empty(), "{:?}", buy.looks);
        match buy.origin_of("background-color") {
            Some(PropertyOrigin::State { style, parts, own, .. }) => {
                assert_eq!(style, "Buy");
                assert_eq!(parts, vec![StylePartKind::Disabled]);
                assert!(own.is_none());
            }
            other => panic!("expected Buy state origin, got {other:?}"),
        }

        // Shorthand `padding` in style resolves longhand `padding-top`.
        let padded = at("box class=Padded");
        match padded.origin_of("padding-top") {
            Some(PropertyOrigin::Look(look)) => {
                assert_eq!(look.property, "padding");
                assert!(matches!(&look.origin, Origin::Style { style, .. } if style == "Padded"));
            }
            other => panic!("expected Padded shorthand look, got {other:?}"),
        }
        assert_eq!(padded.origin_of("height"), None);

        // Base `padding` + `:checked { padding-top=8 }`: only `padding-top` and `padding` carry `:checked`, not `padding-bottom`.
        let mixed = at("button \"Mixed\"");
        match mixed.origin_of("padding-top") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "MixedPad");
                assert_eq!(parts, vec![StylePartKind::Checked]);
            }
            other => panic!("expected MixedPad checked padding-top, got {other:?}"),
        }
        match mixed.origin_of("padding-bottom") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "MixedPad");
                assert!(parts.is_empty(), "padding-bottom is not in :checked: {parts:?}");
            }
            other => panic!("expected MixedPad unparted padding-bottom, got {other:?}"),
        }
        match mixed.origin_of("padding") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "MixedPad");
                assert_eq!(parts, vec![StylePartKind::Checked]);
            }
            other => panic!("expected MixedPad checked padding shorthand, got {other:?}"),
        }
    }

    /// Proves the actual compiler rule when an element's own tag sets a
    /// property that its style's `:checked` or `:disabled` part also sets:
    /// the tag's value overrides the style's base look (unchecked/enabled),
    /// while the style's `:checked` and `:disabled` parts still win in
    /// those states.
    #[test]
    fn tag_attribute_beside_state_part_keeps_state_part_in_that_state() {
        let source = "\
routes nav
  thing \"/\"

event client opened()

style Card
  background-color=#111111
  :checked
    background-color=#222222
  :disabled
    background-color=#444444

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"thing\"))

  view
    for e in stack(nav) key=e.id
      Thing

component Thing
  state on = false
  state busy = false

  action flip
    on = true

  view
    column
      button \"Dynamic\" role=\"radio\" checked=on class=Card background-color=#333333 press=flip
      button \"Checked\" role=\"radio\" checked=true class=Card background-color=#333333 press=flip
      button \"Unchecked\" role=\"radio\" checked=false class=Card background-color=#333333 press=flip
      button \"Disabled\" disabled=true class=Card background-color=#333333 press=flip
      button \"Busy\" disabled=busy class=Card background-color=#333333 press=flip
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();

        let decl = program.components.iter().find(|component| component.name.text == "Thing").expect("Thing");
        let mut nodes = Nodes::default();
        walk(&decl.view, &mut nodes);
        let decl_at = |needle: &str| {
            let line = line_of(needle);
            nodes.elements.iter().copied().find(|element| element.span.start.line == line).expect("element decl")
        };
        fn bg_of(element: &ElementDecl) -> &AttributeDecl {
            element.attributes.iter().find(|attribute| attribute.name.text == "background-color").expect("background-color")
        }

        // Dynamic `checked=on`: checker folds `:checked` (#222222) over the tag's own literal (#333333).
        let dynamic = decl_at("button \"Dynamic\"");
        match &bg_of(dynamic).value {
            Shown::Chosen { then, otherwise, .. } => {
                assert!(matches!(then.as_ref(), Shown::Color(colors) if colors.light == "#222222"), "{then:?}");
                assert!(matches!(otherwise.as_ref(), Shown::Color(colors) if colors.light == "#333333"), "{otherwise:?}");
            }
            other => panic!("expected Chosen(on, #222222, #333333), got {other:?}"),
        }

        // Constant `checked=true`: `:checked` (#222222) wins over the tag's `#333333`.
        let always_checked = decl_at("button \"Checked\"");
        assert!(matches!(&bg_of(always_checked).value, Shown::Color(colors) if colors.light == "#222222"));

        // Constant `checked=false`: tag's `#333333` applies.
        let unchecked = decl_at("button \"Unchecked\"");
        assert!(matches!(&bg_of(unchecked).value, Shown::Color(colors) if colors.light == "#333333"));

        // Constant `disabled=true`: `:disabled` (#444444) wins over the tag's `#333333`.
        let always_disabled = decl_at("button \"Disabled\"");
        let (shown, part) = bg_of(always_disabled).held(always_disabled.disabled.as_ref());
        assert!(part.is_none());
        assert!(matches!(shown, Shown::Color(colors) if colors.light == "#444444"));

        // Dynamic `disabled=busy`: enabled uses tag's `#333333`, disabled uses `:disabled`'s `#444444`.
        let busy = decl_at("button \"Busy\"");
        let (shown, part) = bg_of(busy).held(busy.disabled.as_ref());
        assert!(matches!(shown, Shown::Color(colors) if colors.light == "#333333"));
        let (_, disabled_shown) = part.expect("disabled branch");
        assert!(matches!(disabled_shown, Shown::Color(colors) if colors.light == "#444444"));

        // Emitter confirms runtime bindings exist for the two dynamic state-part elements
        // and not for the three statically resolved ones.
        let tables = host.plan.tables();
        let thing_map = host.map.components.iter().find(|component| component.name == "Thing").expect("Thing map");
        let has_bg_binding = |needle: &str| {
            let line = line_of(needle);
            let object = thing_map.elements.iter().find(|element| element.at.span.start.line == line).expect("mapped").object;
            let Some(object) = object else { return false };
            tables.bindings.iter().any(|binding| {
                binding.component == thing_map.component
                    && binding.object == object
                    && tables.string(binding.key).is_some_and(|name| name == "background-color")
            })
        };
        assert!(has_bg_binding("button \"Dynamic\""), "dynamic checked must emit runtime binding");
        assert!(has_bg_binding("button \"Busy\""), "dynamic disabled must emit runtime binding");
        assert!(!has_bg_binding("button \"Checked\""), "checked=true resolves statically to :checked");
        assert!(!has_bg_binding("button \"Unchecked\""), "checked=false resolves statically to tag");
        assert!(!has_bg_binding("button \"Disabled\""), "disabled=true resolves statically to :disabled");
    }

    /// A component use carries each written argument with its prop index,
    /// name, type, value extent, and origin; a `text`'s words carry
    /// `literal`, `expression`, `argument`, or `row`.
    #[test]
    fn use_arguments_and_text_content_origins_are_mapped_and_serialized() {
        let source = "\
routes nav
  paywall \"/\"

event client opened()

shape Plan
  id: string
  name: string

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"paywall\"))

  view
    for e in stack(nav) key=e.id
      Paywall(title=\"Choose\", plans=[Plan(id=\"a\", name=\"Annual\")])

component Paywall
  props
    title: string
    plans: Plan[]

  state flag = false

  action pick
    flag = not flag

  view
    column
      text title
      text (flag ? \"On\" : \"Off\")
      PlanCard(name=title, price=\"$39.99\", featured=true, count=3, tier=\"annual\", press=pick)
      for plan in plans key=plan.id
        RowCard(name=plan.name, price=\"$19.99\")

component PlanCard
  props
    name: string
    price: string
    featured: boolean
    count: number
    tier: enum<\"annual\", \"monthly\">
    press: action

  view
    button press=press
      text name
      text price
      text \"Static\"
      text (featured ? \"Best\" : \"Regular\")
      box width=count
      text (tier == \"annual\" ? \"Year\" : \"Month\")

component RowCard
  props
    name: string
    price: string

  view
    column
      text name
      text price
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
        let component = |name: &str| map.components.iter().find(|one| one.name == name).expect(name);

        let paywall = component("Paywall");
        let plan_card = component("PlanCard");
        let row_card = component("RowCard");

        // Paywall's own text words: prop from route (`argument 0`) and `if` (`expression`).
        let title_text = paywall.elements.iter().find(|el| el.at.span.start.line == line_of("text title")).expect("title");
        let title_words = title_text.content.expect("title words");
        assert!(!title_words.literal);
        assert_eq!(title_words.origin, WordsOrigin::Argument { prop: 0 });

        let flag_text = paywall.elements.iter().find(|el| el.at.span.start.line == line_of("text (flag")).expect("flag");
        let flag_words = flag_text.content.expect("flag words");
        assert!(!flag_words.literal);
        assert_eq!(flag_words.origin, WordsOrigin::Expression);

        // PlanCard is used directly (not in a `for`): `name` and `price` are `argument`, `"Static"` is `literal`, `if` is `expression`.
        let card_name = plan_card.elements.iter().find(|el| el.at.span.start.line == line_of("      text name")).expect("card name");
        assert_eq!(card_name.content.expect("card name words").origin, WordsOrigin::Argument { prop: 0 });
        let card_price = plan_card.elements.iter().find(|el| el.at.span.start.line == line_of("      text price")).expect("card price");
        assert_eq!(card_price.content.expect("card price words").origin, WordsOrigin::Argument { prop: 1 });
        let card_static = plan_card.elements.iter().find(|el| el.at.span.start.line == line_of("text \"Static\"")).expect("static");
        let static_words = card_static.content.expect("static words");
        assert!(static_words.literal);
        assert_eq!(static_words.origin, WordsOrigin::Literal);
        let card_featured = plan_card.elements.iter().find(|el| el.at.span.start.line == line_of("text (featured")).expect("featured");
        assert_eq!(card_featured.content.expect("featured words").origin, WordsOrigin::Expression);

        // RowCard is used only in `for`: its `name` and `price` words are `row`.
        assert_eq!(row_card.elements[1].content.expect("row name").origin, WordsOrigin::Row { prop: 0 });
        assert_eq!(row_card.elements[2].content.expect("row price").origin, WordsOrigin::Row { prop: 1 });

        // Direct use `PlanCard(...)`: all six arguments with prop index, name, type, line, and origin.
        let direct = paywall.uses.iter().find(|used| used.component == plan_card.component).expect("PlanCard use");
        let direct_args: Vec<(u32, &str, ArgumentType, ArgumentOrigin, u32)> = direct
            .arguments
            .iter()
            .map(|arg| (arg.prop, arg.name.as_str(), arg.ty, arg.origin, arg.value.span.start.line))
            .collect();
        let direct_line = line_of("PlanCard(name=title");
        assert_eq!(
            direct_args,
            vec![
                (0, "name", ArgumentType::String, ArgumentOrigin::Argument { prop: 0 }, direct_line),
                (1, "price", ArgumentType::String, ArgumentOrigin::Literal, direct_line),
                (2, "featured", ArgumentType::Boolean, ArgumentOrigin::Literal, direct_line),
                (3, "count", ArgumentType::Number, ArgumentOrigin::Literal, direct_line),
                (4, "tier", ArgumentType::Enum, ArgumentOrigin::Literal, direct_line),
                (5, "press", ArgumentType::Action, ArgumentOrigin::Action, direct_line),
            ]
        );

        // `for` row use `RowCard(name=plan.name, price="$19.99")`.
        let row_use = paywall.uses.iter().find(|used| used.component == row_card.component).expect("RowCard use");
        let row_line = line_of("RowCard(name=plan.name");
        let row_args: Vec<(u32, &str, ArgumentType, ArgumentOrigin, u32)> = row_use
            .arguments
            .iter()
            .map(|arg| (arg.prop, arg.name.as_str(), arg.ty, arg.origin, arg.value.span.start.line))
            .collect();
        assert_eq!(
            row_args,
            vec![
                (0, "name", ArgumentType::String, ArgumentOrigin::Expression, row_line),
                (1, "price", ArgumentType::String, ArgumentOrigin::Literal, row_line),
            ]
        );

        let json = map.json();
        assert!(json.contains("\"arguments\":[{\"prop\":0,\"name\":\"name\",\"type\":\"string\""), "{json}");
        assert!(json.contains("\"type\":\"enum\""), "{json}");
        assert!(json.contains("\"origin\":{\"kind\":\"action\"}"), "{json}");
        assert!(json.contains("\"origin\":{\"kind\":\"row\",\"prop\":1}"), "{json}");
    }

    /// A `keyframes` block written with headings lists each heading's frames
    /// with the heading's `id`, earliest first within each heading, and
    /// elements keyed by a heading carry that heading on their animation
    /// (UNIV-8112 item 2).
    #[test]
    fn headed_keyframes_block_lists_frames_and_element_headings() {
        let source = "\
routes nav
  card \"/\"

event client opened()

keyframes entrance
  \"hero\"
    300ms opacity=1
      translate=\"0 0\"
    0ms opacity=0 translate=\"0 16\" animation-timing-function=\"ease-in\"
  \"cta\"
    0ms opacity=0
    450ms opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      Card

component Card
  view
    column animation=\"entrance 450ms ease-out\"
      text \"Welcome\" id=\"hero\"
      button \"Start\" id=\"cta\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();

        assert_eq!(map.keyframes.len(), 1);
        let block = &map.keyframes[0];
        assert_eq!(block.name, "entrance");
        assert!(block.timed);
        let listed: Vec<(Option<&str>, f64, u32, bool)> = block
            .frames
            .iter()
            .map(|frame| (frame.heading.as_deref(), frame.time, frame.at.span.start.line, frame.curve.is_some()))
            .collect();
        let exact_line = |needle: &str| u32::try_from(source.lines().position(|line| line.trim() == needle).expect("the exact line") + 1).unwrap();
        assert_eq!(
            listed,
            vec![
                (Some("hero"), 0.0, line_of("0ms opacity=0 translate"), true),
                (Some("hero"), 300.0, line_of("300ms opacity=1"), false),
                (Some("cta"), 0.0, exact_line("0ms opacity=0"), false),
                (Some("cta"), 450.0, line_of("450ms opacity=1"), false),
            ]
        );
        // Multi-line headed frame spans both its lines.
        assert_eq!(block.frames[1].at.span.end.line, line_of("translate=\"0 0\""));

        let card = map.components.iter().find(|comp| comp.name == "Card").expect("Card");
        let col = card.elements.iter().find(|el| el.tag == "column").expect("column");
        let hero = card.elements.iter().find(|el| el.tag == "text").expect("hero");
        let cta = card.elements.iter().find(|el| el.tag == "button").expect("cta");
        // Player without its own heading carries the block with `heading: None`.
        assert_eq!(col.animation.as_ref().map(|a| (a.keyframes, a.heading.as_deref())), Some((0, None)));
        // Joined children carry the block and their own heading `id`.
        assert_eq!(hero.animation.as_ref().map(|a| (a.keyframes, a.heading.as_deref())), Some((0, Some("hero"))));
        assert_eq!(cta.animation.as_ref().map(|a| (a.keyframes, a.heading.as_deref())), Some((0, Some("cta"))));

        let json = map.json();
        assert!(json.contains("\"heading\":\"hero\",\"at\":"), "{json}");
        assert!(json.contains("\"heading\":\"cta\",\"at\":"), "{json}");
        assert!(json.contains("\"keyframes\":0,\"heading\":\"hero\""), "{json}");
    }

    /// Elements and component uses after a paragraph of styled runs keep
    /// their own source extents, parent links, and box local ids: runs draw
    /// inside the paragraph's box and have no map entries of their own
    /// (UNIV-8137).
    #[test]
    fn map_stays_in_step_after_a_paragraph_of_runs() {
        let source = "\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      Card

component Badge
  view
    text \"Pro\"

component Card
  state picked = false

  action choose
    picked = true

  view
    column
      text font-size=16
        text \"Start free. \"
        text \"$4.99\" font-weight=700
      button id=\"cta\" press=choose
        text \"Continue\"
      row
        Badge
      text \"Footer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();

        let card = host.map.components.iter().find(|comp| comp.name == "Card").expect("Card");
        let tags: Vec<&str> = card.elements.iter().map(|el| el.tag.as_str()).collect();
        assert_eq!(tags, vec!["column", "text", "button", "text", "row", "text"], "paragraph covers its runs; button, row, and trailing text follow in order");

        let col = &card.elements[0];
        let paragraph = &card.elements[1];
        let button = &card.elements[2];
        let label = &card.elements[3];
        let row = &card.elements[4];
        let footer = &card.elements[5];

        assert_eq!(paragraph.at.span.start.line, line_of("text font-size=16"));
        assert_eq!(paragraph.parent, Some(col.key.element));
        assert_eq!(button.at.span.start.line, line_of("button id=\"cta\""));
        assert_eq!(button.parent, Some(col.key.element));
        assert_eq!(label.at.span.start.line, line_of("text \"Continue\""));
        assert_eq!(label.parent, Some(button.key.element));
        assert_eq!(row.at.span.start.line, line_of("      row"));
        assert_eq!(row.parent, Some(col.key.element));
        assert_eq!(footer.at.span.start.line, line_of("text \"Footer\""));
        assert_eq!(footer.parent, Some(col.key.element));
        assert_eq!(card.uses.len(), 1);
        assert_eq!(card.uses[0].parent, Some(row.key.element));
    }

    /// Stillwater's Paywall receives `headline_text` derived from
    /// `assigned("headline")` with 2 cases; Offer, Thanks, Done and PlanCard
    /// do not depend on an experiment.
    #[test]
    fn stillwater_paywall_has_headline_versions_and_others_have_none() {
        let files = [
            ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
            ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
            ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
            ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
            ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
        ];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "stillwater", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let versions_of = |name: &str| {
            host.map
                .components
                .iter()
                .find(|comp| comp.name == name)
                .unwrap_or_else(|| panic!("component {name} missing"))
                .versions
                .clone()
        };

        assert_eq!(versions_of("Paywall"), Some(MapVersions { experiment: "headline".to_owned(), cases: 2 }));
        assert_eq!(versions_of("Offer"), None);
        assert_eq!(versions_of("Thanks"), None);
        assert_eq!(versions_of("Done"), None);
        assert_eq!(versions_of("PlanCard"), None);

        let json = host.map.json();
        assert!(json.contains("\"versions\":{\"experiment\":\"headline\",\"cases\":2}"), "{json}");
    }

    /// Direct `assigned(...)` fills, chained `derive`s and multiple
    /// experiments on one presented component (taking the first in prop order).
    #[test]
    fn versions_follow_direct_resource_chained_derive_and_first_experiment() {
        let source = "\
use assigned from \"nuxie/experiments\"

routes nav
  direct \"/\"
  chained \"/chained\"
  multi \"/multi\"
  plain \"/plain\"

event client opened()

component App
  resource tier: enum<\"free\", \"plus\", \"pro\"> = assigned(\"tier\")
  resource copy: enum<\"short\", \"long\"> = assigned(\"copy\")

  derive tier_step = tier == \"free\" ? \"Free\" : tier == \"plus\" ? \"Plus\" : \"Pro\"

  derive tier_label = `Plan: ${tier_step}`

  on opened
    begin

  action begin
    nav = push(nav, path(\"direct\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"direct\"
        Direct(tier=tier)
      if e.name == \"chained\"
        Chained(label=tier_label)
      if e.name == \"multi\"
        Multi(first=copy, second=tier_label)
      if e.name == \"plain\"
        Plain(title=\"Static\")

component Direct
  props
    tier: enum<\"free\", \"plus\", \"pro\">
  view
    text (tier == \"free\" ? \"Free\" : \"Paid\")

component Chained
  props
    label: string
  view
    text label

component Multi
  props
    first: enum<\"short\", \"long\">
    second: string
  view
    column
      text (first == \"short\" ? \"S\" : \"L\")
      text second

component Plain
  props
    title: string
  view
    text title
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "versions", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let versions_of = |name: &str| {
            host.map
                .components
                .iter()
                .find(|comp| comp.name == name)
                .unwrap_or_else(|| panic!("component {name} missing"))
                .versions
                .clone()
        };

        assert_eq!(versions_of("Direct"), Some(MapVersions { experiment: "tier".to_owned(), cases: 3 }));
        assert_eq!(versions_of("Chained"), Some(MapVersions { experiment: "tier".to_owned(), cases: 3 }));
        assert_eq!(versions_of("Multi"), Some(MapVersions { experiment: "copy".to_owned(), cases: 2 }));
        assert_eq!(versions_of("Plain"), None);
    }

    /// With both a shorthand and an exact longhand on the tag (`padding=10
    /// padding-top=20`) beside a style `:checked` `padding-top`, `state_looks`
    /// records the exact `padding-top` own look rather than the `padding`
    /// shorthand (UNIV-8078 finding 1).
    #[test]
    fn state_look_prefers_exact_own_longhand_over_preceding_shorthand() {
        let source = "\
routes nav
  card \"/\"

event client opened()

style Card
  padding-top=8
  :checked
    padding-top=30

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      CardView

component CardView
  state on = false

  action flip
    on = true

  view
    column
      button \"Plan\" role=\"radio\" checked=on class=Card padding=10 padding-top=20 press=flip
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let card = host.map.components.iter().find(|comp| comp.name == "CardView").expect("CardView");
        let button = card.elements.iter().find(|el| el.tag == "button").expect("button");
        match button.origin_of("padding-top") {
            Some(PropertyOrigin::State { style, parts, own, .. }) => {
                assert_eq!(style, "Card");
                assert_eq!(parts, vec![StylePartKind::Checked]);
                assert_eq!(own.map(|look| look.property.as_str()), Some("padding-top"));
            }
            other => panic!("expected State with exact own padding-top, got {other:?}"),
        }
    }

    /// When a style's `:checked` or `:disabled` part only sets `font=`, writing
    /// an explicit `font-size` or `font-weight` on the tag wins in every state
    /// (`check/look.rs::text_style`), so `origin_of("font-size")` omits those
    /// parts; an explicit `font-size` in `:checked` or `:disabled` stays listed
    /// (UNIV-8078 finding 2).
    #[test]
    fn parted_font_omits_state_parts_on_font_size_and_weight_but_keeps_explicit_parts() {
        let source = "\
routes nav
  card \"/\"

event client opened()

style FontOnly
  font=\"body\"
  :checked
    font=\"title1\"
  :disabled
    font=\"caption1\"

style MixedFont
  font=\"body\"
  :checked
    font=\"title1\"
  :disabled
    font-size=14

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      CardView

component CardView
  state on = false
  state busy = false

  action flip
    on = true

  view
    column
      button \"A\" role=\"radio\" checked=on disabled=busy class=FontOnly press=flip
      button \"B\" role=\"radio\" checked=on disabled=busy class=MixedFont press=flip
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let card = host.map.components.iter().find(|comp| comp.name == "CardView").expect("CardView");
        let buttons: Vec<&MapElement> = card.elements.iter().filter(|el| el.tag == "button").collect();
        assert_eq!(buttons.len(), 2);

        // FontOnly: neither :checked nor :disabled sets font-size/font-weight explicitly.
        match buttons[0].origin_of("font-size") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "FontOnly");
                assert!(parts.is_empty(), "expected no state parts from font=, got {parts:?}");
            }
            other => panic!("expected State for font-size on FontOnly, got {other:?}"),
        }
        match buttons[0].origin_of("font-weight") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "FontOnly");
                assert!(parts.is_empty(), "expected no state parts from font=, got {parts:?}");
            }
            other => panic!("expected State for font-weight on FontOnly, got {other:?}"),
        }
        // Writing `font` itself still keeps both parts.
        match buttons[0].origin_of("font") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "FontOnly");
                assert_eq!(parts, vec![StylePartKind::Checked, StylePartKind::Disabled]);
            }
            other => panic!("expected State for font on FontOnly, got {other:?}"),
        }

        // MixedFont: :checked is from `font=`, :disabled is explicit `font-size=14`.
        match buttons[1].origin_of("font-size") {
            Some(PropertyOrigin::State { style, parts, .. }) => {
                assert_eq!(style, "MixedFont");
                assert_eq!(parts, vec![StylePartKind::Disabled]);
            }
            other => panic!("expected State with Disabled only for font-size on MixedFont, got {other:?}"),
        }
    }

    /// Each element, component use, and `for` row use in the map carries its
    /// authored literal `id=`, and `None` when none is written or when `id=`
    /// is an expression (filling a component prop of that name; on an element,
    /// a non-literal `id=` is refused by `id.not_text`) (UNIV-7936).
    #[test]
    fn elements_and_uses_carry_authored_literal_ids() {
        let source = "\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      Card

component PlanCard
  view
    box width=100 height=40

component RowCard
  props
    name: string
  view
    text name

component IdPropCard
  props
    id: string
  view
    text id

component Card
  state dynamic_id = \"computed\"
  state items = [\"a\", \"b\"]

  view
    column
      text \"Ready\" id=\"status\"
      text \"Plain\"
      PlanCard id=\"plan\"
      IdPropCard(id=dynamic_id)
      for item in items key=item
        RowCard(name=item) id=\"row\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
        let component = |name: &str| map.components.iter().find(|one| one.name == name).expect(name);

        let card = component("Card");
        let plan_card = component("PlanCard");
        let id_prop_card = component("IdPropCard");
        let row_card = component("RowCard");

        let status = card.elements.iter().find(|el| el.at.span.start.line == line_of("text \"Ready\"")).expect("status");
        let plain = card.elements.iter().find(|el| el.at.span.start.line == line_of("text \"Plain\"")).expect("plain");
        let plan_use = card.uses.iter().find(|used| used.component == plan_card.component).expect("PlanCard use");
        let expr_id_use = card.uses.iter().find(|used| used.component == id_prop_card.component).expect("IdPropCard use");
        let row_use = card.uses.iter().find(|used| used.component == row_card.component).expect("RowCard use");

        assert_eq!(status.id.as_deref(), Some("status"));
        assert_eq!(plain.id, None);
        assert_eq!(plan_use.id.as_deref(), Some("plan"));
        assert_eq!(expr_id_use.id, None);
        assert_eq!(row_use.id.as_deref(), Some("row"));

        let json = map.json();
        assert!(json.contains("\"tag\":\"text\",\"id\":\"status\""), "{json}");
        assert!(json.contains("\"id\":\"plan\""), "{json}");
        assert!(json.contains("\"id\":\"row\""), "{json}");
        assert!(!json.contains("\"id\":\"computed\""), "{json}");
        assert!(!json.contains("\"id\":null"), "{json}");

        // On an element, an `id=` worked out from an expression is refused.
        let expr_id_element = source.replace("text \"Plain\"", "text \"Plain\" id=dynamic_id");
        let bad_files = [("main.pr", expr_id_element.as_str())];
        let refused = check(&bad_files, "main").expect_err("expression id on an element is refused");
        assert!(
            refused.refusals.iter().any(|one| one.id == "id.not_text"),
            "{}",
            refused.text(&bad_files)
        );
    }

    /// Each component prop carries its `ArgumentType` and declared enum case
    /// names, each component lists its own state slots with type, cases and
    /// source extent, and both orders agree with `Tables::props_of` and
    /// `Tables::component_slots_of` (UNIV-8102).
    #[test]
    fn props_carry_types_and_cases_and_component_lists_own_state_in_table_order() {
        let source = "\
routes nav
  card \"/\"

event client opened()

component App
  state fallback_tier: enum<\"free\", \"starter\", \"pro\"> = \"free\"

  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  action chosen
    fallback_tier = \"pro\"

  view
    for e in stack(nav) key=e.id
      Card(featured=true, tier=fallback_tier, title=\"Annual\", press=chosen, tags=[\"best\"])

component Badge
  view
    text \"New\"

component Card
  props
    featured: boolean
    tier: enum<\"pro\", \"starter\", \"free\">
    title: string
    press: action
    tags: string[]

  state expanded = false
  state tab: enum<\"plans\", \"faq\"> = \"plans\"
  state count = 0

  action toggle
    expanded = not expanded

  view
    column
      Badge
      button press=press
        text title
        text (featured ? \"Featured\" : \"Standard\")
        text (tier == \"pro\" ? \"Pro\" : \"Other\")
      button press=toggle
        text (expanded ? \"Open\" : \"Closed\")
        text (tab == \"plans\" ? \"Plans\" : \"FAQ\")
        box width=count
      for tag in tags key=tag
        Badge
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let tables = host.plan.tables();
        let line_of = |needle: &str| u32::try_from(source.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
        let component = |name: &str| map.components.iter().find(|one| one.name == name).expect(name);

        let card = component("Card");
        let badge = component("Badge");

        // Props carry type and declared enum cases (ignoring an earlier enum with the same set in another order).
        let props_summary: Vec<(&str, ArgumentType, Vec<&str>)> = card
            .props
            .iter()
            .map(|prop| (prop.name.as_str(), prop.ty, prop.cases.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            props_summary,
            vec![
                ("featured", ArgumentType::Boolean, vec![]),
                ("tier", ArgumentType::Enum, vec!["pro", "starter", "free"]),
                ("title", ArgumentType::String, vec![]),
                ("press", ArgumentType::Action, vec![]),
                ("tags", ArgumentType::Other, vec![]),
            ]
        );

        // Own state carries name, type, declared enum cases, and extent of each `state` line.
        let state_summary: Vec<(&str, ArgumentType, Vec<&str>, u32)> = card
            .state
            .iter()
            .map(|slot| (slot.name.as_str(), slot.ty, slot.cases.iter().map(String::as_str).collect(), slot.at.span.start.line))
            .collect();
        assert_eq!(
            state_summary,
            vec![
                ("expanded", ArgumentType::Boolean, vec![], line_of("state expanded = false")),
                ("tab", ArgumentType::Enum, vec!["plans", "faq"], line_of("state tab:")),
                ("count", ArgumentType::Number, vec![], line_of("state count = 0")),
            ]
        );
        assert!(badge.state.is_empty());

        // Order of `props` and `state` matches `Tables::props_of` and `Tables::component_slots_of`.
        let table_props: Vec<&str> = tables
            .props_of(card.component)
            .expect("props_of")
            .iter()
            .map(|row| tables.string(row.name).expect("prop name"))
            .collect();
        let map_props: Vec<&str> = card.props.iter().map(|prop| prop.name.as_str()).collect();
        assert_eq!(map_props, table_props);

        let table_slots: Vec<&str> = tables
            .component_slots_of(card.component)
            .expect("component_slots_of")
            .iter()
            .map(|row| tables.string(row.name).expect("slot name"))
            .collect();
        let map_slots: Vec<&str> = card.state.iter().map(|slot| slot.name.as_str()).collect();
        assert_eq!(map_slots, table_slots);

        // JSON form: prop "type" and optional "cases", component "state" always present.
        let json = map.json();
        assert!(json.contains("\"name\":\"featured\",\"type\":\"boolean\",\"fills\":["), "{json}");
        assert!(json.contains("\"name\":\"tier\",\"type\":\"enum\",\"cases\":[\"pro\",\"starter\",\"free\"],\"fills\":["), "{json}");
        assert!(json.contains("\"name\":\"title\",\"type\":\"string\",\"fills\":["), "{json}");
        assert!(json.contains("\"name\":\"press\",\"type\":\"action\",\"fills\":["), "{json}");
        assert!(json.contains("\"name\":\"tags\",\"type\":\"other\",\"fills\":["), "{json}");
        assert!(json.contains("\"state\":[{\"name\":\"expanded\",\"type\":\"boolean\",\"at\":{"), "{json}");
        assert!(json.contains("{\"name\":\"tab\",\"type\":\"enum\",\"cases\":[\"plans\",\"faq\"],\"at\":{"), "{json}");
        assert!(json.contains("{\"name\":\"count\",\"type\":\"number\",\"at\":{"), "{json}");
        // Badge has no own state: `"state":[]` is still present.
        assert!(json.contains("\"name\":\"Badge\",\"at\":"), "{json}");
        assert!(json.contains("\"props\":[],\"state\":[],\"elements\":["), "{json}");
    }

    /// A `video` element exposes its own values (`file`, `poster`, `fit`,
    /// `autoplay`, `muted`, `loop`) in `looks` with their exact extents and
    /// origins, leaving unwritten optional attributes out and not affecting
    /// non-`video` tags or component uses (UNIV-8244).
    #[test]
    fn video_own_values_are_mapped_with_extents_and_origins() {
        let source = "\
routes nav
  card \"/\"

event client opened()

style Frame
  border-radius=12

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      Card

component Badge
  props
    fit: string
    loop: boolean

  view
    text fit

component Card
  view
    column
      video \"assets/night-sky.mp4\" poster=\"assets/night-sky.jpg\" fit=\"cover\" autoplay=true muted=true loop=true width=320 height=180 class=Frame
      video \"assets/night-sky.mp4\" width=240
      image \"assets/night-sky.jpg\" fit=\"contain\" width=120
      Badge(fit=\"cover\", loop=true)
";
        let files = [("main.pr", source)];
        let assets = [
            crate::Asset { path: "assets/night-sky.jpg", kind: crate::AssetKind::Picture { width: 1280, height: 720 }, bytes: 4_096 },
            crate::Asset { path: "assets/night-sky.mp4", kind: crate::AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
        ];
        let program = crate::check_in(&files, &assets, &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let card = map.components.iter().find(|one| one.name == "Card").expect("Card");
        let videos: Vec<&MapElement> = card.elements.iter().filter(|el| el.tag == "video").collect();
        assert_eq!(videos.len(), 2);

        let cut = |extent: Extent| -> String {
            assert_eq!(extent.file, 0);
            let lines: Vec<&str> = source.lines().collect();
            let line = lines[(extent.span.start.line - 1) as usize];
            assert_eq!(extent.span.start.line, extent.span.end.line);
            let chars: Vec<char> = line.chars().collect();
            chars[(extent.span.start.column - 1) as usize..(extent.span.end.column - 1) as usize].iter().collect()
        };

        let full = videos[0];
        assert_eq!(full.content, None, "video uses looks for file, not text content");
        let props_and_text: Vec<(&str, String, Origin)> = full
            .looks
            .iter()
            .map(|look| (look.property.as_str(), cut(look.value), look.origin.clone()))
            .collect();
        assert_eq!(
            props_and_text,
            vec![
                ("file", "\"assets/night-sky.mp4\"".to_string(), Origin::Literal),
                ("poster", "\"assets/night-sky.jpg\"".to_string(), Origin::Literal),
                ("fit", "\"cover\"".to_string(), Origin::Literal),
                ("autoplay", "true".to_string(), Origin::Literal),
                ("muted", "true".to_string(), Origin::Literal),
                ("loop", "true".to_string(), Origin::Literal),
                ("width", "320".to_string(), Origin::Literal),
                ("height", "180".to_string(), Origin::Literal),
                (
                    "border-radius",
                    "12".to_string(),
                    Origin::Style {
                        style: "Frame".to_string(),
                        member: Extent { file: 0, span: Span::new(syn::Pos::new(7, 3), syn::Pos::new(7, 19)) },
                        token: None,
                    },
                ),
            ]
        );
        for name in ["file", "poster", "fit", "autoplay", "muted", "loop"] {
            assert!(
                matches!(full.origin_of(name), Some(PropertyOrigin::Look(look)) if look.origin == Origin::Literal),
                "origin_of({name}) should resolve on video"
            );
        }

        // Minimal video lists only its file and written looks.
        let minimal = videos[1];
        let minimal_props: Vec<&str> = minimal.looks.iter().map(|look| look.property.as_str()).collect();
        assert_eq!(minimal_props, vec!["file", "width"]);

        // An `image` exposes its quoted `file` word (Properties A2), not video's
        // `fit`/`poster`/playback attributes as looks; component uses expose none.
        let image = card.elements.iter().find(|el| el.tag == "image").expect("image");
        let image_props: Vec<&str> = image.looks.iter().map(|look| look.property.as_str()).collect();
        assert_eq!(image_props, vec!["file", "width"]);
        let badge_use = card.uses.first().expect("Badge use");
        assert!(badge_use.looks.is_empty(), "{:?}", badge_use.looks);

        // JSON form carries every video property in `looks`.
        let json = map.json();
        for name in ["file", "poster", "fit", "autoplay", "muted", "loop"] {
            assert!(json.contains(&format!("\"property\":\"{name}\"")), "missing {name} in {json}");
        }
    }

    /// Stillwater's flow matches `specs/journey-canvas-from-nux-build-spec.md`
    /// ("Tests for the flow") and UNIV-8243 verbatim:
    /// - one start "Onboarding completed" (`once: true`) into Paywall and Thanks;
    /// - Continue (Paywall element 10) and Restore purchases (18) into Done;
    /// - Not now (15) into Offer with wait "6 pm", and no End on Not now;
    /// - Offer's Claim the offer (Offer element 3) into Done;
    /// - Ends on Offer's No thanks (5), Thanks' Done (2), and Done's Start listening (2);
    /// - no line, end, or back for PlanCard or Paywall's About the trial (20).
    #[test]
    fn stillwater_flow_matches_spec_marks_and_json() {
        let files = [
            ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
            ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
            ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
            ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
            ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
        ];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "stillwater", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let flow = &map.flow;

        let comp_id = |name: &str| {
            map.components
                .iter()
                .find(|comp| comp.name == name)
                .unwrap_or_else(|| panic!("component {name} missing"))
                .component
        };
        let paywall = comp_id("Paywall");
        let offer = comp_id("Offer");
        let thanks = comp_id("Thanks");
        let done = comp_id("Done");
        let plan_card = comp_id("PlanCard");

        // 1. One start: "Onboarding completed" into Paywall and Thanks,
        //    with its `only_if` guard from `decide` and top-level `goal`.
        assert_eq!(flow.starts.len(), 1, "starts: {:#?}", flow.starts);
        let start = &flow.starts[0];
        assert_eq!(start.words, "Onboarding completed");
        assert!(start.once);
        assert_eq!(start.to.len(), 2, "start.to: {:?}", start.to);
        assert!(start.to.contains(&paywall), "start.to missing Paywall: {:?}", start.to);
        assert!(start.to.contains(&thanks), "start.to missing Thanks: {:?}", start.to);
        assert_eq!(map.files[start.at.file as usize].path, "main.pr");
        let start_only_if = start.only_if.as_ref().expect("start carries Only if guard");
        assert_eq!(start_only_if.words, "Customer plan is unset or free and no pro access");
        assert_eq!(map.files[start_only_if.at.file as usize].path, "main.pr");
        let start_goal = start.goal.as_ref().expect("start carries top-level Goal");
        assert_eq!(start_goal.words, "\"$purchase_completed\" within 14d");
        assert_eq!(map.files[start_goal.at.file as usize].path, "main.pr");

        // 2. Lines: Continue (10 -> Done, Bought), Not now (15 -> Offer, wait "6 pm" + Only if + Give up),
        //    Restore purchases (18 -> Done, Restored), Claim the offer (Offer 3 -> Done, Bought).
        let line_summary: Vec<(ComponentId, ElementKey, ComponentId, Option<&str>, Option<&str>)> = flow
            .lines
            .iter()
            .map(|line| {
                (
                    line.board,
                    line.from,
                    line.to,
                    line.wait.as_ref().map(|w| w.words.as_str()),
                    line.outcome.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            line_summary,
            vec![
                (paywall, ElementKey { component: paywall, element: 10 }, done, None, Some("Bought")),
                (paywall, ElementKey { component: paywall, element: 15 }, offer, Some("6 pm"), None),
                (paywall, ElementKey { component: paywall, element: 18 }, done, None, Some("Restored")),
                (offer, ElementKey { component: offer, element: 3 }, done, None, Some("Bought")),
            ],
            "lines: {:#?}",
            flow.lines
        );
        for line in &flow.lines {
            assert!(!line.at.is_empty(), "every line carries spans: {line:#?}");
            if let Some(wait) = &line.wait {
                assert_eq!(map.files[wait.at.file as usize].path, "main.pr");
                let only_if = wait.only_if.as_ref().expect("Not now wait carries Only if");
                assert_eq!(only_if.words, "Offer due");
                let give_up = wait.give_up.as_ref().expect("Not now wait carries Give up");
                assert_eq!(give_up.words, "After 6 h, end");
                assert_eq!(map.files[give_up.at.file as usize].path, "main.pr");
            } else {
                assert_eq!(
                    line.stays.iter().map(|s| s.words.as_str()).collect::<Vec<_>>(),
                    vec!["Failed"],
                    "store-call lines list Failed as stays-here outcome: {line:#?}"
                );
            }
        }

        // 3. Ends: No thanks (Offer 5), Thanks' Done (Thanks 2), Done's Start listening (Done 2).
        //    No End on Not now (Paywall 15) because its wait line is drawn instead.
        let end_summary: Vec<(ComponentId, ElementKey)> = flow.ends.iter().map(|end| (end.board, end.from)).collect();
        assert_eq!(
            end_summary,
            vec![
                (offer, ElementKey { component: offer, element: 5 }),
                (thanks, ElementKey { component: thanks, element: 2 }),
                (done, ElementKey { component: done, element: 2 }),
            ],
            "ends: {:#?}",
            flow.ends
        );

        // 4. Backs: none in Stillwater.
        assert!(flow.backs.is_empty(), "backs: {:#?}", flow.backs);

        // 5. Nothing for PlanCard or Paywall's About the trial (element 20).
        let trial_key = ElementKey { component: paywall, element: 20 };
        assert!(!flow.lines.iter().any(|l| l.board == plan_card || l.from.component == plan_card || l.to == plan_card));
        assert!(!flow.ends.iter().any(|e| e.board == plan_card || e.from.component == plan_card));
        assert!(!flow.lines.iter().any(|l| l.from == trial_key));
        assert!(!flow.ends.iter().any(|e| e.from == trial_key));

        // 6. JSON serializes `flow` in the exact `ExperienceNuxFlow` shape.
        let json = map.json();
        assert!(json.contains("\"flow\":{\"starts\":["), "{json}");
        assert!(json.contains("\"words\":\"Onboarding completed\",\"once\":true"), "{json}");
        assert!(json.contains("\"goal\":{\"words\":\"\\\"$purchase_completed\\\" within 14d\""), "{json}");
        assert!(json.contains("\"giveUp\":{\"words\":\"After 6 h, end\""), "{json}");
        assert!(json.contains("\"outcome\":\"Bought\""), "{json}");
        assert!(json.contains("\"stays\":[{\"words\":\"Failed\""), "{json}");
        assert!(json.contains(&format!("\"board\":{},\"from\":{{\"component\":{},\"element\":10}},\"to\":{},\"wait\":null", paywall.0, paywall.0, done.0)), "{json}");
        assert!(json.contains(&format!("\"board\":{},\"from\":{{\"component\":{},\"element\":15}},\"to\":{},\"wait\":{{\"words\":\"6 pm\"", paywall.0, paywall.0, offer.0)), "{json}");
        assert!(json.contains(&format!("\"board\":{},\"from\":{{\"component\":{},\"element\":18}},\"to\":{},\"wait\":null", paywall.0, paywall.0, done.0)), "{json}");
        assert!(json.contains(&format!("\"board\":{},\"from\":{{\"component\":{},\"element\":3}},\"to\":{},\"wait\":null", offer.0, offer.0, done.0)), "{json}");
    }

    /// The `back(nav)` rule names its destination only when the component's
    /// single way in is a single-push tap and the back action makes no other
    /// change; replace, multiple ways in, start reachability, or extra changes
    /// leave `to: None`.
    #[test]
    fn flow_back_rule_names_only_uniquely_proved_single_push_backs() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"
  replaced \"/replaced\"
  shared \"/shared\"
  noisy \"/noisy\"

event client opened()

component App
  state flag = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action open_detail
    nav = push(nav, path(\"detail\"))

  action open_replaced
    nav = replace(nav, path(\"replaced\"))

  action open_shared_from_home
    nav = push(nav, path(\"shared\"))

  action open_shared_from_detail
    nav = push(nav, path(\"shared\"))

  action open_noisy
    nav = push(nav, path(\"noisy\"))

  action go_back
    nav = back(nav)

  action noisy_back
    if flag
      nav = back(nav)
    else
      nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(to_detail=open_detail, to_replaced=open_replaced, to_shared=open_shared_from_home, to_noisy=open_noisy)
      if e.name == \"detail\"
        Detail(back=go_back, to_shared=open_shared_from_detail)
      if e.name == \"replaced\"
        Replaced(back=go_back)
      if e.name == \"shared\"
        Shared(back=go_back)
      if e.name == \"noisy\"
        Noisy(back=noisy_back)

component Home
  props
    to_detail: action
    to_replaced: action
    to_shared: action
    to_noisy: action
  view
    column
      button \"Detail\" press=to_detail
      button \"Replaced\" press=to_replaced
      button \"Shared\" press=to_shared
      button \"Noisy\" press=to_noisy

component Detail
  props
    back: action
    to_shared: action
  view
    column
      button \"Back\" press=back
      button \"Shared\" press=to_shared

component Replaced
  props
    back: action
  view
    column
      button \"Back\" press=back

component Shared
  props
    back: action
  view
    column
      button \"Back\" press=back

component Noisy
  props
    back: action
  view
    column
      button \"Back\" press=back
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "backs", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        let replaced = comp_id("Replaced");
        let shared = comp_id("Shared");
        let noisy = comp_id("Noisy");

        let back_to = |board: ComponentId| {
            map.flow
                .backs
                .iter()
                .find(|back| back.board == board)
                .unwrap_or_else(|| panic!("missing back on {board:?}"))
                .to
        };
        assert_eq!(back_to(detail), Some(home), "Detail has single-push tap from Home and single-back action");
        assert_eq!(back_to(replaced), None, "Replaced entered via replace, not push");
        assert_eq!(back_to(shared), None, "Shared has two incoming taps");
        assert_eq!(back_to(noisy), None, "Noisy back action also pushes Home");
    }

    /// Buttons inside used components and `for` rows carry the enclosing route
    /// component's `board` and the child component's `ElementKey`; component
    /// actions forwarding to action props and `Fill::Request` `exit` resolve
    /// cleanly.
    #[test]
    fn flow_follows_used_components_for_rows_component_actions_and_request_fills() {
        let source = "\
routes nav
  list \"/\"
  detail \"/detail\"

event client opened()

shape Row
  id: string
  title: string

component App
  state rows: Row[] = []

  on opened
    begin

  action begin
    nav = push(nav, path(\"list\"))

  action open_detail
    nav = push(nav, path(\"detail\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"list\"
        ListScreen(items=rows, open=open_detail, dismiss=exit)
      if e.name == \"detail\"
        DetailScreen(close=exit)

component ListScreen
  props
    items: Row[]
    open: action
    dismiss: action

  action confirm_dismiss
    dismiss

  view
    column
      for item in items key=item.id
        RowCard(title=item.title, press=open)
      FooterBar(on_close=confirm_dismiss)

component RowCard
  props
    title: string
    press: action
  view
    button title press=press

component FooterBar
  props
    on_close: action
  view
    column
      button \"Close\" press=on_close

component DetailScreen
  props
    close: action
  view
    column
      button \"Done\" press=close
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "nested", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let list_screen = comp_id("ListScreen");
        let row_card = comp_id("RowCard");
        let footer_bar = comp_id("FooterBar");
        let detail_screen = comp_id("DetailScreen");

        // RowCard button inside ListScreen's `for` loop opens DetailScreen on ListScreen's board.
        assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
        assert_eq!(map.flow.lines[0].board, list_screen);
        assert_eq!(map.flow.lines[0].from, ElementKey { component: row_card, element: 0 });
        assert_eq!(map.flow.lines[0].to, detail_screen);
        assert!(map.flow.lines[0].wait.is_none());

        // FooterBar button goes through ListScreen's own action `confirm_dismiss` -> `dismiss` -> `Fill::Request(Exit)`.
        // DetailScreen's button goes directly to `Fill::Request(Exit)`.
        let ends: Vec<(ComponentId, ElementKey)> = map.flow.ends.iter().map(|e| (e.board, e.from)).collect();
        assert_eq!(
            ends,
            vec![
                (list_screen, ElementKey { component: footer_bar, element: 1 }),
                (detail_screen, ElementKey { component: detail_screen, element: 1 }),
            ],
            "{:#?}",
            map.flow.ends
        );
    }

    /// Mutual navigation cycles, cyclic `change` tasks, conditional multi-arm
    /// navigation, duration/time wait wording ("6 h", "9:30 am"), `$app_opened`
    /// with `once` ("First open"), `on navigate` exclusion, `every(...)`
    /// exclusion, and unowned wait start tabs all behave per spec.
    #[test]
    fn flow_handles_cycles_conditionals_waits_and_special_starts() {
        let source = "\
use app_opened, navigate from \"nux/app\"

routes nav
  alpha \"/\"
  beta \"/beta\"
  gamma \"/gamma\"
  notfound \"/notfound\"

component App
  state pick: option<string> = none
  state ping = false
  state pong = false
  state remind = false
  state unowned = false

  on app_opened
    once(start_app)

  on navigate
    handle_link

  action start_app
    unowned = true
    nav = push(nav, path(\"alpha\"))

  action handle_link(to: Location)
    nav = open(nav, path(\"notfound\"))

  action to_branch
    match pick
      case some(v)
        nav = push(nav, path(\"beta\"))
      case none
        nav = go(nav, path(\"gamma\"))

  action back_to_alpha
    nav = push(nav, path(\"alpha\"))

  action schedule_remind
    remind = true
    nav = empty(nav)

  action start_cycle
    ping = true

  task cycle_a  when ping
    change(do_pong)

  task cycle_b  when pong and here
    change(do_ping)

  action do_pong
    ping = false
    pong = true

  action do_ping
    pong = false
    ping = true
    nav = push(nav, path(\"gamma\"))

  task wait_duration  when remind and here
    after(6h, show_gamma)

  task wait_unowned  when unowned and here
    after(next 09:30, show_beta)

  task repeat_ignored  when unowned and here
    every(1h, show_gamma)

  action show_gamma
    remind = false
    nav = push(nav, path(\"gamma\"))

  action show_beta
    unowned = false
    nav = push(nav, path(\"beta\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"alpha\"
        Alpha(branch=to_branch, snooze=schedule_remind, spin=start_cycle)
      if e.name == \"beta\"
        Beta(return_alpha=back_to_alpha)
      if e.name == \"gamma\"
        Gamma
      if e.name == \"notfound\"
        NotFound

component Alpha
  props
    branch: action
    snooze: action
    spin: action
  view
    column
      button \"Branch\" press=branch
      button \"Snooze\" press=snooze
      button \"Spin\" press=spin

component Beta
  props
    return_alpha: action
  view
    column
      button \"Return\" press=return_alpha

component Gamma
  view
    text \"Gamma\"

component NotFound
  view
    text \"Not found\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "edges", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let alpha = comp_id("Alpha");
        let beta = comp_id("Beta");
        let gamma = comp_id("Gamma");
        let notfound = comp_id("NotFound");

        // Starts: "First open" (from `on app_opened once(...)`) -> [Alpha],
        // unowned wait task "9:30 am" -> [Beta], and unowned repeating wait
        // task "Every hour" (`every(1h, ...)`, UNIV-8291) -> [Gamma].
        // `on navigate` does not produce a start tab.
        let starts: Vec<(&str, bool, &[ComponentId])> = map
            .flow
            .starts
            .iter()
            .map(|s| (s.words.as_str(), s.once, s.to.as_slice()))
            .collect();
        assert_eq!(
            starts,
            vec![
                ("First open", true, &[alpha][..]),
                ("9:30 am", false, &[beta][..]),
                ("Every hour", false, &[gamma][..]),
            ],
            "{:#?}",
            map.flow.starts
        );
        assert!(!map.flow.starts.iter().any(|s| s.to.contains(&notfound)));

        // Lines:
        // - Alpha button 1 (match) -> Beta and Gamma
        // - Alpha button 2 (snooze) -> Gamma with wait "6 h" (and no End on button 2)
        // - Alpha button 3 (cyclic change tasks) -> Gamma (terminates cleanly!)
        // - Beta button 1 (mutual cycle back to Alpha) -> Alpha
        let lines: Vec<(ComponentId, u32, ComponentId, Option<&str>)> = map
            .flow
            .lines
            .iter()
            .map(|l| (l.board, l.from.element, l.to, l.wait.as_ref().map(|w| w.words.as_str())))
            .collect();
        assert_eq!(
            lines,
            vec![
                (alpha, 1, gamma, None),
                (alpha, 1, beta, None),
                (alpha, 2, gamma, Some("6 h")),
                (alpha, 3, gamma, None),
                (beta, 1, alpha, None),
            ],
            "{:#?}",
            map.flow.lines
        );
        assert!(map.flow.ends.is_empty(), "snooze armed a wait so empty(nav) emits no End: {:#?}", map.flow.ends);
    }

    /// An Experience with no `routes` table produces an empty `flow` section
    /// without failing.
    #[test]
    fn flow_is_empty_for_experience_without_routes() {
        let source = "\
event client opened()

component App
  on opened
    ping

  action ping
    exit
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "empty", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        assert_eq!(host.map.flow, MapFlow::default());
    }

    /// Deep chains of root derives must evaluate iteratively without overflowing
    /// the Rust call stack.
    #[test]
    fn flow_deep_root_derive_chain_does_not_overflow_stack() {
        let handle = std::thread::Builder::new()
            .name("flow-deep-derive-chain".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut source = String::from(
                    "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state flag = false
  derive d0 = flag
",
                );
                for i in 1..600 {
                    source.push_str(&format!("  derive d{i} = d{}\n", i - 1));
                }
                source.push_str(
                    "  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action arm
    flag = true
    nav = empty(nav)

  task remind  when d599 and here
    after(1h, show_offer)

  action show_offer
    flag = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(arm=arm)
      if e.name == \"offer\"
        Offer

component Home
  props
    arm: action
  view
    column
      button \"Later\" press=arm

component Offer
  view
    text \"Offer\"
",
                );
                let files = [("main.pr", source.as_str())];
                let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
                let header = Header { app: "app", experience: "deep_derive", version: 1 };
                let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
                let map = &host.map;
                let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
                let home = comp_id("Home");
                let offer = comp_id("Offer");
                assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
                assert_eq!(map.flow.lines[0].board, home);
                assert_eq!(map.flow.lines[0].to, offer);
                assert_eq!(map.flow.lines[0].wait.as_ref().map(|w| w.words.as_str()), Some("1 h"));
                assert!(map.flow.ends.is_empty(), "{:#?}", map.flow.ends);
            })
            .expect("spawn thread");
        handle.join().expect("deep derive chain should not overflow stack");
    }

    /// Many root derives aliasing a large string literal borrow `&str` without
    /// cloning bytes in `derive_cache` and stay well within the flow meter.
    #[test]
    fn flow_large_string_derive_aliases_do_not_clone_or_exhaust_meter() {
        let big = "a".repeat(16 * 1024);
        let mut source = format!(
            "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state picked = \"\"
  derive s0 = \"{big}\"
"
        );
        for i in 1..150 {
            source.push_str(&format!("  derive s{i} = s{}\n", i - 1));
        }
        source.push_str(
            "  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action choose
    picked = s149
    nav = empty(nav)

  task remind  when picked == s0 and here
    after(2h, show_offer)

  action show_offer
    picked = \"\"
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(choose=choose)
      if e.name == \"offer\"
        Offer

component Home
  props
    choose: action
  view
    column
      button \"Pick\" press=choose

component Offer
  view
    text \"Offer\"
",
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let rows: HashMap<usize, ComponentId> = program
            .components
            .iter()
            .enumerate()
            .map(|(idx, _)| (idx, ComponentId(u32::try_from(idx).unwrap())))
            .collect();
        let comp_id = |name: &str| {
            let idx = program.components.iter().position(|c| c.name.text == name).expect(name);
            rows[&idx]
        };
        let flow = flow::of(&program, &[source.as_str()], &rows);
        let home = comp_id("Home");
        let offer = comp_id("Offer");
        assert_eq!(flow.lines.len(), 1, "{:#?}", flow.lines);
        assert_eq!(flow.lines[0].board, home);
        assert_eq!(flow.lines[0].to, offer);
        assert_eq!(flow.lines[0].wait.as_ref().map(|w| w.words.as_str()), Some("2 h"));
    }

    /// Both async mutation `then` continuation diamonds and synchronous action
    /// call diamonds are memoized so flow analysis stays linear and does not
    /// exhaust the meter.
    #[test]
    fn flow_memoizes_mutation_continuation_and_action_diamonds() {
        const LEVELS: usize = 24;
        let mut source = String::from(
            "\
routes nav
  home \"/\"
  done \"/done\"

event client opened()

shape Ack
  ok: boolean

send server ping(): Ack

component App
  state branch = false
",
        );
        for i in 0..=LEVELS {
            source.push_str(&format!("  mutation m{i}: Ack  then on_m{i}\n"));
        }
        source.push_str(
            "  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action start_mut
    send m0 = ping()
",
        );
        for i in 0..LEVELS {
            let next = i + 1;
            source.push_str(&format!(
                "  action on_m{i}
    if branch
      send m{next} = ping()
    else
      send m{next} = ping()
"
            ));
        }
        source.push_str(&format!(
            "  action on_m{LEVELS}
    nav = push(nav, path(\"done\"))

  action start_sync
    sync_0
"
        ));
        for i in 0..LEVELS {
            let next = i + 1;
            source.push_str(&format!(
                "  action sync_{i}
    if branch
      sync_{next}
    else
      sync_{next}
"
            ));
        }
        source.push_str(&format!(
            "  action sync_{LEVELS}
    nav = push(nav, path(\"done\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(mut_go=start_mut, sync_go=start_sync)
      if e.name == \"done\"
        Done

component Home
  props
    mut_go: action
    sync_go: action
  view
    column
      button \"Mut\" press=mut_go
      button \"Sync\" press=sync_go

component Done
  view
    text \"Done\"
"
        ));
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let rows: HashMap<usize, ComponentId> = program
            .components
            .iter()
            .enumerate()
            .map(|(idx, _)| (idx, ComponentId(u32::try_from(idx).unwrap())))
            .collect();
        let comp_id = |name: &str| {
            let idx = program.components.iter().position(|c| c.name.text == name).expect(name);
            rows[&idx]
        };
        let flow = flow::of(&program, &[source.as_str()], &rows);
        let home = comp_id("Home");
        let done = comp_id("Done");
        let lines: Vec<(ComponentId, u32, ComponentId)> =
            flow.lines.iter().map(|l| (l.board, l.from.element, l.to)).collect();
        assert_eq!(lines, vec![(home, 1, done), (home, 2, done)], "{:#?}", flow.lines);
    }

    /// Exceeding the branch cap preserves possible task-arming writes via
    /// may-write union instead of dropping them via intersection.
    #[test]
    fn flow_branch_cap_preserves_possible_task_arming_writes() {
        let source = "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state c1 = false
  state c2 = false
  state c3 = false
  state c4 = false
  state c5 = false
  state c6 = false
  state s1 = false
  state s2 = false
  state s3 = false
  state s4 = false
  state s5 = false
  state offer_due = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action dismiss
    if c1
      s1 = true
    if c2
      s2 = true
    if c3
      s3 = true
    if c4
      s4 = true
    if c5
      s5 = true
    if c6
      offer_due = true
    nav = empty(nav)

  task remind  when offer_due and here
    after(6h, show_offer)

  action show_offer
    offer_due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(dismiss=dismiss)
      if e.name == \"offer\"
        Offer

component Home
  props
    dismiss: action
  view
    column
      button \"Dismiss\" press=dismiss

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "branch_cap", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let offer = comp_id("Offer");
        assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
        assert_eq!(map.flow.lines[0].board, home);
        assert_eq!(map.flow.lines[0].to, offer);
        assert_eq!(map.flow.lines[0].wait.as_ref().map(|w| w.words.as_str()), Some("6 h"));
        assert!(map.flow.ends.is_empty(), "armed wait suppresses End on empty(nav): {:#?}", map.flow.ends);
    }

    /// Chained immediate `change` tasks carry previously committed writes
    /// forward so downstream tasks whose `when` reads both earlier and later
    /// writes still trigger.
    #[test]
    fn flow_chained_immediate_change_tasks_keep_prior_committed_writes() {
        let source = "\
routes nav
  home \"/\"
  done \"/done\"

event client opened()

component App
  state a = false
  state b = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action trigger_chain
    a = true

  task first_step  when a
    change(set_b)

  action set_b
    b = true

  task second_step  when a and b and here
    change(go_done)

  action go_done
    nav = push(nav, path(\"done\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=trigger_chain)
      if e.name == \"done\"
        Done

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Done
  view
    text \"Done\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "change_chain", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let done = comp_id("Done");
        assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
        assert_eq!(map.flow.lines[0].board, home);
        assert_eq!(map.flow.lines[0].to, done);
        assert!(map.flow.lines[0].wait.is_none());
        assert_eq!(map.flow.starts.len(), 1, "second_step is button-triggered, not a start: {:#?}", map.flow.starts);
    }

    /// Sequential assignments in one action read the pre-action snapshot rather
    /// than pending writes from earlier lines of the same action.
    #[test]
    fn flow_sequential_assignments_read_pre_action_snapshot() {
        let source = "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state a = false
  state offer_due = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action dismiss
    a = true
    offer_due = a
    nav = empty(nav)

  task remind  when offer_due and here
    after(6h, show_offer)

  action show_offer
    offer_due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(dismiss=dismiss)
      if e.name == \"offer\"
        Offer

component Home
  props
    dismiss: action
  view
    column
      button \"Dismiss\" press=dismiss

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "snapshot", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        assert!(
            map.flow.lines.is_empty(),
            "offer_due = a reads pre-action snapshot (not pending a = true): {:#?}",
            map.flow.lines
        );
        assert_eq!(map.flow.ends.len(), 1, "{:#?}", map.flow.ends);
        assert_eq!(map.flow.ends[0].board, home);
    }

    /// Arguments passed through root action calls, route fill leading arguments,
    /// button presses, and child component action forwards are propagated to
    /// `Read::Parameter`.
    #[test]
    fn flow_propagates_arguments_through_actions_fills_and_presses() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"
  offer \"/offer\"

event client opened()

component App
  state due = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action open(dest: Location)
    nav = push(nav, dest)

  action open_via_call
    open(path(\"detail\"))

  action arm(flag: boolean)
    due = flag
    nav = empty(nav)

  task remind  when due and here
    after(4h, show_offer)

  action show_offer
    due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go_call=open_via_call, arm_fill=arm(true), arm_raw=arm)
      if e.name == \"detail\"
        Detail
      if e.name == \"offer\"
        Offer

component Home
  props
    go_call: action
    arm_fill: action
    arm_raw: action(boolean)

  action relay(v: boolean)
    arm_raw(v)

  view
    column
      button \"ViaCall\" press=go_call
      button \"ArmFill\" press=arm_fill
      button \"ArmPress\" press=arm_raw(true)
      button \"ArmRelay\" press=relay(true)

component Detail
  view
    text \"Detail\"

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "params", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        let offer = comp_id("Offer");
        let lines: Vec<(ComponentId, u32, ComponentId, Option<&str>)> = map
            .flow
            .lines
            .iter()
            .map(|l| (l.board, l.from.element, l.to, l.wait.as_ref().map(|w| w.words.as_str())))
            .collect();
        assert_eq!(
            lines,
            vec![
                (home, 1, detail, None),
                (home, 2, offer, Some("4 h")),
                (home, 3, offer, Some("4 h")),
                (home, 4, offer, Some("4 h")),
            ],
            "{:#?}",
            map.flow.lines
        );
        assert!(map.flow.ends.is_empty(), "{:#?}", map.flow.ends);
    }

    /// `let` bindings inside actions are evaluated and visible to subsequent
    /// assignments and router changes.
    #[test]
    fn flow_evaluates_let_bindings_in_actions() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"
  offer \"/offer\"

event client opened()

component App
  state due = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action go_via_let
    let next_nav = push(nav, path(\"detail\"))
    nav = next_nav

  action snooze_via_let
    let armed = true
    due = armed
    nav = empty(nav)

  task remind  when due and here
    after(3h, show_offer)

  action show_offer
    due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=go_via_let, snooze=snooze_via_let)
      if e.name == \"detail\"
        Detail
      if e.name == \"offer\"
        Offer

component Home
  props
    go: action
    snooze: action
  view
    column
      button \"Go\" press=go
      button \"Snooze\" press=snooze

component Detail
  view
    text \"Detail\"

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "lets", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        let offer = comp_id("Offer");
        let lines: Vec<(ComponentId, u32, ComponentId, Option<&str>)> = map
            .flow
            .lines
            .iter()
            .map(|l| (l.board, l.from.element, l.to, l.wait.as_ref().map(|w| w.words.as_str())))
            .collect();
        assert_eq!(
            lines,
            vec![(home, 1, detail, None), (home, 2, offer, Some("3 h"))],
            "{:#?}",
            map.flow.lines
        );
        assert!(map.flow.ends.is_empty(), "{:#?}", map.flow.ends);
    }

    /// An immediate `change` task that exits cancels wait-task ownership on
    /// that branch so the button emits `End` and no wait line.
    #[test]
    fn flow_immediate_change_task_exit_cancels_wait_ownership() {
        let source = "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state due = false

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action leave
    due = true
    nav = empty(nav)

  task stop_now  when due
    change(do_exit)

  action do_exit
    exit

  task later  when due and here
    after(6h, show_offer)

  action show_offer
    due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(leave=leave)
      if e.name == \"offer\"
        Offer

component Home
  props
    leave: action
  view
    column
      button \"Leave\" press=leave

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "exit_cancels_wait", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        assert!(
            map.flow.lines.is_empty(),
            "immediate change-task exit must cancel wait ownership: {:#?}",
            map.flow.lines
        );
        assert_eq!(map.flow.ends.len(), 1, "{:#?}", map.flow.ends);
        assert_eq!(map.flow.ends[0].board, home);
    }

    /// Router and place aliases through root `derive` declarations and `fn`
    /// helpers resolve to their routes and preserve `direct_nav` for Back.
    #[test]
    fn flow_resolves_router_and_place_aliases_through_derives_and_functions() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"
  solo \"/solo\"

event client opened()

fn go_detail(r: Router): Router = push(r, path(\"detail\"))
fn go_detail_nested(r: Router): Router = go_detail(r)
fn go_solo(r: Router): Router = push(r, path(\"solo\"))
fn pop_one(r: Router): Router = back(r)

component App
  derive detail_nav = push(nav, path(\"detail\"))

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action via_derive
    nav = detail_nav

  action via_fn
    nav = go_detail(nav)

  action via_nested_fn
    nav = go_detail_nested(nav)

  action to_solo
    nav = go_solo(nav)

  action go_back
    nav = pop_one(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(a=via_derive, b=via_fn, c=via_nested_fn, s=to_solo)
      if e.name == \"detail\"
        Detail
      if e.name == \"solo\"
        Solo(back=go_back)

component Home
  props
    a: action
    b: action
    c: action
    s: action
  view
    column
      button \"Derive\" press=a
      button \"Fn\" press=b
      button \"FnParam\" press=c
      button \"Solo\" press=s

component Detail
  view
    text \"Detail\"

component Solo
  props
    back: action
  view
    column
      button \"Back\" press=back
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "aliases", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        let solo = comp_id("Solo");
        let lines: Vec<(ComponentId, u32, ComponentId)> =
            map.flow.lines.iter().map(|l| (l.board, l.from.element, l.to)).collect();
        assert_eq!(
            lines,
            vec![(home, 1, detail), (home, 2, detail), (home, 3, detail), (home, 4, solo)],
            "{:#?}",
            map.flow.lines
        );
        assert_eq!(map.flow.backs.len(), 1, "{:#?}", map.flow.backs);
        assert_eq!(map.flow.backs[0].board, solo);
        assert_eq!(
            map.flow.backs[0].to,
            Some(home),
            "direct_nav preserved through fn aliases for Solo's single push and single back"
        );
    }

    /// Regression (UNIV-8243 r2 #1 [P1]): large shared-prefix string literals
    /// assigned in sequential `if` branches are interned once into O(1) IDs so
    /// branch dedup and `ValSet` union never perform unmetered string scans.
    #[test]
    fn flow_interned_text_dedup_handles_large_shared_prefix_strings() {
        let prefix = "a".repeat(32 * 1024);
        let source = format!(
            "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state flag = false
  state msg1 = \"\"
  state msg2 = \"\"
  state msg3 = \"\"
  derive big_a = \"{prefix}A\"
  derive big_b = \"{prefix}B\"

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action choose
    if flag
      msg1 = big_a
    else
      msg1 = big_b
    if flag
      msg2 = big_a
    else
      msg2 = big_b
    if flag
      msg3 = big_a
    else
      msg3 = big_b
    nav = empty(nav)

  task remind  when msg1 == big_b and msg2 == big_b and msg3 == big_b and here
    after(1h, show_offer)

  action show_offer
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(choose=choose)
      if e.name == \"offer\"
        Offer

component Home
  props
    choose: action
  view
    column
      button \"Choose\" press=choose

component Offer
  view
    text \"Offer\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "interned-text", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let offer = comp_id("Offer");
        assert!(
            map.flow
                .lines
                .iter()
                .any(|l| l.board == home && l.to == offer && l.wait.as_ref().map(|w| w.words.as_str()) == Some("1 h")),
            "interned shared-prefix strings keep button->wait line under meter: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r2 #2 [P2]): component `press=go(path("detail"))`,
    /// child component action forwarding a `Location` parameter, and `Router`
    /// arguments passed through component props preserve their route targets.
    #[test]
    fn flow_component_press_and_action_arguments_preserve_locations() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"
  other \"/other\"

event client opened()

component App
  on opened
    open_home

  action open_home
    nav = push(nav, path(\"home\"))

  action open_loc(dest: Location)
    nav = push(nav, dest)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=open_loc)
      if e.name == \"detail\"
        Detail
      if e.name == \"other\"
        Other

component Home
  props
    go: action(Location)

  action forward(dest: Location)
    go(dest)

  view
    column
      button \"Direct\" press=go(path(\"detail\"))
      button \"Forwarded\" press=forward(path(\"other\"))

component Detail
  view
    text \"Detail\"

component Other
  view
    text \"Other\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "comp-loc-args", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        let other = comp_id("Other");
        let lines: Vec<(ComponentId, u32, ComponentId)> =
            map.flow.lines.iter().map(|l| (l.board, l.from.element, l.to)).collect();
        assert_eq!(lines, vec![(home, 1, detail), (home, 2, other)], "{:#?}", map.flow.lines);
    }

    /// Regression (UNIV-8243 r2 #3 [P2]): branch compaction records pairwise
    /// co-occurrences so `if choose { a = true } else { b = true }` followed by
    /// many optional writes never invents an unreachable `a and b` conjunction.
    #[test]
    fn flow_branch_collapse_does_not_invent_unreachable_conjunctions() {
        let source = "\
routes nav
  home \"/\"
  bogus \"/bogus\"
  real \"/real\"

event client opened()

component App
  state cond = false
  state a = false
  state b = false
  state s1 = false
  state s2 = false
  state s3 = false
  state s4 = false
  state s5 = false
  state s6 = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action close
    if cond
      a = true
    else
      b = true
    if cond
      s1 = true
    if cond
      s2 = true
    if cond
      s3 = true
    if cond
      s4 = true
    if cond
      s5 = true
    if cond
      s6 = true
    nav = empty(nav)

  task keep_s1  when s1 and s2 and s3 and s4 and s5 and s6 and false and here
    after(1h, show_real)

  task impossible  when a and b and here
    after(2h, show_bogus)

  action show_bogus
    nav = push(nav, path(\"bogus\"))

  action show_real
    nav = push(nav, path(\"real\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(close=close)
      if e.name == \"bogus\"
        Bogus
      if e.name == \"real\"
        Real

component Home
  props
    close: action
  view
    column
      button \"Close\" press=close

component Bogus
  view
    text \"Bogus\"

component Real
  view
    text \"Real\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "co-pairs", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let bogus = comp_id("Bogus");
        assert!(
            !map.flow.lines.iter().any(|l| l.board == home && l.to == bogus),
            "impossible `a and b` must not produce a button-owned line: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow.ends.iter().any(|e| e.board == home && e.from.element == 1),
            "Close keeps its End tab when no reachable wait is armed: {:#?}",
            map.flow.ends
        );
    }

    /// Regression (UNIV-8243 r2 #4 [P2]): writing > MAX_VAL_SET distinct values
    /// to a slot records `ValSet::overflow` instead of silently dropping values
    /// past the 4th, preserving wait ownership for `selected == 16`.
    #[test]
    fn flow_val_set_overflow_preserves_wait_ownership_past_cap() {
        let mut ifs = String::new();
        for i in 0..=16 {
            if i == 0 {
                ifs.push_str("    if picked == 0\n      selected = 0\n");
            } else {
                ifs.push_str(&format!("    else if picked == {i}\n      selected = {i}\n"));
            }
        }
        let source = format!(
            "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state picked = 0
  state selected = -1

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action choose
{ifs}    nav = empty(nav)

  task late_offer  when selected == 16 and here
    after(3h, show_offer)

  action show_offer
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(choose=choose)
      if e.name == \"offer\"
        Offer

component Home
  props
    choose: action
  view
    column
      button \"Choose\" press=choose

component Offer
  view
    text \"Offer\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "valset-overflow", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let offer = comp_id("Offer");
        assert!(
            map.flow
                .lines
                .iter()
                .any(|l| l.board == home && l.to == offer && l.wait.as_ref().map(|w| w.words.as_str()) == Some("3 h")),
            "selected == 16 must match overflowed ValSet and own the wait: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r2 #5 [P2]): repeated pushes through either
    /// duplicate mutation `then` actions or a synchronous action calling the
    /// same `push` helper twice must NOT prove `single_push` on `Back`.
    #[test]
    fn flow_repeated_push_via_then_or_cached_helper_leaves_back_unnamed() {
        let source = "\
use Purchase, restore from \"nux/store\"

routes nav
  home \"/\"
  via_sync \"/via-sync\"
  via_async \"/via-async\"

event client opened()

component App
  state pick = false
  mutation m1: Purchase  then finish_async
  mutation m2: Purchase  then finish_async

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action push_sync_once
    nav = push(nav, path(\"via_sync\"))

  action push_sync_twice
    if pick
      push_sync_once
    else
      push_sync_once

  action send_two
    send m1 = restore()
    send m2 = restore()

  action finish_async
    nav = push(nav, path(\"via_async\"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(sync_twice=push_sync_twice, async_two=send_two)
      if e.name == \"via_sync\"
        ViaSync(back=go_back)
      if e.name == \"via_async\"
        ViaAsync(back=go_back)

component Home
  props
    sync_twice: action
    async_two: action
  view
    column
      button \"SyncTwice\" press=sync_twice
      button \"AsyncTwo\" press=async_two

component ViaSync
  props
    back: action
  view
    column
      button \"Back\" press=back

component ViaAsync
  props
    back: action
  view
    column
      button \"Back\" press=back
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "push-multiplicity", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let via_sync = comp_id("ViaSync");
        let via_async = comp_id("ViaAsync");
        let back_to = |board: ComponentId| {
            map.flow
                .backs
                .iter()
                .find(|b| b.board == board)
                .unwrap_or_else(|| panic!("missing back for {board:?}"))
                .to
        };
        assert_eq!(back_to(via_sync), None, "calling push helper twice synchronously must not prove single_push");
        assert_eq!(back_to(via_async), None, "async mutation then push must not prove single_push");
    }

    /// Regression (UNIV-8243 r2 #6 [P2]): `settle_immediate_tasks` rescans
    /// tasks after each commit so when task 1 clears `a = false`, task 2
    /// guarded by `when a` does NOT fire against the stale pre-task-1 list.
    #[test]
    fn flow_settle_immediate_tasks_rescans_after_each_commit() {
        let source = "\
routes nav
  home \"/\"
  stale \"/stale\"

event client opened()

component App
  state a = false
  state offer_due = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action trigger
    a = true
    nav = empty(nav)

  task first  when a
    change(clear_a)

  task second  when a
    change(arm_stale)

  action clear_a
    a = false

  action arm_stale
    offer_due = not a

  task stale_wait  when offer_due and here
    after(1h, show_stale)

  action show_stale
    nav = push(nav, path(\"stale\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=trigger)
      if e.name == \"stale\"
        Stale

component Home
  props
    go: action
  view
    column
      button \"Trigger\" press=go

component Stale
  view
    text \"Stale\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "rescan-tasks", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let stale = comp_id("Stale");
        assert!(
            !map.flow.lines.iter().any(|l| l.board == home && l.to == stale),
            "second task must not fire after first task cleared `a`: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow.ends.iter().any(|e| e.board == home && e.from.element == 1),
            "Trigger keeps its End tab when stale wait is never armed: {:#?}",
            map.flow.ends
        );
    }

    /// Regression (UNIV-8243 r2 #7 [P2]): `compose_deltas` preserves callee
    /// action spans so a wait line armed by a helper action keeps the callee's
    /// span in `line.at`.
    #[test]
    fn flow_compose_deltas_preserves_callee_action_spans() {
        let source = "\
routes nav
  home \"/\"
  offer \"/offer\"

event client opened()

component App
  state due = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action outer
    inner
    nav = empty(nav)

  action inner
    due = true

  task later  when due and here
    after(2h, show_offer)

  action show_offer
    due = false
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=outer)
      if e.name == \"offer\"
        Offer

component Home
  props
    go: action
  view
    column
      button \"Later\" press=go

component Offer
  view
    text \"Offer\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "callee-spans", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let inner_line = source.lines().position(|l| l.trim() == "action inner").unwrap() as u32 + 1;
        let line = map.flow.lines.first().expect("wait line emitted");
        assert!(
            line.at.iter().any(|ext| ext.span.start.line == inner_line),
            "wait line.at must include callee `action inner` (line {inner_line}): {:#?}",
            line.at
        );
    }

    /// Regression (UNIV-8243 r2 #8 [P3]): iterative Router/Location helper
    /// resolution handles chains deeper than 16 without truncating destinations.
    #[test]
    fn flow_deep_router_helper_function_chain_resolves_without_truncation() {
        let mut fns = String::from("fn f0(r: Router): Router = push(r, path(\"detail\"))\n");
        for i in 1..=18 {
            fns.push_str(&format!("fn f{i}(r: Router): Router = f{}(r)\n", i - 1));
        }
        let source = format!(
            "\
routes nav
  home \"/\"
  detail \"/detail\"

{fns}
event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action go_deep
    nav = f18(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=go_deep)
      if e.name == \"detail\"
        Detail

component Home
  props
    go: action
  view
    column
      button \"Deep\" press=go

component Detail
  view
    text \"Detail\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "deep-fn", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let detail = comp_id("Detail");
        assert!(
            map.flow.lines.iter().any(|l| l.board == home && l.to == detail),
            "19-deep router helper chain must resolve to Detail: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8291): `every(...)` tasks armed by a button emit wait
    /// lines ("Every hour", "Every 30 min", "Every 2 h"), and unowned `every`
    /// tasks that open a component emit a Start tab.
    #[test]
    fn flow_emits_every_tasks_as_waits_and_unowned_starts() {
        let source = "\
routes nav
  home \"/\"
  hourly \"/hourly\"
  half_hour \"/half-hour\"
  two_hours \"/two-hours\"
  unowned_dest \"/unowned\"

event client opened()

component App
  state armed_1h = false
  state armed_30m = false
  state armed_2h = false
  state external = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action arm_1h
    armed_1h = true
    nav = empty(nav)

  action arm_30m
    armed_30m = true
    nav = empty(nav)

  action arm_2h
    armed_2h = true
    nav = empty(nav)

  task repeat_1h  when armed_1h and here
    every(1h, show_hourly)

  task repeat_30m  when armed_30m and here
    every(30m, show_half_hour)

  task repeat_2h  when armed_2h and here
    every(2h, show_two_hours)

  task repeat_unowned  when external and here
    every(1h, show_unowned)

  action show_hourly
    nav = push(nav, path(\"hourly\"))

  action show_half_hour
    nav = push(nav, path(\"half_hour\"))

  action show_two_hours
    nav = push(nav, path(\"two_hours\"))

  action show_unowned
    nav = push(nav, path(\"unowned_dest\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(b1=arm_1h, b2=arm_30m, b3=arm_2h)
      if e.name == \"hourly\"
        Hourly
      if e.name == \"half_hour\"
        HalfHour
      if e.name == \"two_hours\"
        TwoHours
      if e.name == \"unowned_dest\"
        UnownedDest

component Home
  props
    b1: action
    b2: action
    b3: action
  view
    column
      button \"Hourly\" press=b1
      button \"HalfHour\" press=b2
      button \"TwoHours\" press=b3

component Hourly
  view
    text \"Hourly\"

component HalfHour
  view
    text \"HalfHour\"

component TwoHours
  view
    text \"TwoHours\"

component UnownedDest
  view
    text \"UnownedDest\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "every-waits", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let hourly = comp_id("Hourly");
        let half_hour = comp_id("HalfHour");
        let two_hours = comp_id("TwoHours");
        let unowned_dest = comp_id("UnownedDest");
        let lines: Vec<(ComponentId, u32, ComponentId, Option<&str>)> = map
            .flow
            .lines
            .iter()
            .map(|l| (l.board, l.from.element, l.to, l.wait.as_ref().map(|w| w.words.as_str())))
            .collect();
        assert_eq!(
            lines,
            vec![
                (home, 1, hourly, Some("Every hour")),
                (home, 2, half_hour, Some("Every 30 min")),
                (home, 3, two_hours, Some("Every 2 h")),
            ],
            "{:#?}",
            map.flow.lines
        );
        assert!(map.flow.ends.is_empty(), "every waits suppress End on empty(nav): {:#?}", map.flow.ends);
        assert!(
            map.flow
                .starts
                .iter()
                .any(|s| s.words == "Every hour" && s.to == vec![unowned_dest]),
            "unowned every(1h, ...) emits Start with \"Every hour\": {:#?}",
            map.flow.starts
        );
    }

    /// Regression (UNIV-8243 r4 #1 [P1]): large outcome status literals are
    /// interned to `u32` IDs and metered once instead of cloned/hashed per
    /// branch in `seen_lines`.
    #[test]
    fn flow_interns_and_meters_large_outcome_labels() {
        let long_status = "purchased_".to_owned() + &"x".repeat(400);
        let expected_outcome = "Purchased ".to_owned() + &"x".repeat(400);
        let source = format!(
            "\
shape CustomResult
  status: string

send client buy_custom(): CustomResult

routes nav
  home \"/\"
  thanks \"/thanks\"

event client opened()

component App
  state branch = 0
  mutation order: CustomResult  then after_order

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action start_order
    send order = buy_custom()

  action after_order
    match order
      case some(r)
        if r.status == \"{long_status}\"
          if branch == 0
            nav = push(nav, path(\"thanks\"))
          else if branch == 1
            nav = push(nav, path(\"thanks\"))
          else
            nav = push(nav, path(\"thanks\"))
      case none
        branch = 0

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(buy=start_order)
      if e.name == \"thanks\"
        Thanks

component Home
  props
    buy: action
  view
    column
      button \"Buy\" press=buy

component Thanks
  view
    text \"Thanks\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "intern-outcome", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let thanks = comp_id("Thanks");
        let matching: Vec<_> = map.flow.lines.iter().filter(|l| l.board == home && l.to == thanks).collect();
        assert_eq!(matching.len(), 1, "duplicate interned outcome lines collapse to one: {matching:#?}");
        assert_eq!(matching[0].outcome.as_deref(), Some(expected_outcome.as_str()));
    }

    /// Regression (UNIV-8243 r4 #2 & #3 [P2]): state-dependency pruning walks
    /// `Step::Action` arguments into callee parameters and resolves root derives
    /// per caller instead of dropping derives after an earlier unrelated action
    /// visits them.
    #[test]
    fn flow_relevant_states_tracks_action_parameters_and_shared_derives() {
        let source = "\
routes nav
  home \"/\"
  later \"/later\"

event client opened()

component App
  state source = false
  state sink = false
  state due = false
  state unused = false
  derive shared = source

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action earlier_unrelated
    unused = shared

  action copy_to_due(flag: boolean)
    due = flag

  action copy_chain(flag: boolean)
    copy_to_due(flag)

  action arm_via_param
    source = true
    nav = empty(nav)

  action forward_source
    copy_chain(shared)

  task step_one  when source
    change(forward_source)

  task show_later  when due and here
    after(2h, open_later)

  action open_later
    nav = push(nav, path(\"later\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(arm=arm_via_param)
      if e.name == \"later\"
        Later

component Home
  props
    arm: action
  view
    column
      button \"Arm\" press=arm

component Later
  view
    text \"Later\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "param-derive-deps", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let later = comp_id("Later");
        assert!(
            map.flow.lines.iter().any(|l| l.board == home && l.to == later && l.wait.is_some()),
            "source flowing through shared derive + Step::Action params must not be pruned: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r4 #4 & #5 [P2]): when collapsed-branch co-pairs
    /// hit `MAX_CO_PAIRS` or expression witnesses hit `MAX_WITNESSES`, overflow
    /// flags fail open so valid cross-slot combinations are never falsely
    /// rejected.
    #[test]
    fn flow_co_pairs_and_witness_overflow_fail_open() {
        // 1. Over 16 disjuncts on a collapsed branch exceed `MAX_WITNESSES` (16);
        //    the 17th/18th branch must still arm its wait task.
        let mut ifs = String::new();
        for i in 0..=36 {
            let kw = if i == 0 { "if" } else { "else if" };
            ifs.push_str(&format!(
                "    {kw} pick == {i}\n      a = {a}\n      b = {b}\n      c = {c}\n",
                a = i % 3,
                b = (i / 3) % 3,
                c = i == 36,
            ));
        }
        let mut or_terms = Vec::new();
        for i in 0..=17 {
            or_terms.push(format!("(a == {} and b == {})", i % 3, (i / 3) % 3));
        }
        let or_chain = or_terms.join(" or ");
        let source = format!(
            "\
routes nav
  home \"/\"
  dest \"/dest\"

event client opened()

component App
  state pick = 0
  state a = 0
  state b = 0
  state c = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action choose
{ifs}    nav = empty(nav)

  task fire  when ({or_chain}) and c and here
    after(1h, open_dest)

  action open_dest
    nav = push(nav, path(\"dest\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=choose)
      if e.name == \"dest\"
        Dest

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Dest
  view
    text \"Dest\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "witness-overflow", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let dest = comp_id("Dest");
        assert!(
            map.flow.lines.iter().any(|l| l.board == home && l.to == dest && l.wait.is_some()),
            "witness overflow on >16 disjuncts must fail open and emit wait line: {:#?}",
            map.flow.lines
        );

        // 2. Overflowing `CoPairs` past `MAX_CO_PAIRS` still rejects same-slot
        //    contradictions while treating unrecorded cross-slot pairs as
        //    conservatively compatible.
        let mut co = flow::CoPairs::default();
        for s in 0..=2100usize {
            co.insert(((0, flow::ValAtom::Exact(0, 1)), (s.saturating_add(1), flow::ValAtom::Exact(0, 1))));
        }
        assert!(co.overflow, "CoPairs must mark overflow once MAX_CO_PAIRS is exceeded");
        assert!(
            flow::FlowBuilder::witnesses_compatible(
                &co,
                &[(9999, flow::ValAtom::Exact(0, 1))],
                &[(8888, flow::ValAtom::Exact(0, 1))],
            ),
            "overflowed CoPairs must treat cross-slot pairs as compatible"
        );
        assert!(
            !flow::FlowBuilder::witnesses_compatible(
                &co,
                &[(5, flow::ValAtom::Exact(0, 0))],
                &[(5, flow::ValAtom::Exact(0, 1))],
            ),
            "overflowed CoPairs must still reject same-slot contradictions"
        );
    }

    /// Regression (UNIV-8243 r4 #6 [P2]): a conditional router alias like
    /// `pick ? nav : empty(nav)` is NOT unconditionally the direct `nav` state,
    /// so `back(chosen)` must leave `MapFlowBack.to` unnamed (`None`).
    #[test]
    fn flow_mixed_conditional_nav_alias_keeps_back_unnamed() {
        let source = "\
routes nav
  home \"/\"
  detail \"/detail\"

event client opened()

component App
  state pick = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action open_detail
    nav = push(nav, path(\"detail\"))

  action go_back_mixed
    let chosen = pick ? nav : empty(nav)
    nav = back(chosen)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(next=open_detail)
      if e.name == \"detail\"
        Detail(back=go_back_mixed)

component Home
  props
    next: action
  view
    column
      button \"Next\" press=next

component Detail
  props
    back: action
  view
    column
      button \"Back\" press=back
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "mixed-nav-alias", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let detail = comp_id("Detail");
        let back = map.flow.backs.iter().find(|b| b.board == detail).expect("Detail Back emitted");
        assert_eq!(back.to, None, "pick ? nav : empty(nav) must not prove a direct Back target: {back:#?}");
    }

    /// Regression (UNIV-8243 r4 #7 [P2]): 15 uncertain immediate `change` tasks
    /// settle via wave-based frontier compaction without exponential queue
    /// blowup or meter exhaustion.
    #[test]
    fn flow_fifteen_uncertain_change_tasks_settle_under_wave_compaction() {
        let mut states = String::from("  state armed = false\n  state ready = false\n");
        let mut tasks = String::new();
        let mut actions = String::new();
        for i in 0..15 {
            states.push_str(&format!("  state ext_{i} = false\n  state flag_{i} = false\n"));
            tasks.push_str(&format!(
                "  task t_{i}  when armed and ext_{i}\n    change(set_{i})\n\n"
            ));
            actions.push_str(&format!("  action set_{i}\n    flag_{i} = true\n\n"));
        }
        let source = format!(
            "\
routes nav
  home \"/\"
  done \"/done\"

event client opened()

component App
{states}
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action start_work
    armed = true
    ready = true
    nav = empty(nav)

{tasks}{actions}
  task finish_later  when ready and here
    after(2h, go_done)

  action go_done
    nav = push(nav, path(\"done\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=start_work)
      if e.name == \"done\"
        Done

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Done
  view
    text \"Done\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "wave-compaction", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let done = comp_id("Done");
        assert!(
            map.flow.lines.iter().any(|l| l.board == home && l.to == done && l.wait.is_some()),
            "15 uncertain change tasks must settle cleanly without blowing meter: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r4 #8 [P2]): multiple wait tasks sharing a give-up
    /// exit task reuse cached `find_wait_give_up` results and all carry the
    /// expected give-up clause.
    #[test]
    fn flow_multiple_wait_tasks_share_cached_give_up_probe() {
        let source = "\
routes nav
  home \"/\"
  w1 \"/w1\"
  w2 \"/w2\"
  w3 \"/w3\"

event client opened()

component App
  state armed = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action arm_all
    armed = true
    nav = empty(nav)

  task wait_one  when armed and here
    after(1h, open_w1)

  task wait_two  when armed and here
    after(2h, open_w2)

  task wait_three  when armed and here
    after(3h, open_w3)

  task give_up  when armed and not here
    after(24h, leave_now)

  action open_w1
    nav = push(nav, path(\"w1\"))

  action open_w2
    nav = push(nav, path(\"w2\"))

  action open_w3
    nav = push(nav, path(\"w3\"))

  action leave_now
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(arm=arm_all)
      if e.name == \"w1\"
        W1
      if e.name == \"w2\"
        W2
      if e.name == \"w3\"
        W3

component Home
  props
    arm: action
  view
    column
      button \"Arm\" press=arm

component W1
  view
    text \"W1\"

component W2
  view
    text \"W2\"

component W3
  view
    text \"W3\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "cached-give-up", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.lines.len(), 3, "expected 3 wait lines: {:#?}", map.flow.lines);
        for line in &map.flow.lines {
            let wait = line.wait.as_ref().expect("wait clause present");
            let give_up = wait.give_up.as_ref().expect("give_up present on every wait line");
            assert_eq!(give_up.words, "After 24 h, end");
        }
    }

    /// Regression (UNIV-8243 r4 #9 [P2]): when a mutation's `then` arm writes
    /// state that triggers an immediate `change` task to navigate, the emitted
    /// line preserves the originating mutation's `outcome` and sibling `stays`
    /// (without listing the navigating outcome as a stay).
    #[test]
    fn flow_mutation_outcome_and_stays_survive_immediate_change_task() {
        let source = "\
use Purchase, restore from \"nux/store\"

routes nav
  home \"/\"
  thanks \"/thanks\"

event client opened()

component App
  state bought_ok = false
  state note = \"\"
  mutation bought: Purchase  then handle_bought

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_buy
    send bought = restore()

  action handle_bought
    match bought
      case some(r)
        if r.status == \"completed\"
          bought_ok = true
        if r.status == \"failed\"
          note = \"failed\"
      case none
        note = \"none\"

  task open_thanks  when bought_ok and here
    change(go_thanks)

  action go_thanks
    nav = push(nav, path(\"thanks\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(buy=tap_buy)
      if e.name == \"thanks\"
        Thanks

component Home
  props
    buy: action
  view
    column
      button \"Buy\" press=buy

component Thanks
  view
    text \"Thanks\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "change-preserves-outcome", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let comp_id = |name: &str| map.components.iter().find(|c| c.name == name).expect(name).component;
        let home = comp_id("Home");
        let thanks = comp_id("Thanks");
        let line = map
            .flow
            .lines
            .iter()
            .find(|l| l.board == home && l.to == thanks)
            .expect("line Home -> Thanks emitted");
        assert_eq!(line.outcome.as_deref(), Some("Restored"), "outcome preserved across change task: {line:#?}");
        let stay_words: Vec<&str> = line.stays.iter().map(|s| s.words.as_str()).collect();
        assert_eq!(stay_words, vec!["Failed"], "only non-navigating sibling outcome listed in stays: {line:#?}");
    }

    /// Regression (UNIV-8243 r4 #10 [P2]): nested start guards accumulate with
    /// `and`, sequential guarded start branches accumulate with `or`, and an
    /// unconditional sibling start path clears `only_if`.
    #[test]
    fn flow_start_guards_accumulate_nested_and_sequential_conditions() {
        let source = "\
routes nav
  a \"/a\"
  b \"/b\"

event client nested_ev()
event client sequential_ev()
event client mixed_ev()

component App
  state allowed = false
  state eligible = false
  state first = false
  state second = false

  on nested_ev
    enter_nested

  on sequential_ev
    enter_sequential

  on mixed_ev
    enter_mixed

  action enter_nested
    if allowed
      if eligible
        nav = push(nav, path(\"a\"))

  action enter_sequential
    if first
      nav = push(nav, path(\"a\"))
    else if second
      nav = push(nav, path(\"b\"))

  action enter_mixed
    if first
      nav = push(nav, path(\"a\"))
    else
      nav = push(nav, path(\"b\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"a\"
        A
      if e.name == \"b\"
        B

component A
  view
    text \"A\"

component B
  view
    text \"B\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "nested-start-guards", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.starts.len(), 3, "{:#?}", map.flow.starts);
        assert_eq!(
            map.flow.starts[0].only_if.as_ref().map(|c| c.words.as_str()),
            Some("Allowed and eligible"),
            "nested guards must combine with `and`: {:#?}",
            map.flow.starts[0]
        );
        assert_eq!(
            map.flow.starts[1].only_if.as_ref().map(|c| c.words.as_str()),
            Some("First or second"),
            "sequential guarded start paths must combine with `or`: {:#?}",
            map.flow.starts[1]
        );
        assert_eq!(
            map.flow.starts[2].only_if, None,
            "unconditional sibling start path must leave only_if as None: {:#?}",
            map.flow.starts[2]
        );
    }

    /// Regression (UNIV-8243 r4 #11 [P2]): when one button sends two distinct
    /// mutations, each mutation's emitted line lists only its own non-navigating
    /// `stays` and never mixes sibling outcomes from the other mutation.
    #[test]
    fn flow_stays_are_scoped_to_originating_mutation() {
        let source = "\
use Purchase, product, purchase, restore from \"nux/store\"

routes nav
  home \"/\"
  thanks \"/thanks\"

event client opened()

component App
  resource annual_product = product(ios=\"pro.yearly\", android=\"pro:yearly\")
  state note = \"\"
  mutation bought: Purchase  then handle_bought
  mutation restored: Purchase  then handle_restored

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_both
    send bought = purchase(annual_product)
    send restored = restore()

  action handle_bought
    match bought
      case some(r)
        if r.status == \"completed\"
          nav = push(nav, path(\"thanks\"))
        if r.status == \"canceled\"
          note = \"canceled\"
      case none
        note = \"none\"

  action handle_restored
    match restored
      case some(r)
        if r.status == \"completed\"
          nav = push(nav, path(\"thanks\"))
        if r.status == \"failed\"
          note = \"failed\"
      case none
        note = \"none\"

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_both)
      if e.name == \"thanks\"
        Thanks

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Thanks
  view
    text \"Thanks\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "scoped-stays", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let bought_line = map
            .flow
            .lines
            .iter()
            .find(|l| l.outcome.as_deref() == Some("Bought"))
            .expect("Bought line emitted");
        let restored_line = map
            .flow
            .lines
            .iter()
            .find(|l| l.outcome.as_deref() == Some("Restored"))
            .expect("Restored line emitted");
        let bought_stays: Vec<&str> = bought_line.stays.iter().map(|s| s.words.as_str()).collect();
        let restored_stays: Vec<&str> = restored_line.stays.iter().map(|s| s.words.as_str()).collect();
        assert_eq!(bought_stays, vec!["Canceled"], "Bought stays must not include Restored's Failed: {bought_line:#?}");
        assert_eq!(restored_stays, vec!["Failed"], "Restored stays must not include Bought's Canceled: {restored_line:#?}");
    }

    /// Regression (UNIV-8243 r5 #1 [P1] & #6 [P2]): large start guards are
    /// interned once to `GuardClauseId` (no per-`NavHit` string cloning) and
    /// deduplicated via `HashSet` in `combine_start_guards` instead of an
    /// O(N^2 * literal_len) linear scan.
    #[test]
    fn flow_guarded_many_arm_match_interns_guard_without_cloning_strings() {
        let long_lit = "g_".to_owned() + &"z".repeat(400);
        let mut match_arms = String::new();
        for i in 0..40 {
            let kw = if i == 0 { "if" } else { "else if" };
            match_arms.push_str(&format!("      {kw} branch == {i}\n        nav = push(nav, path(\"dest\"))\n"));
        }
        match_arms.push_str("      else\n        nav = push(nav, path(\"dest\"))\n");
        let mut sibling_ifs = String::new();
        for i in 0..30 {
            let kw = if i == 0 { "if" } else { "else if" };
            sibling_ifs.push_str(&format!(
                "    {kw} tag == \"{long_lit}_{i}\"\n      nav = push(nav, path(\"dest\"))\n"
            ));
        }
        let source = format!(
            "\
routes nav
  dest \"/dest\"

event client many_arms()
event client many_siblings()

component App
  state tag = \"\"
  state branch = 0

  on many_arms
    enter_many_arms

  on many_siblings
    enter_many_siblings

  action enter_many_arms
    if tag == \"{long_lit}\"
{match_arms}
  action enter_many_siblings
{sibling_ifs}
  view
    for e in stack(nav) key=e.id
      if e.name == \"dest\"
        Dest

component Dest
  view
    text \"Dest\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "intern-guards", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.starts.len(), 2, "{:#?}", map.flow.starts);
        let expected_many = format!("Tag is {long_lit}");
        assert_eq!(
            map.flow.starts[0].only_if.as_ref().map(|c| c.words.as_str()),
            Some(expected_many.as_str()),
            "40-arm match under large guard collapses to single interned guard"
        );
        let sibling_guard = map.flow.starts[1]
            .only_if
            .as_ref()
            .expect("30 sibling guarded starts emit combined only_if");
        assert!(sibling_guard.words.contains(&format!("Tag is {long_lit}_0")));
        assert!(sibling_guard.words.contains(&format!("tag is {long_lit}_29")));
    }

    /// Regression (UNIV-8243 r5 #2 [P2]): when `settle_immediate_tasks` hits
    /// `max_waves` with unresolved branches still in `frontier`, those
    /// unfinished branches are NOT appended to `settled` so waits that an
    /// eventual exit task would cancel are never emitted.
    #[test]
    fn flow_unsettled_wave_exhaustion_omits_speculative_waits() {
        let mut states = String::from(
            "  state armed = false\n  state ext_a = false\n  state ext_b = false\n",
        );
        let mut tasks = String::from(
            "  task maybe_exit_a  when armed and ext_a\n    change(do_exit)\n\n\
             \x20 task maybe_exit_b  when armed and ext_b\n    change(do_exit)\n\n",
        );
        let mut actions = String::from("  action do_exit\n    exit\n\n");
        for i in 0..40 {
            states.push_str(&format!("  state c_{i} = false\n"));
            let trigger = if i == 0 {
                "armed".to_owned()
            } else {
                format!("c_{}", i - 1)
            };
            tasks.push_str(&format!("  task step_{i}  when {trigger}\n    change(mark_{i})\n\n"));
            actions.push_str(&format!("  action mark_{i}\n    c_{i} = true\n\n"));
        }
        tasks.push_str("  task final_cancel  when c_39\n    change(do_exit)\n\n");
        let source = format!(
            "\
routes nav
  home \"/\"
  later \"/later\"

event client opened()

component App
{states}
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action arm_wait
    armed = true
    nav = empty(nav)

{tasks}{actions}
  task show_later  when armed and here
    after(2h, open_later)

  action open_later
    nav = push(nav, path(\"later\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(arm=arm_wait)
      if e.name == \"later\"
        Later

component Home
  props
    arm: action
  view
    column
      button \"Arm\" press=arm

component Later
  view
    text \"Later\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "wave-exhaustion-exit", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(
            map.flow.lines.is_empty(),
            "unfinished frontier after wave exhaustion must not emit speculative wait lines: {:#?}",
            map.flow.lines
        );
        assert_eq!(
            map.flow.starts.len(),
            1,
            "wave-exhausted button wait must stay owned and never leak into standalone starts: {:#?}",
            map.flow.starts
        );
    }

    /// Regression (UNIV-8243 r5 #3 [P2]): sibling mutually exclusive status
    /// `if`s (`r.status == "completed"` followed by `r.status == "failed"`) do
    /// not relabel the completed branch as `Failed` or emit a spurious
    /// `Failed -> Thanks` line.
    #[test]
    fn flow_sibling_mutually_exclusive_status_ifs_do_not_relabel_branches() {
        let source = "\
use Purchase, restore from \"nux/store\"

routes nav
  home \"/\"
  thanks \"/thanks\"

event client opened()

component App
  state bought_ok = false
  state failed_flag = false
  mutation bought: Purchase  then handle_bought

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_buy
    send bought = restore()

  action handle_bought
    match bought
      case some(r)
        if r.status == \"completed\"
          bought_ok = true
        if r.status == \"failed\"
          failed_flag = true
      case none
        failed_flag = false

  task open_thanks  when bought_ok and here
    change(go_thanks)

  task clear_failed  when failed_flag
    change(noop_failed)

  action go_thanks
    nav = push(nav, path(\"thanks\"))

  action noop_failed
    failed_flag = false

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(buy=tap_buy)
      if e.name == \"thanks\"
        Thanks

component Home
  props
    buy: action
  view
    column
      button \"Buy\" press=buy

component Thanks
  view
    text \"Thanks\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "sibling-status-ifs", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let outcomes: Vec<Option<&str>> = map.flow.lines.iter().map(|l| l.outcome.as_deref()).collect();
        assert_eq!(
            outcomes,
            vec![Some("Restored")],
            "sibling failed `if` must not relabel completed branch as Failed: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r5 #4 [P2]): an unconditional follow-up state write
    /// outside an outcome `if` preserves the branch's `outcome_label` instead of
    /// resetting it to `Unset` (which would fall back to the mutation's success
    /// name and leave `Failed` in `stays`).
    #[test]
    fn flow_unconditional_followup_write_preserves_branch_outcome_label() {
        let source = "\
use Purchase, restore from \"nux/store\"

routes nav
  home \"/\"
  retry \"/retry\"

event client opened()

component App
  state retry_ready = false
  state done = false
  mutation bought: Purchase  then handle_bought

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_buy
    send bought = restore()

  action handle_bought
    match bought
      case some(r)
        if r.status == \"failed\"
          retry_ready = true
        done = true
      case none
        done = false

  task open_retry  when retry_ready and done and here
    change(go_retry)

  action go_retry
    nav = push(nav, path(\"retry\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(buy=tap_buy)
      if e.name == \"retry\"
        Retry

component Home
  props
    buy: action
  view
    column
      button \"Buy\" press=buy

component Retry
  view
    text \"Retry\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "followup-preserves-outcome", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
        assert_eq!(
            map.flow.lines[0].outcome.as_deref(),
            Some("Failed"),
            "follow-up write outside `if` must preserve Failed outcome: {:#?}",
            map.flow.lines[0]
        );
        assert!(
            map.flow.lines[0].stays.is_empty(),
            "Failed navigated via change task and must not remain in stays: {:#?}",
            map.flow.lines[0]
        );
    }

    /// Regression (UNIV-8243 r5 #5 [P2]): compacting >32 differing non-success
    /// status branches marks `outcome_label` as `Ambiguous` rather than `Unset`,
    /// so downstream tasks never fall back to the mutation's success name.
    #[test]
    fn flow_compacted_differing_status_branches_do_not_fall_back_to_success_name() {
        let mut states = String::from("  state trig = false\n");
        let mut ifs = String::new();
        for i in 0..33 {
            let kw = if i == 0 { "if" } else { "else if" };
            states.push_str(&format!("  state s_{i} = false\n"));
            ifs.push_str(&format!(
                "        {kw} r.status == \"err_{i}\"\n          s_{i} = true\n          trig = true\n"
            ));
        }
        let mut tasks = String::from("  task on_trig  when trig and here\n    change(go_err)\n\n");
        let mut actions = String::from("  action go_err\n    nav = push(nav, path(\"err\"))\n\n");
        for i in 0..33 {
            tasks.push_str(&format!("  task keep_{i}  when s_{i}\n    change(clear_{i})\n\n"));
            actions.push_str(&format!("  action clear_{i}\n    s_{i} = false\n\n"));
        }
        let source = format!(
            "\
shape CustomResult
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  err \"/err\"

event client opened()

component App
{states}  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
{ifs}      case none
        trig = false

{tasks}{actions}
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"err\"
        ErrView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component ErrView
  view
    text \"Err\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "ambiguous-outcome-compact", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(
            !map.flow.lines.is_empty(),
            "expected compacted error branches to emit Home -> ErrView line"
        );
        assert!(
            map.flow.lines.iter().all(|l| l.outcome.as_deref() != Some("Bought")),
            "compacting 33 non-success status branches must never fall back to mutation success name `Bought`: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r6 #1 [P2]): an explicit `if r.status == "failed"`
    /// guard refines a previously compacted `OutcomeLabel::Ambiguous` branch to
    /// `OutcomeLabel::Exact("Failed")` instead of leaving the downstream Retry
    /// line unlabeled.
    #[test]
    fn flow_explicit_status_if_refines_ambiguous_compacted_branch() {
        let mut states = String::from("  state retry_ready = false\n");
        let mut pre_ifs = String::new();
        for i in 0..33 {
            let kw = if i == 0 { "if" } else { "else if" };
            states.push_str(&format!("  state s_{i} = false\n"));
            pre_ifs.push_str(&format!(
                "        {kw} r.code == \"code_{i}\"\n          s_{i} = true\n"
            ));
        }
        let mut tasks = String::from("  task open_retry  when retry_ready and here\n    change(go_retry)\n\n");
        let mut actions = String::from("  action go_retry\n    nav = push(nav, path(\"retry\"))\n\n");
        for i in 0..33 {
            tasks.push_str(&format!("  task keep_{i}  when s_{i}\n    change(clear_{i})\n\n"));
            actions.push_str(&format!("  action clear_{i}\n    s_{i} = false\n\n"));
        }
        let source = format!(
            "\
shape CustomResult
  code: string
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  retry \"/retry\"

event client opened()

component App
{states}  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
{pre_ifs}        if r.status == \"failed\"
          retry_ready = true
      case none
        retry_ready = false

{tasks}{actions}
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"retry\"
        Retry

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Retry
  view
    text \"Retry\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "refine-ambiguous-status", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.lines.len(), 1, "{:#?}", map.flow.lines);
        assert_eq!(
            map.flow.lines[0].outcome.as_deref(),
            Some("Failed"),
            "explicit `if r.status == \"failed\"` must refine Ambiguous branch to Failed: {:#?}",
            map.flow.lines[0]
        );
    }

    /// Regression (UNIV-8243 r5 #7 & r6 #3 [P2]): guard precedence is tracked
    /// from the typed AST (`has_top_level_or`), so both `(a) or (b)` and
    /// backtick template literals containing an unmatched `(` like `` `(${suffix}` ``
    /// wrap cleanly when combined under a nested `and`, while `(a or b) and not pro`
    /// keeps its grouping.
    #[test]
    fn flow_parenthesize_if_or_tracks_ast_precedence_across_parens_and_templates() {
        let source = "\
routes nav
  dest \"/dest\"

event client parens_ev()
event client template_ev()
event client and_ev()

component App
  state a = false
  state b = false
  state c = false
  state pro = false
  state tag = \"\"
  state suffix = \"x\"

  on parens_ev
    enter_parens

  on template_ev
    enter_template

  on and_ev
    enter_and

  action enter_parens
    if (a) or (b)
      if c
        nav = push(nav, path(\"dest\"))

  action enter_template
    if tag == `(${suffix}` or b
      if c
        nav = push(nav, path(\"dest\"))

  action enter_and
    if (a or b) and not pro
      if c
        nav = push(nav, path(\"dest\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"dest\"
        Dest

component Dest
  view
    text \"Dest\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "ast-or-parens", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert_eq!(map.flow.starts.len(), 3, "{:#?}", map.flow.starts);
        assert_eq!(
            map.flow.starts[0].only_if.as_ref().map(|cl| cl.words.as_str()),
            Some("Either a or b, and c")
        );
        assert_eq!(
            map.flow.starts[1].only_if.as_ref().map(|cl| cl.words.as_str()),
            Some("(tag == `(${suffix}` or b) and c")
        );
        assert_eq!(
            map.flow.starts[2].only_if.as_ref().map(|cl| cl.words.as_str()),
            Some("Either a or b, and not pro and c")
        );
    }

    #[test]
    fn map_shapes_and_preview_records_carry_shape_and_field_names() {
        let paywall = "\
use Product from \"nux/store\"

shape Choice
  plan: enum<\"annual\", \"monthly\">
  name: string
  product: Product

component Paywall
  props
    plans: Choice[]
    failed: boolean
    close: action
  view
    column
      for c in plans key=c.plan
        text c.name
      if failed
        text \"Failed\"
      button \"Close\" press=close

preview \"Failed\"
  Paywall(plans=[Choice(plan=\"annual\", name=\"Yearly\", product=Product(id=\"a\", title=\"Annual\", price=\"$59\", period=\"year\", owned=false))], failed=true)
";
        let main = "\
use Paywall, Choice from \"paywall\"
use product from \"nux/store\"

routes nav
  paywall \"/paywall\"

event client started()

component App
  resource annual = product(ios=\"a\", android=\"a\")
  derive c = Choice(plan=\"annual\", name=\"Yearly\", product=annual)
  on started
    open
  action open
    nav = push(nav, path(\"paywall\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == \"paywall\"
        Paywall(plans=[c], failed=false, close=close)
";
        let files = [("main.pr", main), ("paywall.pr", paywall)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "shapes-map", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;

        let main_file = map.files.iter().position(|f| !f.shipped && f.path == "main.pr").expect("main.pr") as u32;
        let paywall_file = map.files.iter().position(|f| !f.shipped && f.path == "paywall.pr").expect("paywall.pr") as u32;

        let choice = map.shapes.iter().find(|s| s.name == "Choice").expect("Choice shape");
        assert_eq!(choice.file, paywall_file);
        assert_eq!(choice.fields, vec!["plan", "name", "product"]);
        assert_eq!(choice.in_files, vec![main_file, paywall_file]);

        let product = map.shapes.iter().find(|s| s.name == "Product").expect("Product shape");
        assert!(map.files[product.file as usize].shipped, "Product is from shipped library");
        assert_eq!(product.fields[0], "id");
        assert_eq!(product.in_files, vec![paywall_file], "only paywall.pr imports Product by name");

        let preview = map.previews.first().expect("Failed preview");
        assert!(preview.props[0].literal, "literal list of shape constructors is literal");
        let MapPreviewValue::List(items) = &preview.props[0].value else {
            panic!("expected list, got {:?}", preview.props[0].value);
        };
        let MapPreviewValue::Record { shape, names, fields } = &items[0] else {
            panic!("expected Choice record, got {:?}", items[0]);
        };
        assert_eq!(shape.as_deref(), Some("Choice"));
        assert_eq!(names, &vec!["plan".to_owned(), "name".to_owned(), "product".to_owned()]);
        let MapPreviewValue::Record { shape: prod_shape, names: prod_names, .. } = &fields[2] else {
            panic!("expected nested Product record, got {:?}", fields[2]);
        };
        assert_eq!(prod_shape.as_deref(), Some("Product"));
        assert_eq!(prod_names, &product.fields);

        let json = map.json();
        assert!(json.contains("\"shapes\":["), "{json}");
        assert!(json.contains("\"shape\":\"Choice\",\"names\":[\"plan\",\"name\",\"product\"]"), "{json}");
        assert!(json.contains("\"shape\":\"Product\",\"names\":[\"id\",\"title\",\"price\""), "{json}");
    }

    /// Regression (UNIV-8243 r7 #1 [P1]): exiting across many uncertain
    /// settlement branches merges written slots into a single O(|states|)
    /// `unsettled_states` map without cloning `committed` / `spans` per fork,
    /// keeping wait ownership intact with no leaked standalone Start tab.
    #[test]
    fn flow_many_exiting_settlement_branches_preserve_wait_ownership_in_bounded_memory() {
        let mut states = String::from("  state armed = false\n  state stage = false\n");
        let mut tasks = String::from("  task start_stage  when armed\n    change(set_stage)\n\n");
        let mut actions = String::from("  action set_stage\n    stage = true\n\n  action do_exit\n    exit\n\n");
        for i in 0..14 {
            states.push_str(&format!("  state ext_{i} = false\n  state f_{i} = false\n"));
            tasks.push_str(&format!(
                "  task maybe_step_{i}  when stage and ext_{i}\n    change(step_{i})\n\n"
            ));
            actions.push_str(&format!(
                "  action step_{i}\n    if ext_{i}\n      exit\n    else\n      f_{i} = true\n\n"
            ));
        }
        tasks.push_str("  task always_exit  when stage\n    change(do_exit)\n\n");
        let source = format!(
            "\
routes nav
  home \"/\"
  later \"/later\"

event client opened()

component App
{states}
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_arm
    armed = true
    nav = empty(nav)

{tasks}{actions}
  task later_wait  when stage and here
    after(2h, open_later)

  action open_later
    nav = push(nav, path(\"later\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(arm=tap_arm)
      if e.name == \"later\"
        Later

component Home
  props
    arm: action
  view
    column
      button \"Arm\" press=arm

component Later
  view
    text \"Later\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "bounded-unsettled", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(
            map.flow.lines.is_empty(),
            "exiting change tasks cancel wait line: {:#?}",
            map.flow.lines
        );
        assert_eq!(
            map.flow.starts.len(),
            1,
            "later_wait armed on exited settlement wave must stay button-owned and never emit Start: {:#?}",
            map.flow.starts
        );
    }

    /// Regression (UNIV-8243 r7 #2 [P2]): after 33 arms on `r.status` compact
    /// to `Ambiguous` (`MixedField`), a subsequent sibling `if r.status == "failed"`
    /// must NOT stamp `Exact("Failed")` onto the merged branch carrying
    /// `completed`-only `bought_ok`, so `change(go_thanks)` never emits
    /// `Failed -> Thanks`.
    #[test]
    fn flow_sibling_status_if_after_same_field_compaction_does_not_relabel_completed() {
        let mut states = String::from("  state bought_ok = false\n  state failed_flag = false\n");
        let mut ifs = String::new();
        for i in 0..32 {
            let kw = if i == 0 { "if" } else { "else if" };
            states.push_str(&format!("  state s_{i} = false\n"));
            ifs.push_str(&format!(
                "        {kw} r.status == \"err_{i}\"\n          s_{i} = true\n"
            ));
        }
        ifs.push_str("        else if r.status == \"completed\"\n          bought_ok = true\n");
        let mut tasks = String::from(
            "  task open_thanks  when bought_ok and here\n    change(go_thanks)\n\n\
             \x20 task clear_failed  when failed_flag\n    change(noop_failed)\n\n",
        );
        let mut actions = String::from(
            "  action go_thanks\n    nav = push(nav, path(\"thanks\"))\n\n\
             \x20 action noop_failed\n    failed_flag = false\n\n",
        );
        for i in 0..32 {
            tasks.push_str(&format!("  task keep_{i}  when s_{i}\n    change(clear_{i})\n\n"));
            actions.push_str(&format!("  action clear_{i}\n    s_{i} = false\n\n"));
        }
        let source = format!(
            "\
shape CustomResult
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  thanks \"/thanks\"

event client opened()

component App
{states}  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
{ifs}        if r.status == \"failed\"
          failed_flag = true
      case none
        failed_flag = false

{tasks}{actions}
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"thanks\"
        Thanks

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component Thanks
  view
    text \"Thanks\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "no-relabel-same-field", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(!map.flow.lines.is_empty(), "expected Home -> Thanks line");
        assert!(
            map.flow.lines.iter().all(|l| l.outcome.as_deref() != Some("Failed")),
            "sibling `if r.status == \"failed\"` after same-field compaction must never emit `Failed -> Thanks`: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow.lines.iter().all(|l| l.outcome.as_deref() != Some("Bought")),
            "compacted mixed-status branch must not fall back to `Bought`: {:#?}",
            map.flow.lines
        );
    }

    /// Regression (UNIV-8243 r7 #3 [P2]): an ordinary follow-up write (`done = true`)
    /// inside an outer `if r.code == "group"` after an inner 33-arm status
    /// ladder compacts to `Ambiguous` must preserve `Ambiguous` instead of
    /// overwriting it with the outer `Exact("Group")` label.
    #[test]
    fn flow_followup_write_inside_outer_outcome_if_preserves_ambiguous_inner_ladder() {
        let mut states = String::from("  state trig = false\n  state done = false\n");
        let mut inner_ifs = String::new();
        for i in 0..33 {
            let kw = if i == 0 { "if" } else { "else if" };
            states.push_str(&format!("  state s_{i} = false\n"));
            inner_ifs.push_str(&format!(
                "          {kw} r.status == \"err_{i}\"\n            s_{i} = true\n            trig = true\n"
            ));
        }
        let mut tasks = String::from("  task on_trig  when trig and done and here\n    change(go_err)\n\n");
        let mut actions = String::from("  action go_err\n    nav = push(nav, path(\"err\"))\n\n");
        for i in 0..33 {
            tasks.push_str(&format!("  task keep_{i}  when s_{i}\n    change(clear_{i})\n\n"));
            actions.push_str(&format!("  action clear_{i}\n    s_{i} = false\n\n"));
        }
        let source = format!(
            "\
shape CustomResult
  code: string
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  err \"/err\"

event client opened()

component App
{states}  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
        if r.code == \"group\"
{inner_ifs}          done = true
      case none
        done = false

{tasks}{actions}
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"err\"
        ErrView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component ErrView
  view
    text \"Err\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "outer-if-keeps-ambiguous", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(!map.flow.lines.is_empty(), "expected Home -> ErrView line");
        assert!(
            map.flow.lines.iter().any(|l| l.outcome.is_none()),
            "compacted inner ladder must preserve Ambiguous (None) after follow-up `done = true`: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow
                .lines
                .iter()
                .all(|l| l.outcome.as_deref() != Some("Group") && l.outcome.as_deref() != Some("Bought")),
            "follow-up `done = true` inside `if r.code == \"group\"` must never overwrite inner outcomes with `Group` or `Bought`: {:#?}",
            map.flow.lines
        );
    }

    #[test]
    fn map_shapes_indexes_imports_and_builtin_shadowing_accurately() {
        let other = "\
shape LocalOnly
  value: number

component Helper
  props
    item: LocalOnly
  view
    text \"{item.value}\"
";
        let shadowed = "\
shape Failure
  custom: string

component CustomErr
  props
    err: Failure
  view
    text err.custom

component ShadowedBox
  view
    CustomErr(err=Failure(custom=\"oops\"))
";
        let main = "\
use Helper, LocalOnly from \"other\"
use ShadowedBox from \"shadowed\"

routes nav
  home \"/home\"

event client started()

component App
  state err: option<Failure> = none
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(item=LocalOnly(value=1), err=err)

component Home
  props
    item: LocalOnly
    err: option<Failure>
  view
    column
      Helper(item=item)
      ShadowedBox()
      if err != none
        text \"err\"
";
        let files = [("main.pr", main), ("other.pr", other), ("shadowed.pr", shadowed)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "shapes-index", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;

        let main_file = map.files.iter().position(|f| !f.shipped && f.path == "main.pr").expect("main.pr") as u32;
        let other_file = map.files.iter().position(|f| !f.shipped && f.path == "other.pr").expect("other.pr") as u32;
        let shadowed_file = map.files.iter().position(|f| !f.shipped && f.path == "shadowed.pr").expect("shadowed.pr") as u32;

        let local_only = map.shapes.iter().find(|s| s.name == "LocalOnly").expect("LocalOnly");
        assert_eq!(local_only.file, other_file);
        assert_eq!(local_only.in_files, vec![main_file, other_file]);

        let builtin_failure = map
            .shapes
            .iter()
            .find(|s| s.name == "Failure" && map.files[s.file as usize].shipped)
            .expect("built-in Failure");
        assert_eq!(builtin_failure.in_files, vec![main_file, other_file]);

        let custom_failure = map
            .shapes
            .iter()
            .find(|s| s.name == "Failure" && s.file == shadowed_file)
            .expect("shadowed Failure");
        assert_eq!(custom_failure.in_files, vec![shadowed_file]);
    }

    #[test]
    fn unsettled_mutually_exclusive_branches_do_not_suppress_standalone_wait_start() {
        let source = "\
routes nav
  home \"/\"
  later \"/later\"

event client opened()
event client arm_later()

component App
  state cond = false
  state step_a = false
  state step_b = false
  state a = false
  state b = false

  on opened
    open

  on arm_later
    arm_both

  action open
    nav = push(nav, path(\"home\"))

  action arm_both
    a = true
    b = true

  action tap_go
    if cond
      step_a = true
    else
      step_b = true

  action do_a
    step_a = false
    a = true
    b = false

  action do_b
    step_b = false
    a = false
    b = true

  action end_now
    exit

  action show_later
    nav = push(nav, path(\"later\"))

  task set_a  when step_a
    change(do_a)

  task set_b  when step_b
    change(do_b)

  task finish_a  when a and not b
    change(end_now)

  task finish_b  when b and not a
    change(end_now)

  task open_later  when a and b and here
    after(2h, show_later)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_go)
      if e.name == \"later\"
        LaterView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component LaterView
  view
    text \"Later\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "unsettled-co-pairs", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let later_id = map
            .components
            .iter()
            .find(|c| c.name == "LaterView")
            .map(|c| c.component)
            .expect("LaterView component");
        assert!(
            map.flow
                .starts
                .iter()
                .any(|s| s.to.contains(&later_id) && s.words.contains("2 h")),
            "mutually exclusive unsettled `(a=true, b=false)` and `(a=false, b=true)` branches must not falsely claim `when a and b` and suppress the standalone Start: {:#?}",
            map.flow.starts
        );
    }

    #[test]
    fn sequential_action_call_preserves_conjunctive_status_guards() {
        let source = "\
shape CustomResult
  code: string
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  done \"/done\"
  err \"/err\"

event client opened()

component App
  state ok = false
  state err = false
  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action mark_completed
    match bought
      case some(r)
        if r.status == \"completed\"
          ok = true
      case none
        exit

  action handle_op
    match bought
      case some(r)
        if r.code == \"group\"
          mark_completed
          if r.status == \"failed\"
            err = true
      case none
        err = false

  action go_done
    nav = push(nav, path(\"done\"))

  action go_err
    nav = push(nav, path(\"err\"))

  task on_ok  when ok and here
    change(go_done)

  task on_err  when err and here
    change(go_err)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"done\"
        DoneView
      if e.name == \"err\"
        ErrView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component DoneView
  view
    text \"Done\"

component ErrView
  view
    text \"Err\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "conjunctive-action-guards", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let done_id = map.components.iter().find(|c| c.name == "DoneView").map(|c| c.component).expect("DoneView");
        let err_id = map.components.iter().find(|c| c.name == "ErrView").map(|c| c.component).expect("ErrView");
        assert!(
            map.flow
                .lines
                .iter()
                .any(|l| l.to == done_id && l.outcome.as_deref() == Some("Bought")),
            "expected Bought -> DoneView line: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow
                .lines
                .iter()
                .any(|l| l.to == err_id && l.outcome.as_deref() == Some("Failed")),
            "expected Failed -> ErrView line: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow
                .lines
                .iter()
                .all(|l| !(l.to == err_id && l.outcome.as_deref() == Some("Bought"))),
            "sequential helper call guarded by `r.status == \"completed\"` inside `if r.code == \"group\"` must not admit the completed branch into `if r.status == \"failed\"`: {:#?}",
            map.flow.lines
        );
    }

    #[test]
    fn action_call_composition_preserves_callee_ambiguous_outcome_label() {
        let mut states = String::from("  state done = false\n");
        for i in 0..33 {
            states.push_str(&format!("  state s_{i} = false\n"));
        }
        let mut inner_ifs = String::new();
        for i in 0..33 {
            inner_ifs.push_str(&format!(
                "        if r.status == \"s_{i}\"\n          s_{i} = true\n"
            ));
        }
        let mut tasks = String::from("  task on_done  when done and here\n    change(go_err)\n\n");
        let mut actions = String::from("  action go_err\n    nav = push(nav, path(\"err\"))\n\n");
        for i in 0..33 {
            tasks.push_str(&format!("  task keep_{i}  when s_{i}\n    change(clear_{i})\n\n"));
            actions.push_str(&format!("  action clear_{i}\n    s_{i} = false\n\n"));
        }
        let source = format!(
            "\
shape CustomResult
  code: string
  status: string

send client run_op(): CustomResult

routes nav
  home \"/\"
  err \"/err\"

event client opened()

component App
{states}  mutation bought: CustomResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action fan_out_status
    match bought
      case some(r)
{inner_ifs}      case none
        exit

  action handle_op
    match bought
      case some(r)
        if r.code == \"group\"
          fan_out_status
          done = true
      case none
        done = false

{tasks}{actions}
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"err\"
        ErrView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component ErrView
  view
    text \"Err\"
"
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "callee-ambiguous-preserved", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        assert!(!map.flow.lines.is_empty(), "expected Home -> ErrView line");
        assert!(
            map.flow.lines.iter().any(|l| l.outcome.is_none()),
            "callee compacting >32 status branches into Ambiguous must keep Ambiguous (None) when composed with caller `Exact(\"Group\")`: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow
                .lines
                .iter()
                .all(|l| l.outcome.as_deref() != Some("Group") && l.outcome.as_deref() != Some("Bought")),
            "caller `Exact(\"Group\")` must not overwrite callee `OutcomeLabel::Ambiguous`: {:#?}",
            map.flow.lines
        );
    }

    #[test]
    fn status_guard_overflow_degrades_to_ambiguous_instead_of_emitting_impossible_outcome() {
        let source = "\
shape DeepResult
  f0: string
  f1: string
  f2: string
  f3: string
  f4: string
  f5: string
  f6: string
  f7: string
  status: string

send client run_op(): DeepResult

routes nav
  home \"/\"
  done \"/done\"
  err \"/err\"

event client opened()

component App
  state ok = false
  state err = false
  mutation bought: DeepResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
        if r.f0 == \"v0\"
          if r.f1 == \"v1\"
            if r.f2 == \"v2\"
              if r.f3 == \"v3\"
                if r.f4 == \"v4\"
                  if r.f5 == \"v5\"
                    if r.f6 == \"v6\"
                      if r.f7 == \"v7\"
                        if r.status == \"completed\"
                          ok = true
                        if r.status == \"failed\"
                          err = true
      case none
        exit

  action go_done
    nav = push(nav, path(\"done\"))

  action go_err
    nav = push(nav, path(\"err\"))

  task on_ok  when ok and here
    change(go_done)

  task on_err  when err and here
    change(go_err)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"done\"
        DoneView
      if e.name == \"err\"
        ErrView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component DoneView
  view
    text \"Done\"

component ErrView
  view
    text \"Err\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "status-guard-overflow", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let err_id = map.components.iter().find(|c| c.name == "ErrView").map(|c| c.component).expect("ErrView");
        assert!(
            map.flow.lines.iter().any(|l| l.to == err_id),
            "expected Home -> ErrView line: {:#?}",
            map.flow.lines
        );
        assert!(
            map.flow
                .lines
                .iter()
                .all(|l| !(l.to == err_id && l.outcome.as_deref() == Some("Bought"))),
            "overflowing MAX_STATUS_GUARDS on the 9th field guard must degrade to Ambiguous and never emit an impossible Bought -> ErrView line: {:#?}",
            map.flow.lines
        );
    }

    #[test]
    fn status_guard_overflow_suppresses_false_stays_on_direct_nav_sibling() {
        let source = "\
shape DeepResult
  f0: string
  f1: string
  f2: string
  f3: string
  f4: string
  f5: string
  f6: string
  f7: string
  status: string

send client run_op(): DeepResult

routes nav
  home \"/\"
  done \"/done\"
  err \"/err\"
  cancelled \"/cancelled\"

event client opened()

component App
  state ok = false
  state err = false
  mutation bought: DeepResult  then handle_op

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action tap_op
    send bought = run_op()

  action handle_op
    match bought
      case some(r)
        if r.f0 == \"v0\"
          if r.f1 == \"v1\"
            if r.f2 == \"v2\"
              if r.f3 == \"v3\"
                if r.f4 == \"v4\"
                  if r.f5 == \"v5\"
                    if r.f6 == \"v6\"
                      if r.f7 == \"v7\"
                        if r.status == \"completed\"
                          ok = true
                        if r.status == \"failed\"
                          err = true
                        if r.status == \"cancelled\"
                          nav = push(nav, path(\"cancelled\"))
                      else
                        exit
                    else
                      exit
                  else
                    exit
                else
                  exit
              else
                exit
            else
              exit
          else
            exit
        else
          exit
      case none
        exit

  action go_done
    nav = push(nav, path(\"done\"))

  action go_err
    nav = push(nav, path(\"err\"))

  task on_ok  when ok and here
    change(go_done)

  task on_err  when err and here
    change(go_err)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=tap_op)
      if e.name == \"done\"
        DoneView
      if e.name == \"err\"
        ErrView
      if e.name == \"cancelled\"
        CancelledView

component Home
  props
    go: action
  view
    column
      button \"Go\" press=go

component DoneView
  view
    text \"Done\"

component ErrView
  view
    text \"Err\"

component CancelledView
  view
    text \"Cancelled\"
";
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "status-guard-overflow-stays", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let map = &host.map;
        let cancelled_id = map
            .components
            .iter()
            .find(|c| c.name == "CancelledView")
            .map(|c| c.component)
            .expect("CancelledView");
        let err_id = map.components.iter().find(|c| c.name == "ErrView").map(|c| c.component).expect("ErrView");
        let cancelled_line = map
            .flow
            .lines
            .iter()
            .find(|l| l.to == cancelled_id && l.outcome.as_deref() == Some("Cancelled"))
            .unwrap_or_else(|| panic!("expected Cancelled -> CancelledView line: {:#?}", map.flow.lines));
        assert!(
            cancelled_line.stays.is_empty(),
            "overflowing MAX_STATUS_GUARDS on change-task siblings must not attach false Bought/Failed stays to Cancelled line: {:#?}",
            cancelled_line
        );
        assert!(
            map.flow
                .lines
                .iter()
                .all(|l| !(l.to == err_id && l.outcome.as_deref() == Some("Bought"))),
            "overflowing MAX_STATUS_GUARDS must still never emit Bought -> ErrView: {:#?}",
            map.flow.lines
        );
    }

    #[test]
    fn map_people_carry_named_people_and_play_world_givens_with_zero_plan_diff() {
        let base_main = "\
use access, customer from \"nuxie/person\"
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client opened()

shape Customer
  plan: option<string>
  visits: number

component App
  resource who: Customer = customer()
  resource pro = access(\"pro\")
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home(paid=pro)

component Home
  props
    paid: boolean

  view
    if paid
      text \"Pro\"
    else
      text \"Free\"
";
        let with_people = format!(
            "{base_main}\n\
person \"Annual subscriber\"
  given pro = true
  given who.plan = \"pro\"
  given who.visits = 7
  given headline = \"sleep\"

person \"Lapsed\"
  given pro = false
  given who.plan = none

person \"New person\"
"
        );
        let header = Header { app: "app", experience: "people-map", version: 1 };
        let base_files = [("main.pr", base_main)];
        let base_program = check(&base_files, "main").unwrap_or_else(|r| panic!("{}", r.text(&base_files)));
        let base_host = emit_for_host(&base_program, &base_files, &header).unwrap_or_else(|r| panic!("{}", r.text(&base_files)));

        let files = [("main.pr", with_people.as_str())];
        let program = check(&files, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));

        // Adding `person` blocks never touches a single byte of the shipped plan or scene.
        assert_eq!(host.plan.name(), base_host.plan.name(), "plan identity must be unchanged by person blocks");
        assert_eq!(host.plan.tables(), base_host.plan.tables(), "plan tables must be unchanged by person blocks");
        assert_eq!(host.scene.file, base_host.scene.file, "scene bytes must be unchanged by person blocks");

        assert_eq!(host.map.people.len(), 3);
        let sub = &host.map.people[0];
        assert_eq!(sub.name, "Annual subscriber");
        assert_eq!(sub.at.file, 0);
        assert_eq!(sub.given.len(), 4);
        assert_eq!(sub.given[0].read, "pro");
        assert_eq!(sub.given[0].field, None);
        assert_eq!(sub.given[0].value, MapPersonValue::Boolean(true));
        assert_eq!(sub.given[1].read, "who");
        assert_eq!(sub.given[1].field.as_deref(), Some("plan"));
        assert_eq!(sub.given[1].value, MapPersonValue::String("pro".to_owned()));
        assert_eq!(sub.given[2].read, "who");
        assert_eq!(sub.given[2].field.as_deref(), Some("visits"));
        assert_eq!(sub.given[2].value, MapPersonValue::Number(7.0));
        assert_eq!(sub.given[3].read, "headline");
        assert_eq!(sub.given[3].field, None);
        assert_eq!(sub.given[3].value, MapPersonValue::String("sleep".to_owned()));

        let lapsed = &host.map.people[1];
        assert_eq!(lapsed.name, "Lapsed");
        assert_eq!(lapsed.given[1].value, MapPersonValue::None);

        let empty = &host.map.people[2];
        assert_eq!(empty.name, "New person");
        assert!(empty.given.is_empty());

        let json = host.map.json();
        assert!(json.contains("\"people\":["), "{json}");
        assert!(json.contains("\"name\":\"Annual subscriber\""), "{json}");
        assert!(json.contains("\"read\":\"who\",\"field\":\"plan\",\"value\":\"pro\""), "{json}");
        assert!(json.contains("\"read\":\"who\",\"field\":\"plan\",\"value\":null"), "{json}");
        assert!(json.contains("\"name\":\"New person\""), "{json}");
    }

    #[test]
    fn person_refuses_duplicate_name_wrong_file_and_bad_given() {
        let dup = "\
use access from \"nuxie/person\"

routes nav
  home \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(paid=pro)

component Home
  props
    paid: boolean
  view
    text paid ? \"Pro\" : \"Free\"

person \"Subscriber\"
  given pro = true

person \"Subscriber\"
  given pro = false
";
        let err = check(&[("main.pr", dup)], "main").expect_err("duplicate person name must be refused");
        assert!(err.refusals.iter().any(|r| r.id == "name.declared_twice"), "{:?}", err.refusals);

        let bad_type = "\
use access from \"nuxie/person\"

routes nav
  home \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(paid=pro)

component Home
  props
    paid: boolean
  view
    text paid ? \"Pro\" : \"Free\"

person \"Broken\"
  given pro = \"yes\"
";
        let err = check(&[("main.pr", bad_type)], "main").expect_err("wrong type in person given must be refused");
        assert!(err.refusals.iter().any(|r| r.id == "type.mismatch"), "{:?}", err.refusals);

        // Regression (UNIV-8339 P2 #2): `count(...)` resources have no `t.reads` row and must be refused.
        let count_given = "\
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client opened()

component App
  resource shown = count(\"offer_shown\")
  on opened
    open
  action open
    if shown > 0
      nav = push(nav, path(\"home\"))
    else
      exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"

person \"Frequent\"
  given shown = 3
";
        let err = check(&[("main.pr", count_given)], "main").expect_err("count(...) resource in person given must be refused");
        assert!(err.refusals.iter().any(|r| r.id == "person.body"), "{:?}", err.refusals);

        // Regression (UNIV-8339 P2 #3): client source shape with a non-scalar sibling (`tags: string[]`)
        // cannot be synthesized by Play's `Slot::empty` and must be refused at check time.
        let client_list_sibling = "\
source client profile(): Profile

shape Profile
  plan: option<string>
  tags: string[]

routes nav
  home \"/\"

event client opened()

component App
  resource who = profile()
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"

person \"Pro\"
  given who.plan = \"pro\"
";
        let err = check(&[("main.pr", client_list_sibling)], "main")
            .expect_err("client source shape with non-scalar sibling must be refused in person");
        assert!(err.refusals.iter().any(|r| r.id == "person.body"), "{:?}", err.refusals);

        // Server source shape with a non-scalar sibling IS supported by Play's `world::empty` and compiles cleanly.
        let server_list_sibling = "\
use customer from \"nuxie/person\"

shape Customer
  plan: option<string>
  tags: string[]

routes nav
  home \"/\"

event client opened()

component App
  resource who: Customer = customer()
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"

person \"Pro\"
  given who.plan = \"pro\"
";
        let ok = check(&[("main.pr", server_list_sibling)], "main")
            .unwrap_or_else(|r| panic!("server source shape with list sibling should compile: {}", r.text(&[("main.pr", server_list_sibling)])));
        assert_eq!(ok.people.len(), 1);
        assert_eq!(ok.people[0].given.len(), 1);

        // Regression (UNIV-8339 r3): optional client shape source supports `given who = none`
        // because `Tables::answer_parts` + Play `Slot::empty`/`Slot::of` handle `Optional(Shape)`.
        let optional_client_shape = "\
source client profile(): option<Profile>

shape Profile
  plan: option<string>
  tags: string[]

routes nav
  home \"/\"

event client opened()

component App
  resource who = profile()
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"

person \"Anonymous\"
  given who = none
";
        let ok_opt = check(&[("main.pr", optional_client_shape)], "main")
            .unwrap_or_else(|r| panic!("optional client shape with `given who = none` should compile: {}", r.text(&[("main.pr", optional_client_shape)])));
        assert_eq!(ok_opt.people.len(), 1);
        assert_eq!(ok_opt.people[0].given.len(), 1);
        assert_eq!(ok_opt.people[0].given[0].read, "who");
        assert_eq!(ok_opt.people[0].given[0].field, None);
        assert_eq!(ok_opt.people[0].given[0].value, crate::checked::PersonValue::None);
    }

    #[test]
    fn goal2_properties_a1_a2_a3_a4_a5_and_motion_a1_a4_a8() {
        let source = "\
theme
  ink = #112233

font \"Brand\"
  400 = \"assets/brand-regular.ttf\"
  700 italic = \"assets/brand-bold-italic.ttf\"

font \"Mono\" = \"assets/mono.ttf\"

style BaseCard
  padding=16
  color=\"ink\"

style Card from BaseCard
  border-radius=12
  :disabled
    opacity=0.5
  :checked
    background-color=\"ink\"
  :active
    opacity=0.8

style FieldStyle
  padding=8
  ::placeholder
    color=#999999

keyframes pulse fps=30 quantize=true work-start=100ms work-end=900ms
  0ms rotate=0
  500ms rotate=5 cue=\"peak\"
  1000ms rotate=0

keyframes fade_out
  from opacity=1
  to opacity=0

keyframes idle_loop
  \"hero\"
    0ms translate=\"0 0\"
    400ms translate=\"0 4\"

keyframes cheer_loop
  \"hero\"
    0ms translate=\"0 0\"
    400ms translate=\"0 -4\"

routes nav
  home \"/\"
  sheet \"/sheet\"

event client opened()

component App
  state chosen = false
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  action close
    nav = empty(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(on=chosen, close=close) presentation=\"push\" swipe=none
      if e.name == \"sheet\"
        Sheet(close=close) presentation=\"sheet\" detent=\"medium large\" swipe=\"dismiss\"

component Sheet
  props
    close: action
  view
    column
      button \"Dismiss\" id=\"dismiss\" press=close

component Row
  props
    label_text: string
  view
    text label_text

component Home
  props
    on: boolean
    close: action
  state name = \"\"
  state note: option<string> = some(\"hello\")
  state items: string[] = [\"one\", \"two\"]

  action on_change(v: string)
    name = v
  action on_submit
    name = \"\"
  action on_enter
    note = none

  animator
    layer body
      entry
        to idle
      any
        to cheer when=on duration=150ms
      state idle animation=\"idle_loop 400ms infinite\" entered=on_enter
        to cheer when=on duration=200ms exit-time=50%
      state cheer animation=\"cheer_loop 400ms\"

  view
    column id=\"hero\" class=BaseCard color-scheme=\"dark\" transition=\"opacity 200ms ease-out, scale 300ms -primer-spring(0.3)\" animation=\"pulse 1s ease-in-out infinite\"
      image \"assets/pic.png\" id=\"pic\" fit=\"cover\"
      symbol \"lucide:x\" id=\"icon\"
      button \"Go\" id=\"btn\" class=Card press=close label=\"Go button\" role=\"radio\" disabled=on checked=on
      input id=\"field\" class=FieldStyle value=name change=on_change submit=on_submit placeholder=\"Type\" maxlength=40 type=\"email\" label=\"Name\"
      if on
        text \"Yes\" id=\"exit_text\" -primer-exit-animation=\"fade_out 200ms ease-in\"
      else
        text \"No\"
      match note
        case some(v)
          text v
        case none
          text \"Empty\"
      for item, idx in items key=item
        Row(label_text=item)

take walkthrough
  event opened
  tap \"btn\" hold=100ms
  wait 500ms
";
        let files = [("main.pr", source)];
        let assets = [
            crate::Asset { path: "assets/brand-regular.ttf", kind: crate::AssetKind::Font, bytes: 10 },
            crate::Asset { path: "assets/brand-bold-italic.ttf", kind: crate::AssetKind::Font, bytes: 10 },
            crate::Asset { path: "assets/mono.ttf", kind: crate::AssetKind::Font, bytes: 10 },
            crate::Asset { path: "assets/pic.png", kind: crate::AssetKind::Picture { width: 100, height: 100 }, bytes: 10 },
        ];
        let drawings = [crate::Drawing {
            set: "lucide",
            name: "x",
            width: 24.0,
            height: 24.0,
            body: "<path d=\"M18 6L6 18M6 6l12 12\" stroke=\"currentColor\" stroke-width=\"2\"/>",
        }];
        let program = crate::check_in(&files, &assets, &drawings, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let header = Header { app: "app", experience: "goal2", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let map = &host.map;

        // A4: Map.styles
        assert_eq!(map.styles.len(), 3);
        assert_eq!(map.styles[0].name, "BaseCard");
        assert_eq!(map.styles[0].from, None);
        assert_eq!(map.styles[0].members.len(), 2);
        assert_eq!(map.styles[1].name, "Card");
        assert_eq!(map.styles[1].from.as_deref(), Some("BaseCard"));
        let card_parts: Vec<StylePartKind> = map.styles[1].parts.iter().map(|p| p.kind).collect();
        assert_eq!(card_parts, vec![StylePartKind::Disabled, StylePartKind::Checked, StylePartKind::Active]);
        assert_eq!(map.styles[2].name, "FieldStyle");
        let field_parts: Vec<StylePartKind> = map.styles[2].parts.iter().map(|p| p.kind).collect();
        assert_eq!(field_parts, vec![StylePartKind::Placeholder]);

        // A5: Map.fonts
        assert_eq!(map.fonts.len(), 2);
        assert_eq!(map.fonts[0].family, "Brand");
        assert_eq!(map.fonts[0].faces.len(), 2);
        assert_eq!(map.fonts[0].faces[0].weights, (400, 400));
        assert!(!map.fonts[0].faces[0].italic);
        assert_eq!(map.fonts[0].faces[1].weights, (700, 700));
        assert!(map.fonts[0].faces[1].italic);
        assert_eq!(map.fonts[1].family, "Mono");
        assert_eq!(map.fonts[1].faces[0].weights, (1, 1000));

        // Motion A8: Map.takes
        assert_eq!(map.takes.len(), 1);
        assert_eq!(map.takes[0].name, "walkthrough");
        assert_eq!(map.takes[0].steps.len(), 3);
        assert_eq!(map.takes[0].steps[0].kind, "event");
        assert_eq!(map.takes[0].steps[1].kind, "tap");
        assert_eq!(map.takes[0].steps[1].pacing.len(), 1);
        assert_eq!(map.takes[0].steps[1].pacing[0].word, "hold");
        assert_eq!(map.takes[0].steps[2].kind, "wait");

        // Motion A1: Keyframes metadata
        let pulse = map.keyframes.iter().find(|k| k.name == "pulse").expect("pulse");
        assert_eq!(pulse.fps.map(|f| f.value), Some(30));
        assert_eq!(pulse.quantize.map(|q| q.value), Some(true));
        assert_eq!(pulse.work_start.map(|m| (m.value, m.timed)), Some((100.0, true)));
        assert_eq!(pulse.work_end.map(|m| (m.value, m.timed)), Some((900.0, true)));
        assert_eq!(pulse.cue.as_ref().map(|c| (c.name.as_str(), c.time)), Some(("peak", 500.0)));

        // Motion A4: MapFlow.routes
        assert_eq!(map.flow.routes.len(), 2);
        let home_route = map.flow.routes.iter().find(|r| r.name == "home").expect("home route");
        assert!(home_route.presentation.is_some());
        assert!(home_route.detent.is_none());
        assert!(home_route.swipe.is_some());
        let sheet_route = map.flow.routes.iter().find(|r| r.name == "sheet").expect("sheet route");
        assert!(sheet_route.presentation.is_some());
        assert!(sheet_route.detent.is_some());
        assert!(sheet_route.swipe.is_some());

        // Home component checks: A1, A2, A3, Motion A1
        let home = map.components.iter().find(|c| c.name == "Home").expect("Home");
        let hero = home.elements.iter().find(|e| e.id.as_deref() == Some("hero")).expect("hero");
        let hero_attr_names: Vec<&str> = hero.attributes.iter().map(|a| a.name.as_str()).collect();
        for expected in ["id", "class", "color-scheme", "transition", "animation"] {
            assert!(hero_attr_names.contains(&expected), "missing `{expected}` in {hero_attr_names:?}");
        }
        assert_eq!(hero.transitions.len(), 2);
        assert_eq!(hero.transitions[0].property, "opacity");
        assert_eq!(hero.transitions[0].duration, 200.0);
        assert!(hero.transitions[0].at.is_some());
        assert_eq!(hero.transitions[1].property, "scale");
        assert!(matches!(hero.transitions[1].ease, MapEase::Bounce(_)));

        let exit_text = home.elements.iter().find(|e| e.id.as_deref() == Some("exit_text")).expect("exit_text");
        assert!(exit_text.attributes.iter().any(|a| a.name == "-primer-exit-animation" && a.origin == Origin::Literal));
        assert!(exit_text.exit_animation.is_some());

        // A2: image `file` and symbol `symbol`
        let pic = home.elements.iter().find(|e| e.id.as_deref() == Some("pic")).expect("pic");
        assert!(pic.looks.iter().any(|l| l.property == "file" && l.origin == Origin::Literal));
        assert!(pic.attributes.iter().any(|a| a.name == "fit" && a.origin == Origin::Literal));
        let icon = home.elements.iter().find(|e| e.id.as_deref() == Some("icon")).expect("icon");
        assert!(icon.looks.iter().any(|l| l.property == "symbol" && l.origin == Origin::Literal));

        // A1: button + input attributes
        let btn = home.elements.iter().find(|e| e.id.as_deref() == Some("btn")).expect("btn");
        let btn_attrs: HashMap<&str, &Origin> = btn.attributes.iter().map(|a| (a.name.as_str(), &a.origin)).collect();
        assert!(matches!(btn_attrs.get("press"), Some(Origin::Argument { prop: 1 })));
        assert_eq!(btn_attrs.get("label"), Some(&&Origin::Literal));
        assert_eq!(btn_attrs.get("role"), Some(&&Origin::Literal));
        assert!(matches!(btn_attrs.get("disabled"), Some(Origin::Argument { prop: 0 })));
        assert!(matches!(btn_attrs.get("checked"), Some(Origin::Argument { prop: 0 })));

        let field = home.elements.iter().find(|e| e.id.as_deref() == Some("field")).expect("field");
        let field_names: Vec<&str> = field.attributes.iter().map(|a| a.name.as_str()).collect();
        for expected in ["value", "change", "submit", "placeholder", "maxlength", "type", "label"] {
            assert!(field_names.contains(&expected), "missing `{expected}` in {field_names:?}");
        }

        // A3: regions (`if`/`else` and `match`) + `for` list metadata
        assert_eq!(home.regions.len(), 2);
        assert_eq!(home.regions[0].kind, MapRegionKind::If);
        assert_eq!(home.regions[0].arms.len(), 2);
        assert_eq!(home.regions[0].parent, Some(0));
        assert_eq!(home.regions[1].kind, MapRegionKind::Match);
        assert_eq!(home.regions[1].arms.len(), 2);
        assert_eq!(home.regions[1].parent, Some(0));

        let row_use = home.uses.iter().find(|u| u.rows.is_some()).expect("for row use");
        let list = row_use.list.as_ref().expect("MapUse.list");
        assert_eq!(list.item, "item");
        assert_eq!(list.index.as_deref(), Some("idx"));
        assert!(list.key.is_some());

        // Motion A1: MapComponent.animator
        let animator = home.animator.as_ref().expect("Home animator");
        assert_eq!(animator.layers.len(), 1);
        let layer = &animator.layers[0];
        assert_eq!(layer.name, "body");
        assert_eq!(layer.entry.len(), 1);
        assert_eq!(layer.entry[0].to, "idle");
        assert_eq!(layer.any.len(), 1);
        assert_eq!(layer.any[0].to, "cheer");
        assert!(layer.any[0].when.is_some());
        assert_eq!(layer.any[0].duration, 150.0);
        assert!(layer.any[0].duration_at.is_some());
        assert_eq!(layer.states.len(), 2);
        assert_eq!(layer.states[0].name, "idle");
        assert!(layer.states[0].entered.is_some());
        assert_eq!(layer.states[0].moves.len(), 1);
        assert_eq!(layer.states[0].moves[0].exit_time.map(|m| (m.value, m.timed)), Some((50.0, false)));

        // JSON serialization smoke check
        let json = map.json();
        assert!(json.contains("\"styles\":["), "{json}");
        assert!(json.contains("\"fonts\":["), "{json}");
        assert!(json.contains("\"takes\":["), "{json}");
        assert!(json.contains("\"routes\":["), "{json}");
        assert!(json.contains("\"regions\":["), "{json}");
        assert!(json.contains("\"animator\":{"), "{json}");
        assert!(json.contains("\"transitions\":["), "{json}");
        assert!(json.contains("\"exitAnimation\":{"), "{json}");
        assert!(json.contains("\"attributes\":["), "{json}");
        assert!(json.contains("\"list\":{"), "{json}");
        assert!(json.contains("\"fps\":{\"value\":30"), "{json}");
        assert!(json.contains("\"quantize\":{\"value\":true"), "{json}");
        assert!(json.contains("\"workStart\":{"), "{json}");
        assert!(json.contains("\"workEnd\":{"), "{json}");
        assert!(json.contains("\"cue\":{\"name\":\"peak\""), "{json}");
    }

    /// UNIV-8385: when an `if`/`else` or `match` contains a `children` branch
    /// inside a slotted component, each split region carries only the exact
    /// source arm head(s) it covers (`IfNot` -> `else` head, `MatchCase(arm)`
    /// -> only that case head).
    #[test]
    fn split_children_regions_map_exact_arm_heads() {
        let src = "\
routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home()

component Home
  state show = true
  state note: option<string> = none
  view
    column
      Card(show=show, note=note)
        text \"Slotted\"

component Card
  slot
  props
    show: boolean
    note: option<string>
  view
    column
      if show
        children
      else
        text \"Fallback\"
      match note
        case some(v)
          children
        case none
          text \"Empty\"
";
        let files = [("main.pr", src)];
        let program = crate::check(&files, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let header = crate::Header { app: "app", experience: "split-regions", version: 1 };
        let host = crate::emit_for_host(&program, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let map = host.map;
        let card = map.components.iter().find(|c| c.name == "Card").expect("Card");

        let slice = |ext: Extent| -> &str {
            let line = src.lines().nth(usize::try_from(ext.span.start.line).unwrap().saturating_sub(1)).unwrap();
            let start = usize::try_from(ext.span.start.column).unwrap().saturating_sub(1);
            let end = if ext.span.end.line == ext.span.start.line {
                usize::try_from(ext.span.end.column).unwrap().saturating_sub(1)
            } else {
                line.len()
            };
            &line[start..end]
        };

        let if_regions: Vec<&MapRegion> = card.regions.iter().filter(|r| r.kind == MapRegionKind::If).collect();
        assert_eq!(if_regions.len(), 1, "only the non-children else arm emits a region: {if_regions:?}");
        assert_eq!(if_regions[0].arms.len(), 1);
        assert_eq!(if_regions[0].arms[0].arm, 0);
        assert!(slice(if_regions[0].arms[0].head).starts_with("else"), "expected else head, got `{}`", slice(if_regions[0].arms[0].head));

        let match_regions: Vec<&MapRegion> = card.regions.iter().filter(|r| r.kind == MapRegionKind::Match).collect();
        assert_eq!(match_regions.len(), 1, "only the non-children match arm emits a split region: {match_regions:?}");
        assert_eq!(match_regions[0].arms.len(), 1, "split match region must cover exactly one arm: {match_regions:?}");
        assert_eq!(match_regions[0].arms[0].arm, 0, "split single-arm region uses local arm index 0: {match_regions:?}");
        assert_eq!(slice(match_regions[0].arms[0].head), "none");
    }

    /// UNIV-8576: reflected WGSL `struct Inputs` fields (`default`, `range`,
    /// `color`, `bool`, `int`, `uint`, `vec2`/`vec3`/`vec4`) and Group 1
    /// textures are emitted in the editor map for `shader`, `shader-effect`,
    /// and `shader-paint` and omitted for non-shader elements.
    #[test]
    fn emits_reflected_shader_inputs_in_map_and_json() {
        let aurora_wgsl = r#"
@group(1) @binding(1) var sky_tex: texture_2d<f32>;

struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// default=-2 range=-10..10
    octaves: i32,
    /// default=4 range=1..16
    layers: u32,
    /// bool default=true
    glow: u32,
    /// color default=#2288cc
    tint: vec4<f32>,
    /// default=0.25,0.75
    offset: vec2<f32>,
    /// default=1,0.5,0.25
    rgb_scale: vec3<f32>,
    /// default=0,0,1,1
    rect: vec4<f32>,
    /// default=0.5 range=0.1..0.9
    scale: f32,
    /// default=1.0
    feedback: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sky_tex, sky_tex_sampler, in.uv + input.offset) * input.tint;
}
"#;
        let peel_wgsl = r#"
@group(1) @binding(1) var mask_tex: texture_2d<f32>;

struct Inputs {
    /// default=0.4 range=0..1
    progress: f32,
    /// color default=#ff660080
    color: vec4<f32>,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    let m = textureSample(mask_tex, mask_tex_sampler, in.uv);
    return base * m * input.color * input.progress;
}
"#;
        let foil_wgsl = r#"
struct Inputs {
    /// default=0.75 range=0..1
    shimmer: f32,
    /// bool default=false
    sparkle: u32,
}

fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(p.uv, input.shimmer, 1.0);
}
"#;
        let empty_wgsl = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.5, 1.0);
}
"#;
        let main_pr = r#"use shader, shader-effect, shader-paint from "nux/graphics"

routes nav
  hero "/"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == "hero"
        Hero()

component Hero
  view
    column
      box id="card" width=200 height=120
        shader-paint "shaders/foil.wgsl" id="foil" opacity=0.9 shimmer=0.5
        text "Hello"
      shader-effect "shaders/peel.wgsl" id="peel" target="card" pad=24 progress=0.2
      shader "shaders/aurora.wgsl" id="aurora" width=320 height=180 speed=1.2 scale=0.1
      shader "shaders/empty.wgsl" id="plain_shader" width=64 height=64
"#;
        let files = [
            ("main.pr", main_pr),
            ("shaders/aurora.wgsl", aurora_wgsl),
            ("shaders/peel.wgsl", peel_wgsl),
            ("shaders/foil.wgsl", foil_wgsl),
            ("shaders/empty.wgsl", empty_wgsl),
        ];
        let program = crate::check(&files, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let header = crate::Header { app: "app", experience: "shader-map", version: 1 };
        let host = crate::emit_for_host(&program, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let map = host.map;
        let hero = map.components.iter().find(|c| c.name == "Hero").expect("Hero");

        // Non-shader elements (`column`, `box`, `text`) and empty-inputs shader have no shader_inputs.
        for el in &hero.elements {
            if el.id.as_deref() != Some("aurora") {
                assert!(el.shader_inputs.is_empty(), "unexpected shader_inputs on {:?}", el.id);
            }
        }

        // `aurora` reflects all uniform kinds + Group 1 texture, filtering `feedback`
        // (checked before `lookup_shader_input`) while keeping `scale` (checked before CSS looks).
        let aurora = hero.elements.iter().find(|e| e.id.as_deref() == Some("aurora")).expect("aurora");
        assert!(
            aurora.attributes.iter().any(|a| a.name == "scale"),
            "look-named WGSL uniform `scale` written on `shader` must stay in `attributes`"
        );
        assert_eq!(
            aurora.shader_inputs,
            vec![
                MapShaderInput {
                    name: "speed".to_owned(),
                    kind: MapShaderInputKind::Float,
                    default: Some(MapShaderInputDefault::Float(0.6)),
                    min: Some(0.0),
                    max: Some(3.0),
                },
                MapShaderInput {
                    name: "octaves".to_owned(),
                    kind: MapShaderInputKind::Int,
                    default: Some(MapShaderInputDefault::Int(-2)),
                    min: Some(-10.0),
                    max: Some(10.0),
                },
                MapShaderInput {
                    name: "layers".to_owned(),
                    kind: MapShaderInputKind::Uint,
                    default: Some(MapShaderInputDefault::Uint(4)),
                    min: Some(1.0),
                    max: Some(16.0),
                },
                MapShaderInput {
                    name: "glow".to_owned(),
                    kind: MapShaderInputKind::Bool,
                    default: Some(MapShaderInputDefault::Bool(true)),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "tint".to_owned(),
                    kind: MapShaderInputKind::Color,
                    default: Some(MapShaderInputDefault::Color("#2288cc".to_owned())),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "offset".to_owned(),
                    kind: MapShaderInputKind::Vec2,
                    default: Some(MapShaderInputDefault::Vec(vec![0.25, 0.75])),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "rgb_scale".to_owned(),
                    kind: MapShaderInputKind::Vec3,
                    default: Some(MapShaderInputDefault::Vec(vec![1.0, 0.5, 0.25])),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "rect".to_owned(),
                    kind: MapShaderInputKind::Vec4,
                    default: Some(MapShaderInputDefault::Vec(vec![0.0, 0.0, 1.0, 1.0])),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "scale".to_owned(),
                    kind: MapShaderInputKind::Float,
                    default: Some(MapShaderInputDefault::Float(0.5)),
                    min: Some(0.1),
                    max: Some(0.9),
                },
                MapShaderInput {
                    name: "sky_tex".to_owned(),
                    kind: MapShaderInputKind::Texture,
                    default: None,
                    min: None,
                    max: None,
                },
            ]
        );

        // `shader-paint` and `shader-effect` appear in `shader_modifiers` in source order with reflected inputs
        // (and `shader-effect` keeps CSS-named `color` because modifiers have no CSS looks).
        assert_eq!(hero.shader_modifiers.len(), 2);
        assert_eq!(hero.shader_modifiers[0].tag, "shader-paint");
        assert_eq!(hero.shader_modifiers[0].id.as_deref(), Some("foil"));
        assert_eq!(hero.shader_modifiers[0].path, "shaders/foil.wgsl");
        assert_eq!(
            hero.shader_modifiers[0].shader_inputs,
            vec![
                MapShaderInput {
                    name: "shimmer".to_owned(),
                    kind: MapShaderInputKind::Float,
                    default: Some(MapShaderInputDefault::Float(0.75)),
                    min: Some(0.0),
                    max: Some(1.0),
                },
                MapShaderInput {
                    name: "sparkle".to_owned(),
                    kind: MapShaderInputKind::Bool,
                    default: Some(MapShaderInputDefault::Bool(false)),
                    min: None,
                    max: None,
                },
            ]
        );
        assert_eq!(hero.shader_modifiers[1].tag, "shader-effect");
        assert_eq!(hero.shader_modifiers[1].id.as_deref(), Some("peel"));
        assert_eq!(hero.shader_modifiers[1].path, "shaders/peel.wgsl");
        assert_eq!(
            hero.shader_modifiers[1].shader_inputs,
            vec![
                MapShaderInput {
                    name: "progress".to_owned(),
                    kind: MapShaderInputKind::Float,
                    default: Some(MapShaderInputDefault::Float(0.4)),
                    min: Some(0.0),
                    max: Some(1.0),
                },
                MapShaderInput {
                    name: "color".to_owned(),
                    kind: MapShaderInputKind::Color,
                    default: Some(MapShaderInputDefault::Color("#ff660080".to_owned())),
                    min: None,
                    max: None,
                },
                MapShaderInput {
                    name: "mask_tex".to_owned(),
                    kind: MapShaderInputKind::Texture,
                    default: None,
                    min: None,
                    max: None,
                },
            ]
        );

        // JSON serialization: exact shapes and omitted when empty.
        let json = map.json();
        assert!(json.contains("\"shaderInputs\":[{\"name\":\"speed\",\"kind\":\"float\",\"default\":0.6,\"min\":0,\"max\":3}"), "{json}");
        assert!(json.contains("{\"name\":\"octaves\",\"kind\":\"int\",\"default\":-2,\"min\":-10,\"max\":10}"), "{json}");
        assert!(json.contains("{\"name\":\"layers\",\"kind\":\"uint\",\"default\":4,\"min\":1,\"max\":16}"), "{json}");
        assert!(json.contains("{\"name\":\"glow\",\"kind\":\"bool\",\"default\":true}"), "{json}");
        assert!(json.contains("{\"name\":\"tint\",\"kind\":\"color\",\"default\":\"#2288cc\"}"), "{json}");
        assert!(json.contains("{\"name\":\"offset\",\"kind\":\"vec2\",\"default\":[0.25,0.75]}"), "{json}");
        assert!(json.contains("{\"name\":\"sky_tex\",\"kind\":\"texture\"}"), "{json}");
        assert!(json.contains("\"shaderModifiers\":["), "{json}");
        assert!(json.contains("{\"name\":\"color\",\"kind\":\"color\",\"default\":\"#ff660080\"}"), "{json}");
        // Non-shader `text` and empty shader emit no `"shaderInputs"` key.
        let plain_idx = json.find("\"id\":\"plain_shader\"").expect("plain_shader in json");
        let plain_end = json[plain_idx..].find('}').expect("end of plain_shader");
        assert!(!json[plain_idx..plain_idx + plain_end].contains("shaderInputs"), "{json}");
    }

    #[test]
    fn flow_words_plain_conditions_and_distinguishes_purchase_vs_restore_outcomes() {
        let source = r#"
use customer, access, count from "nuxie/person"
use product, purchase, restore, Purchase from "nux/store"

shape Customer
  plan: option<string>

routes nav
  paywall "/"
  done "/done"

event client opened()
event client app_opened()

component App
  resource who: Customer = customer()
  resource pro = access("pro")
  resource opens = count("app_opened")
  resource annual_product = product(ios="pro.yearly", android="pro:yearly")
  mutation bought: Purchase  then settled

  on opened
    decide

  action decide
    if who.plan != none and opens >= 3 and pro
      nav = push(nav, path("paywall"))

  action buy
    send bought = purchase(annual_product)

  action do_restore
    send bought = restore()

  action settled
    match bought
      case some(r)
        if r.status == "completed"
          nav = replace(nav, path("done"))
      case none

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy, do_restore=do_restore)
      if e.name == "done"
        Done

component Paywall
  props
    buy: action
    do_restore: action

  view
    column
      button id="buy" press=buy
        text "Buy"
      button id="restore" press=do_restore
        text "Restore"

component Done
  view
    column
      text "Done"
"#;
        let files = [("main.pr", source)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "flow-words", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let flow = &host.map.flow;

        assert_eq!(
            flow.starts[0].only_if.as_ref().map(|c| c.words.as_str()),
            Some("Customer plan is set and app opened count is at least 3 and has pro access"),
            "starts: {:#?}",
            flow.starts
        );
        let outcomes: Vec<Option<&str>> = flow.lines.iter().map(|line| line.outcome.as_deref()).collect();
        assert_eq!(
            outcomes,
            vec![Some("Bought"), Some("Restored")],
            "purchase() vs restore() sharing one mutation must emit Bought and Restored: {:#?}",
            flow.lines
        );
    }

    #[test]
    fn flow_words_preserves_count_windows_ambiguous_grouping_vocab_literals_unknown_outcomes_and_long_guards() {
        let long_lit = "a".repeat(25_000);
        let and_chain = (0..118).map(|_| "flag").collect::<Vec<_>>().join(" and ");
        let source = format!(
            r#"
use count from "nuxie/person"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"
  other "/other"
  vocab "/vocab"
  long "/long"
  done "/done"

event client opened_count()
event client opened_group()
event client opened_vocab()
event client opened_long()
event client closed()

component App
  resource closes_7d = count("closed", within=7d)
  resource annual_product = product(ios="pro.yearly", android="pro:yearly")
  state flag = true
  state a = true
  state b = true
  state c = true
  state d = true
  state tag = "free"
  mutation answer: Purchase  then settled

  on opened_count
    decide_count

  on opened_group
    decide_group

  on opened_vocab
    decide_vocab

  on opened_long
    decide_long

  action decide_count
    if closes_7d >= 2
      nav = push(nav, path("paywall"))

  action decide_group
    if a and (b or c) or d
      nav = push(nav, path("other"))

  action decide_vocab
    if tag == "unset" or tag == "not free"
      nav = push(nav, path("vocab"))

  action decide_long
    if tag == "{long_lit}" and {and_chain}
      nav = push(nav, path("long"))

  action buy
    send answer = purchase(annual_product)

  action settled
    match answer
      case some(r)
        if r.status != "completed"
          nav = replace(nav, path("done"))
      case none

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy)
      if e.name == "other"
        Other
      if e.name == "vocab"
        Vocab
      if e.name == "long"
        Long
      if e.name == "done"
        Done

component Paywall
  props
    buy: action
  view
    column
      button id="buy" press=buy
        text "Buy"

component Other
  view
    text "Other"

component Vocab
  view
    text "Vocab"

component Long
  view
    text "Long"

component Done
  view
    text "Done"
"#
        );
        let files = [("main.pr", source.as_str())];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let header = Header { app: "app", experience: "flow-word-guards", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let flow = &host.map.flow;

        let comp_id = |name: &str| host.map.components.iter().find(|c| c.name == name).expect(name).component;
        let start_words = |name: &str| {
            let id = comp_id(name);
            flow.starts
                .iter()
                .find(|s| s.to == vec![id])
                .and_then(|s| s.only_if.as_ref())
                .map(|c| c.words.as_str())
        };

        assert_eq!(start_words("Paywall"), Some("Closed count in the last 7 d is at least 2"));
        assert_eq!(start_words("Other"), Some("a and (b or c) or d"));
        assert_eq!(start_words("Vocab"), Some("tag == \"unset\" or tag == \"not free\""));
        let long_words = start_words("Long").expect("long guard start must not exhaust meter");
        assert!(long_words.starts_with(&format!("Tag is {long_lit} and flag")));

        let line = flow.lines.first().expect("failure-only mutation line");
        assert_eq!(
            line.outcome.as_deref(),
            Some("Answer"),
            "unknown/non-completed store status must not be labeled Bought: {line:#?}"
        );
    }
}
