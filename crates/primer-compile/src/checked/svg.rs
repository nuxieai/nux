//! Inline SVG and icon symbol geometry, paint and motion targets.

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

/// The icon a `symbol` draws: the set and the name of the drawing handed
/// in ([`crate::Drawing`]), its view box, its shapes as the drawing's own
/// numbers, and the size in points of the drawing's box, which the
/// drawing is whole and centered in and the engine places inside the
/// box's padding and border, as an `image`'s picture is.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub set: String,
    pub name: String,
    /// The drawing's view box, from 0, in its own units.
    pub view: (f64, f64),
    /// The drawing's box: 24 by 24 with no side written; a side written
    /// less the padding and border on it the compiler knows, as every
    /// box's size holds them (`border-box`); the side not written
    /// following the drawing's shape.
    pub size: (f64, f64),
    /// The least its box may be, each way: the drawing's box and the
    /// padding and border on that side the compiler knows, a `min-width`
    /// or `min-height` written and worked out in it already. No `flex`,
    /// `flex-shrink` or `flex-basis` makes the box smaller, so the icon is
    /// never cut. None on a side whose padding or border is worked out
    /// as the view runs: the engine's automatic minimum, the box's
    /// content, the drawing and them as they then are, holds it there.
    pub least: (Option<f64>, Option<f64>),
    /// Whether each side of its box is written on the element: the
    /// records size a side not written to the drawing's box and the
    /// padding and border around it.
    pub written: (bool, bool),
    pub shapes: Vec<SymbolShape>,
}

impl Symbol {
    /// Whether any paint of it is left to the current color, so it draws
    /// in its element's `color`.
    pub fn follows_color(&self) -> bool {
        // unmetered: a drawing's shapes, charged as the checker read them
        self.shapes.iter().any(|shape| shape.fill.is_some_and(|paint| paint.current) || shape.stroke.is_some_and(|stroke| stroke.paint.current))
    }
}

/// The drawing an `svg` holds (UNIV-7784): its `viewBox`, how that fits
/// its box, its box as a `symbol`'s is worked out ([`Symbol::size`],
/// [`Symbol::least`], [`Symbol::written`]), and its parts in the order
/// written.
#[derive(Debug, Clone, PartialEq)]
pub struct Svg {
    /// Where its drawing sits in its box: its `viewBox` fitted as its
    /// `preserveAspectRatio` says, in the form the scene stores.
    pub placed: SvgPlaced,
    /// The drawing's coordinate space `(x, y, width, height)`, either written
    /// in `viewBox=` or implicit `(0, 0, width, height)` when both fixed point
    /// sides were written without a `viewBox`.
    pub view_box: (f64, f64, f64, f64),
    /// How `view_box` fits inside the solved content box (`preserveAspectRatio`).
    pub fit: SvgFit,
    /// Whether the `<svg>`'s box is sized at runtime (e.g. `%`, `flex`, bound
    /// size, or dynamic padding) so `nux-engine` updates the drawing root
    /// `NodeBase` transform from `solved_content_rect` every layout pass.
    pub responsive: bool,
    /// Whether the author explicitly wrote `aspect-ratio=` on the `<svg>`.
    pub has_aspect_ratio: bool,
    pub size: (f64, f64),
    pub least: (Option<f64>, Option<f64>),
    pub written: (bool, bool),
    /// Its parts, each an element with its [`ElementDecl::part`].
    pub parts: Vec<ElementDecl>,
    /// The paints its own `animation=` keys on the parts that take them
    /// from it (`fill`, `stroke`, `stroke-width` on the `svg`).
    pub keyed: Vec<KeyedPaint>,
}

impl Svg {
    /// Whether any paint of it is left to the current color, so it draws
    /// in its element's `color`.
    pub fn follows_color(&self) -> bool {
        // unmetered: a drawing's parts, charged as the checker read them
        self.parts.iter().any(|part| part.part.as_ref().is_some_and(SvgPart::follows_color))
    }
}

/// A paint an `animation=` keys on the `svg` or on a part (UNIV-7827): the
/// property, each value its frames key, in the order first keyed, and
/// each shape whose paint the keys change. The drawing is walked once as
/// written and once with each value written on the element that keys it,
/// so each shape's paint under each value is the walk's own: SVG passes
/// `fill`, `stroke` and `stroke-width` down, `inherit` and `color`
/// included, and a shape that writes its own takes none of it.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyedPaint {
    pub property: String,
    pub values: Vec<PartValue>,
    pub shapes: Vec<PaintTarget>,
}

/// A `path`'s `d` keyed by its animation (UNIV-7802): each `d` its frames
/// key, once each in the order first keyed, and the path's contours under
/// each, walked as its resting `d` is, with every move written in its
/// points, so each key's points are where SVG draws that `d`. Each has
/// the resting shape's contours, each of its vertices and whether each
/// contour is closed, since the two `d` have the same commands; a vertex
/// is keyed point by point.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyedShape {
    pub values: Vec<String>,
    pub contours: Vec<Vec<SymbolContour>>,
}

/// A shape a keyed paint reaches: its part, by where that is written, its
/// place among the part's shapes, and how the walk drew the paint there
/// as written and under each of the paint's values, in their order.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintTarget {
    pub part: Span,
    pub shape: usize,
    pub rest: ShapePaint,
    pub keyed: Vec<ShapePaint>,
}

/// A paint as a walk drew it on a shape: none, a fill's or a stroke's
/// color, or a stroke's width in the drawing's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapePaint {
    None,
    Paint(SymbolPaint),
    Width(f64),
    /// A stroke's dashes, for `stroke-dasharray` and `stroke-dashoffset`.
    Dash(ShapeDash),
    /// A stroke's trim value (`trim-start`, `trim-end`, or `trim-offset`).
    Trim(f64),
}

/// A stroke's dashes as a walk drew them, in the drawing's units: its
/// pattern, its `stroke-dashoffset` as written, how many contours it
/// strokes and how long the first is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeDash {
    pub pattern: DashPattern,
    pub offset: f64,
    pub contours: usize,
    pub length: f64,
}

/// A dash pattern, as SVG repeats one of an odd count: none, one dash and
/// one gap, or any other count of lengths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DashPattern {
    None,
    Pair(f64, f64),
    Other(usize),
}

/// A paint a frame keys on a part, read by SVG's grammar (UNIV-7827); a
/// part's moves are read as a box's are, by the look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartValue {
    /// `fill` or `stroke`.
    Paint(PartPaint),
    /// `stroke-width`, in the `viewBox`'s units.
    Width(f64),
    /// `stroke-dashoffset`, in the `viewBox`'s units.
    Offset(f64),
    /// `stroke-dasharray` of one length, or of a dash and a gap, in the
    /// `viewBox`'s units.
    Dashes(f64, Option<f64>),
    /// `trim-start`, `trim-end` (0..=1), or `trim-offset` (wraps modulo 1).
    Trim(f64),
}

/// A part's paint as written: `none`, `currentColor`, or a color as ARGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartPaint {
    None,
    Current,
    Color(u32),
}

/// Where an `svg`'s drawing sits in its box, as the scene stores it: the
/// move of the drawing's numbers, in points, and the scale of each side,
/// each a finite 32-bit float, so the emitter writes them as they are.
/// The drawing's parts keep its own numbers, so this places the
/// `viewBox`'s origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvgPlaced {
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

/// How an `svg`'s `viewBox` fits its box, `preserveAspectRatio`: stretched
/// to fill it (`none`), or whole at one scale (`meet`) or covering it
/// (`slice`), placed by how far along each side it sits, 0 at its start,
/// 0.5 in its middle and 1 at its end (`xMidYMid`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SvgFit {
    Fill,
    Scaled { x: f64, y: f64, slice: bool },
}

/// What a part of a drawing draws (UNIV-7784, UNIV-7827): a `g` or one
/// shape, one engine node named by its element's `id`, or by its tag with
/// none, its shapes beneath it, and its parts beneath it. A part its
/// animation does not move has its shapes in the `viewBox`'s units from
/// its left and top, each with every transform above it and its own
/// worked out in. One its animation moves ([`Self::moved`]) carries its
/// move on its node, and its shapes, and those of the parts beneath it,
/// are in its node's units.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgPart {
    /// The node's own opacity, its `opacity`, which fades every shape
    /// beneath it each on its own: 1 with none written.
    pub opacity: f64,
    /// Its `opacity` as written, when it is.
    pub faded: Option<SvgFade>,
    pub shapes: Vec<SymbolShape>,
    pub parts: Vec<ElementDecl>,
    /// Where its node sits when its animation keys `rotate`, `scale` or
    /// `translate`: none for a part whose moves are in its points.
    pub moved: Option<SvgMoved>,
    /// The paints its own `animation=` keys on the shapes that take them
    /// from it, itself among them ([`KeyedPaint`]).
    pub keyed: Vec<KeyedPaint>,
    /// Its shape under each `d` its own animation keys, when it is a
    /// `path` keyed so ([`KeyedShape`]).
    pub shaped: Option<KeyedShape>,
    /// The matrix from its shapes' units to the `viewBox`'s at rest, as
    /// SVG's `a b c d e f`: the identity for a part under no moved part.
    pub frame: [f64; 6],
}

/// The node of a part its animation moves (UNIV-7827), as CSS places it:
/// the moves of the parts above it, since the nearest moved one, on plain
/// nodes above its own ([`Self::above`]), each a move, a turn and a scale
/// as the engine composes one; then its own node at its origin moved by
/// its `translate`, turned by its `rotate` and scaled by its `scale`. Its
/// own `transform`, and the move from its origin, are in its points.
/// When a keyed `d` beneath it changes a `transform-box="fill-box"` box,
/// [`Self::keyed_origin`] keys the origin wrapper nodes frame by frame
/// (UNIV-8001).
#[derive(Debug, Clone, PartialEq)]
pub struct SvgMoved {
    pub above: Vec<NodeMove>,
    /// Its `transform-origin` in its parent node's units, where its node
    /// sits before its `translate`.
    pub at: (f64, f64),
    /// Its reference box's width and height, which a percent `translate`
    /// is of.
    pub reference: (f64, f64),
    /// What it writes, each CSS's initial value when it writes none: its
    /// `translate` in the `viewBox`'s units, its `rotate` in degrees, and
    /// its `scale`.
    pub translate: (f64, f64),
    pub rotate: f64,
    pub scale: (f64, f64),
    /// Whether this part's static origin (`Self::at`) sits on a dedicated
    /// parent `NodeBase` so the part's own `NodeBase` carries pure `translate`
    /// without baking `at` into `x`/`y` keyframes (preventing origin
    /// double-addition under multi-layer `animator` `additive=true` / blend
    /// states).
    pub separate_origin: bool,
    /// Frame-by-frame node moves keyed on a descendant `path`'s `d` clock
    /// when a `fill-box` reference box changes with `d` (UNIV-8001).
    pub keyed_origin: Option<KeyedOrigin>,
}

/// How a moved part's origin, enclosing static `fill-box` offset, and static
/// percent `translate` follow one or more keyed `d` animations frame by frame
/// (UNIV-8001).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyedOrigin {
    /// Whether `above[0]`'s `(x, y)` varies with `d`.
    pub keys_above: bool,
    /// Whether an origin wrapper node sits directly above this part's node,
    /// carrying `offset + origin` (plus static `translate` when `translate`
    /// is not keyed).
    pub keys_origin: bool,
    /// Whether an inverse-origin wrapper node sits directly beneath this
    /// part's node, carrying `-A · (origin - origin_rest)` so every child
    /// shape and nested part turns and scales about each frame's own origin.
    pub keys_inverse: bool,
    /// Whether an animation keys `translate` on this part (so the part's
    /// own node carries `translate`, not the origin wrapper).
    pub translate_keyed: bool,
    /// Whether this part's static percent `translate` changes under a keyed `d`
    /// while `translate` is keyed by at least one animation (so morph-only
    /// clocks must also key the part node's resting `translate`).
    pub keys_translate_rest: bool,
    /// Resting `(x, y)` of the origin wrapper node.
    pub rest_origin: (f64, f64),
    /// Per-clock frame tracks (one per distinct `d` animation clock, e.g.
    /// multiple `animator` states morphing `d` inside a `fill-box` group).
    pub clocks: Vec<KeyedOriginClock>,
}

/// One `d` animation clock's origin keyframes within [`KeyedOrigin`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeyedOriginClock {
    /// The clock of the animation that keys `d` ([`Animation::clock`]).
    pub clock: usize,
    /// Whether that animation loops forever (no restore timeline).
    pub infinite: bool,
    /// The `animator` state that plays it, if any ([`Animation::state`]).
    pub state: Option<(usize, usize)>,
    /// Whether that animation is an exit animation ([`Animation::exit`]).
    pub exit: bool,
    /// Whether this part's own animation on this clock also keys `translate`
    /// (in which case `part_tracks` emits the part node's `x`/`y` tracks).
    pub keys_own_translate: bool,
    /// One entry for each landed frame of the `d` animation, earliest first.
    pub frames: Vec<OriginKey>,
}

/// One frame of [`KeyedOrigin`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OriginKey {
    /// Frame number on the `d` animation's timeline.
    pub at: f32,
    /// Curve to the next frame (from the `d` frame).
    pub curve: Curve,
    /// `above[0]`'s `(x, y)` at this frame.
    pub above: (f64, f64),
    /// The origin wrapper node's `(x, y)` at this frame.
    pub origin: (f64, f64),
    /// The inverse-origin wrapper node's `(x, y)` at this frame.
    pub inverse: (f64, f64),
    /// This part's static `translate` in this frame's reference box, used
    /// for an omitted first or last frame of a keyed `translate` on the
    /// same clock.
    pub translate: (f64, f64),
}

/// A plain node of the engine: its move, its turn in radians, and its
/// scale, which the engine composes as move, then turn, then scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeMove {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

/// A part's `opacity` as written: the attribute's place, its value as
/// written, and whether neither the part nor any part beneath it writes
/// its own `fill-opacity` or `stroke-opacity`, so the fade can be written
/// into its paints in its place (`svg.group_opacity`).
#[derive(Debug, Clone, PartialEq)]
pub struct SvgFade {
    pub at: Span,
    pub value: String,
    pub alone: bool,
}

impl SvgPart {
    /// Whether any paint of it, or of a part beneath it, is left to the
    /// current color.
    pub fn follows_color(&self) -> bool {
        // unmetered: a drawing's parts, charged as the checker read them
        self.shapes.iter().any(|shape| shape.fill.is_some_and(|paint| paint.current) || shape.stroke.is_some_and(|stroke| stroke.paint.current))
            || self.parts.iter().any(|part| part.part.as_ref().is_some_and(SvgPart::follows_color))
    }
}

/// One shape of a [`Symbol`]: its contours, its paints and the clips over
/// it, in the drawing's own units.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolShape {
    pub contours: Vec<SymbolContour>,
    pub fill: Option<SymbolPaint>,
    /// The fill's rule, the engine's: 0 nonzero, 1 even-odd.
    pub fill_rule: u32,
    pub stroke: Option<SymbolStroke>,
    /// The contours its stroke draws when they are not its own, as a
    /// dashed stroke's are.
    pub stroke_contours: Option<Vec<SymbolContour>>,
    /// The dashes its stroke draws with, as the walk read them.
    pub dash: Option<rive_compiler_svg::VectorDash>,
    /// Its dashes are keyed: its stroke draws its own contours, dashed by
    /// the engine's dash object as [`Self::dash`] says, and not by
    /// [`Self::stroke_contours`].
    pub dash_keyed: bool,
    /// Its stroke's trim range (`TrimPathBase`), when any `trim-start`,
    /// `trim-end`, or `trim-offset` attribute is authored or keyed.
    pub trim: Option<SymbolTrim>,
    pub clips: Vec<SymbolClip>,
}

/// A stroke's trim parameters (`TrimPathBase`): `start` and `end` in `0..=1`,
/// and `offset` (wrapping modulo 1 in `nux-engine`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymbolTrim {
    pub start: f64,
    pub end: f64,
    pub offset: f64,
}

impl Default for SymbolTrim {
    fn default() -> Self {
        Self { start: 0.0, end: 1.0, offset: 0.0 }
    }
}

/// A contour of a [`SymbolShape`] or of a clip.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolContour {
    pub closed: bool,
    pub is_hole: bool,
    pub path_flags: u32,
    pub vertices: Vec<SymbolVertex>,
}

/// A vertex, with the angle and the length of each of its handles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymbolVertex {
    pub x: f64,
    pub y: f64,
    pub in_rotation: f64,
    pub in_distance: f64,
    pub out_rotation: f64,
    pub out_distance: f64,
}

/// A paint of a [`SymbolShape`]: its color, `0xAARRGGBB`, and whether the
/// drawing leaves it to the current color, which then draws in the
/// element's `color` at the alpha of `color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolPaint {
    pub color: u32,
    pub current: bool,
}

/// A color's alpha, from 0 to 1.
pub fn alpha(color: u32) -> f64 {
    f64::from(color >> 24) / 255.0
}

/// `color` with its alpha `opacity`, from 0 to 1.
pub fn faded(color: u32, opacity: f64) -> u32 {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    (color & 0x00ff_ffff) | (alpha << 24)
}

/// A stroke of a [`SymbolShape`]: its paint, its width in the drawing's
/// units, and its cap and join, the engine's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymbolStroke {
    pub paint: SymbolPaint,
    pub width: f64,
    pub cap: u32,
    pub join: u32,
}

/// A clip over a [`SymbolShape`]: what is drawn outside its contours, by
/// its rule, is cut away.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolClip {
    pub fill_rule: u32,
    pub contours: Vec<SymbolContour>,
}
