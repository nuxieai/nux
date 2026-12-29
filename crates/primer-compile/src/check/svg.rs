//! A drawing written in the view (UNIV-7784): an `svg` and its parts on
//! the lines beneath it, `g`, `path`, `circle`, `ellipse`, `rect`, `line`,
//! `polyline` and `polygon`, each with SVG's own attributes. The drawing is
//! drawn when the file compiles: every value of it is written out
//! (`svg.not_written_out`), read as SVG reads it, and walked by the same
//! reader the editor's imports are ([`rive_compiler_svg`]), with none of
//! the import's caps, into each part's shapes in the `viewBox`'s units.
//!
//! A part keeps its own node in the scene, named by its `id`. Its moves,
//! `transform`, `rotate`, `scale` and `translate` about its
//! `transform-origin`, are worked into its shapes' points, so a part's node
//! stays where its parent is and the drawing is exactly the one CSS draws.
//!
//! Each mistake is refused where it is written: a part outside any `svg`
//! (`svg.outside`), a tag a drawing does not hold (`svg.tag`), an
//! attribute a part or the `svg` does not take (`svg.attribute`), a
//! `viewBox` (`svg.view_box`), a path's data (`svg.path_data`), any other
//! value (`svg.value`), and a value or a tag that is worked out as the view
//! runs (`svg.not_written_out`). The `svg`'s box is sized as a `symbol`'s
//! is ([`Checker::drawing_sized`], `svg.size`).

use std::collections::{HashMap, HashSet};

use rive_compiler_svg::{ComputedStroke, SvgElement, SvgLayer, SvgRefusal, SvgUnsupported, VectorContour, WalkOptions, path_data_error, walk_editable_svg_with};

use super::Checker;
use super::expr::{Found, Space};
use super::look::Reading;
use super::meter::Meter;
use super::motion::KeyedOn;
use super::near::{Pick, What, listed as names_listed};
use super::scope::Site;
use super::symbol::{Sizing, spelled};
use super::view::{Named, node_word};
use crate::checked::{
    Animation, AttributeDecl, AttributeFrom, Curve, DashPattern, ElementDecl, FaceDecl, KeyValue, KeyedOrigin, KeyedOriginClock, KeyedPaint, KeyedShape, KeyframesDecl, NodeMove, OriginKey,
    PaintTarget, PartPaint, PartValue, Press, ShapeDash, ShapePaint, StyleLines, Svg, SvgFade, SvgFit, SvgMoved, SvgPart, SvgPlaced, SymbolContour, SymbolPaint, SymbolShape, SymbolStroke,
    SymbolTrim, ViewNode,
};
use crate::drawing::symbol_shape;
use crate::refusals::{self as ids, Edit, Raised, Remedy, Written};
use crate::syntax::{self as syn, Pos, Span, along};
use crate::words;

/// The color a drawing is read in: each paint left to the current color is
/// marked so, and keeps its own opacity in its color.
const READ_IN: u32 = 0xff00_0000;

/// An `svg` whose box sizing succeeded during `views()`, waiting until after
/// `animators()` and `headings()` so outer animations and `animator` states
/// can join its parts before the drawing is walked into shapes, moved nodes,
/// keyed paints, and morphed paths ([`Checker::finalize_svgs`]).
pub(super) struct PendingSvg<'a> {
    component: usize,
    file: usize,
    span: Span,
    read: SvgRead<'a>,
    view_box: (f64, f64, f64, f64),
}

/// What an `svg` writes of its drawing, read before its box is sized: its
/// `viewBox` and `preserveAspectRatio`, the paint it passes to its parts,
/// its parts, and the `label` its `title` gives it.
pub(super) struct SvgRead<'a> {
    /// Its `viewBox`: none when it writes none, and `Err` when the one it
    /// writes is refused.
    pub(super) view_box: Result<Option<(f64, f64, f64, f64)>, ()>,
    /// Where its `viewBox` is written, when it is.
    view_box_at: Option<Span>,
    /// Where its tag is written: where a refusal of the drawing as a whole
    /// is placed when it writes no `viewBox`.
    tag_at: Span,
    pub(super) fit: SvgFit,
    /// The `label` its `title` gives it, when it writes none of its own.
    pub(super) label: Option<AttributeDecl>,
    /// Whether nothing of the drawing was refused, so it is walked.
    pub(super) whole: bool,
    paint: Vec<Given>,
    parts: Vec<ReadPart<'a>>,
    roots: Vec<usize>,
}

/// One attribute the walk is given: its name, SVG's own, its value as SVG
/// writes it, and where it is written, with what was written there.
#[derive(Clone)]
struct Given {
    name: &'static str,
    value: String,
    at: Span,
    written: String,
}

/// A part as written: its element, its tag, its `id`, what the walk is
/// given of it, how it moves, and the parts beneath it.
#[derive(Clone)]
struct ReadPart<'a> {
    element: &'a syn::Element,
    tag: &'static str,
    id: Option<syn::Text>,
    given: Vec<Given>,
    /// Its `opacity`, which its node takes rather than the walk, so each
    /// shape beneath it fades on its own: the number, the attribute's
    /// place and its value as written.
    opacity: Option<(f64, Span, String)>,
    /// Its stroke's trim parameters (`trim-start`, `trim-end`, `trim-offset`),
    /// emitted as `TrimPathBase` under `StrokeBase` rather than passed to SVG walk.
    trim: Option<SymbolTrim>,
    moves: Moves,
    children: Vec<usize>,
    /// The part it is beneath, when it is beneath one.
    parent: Option<usize>,
    /// Its `animation=` and `animationend=`, as an element's (UNIV-7827).
    animation: Option<Animation>,
    animationend: Option<Press>,
    /// Its `animationcue=`, as an element's.
    animationcue: Option<Press>,
    /// Each property its animation keys, and each animation it joins.
    keyed: Vec<String>,
    /// The animations of the `svg`, the parts above it, outer elements, or
    /// the component's `animator` whose blocks name it in a heading, as
    /// [`ElementDecl::joins`].
    joins: Vec<Animation>,
    /// Exit animations whose blocks name it in a heading, as
    /// [`ElementDecl::exit_joins`].
    exit_joins: Vec<Animation>,
    /// Whether this static `fill-box` group holds a keyed-`d` `path` beside
    /// another shape (or a second keyed-`d` `path`), so it takes its own
    /// moved node and `keyed_origin` wrapper nodes (UNIV-8097).
    fill_box_moved: bool,
}

impl ReadPart<'_> {
    /// Whether its animation keys `rotate`, `scale` or `translate`, or it is
    /// a static `fill-box` group holding a keyed-`d` `path` beside another
    /// shape, so its move is on its node.
    fn moved(&self) -> bool {
        self.fill_box_moved || self.keyed.iter().any(|property| matches!(property.as_str(), "rotate" | "scale" | "translate")) // unmetered: what its block keys, charged as the block was read
    }
}

/// How a part moves, about its origin, in the order CSS applies them:
/// its `translate`, `rotate` and `scale`, then its `transform`.
#[derive(Clone, Default)]
struct Moves {
    transform: Option<String>,
    rotate: Option<f64>,
    scale: Option<(f64, f64)>,
    translate: Option<(Length, Length)>,
    origin: Option<(Length, Length)>,
    fill_box: bool,
}

impl Moves {
    fn any(&self) -> bool {
        self.transform.is_some() || self.rotate.is_some() || self.scale.is_some() || self.translate.is_some()
    }
}

/// A length of a move: points of the `viewBox`, or a percent of the
/// part's reference box.
#[derive(Clone, Copy)]
enum Length {
    Points(f64),
    Percent(f64),
}

impl Length {
    /// The length along a side `side` long that starts at `from`.
    fn along(self, from: f64, side: f64) -> f64 {
        match self {
            Self::Points(points) => from + points,
            Self::Percent(percent) => from + side * percent / 100.0,
        }
    }
}

/// Why a value is not written out as SVG writes it.
enum Bad {
    /// It reads a value of the component, worked out as the view runs.
    Runs,
    /// A token of the theme, one color in light and another in dark.
    Tones(String),
    /// A length in `rem`, which follows the person's text size.
    Rem,
    /// None of what the attribute reads.
    Not,
    /// A word written bare, `none` too, which a drawing takes in quotes.
    Bare(String),
}

/// What an attribute of a part reads, so its message and its checks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    Length { at_least_zero: bool },
    Color,
    Opacity,
    Words(&'static [&'static str]),
    PathData,
    Points,
    Transform,
    DashArray,
    Rotate,
    Scale,
    Translate,
    Origin,
    Trim { clamped: bool },
}

/// The attributes a part reads, and what each reads.
fn reads(name: &str) -> Option<(&'static str, Reads)> {
    let length = Reads::Length { at_least_zero: false };
    let size = Reads::Length { at_least_zero: true };
    Some(match name {
        "cx" => ("cx", length),
        "cy" => ("cy", length),
        "x" => ("x", length),
        "y" => ("y", length),
        "x1" => ("x1", length),
        "y1" => ("y1", length),
        "x2" => ("x2", length),
        "y2" => ("y2", length),
        "r" => ("r", size),
        "rx" => ("rx", size),
        "ry" => ("ry", size),
        "width" => ("width", size),
        "height" => ("height", size),
        "stroke-width" => ("stroke-width", size),
        "stroke-miterlimit" => ("stroke-miterlimit", size),
        "stroke-dashoffset" => ("stroke-dashoffset", length),
        "fill" => ("fill", Reads::Color),
        "stroke" => ("stroke", Reads::Color),
        words::COLOR_PROPERTY => (words::COLOR_PROPERTY, Reads::Color),
        "opacity" => ("opacity", Reads::Opacity),
        "fill-opacity" => ("fill-opacity", Reads::Opacity),
        "stroke-opacity" => ("stroke-opacity", Reads::Opacity),
        "fill-rule" => ("fill-rule", Reads::Words(&["nonzero", "evenodd"])),
        "stroke-linecap" => ("stroke-linecap", Reads::Words(&["butt", "round", "square"])),
        "stroke-linejoin" => ("stroke-linejoin", Reads::Words(&["miter", "round", "bevel"])),
        "transform-box" => ("transform-box", Reads::Words(&["view-box", "fill-box"])),
        "d" => ("d", Reads::PathData),
        "points" => ("points", Reads::Points),
        "transform" => ("transform", Reads::Transform),
        "stroke-dasharray" => ("stroke-dasharray", Reads::DashArray),
        "rotate" => ("rotate", Reads::Rotate),
        "scale" => ("scale", Reads::Scale),
        "translate" => ("translate", Reads::Translate),
        "transform-origin" => ("transform-origin", Reads::Origin),
        "trim-start" => ("trim-start", Reads::Trim { clamped: true }),
        "trim-end" => ("trim-end", Reads::Trim { clamped: true }),
        "trim-offset" => ("trim-offset", Reads::Trim { clamped: false }),
        _ => return None,
    })
}

/// Whether a part of `tag` takes `name`: its geometry, its paint, its
/// opacity, its moves, and (on shape parts) its stroke trim.
fn takes(tag: &str, name: &str) -> bool {
    // unmetered: fixed lists of words
    words::svg_geometry(tag).contains(&name)
        || words::SVG_PAINT.contains(&name)
        || words::SVG_PART_OWN.contains(&name)
        || (tag != words::SVG_GROUP && words::SVG_TRIM.contains(&name))
}

/// A name written in another case of a word a part takes, as `strokeWidth`
/// is `stroke-width`, or a box's look a part takes by another name.
fn meant(tag: &str, name: &str) -> Option<&'static str> {
    let by_look = match name {
        "background" | "background-color" => Some("fill"),
        "border-color" | "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => Some("stroke"),
        "border-width" | "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => Some("stroke-width"),
        _ => None,
    };
    if by_look.is_some() {
        return by_look;
    }
    let mut kebab = String::new();
    // unmetered: one name, at most a name's length
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            kebab.push('-');
            kebab.push(c.to_ascii_lowercase());
        } else {
            kebab.push(c);
        }
    }
    // unmetered: fixed lists of words
    let trim = if tag == words::SVG_GROUP { &[][..] } else { words::SVG_TRIM };
    words::svg_geometry(tag).iter().chain(words::SVG_PAINT).chain(words::SVG_PART_OWN).chain(trim).copied().find(|known| *known == kebab && *known != name)
}

/// The tag a drawing holds that `written` is, with its fix: the one the
/// refusal of a tag it does not hold says.
fn tag_fix(tag: &str, component: bool) -> Option<Remedy> {
    Some(match tag {
        "text" | "tspan" | "textPath" => Remedy::here(Written::SvgTagText, ids::SVG_TAG_TEXT),
        "image" => Remedy::here(Written::SvgTagImage, ids::SVG_TAG_IMAGE),
        "symbol" | "use" => Remedy::here(Written::SvgTagReuse, ids::SVG_TAG_REUSE),
        "animate" | "animateTransform" | "animateMotion" | "set" => {
            Remedy::written(Written::SvgTagMotion, format!("A drawing is drawn as written: leave out `{tag}` and draw the part where it rests."))
        }
        "defs" | "linearGradient" | "radialGradient" | "stop" | "pattern" => Remedy::here(Written::SvgTagPaint, ids::SVG_TAG_PAINT),
        "clipPath" | "mask" => Remedy::here(Written::SvgTagCut, ids::SVG_TAG_CUT),
        "marker" => Remedy::here(Written::SvgTagMarker, ids::SVG_TAG_MARKER),
        // A filter, and each of its `fe` tags, as `feGaussianBlur`.
        _ if tag == "filter" || (tag.starts_with("fe") && tag.chars().nth(2).is_some_and(|c| c.is_ascii_uppercase())) => Remedy::here(Written::SvgTagFilter, ids::SVG_TAG_FILTER), // unmetered: a tag's first three characters
        "style" => Remedy::here(Written::SvgTagStyle, ids::SVG_TAG_STYLE),
        // unmetered: a fixed list of words
        _ if component || tag == "foreignObject" || tag == words::SVG || words::TAGS.contains(&tag) || words::UNDRAWN_TAGS.contains(&tag) => {
            Remedy::here(Written::SvgTagBeside, ids::SVG_TAG_BESIDE)
        }
        _ => return None,
    })
}

/// `a` or `an` before `tag`.
fn article(tag: &str) -> &'static str {
    if tag.starts_with(['a', 'e', 'i', 'o', 'u']) || tag == words::SVG { "an" } else { "a" }
}

/// A value as it is written, for a message: text in its quotes.
pub(super) fn shown(value: &syn::Expr) -> String {
    match &value.kind {
        syn::ExprKind::Text(text) => format!("\"{text}\""),
        syn::ExprKind::Number(number) => spelled(*number),
        syn::ExprKind::Percent(percent) => format!("{}%", spelled(*percent)),
        syn::ExprKind::Rem(rem) => format!("{}rem", spelled(*rem)),
        syn::ExprKind::Negative(inner) => format!("-{}", shown(inner)),
        syn::ExprKind::Color(color) => color.clone(),
        syn::ExprKind::Name(name) => name.clone(),
        syn::ExprKind::None => "none".to_owned(),
        syn::ExprKind::Call { name, .. } => format!("{}(…)", name.text),
        _ => "this value".to_owned(),
    }
}

/// A number as SVG reads one in a list: `12`, `-4.5`, `.5`, held to
/// what the scene stores, as the walk holds every number of a drawing
/// (`rive_compiler_svg::held_f32`): none only when it is not a number.
fn number(word: &str) -> Option<f64> {
    rive_compiler_svg::read_number(word)
}

/// A length of a move as written: points, bare or in `px`, or a percent.
fn move_length(word: &str) -> Option<Length> {
    if let Some(percent) = word.strip_suffix('%') {
        return number(percent).map(Length::Percent);
    }
    number(word.strip_suffix("px").unwrap_or(word)).map(Length::Points)
}

/// The words of a list SVG writes, apart at spaces and commas.
fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == ',').filter(|word| !word.is_empty())
}

/// An angle of a part of an `svg`, its number read as SVG reads one.
fn angle(word: &str) -> Option<f64> {
    angle_in(word, number)
}

/// An angle as CSS writes one, in degrees: a number, or one in `deg`,
/// `rad`, `grad` or `turn`, each number read by `number`. The one reading
/// of an angle's unit, for a part of an `svg` and for an element's
/// `rotate` ([`super::look`]), which reads its number as the look reads
/// one, unnarrowed, so a quoted angle and a bare one are narrowed alike,
/// once, in radians.
pub(super) fn angle_in(word: &str, number: impl Fn(&str) -> Option<f64>) -> Option<f64> {
    if let Some(degrees) = word.strip_suffix("deg") {
        return number(degrees);
    }
    if let Some(grads) = word.strip_suffix("grad") {
        return number(grads).map(|grads| grads * 0.9);
    }
    if let Some(radians) = word.strip_suffix("rad") {
        return number(radians).map(f64::to_degrees);
    }
    if let Some(turns) = word.strip_suffix("turn") {
        return number(turns).map(|turns| turns * 360.0);
    }
    number(word)
}

/// A `transform-origin` as written: one or two lengths, percents or
/// keywords, across first unless a keyword says otherwise.
fn origin(text: &str) -> Option<(Length, Length)> {
    let keyword = |word: &str| match word {
        "left" | "top" => Some(Length::Percent(0.0)),
        "center" => Some(Length::Percent(50.0)),
        "right" | "bottom" => Some(Length::Percent(100.0)),
        _ => None,
    };
    let one = |word: &str| keyword(word).or_else(|| move_length(word));
    let mut words = listed(text);
    let first = words.next()?;
    let second = words.next();
    if words.next().is_some() {
        return None;
    }
    let down = |word: &str| matches!(word, "top" | "bottom");
    let across = |word: &str| matches!(word, "left" | "right");
    match second {
        None if down(first) => Some((Length::Percent(50.0), one(first)?)),
        None => Some((one(first)?, Length::Percent(50.0))),
        Some(second) if down(first) || across(second) => Some((one(second)?, one(first)?)),
        Some(second) => Some((one(first)?, one(second)?)),
    }
}

/// How `fit`, a `preserveAspectRatio` as written, fits a `viewBox`.
fn fit(text: &str) -> Option<SvgFit> {
    let mut words = listed(text).peekable();
    if words.peek() == Some(&"defer") {
        words.next();
    }
    let align = words.next()?;
    let slice = match words.next() {
        None | Some("meet") => false,
        Some("slice") => true,
        Some(_) => return None,
    };
    if words.next().is_some() {
        return None;
    }
    if align == "none" {
        return Some(SvgFit::Fill);
    }
    let side = |word: &str| match word {
        "Min" => Some(0.0),
        "Mid" => Some(0.5),
        "Max" => Some(1.0),
        _ => None,
    };
    let rest = align.strip_prefix('x')?;
    let (x, y) = rest.split_at_checked(3)?;
    let y = y.strip_prefix('Y')?;
    Some(SvgFit::Scaled { x: side(x)?, y: side(y)?, slice })
}

/// `text`, a move of a part that reads `what`, written out, read into
/// `moves`: none when it is not that move.
fn read_move(what: Reads, text: &str, moves: &mut Moves) -> Option<()> {
    match what {
        Reads::Transform => Some(()).filter(|_| syn_transform(text)).map(|()| moves.transform = Some(text.to_owned())),
        Reads::Rotate => angle(text.trim()).map(|degrees| moves.rotate = Some(degrees)),
        Reads::Scale => {
            let scales = listed(text)
                .map(|word| word.strip_suffix('%').map_or_else(|| number(word), |percent| number(percent).map(|percent| percent / 100.0)))
                .collect::<Option<Vec<_>>>();
            match scales.as_deref() {
                Some([both]) => Some(moves.scale = Some((*both, *both))),
                Some([x, y]) => Some(moves.scale = Some((*x, *y))),
                _ => None,
            }
        }
        Reads::Translate => {
            let lengths = listed(text).map(move_length).collect::<Option<Vec<_>>>();
            match lengths.as_deref() {
                Some([x]) => Some(moves.translate = Some((*x, Length::Points(0.0)))),
                Some([x, y]) => Some(moves.translate = Some((*x, *y))),
                _ => None,
            }
        }
        Reads::Origin => origin(text).map(|origin| moves.origin = Some(origin)),
        Reads::Words(known) => known.contains(&text.trim()).then(|| moves.fill_box = text.trim() == "fill-box"),
        _ => None,
    }
}

impl<'a> Checker<'a> {
    /// The drawing `element`, an `svg` of `component`'s view in `file`,
    /// writes: `given`, its attributes of the drawing, `viewBox`,
    /// `preserveAspectRatio`, its paint and what it does not take, and its
    /// parts and `title` beneath it. Its `label` is the one it writes when
    /// `labeled`, and its `title`'s words otherwise.
    pub(super) fn svg_read(&mut self, component: usize, file: usize, element: &'a syn::Element, given: &[&'a syn::Attribute], labeled: bool, named: &mut Named<'a>) -> SvgRead<'a> {
        let before = self.refusals.len();
        let mut read = SvgRead { view_box: Ok(None), view_box_at: None, tag_at: element.tag.span, fit: SvgFit::Scaled { x: 0.5, y: 0.5, slice: false }, label: None, whole: true, paint: Vec::new(), parts: Vec::new(), roots: Vec::new() };
        for attribute in self.meter.each(given) {
            let name = attribute.name.text.as_str();
            if name == words::VIEW_BOX {
                read.view_box = self.view_box(component, file, &attribute.value).map(Some).ok_or(());
                read.view_box_at = Some(attribute.value.span);
            } else if name == words::PRESERVE_ASPECT_RATIO {
                if let Some(fit) = self.aspect(component, file, &attribute.value) {
                    read.fit = fit;
                }
            } else if name == "x" || name == "y" || name == "transform" {
                let fix = if name == "transform" { Remedy::here(Written::SvgTransformOnSvg, ids::SVG_TRANSFORM_ON_SVG) } else { Remedy::here(Written::SvgPlaced, ids::SVG_PLACED) };
                let message = format!("`{name}` is not an attribute an `{}` takes", words::SVG);
                self.refuse(file, attribute.name.span, ids::SVG_ATTRIBUTE, message, fix);
            } else if let Some(given) = self.drawn_value(component, file, attribute, true) {
                read.paint.push(given);
            }
        }
        for node in self.meter.each(&element.children) {
            match node {
                syn::Node::Element(child) if child.tag.text == words::SVG_TITLE => {
                    if !labeled && read.label.is_none() {
                        read.label = self.svg_title(component, file, child);
                    }
                }
                _ => {
                    if let Some(part) = self.svg_node(component, file, node, None, &mut read, named) {
                        read.roots.push(part);
                    }
                }
            }
        }
        read.whole = self.refusals.len() == before;
        read
    }

    /// The drawing `read` of `element`, an `svg` in `component`'s view in
    /// `file`, in its box, sized by `attributes` as placed
    /// ([`Self::drawing_sized`] when fixed points, or runtime `ViewBoxFit`
    /// when responsive with a `viewBox` / implicit box): none when any of it
    /// is refused. The drawing's parts are returned as a skeleton tree here
    /// and walked into shapes, moved nodes, keyed paints, and morphed paths
    /// in [`Self::finalize_svgs`] once `animators()` and `headings()` have
    /// joined every animation targeting its parts.
    pub(super) fn svg_decl(&mut self, component: usize, file: usize, element: &'a syn::Element, read: SvgRead<'a>, attributes: &[AttributeDecl]) -> Option<Svg> {
        let view = read.view_box.ok()?;
        let mut has_width = false;
        let mut has_height = false;
        let mut has_flex_size = false;
        let mut has_min_size = false;
        let mut has_aspect_ratio = false;
        let mut fixed_width: Option<f64> = None;
        let mut fixed_height: Option<f64> = None;
        let mut fixed_across_limit = false;
        let mut fixed_down_limit = false;
        let mut all_sides_fixed = true;
        let mut poisoned_sizing = false;
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            match name {
                "aspect-ratio" => has_aspect_ratio = true,
                "flex" | "flex-grow" | "flex-basis" => {
                    has_flex_size = true;
                    if matches!(&attribute.value, crate::checked::Shown::Bound(expr) | crate::checked::Shown::Fixed(expr) if super::types::is_poison(&expr.ty)) {
                        poisoned_sizing = true;
                    }
                }
                "width" | "height" | "min-width" | "max-width" | "min-height" | "max-height" => {
                    match name {
                        "width" => has_width = true,
                        "height" => has_height = true,
                        "min-width" | "min-height" => has_min_size = true,
                        _ => {}
                    }
                    match &attribute.value {
                        crate::checked::Shown::Fixed(crate::checked::Expr { kind: crate::checked::ExprKind::Number(points), .. }) => match name {
                            "width" => fixed_width = Some(*points),
                            "height" => fixed_height = Some(*points),
                            "min-width" | "max-width" => fixed_across_limit = true,
                            "min-height" | "max-height" => fixed_down_limit = true,
                            _ => {}
                        },
                        crate::checked::Shown::Bound(expr) | crate::checked::Shown::Fixed(expr) if super::types::is_poison(&expr.ty) => {
                            poisoned_sizing = true;
                        }
                        _ => all_sides_fixed = false,
                    }
                }
                _ => {}
            }
        }
        let across_held = fixed_width.is_some() || fixed_across_limit;
        let down_held = fixed_height.is_some() || fixed_down_limit;
        let mut all_held_pad_border_fixed = true;
        for attribute in self.meter.each(attributes) {
            let held = match attribute.name.text.as_str() {
                "padding-left" | "padding-right" | "border-left-width" | "border-right-width" => across_held,
                "padding-top" | "padding-bottom" | "border-top-width" | "border-bottom-width" => down_held,
                "border-width" => across_held || down_held,
                _ => continue,
            };
            if !held {
                continue;
            }
            match &attribute.value {
                crate::checked::Shown::Fixed(crate::checked::Expr { kind: crate::checked::ExprKind::Number(_), .. }) => {}
                crate::checked::Shown::Bound(expr) | crate::checked::Shown::Fixed(expr) if super::types::is_poison(&expr.ty) => {
                    poisoned_sizing = true;
                }
                _ => all_held_pad_border_fixed = false,
            }
        }
        if poisoned_sizing {
            return None;
        }
        let has_sizing_attr = has_width || has_height || has_flex_size || has_min_size;
        let can_static_box = all_sides_fixed && all_held_pad_border_fixed;
        let is_static_fixed = can_static_box && !has_flex_size && !has_aspect_ratio;
        let (placed, view_box, responsive, has_ar, size, least, written) = match view {
            None => {
                // Without an explicit `viewBox`, the drawing's coordinate space is
                // its CSS content box (compile-time fixed points, padding, border,
                // and limits). Responsive or dynamic sizing requires an explicit `viewBox`.
                if !can_static_box || fixed_width.is_none() || fixed_height.is_none() {
                    let at = element.tag.span;
                    let (across, down) = (fixed_width.unwrap_or(300.0), fixed_height.unwrap_or(150.0));
                    let (message, fix_text) = if fixed_width.is_some() && fixed_height.is_some() {
                        (
                            format!("This `{}` has no `viewBox`, so its limits, padding, and borders must be numbers the compiler can work out.", words::SVG),
                            format!("Write the `viewBox`, as `viewBox=\"0 0 {} {}\"`, or write fixed point limits, padding, and borders.", spelled(across), spelled(down)),
                        )
                    } else {
                        (
                            format!("This `{}` has no `viewBox`, so both its `width` and `height` are its drawing's numbers.", words::SVG),
                            format!("Write the `viewBox`, as `viewBox=\"0 0 {} {}\"`, or write both `width` and `height`.", spelled(across), spelled(down)),
                        )
                    };
                    let fix = Remedy::written(Written::SvgNoViewBox, fix_text);
                    self.refuse(file, at, ids::SVG_SIZE, message, fix);
                    return None;
                }
                let fitted = self.drawing_sized(file, element, Sizing::Svg, None, attributes)?;
                if !read.whole {
                    return None;
                }
                let view_box = (0.0, 0.0, fitted.size.0, fitted.size.1);
                let placed = self.svg_placed(file, element, &read, view_box, fitted.size)?;
                (placed, view_box, false, false, fitted.size, fitted.least, fitted.written)
            }
            Some(view_box @ (_, _, vw, vh)) => {
                if !has_sizing_attr {
                    let at = element.tag.span;
                    let side = spelled(vw);
                    let message = format!("This `{}` has no `width` or `height`, and its drawing is fitted to the side written.", words::SVG);
                    let fix = Remedy::written(Written::SvgUnsized, format!("Write `width={side}`, the `viewBox`'s own width, or the width it shows at."));
                    let write = Some(Edit { at: syn::along(at.end, 0), text: format!(" width={side}") });
                    self.raise(Raised { write, ..Raised::new(file, at, ids::SVG_SIZE, message, fix) });
                    return None;
                }
                if is_static_fixed && (fixed_width.is_some() || fixed_height.is_some()) {
                    let fitted = self.drawing_sized(file, element, Sizing::Svg, Some((vw, vh)), attributes)?;
                    if !read.whole {
                        return None;
                    }
                    let placed = self.svg_placed(file, element, &read, view_box, fitted.size)?;
                    (placed, view_box, false, false, fitted.size, fitted.least, fitted.written)
                } else {
                    if !read.whole || vw <= 0.0 || vh <= 0.0 {
                        return None;
                    }
                    let placed = SvgPlaced { x: 0.0, y: 0.0, scale_x: 1.0, scale_y: 1.0 };
                    (placed, view_box, true, has_aspect_ratio, (vw, vh), (None, None), (has_width, has_height))
                }
            }
        };
        let fit = read.fit;
        let parts = self.svg_skeleton_parts(&read);
        self.pending_svgs.push(PendingSvg { component, file, span: element.span, read, view_box });
        Some(Svg {
            placed,
            view_box,
            fit,
            responsive,
            has_aspect_ratio: has_ar,
            size,
            least,
            written,
            parts,
            keyed: Vec::new(),
        })
    }

    /// Skeleton `ElementDecl` hierarchy for `read`'s parts so `scroll_timelines`,
    /// `places`, and `headings` see every part's `id`, `animation`, and position
    /// before [`Self::finalize_svgs`] walks the drawing.
    fn svg_skeleton_parts(&self, read: &SvgRead<'a>) -> Vec<ElementDecl> {
        // unmetered: each part once, charged as it was read
        read.roots.iter().filter_map(|&root| self.skeleton_part(read, root)).collect()
    }

    fn skeleton_part(&self, read: &SvgRead<'a>, at: usize) -> Option<ElementDecl> {
        let part = read.parts.get(at)?;
        self.meter.charge(1);
        // unmetered: each part once
        let parts = part.children.iter().filter_map(|&child| self.skeleton_part(read, child)).collect();
        let drawn = SvgPart {
            opacity: part.opacity.as_ref().map_or(1.0, |(faded, _, _)| *faded),
            faded: None,
            shapes: Vec::new(),
            parts,
            moved: None,
            keyed: Vec::new(),
            shaped: None,
            frame: IDENTITY,
        };
        Some(ElementDecl {
            span: part.element.span,
            tag: part.element.tag.clone(),
            id: part.id.clone(),
            shared_element: None,
            content: None,
            attributes: Vec::new(),
            class: None,
            disabled: None,
            press: None,
            swiperight: None,
            swipeleft: None,
            swipeup: None,
            swipedown: None,
            swipe_mode: crate::checked::SwipeMode::Tug,
            swipe_threshold: None,
            drag_cross_axis: None,
            scroll_axis: crate::checked::ScrollAxis::Y,
            scroll: None,
            input: None,
            toggle: None,
            slider: None,
            select: None,
            option: None,
            progress: None,
            appearance: None,
            scheme: None,
            status_bar: None,
            home_bar: None,
            picture: None,
            picture_placeholder: false,
            picture_choices: None,
            runtime_picture: None,
            video: None,
            canvas: None,
            shader: None,
            shader_effects: Vec::new(),
            shader_paint: None,
            model3d: None,
            scene3d: None,
            symbol: None,
            svg: None,
            part: Some(drawn),
            face: FaceDecl::Platform { italic: false },
            face_from: Vec::new(),
            raw_border_widths: Vec::new(),
            run_inherited: Vec::new(),
            run_own_attributes: Vec::new(),
            animation: part.animation.clone(),
            enter_animation: None,
            exit_animation: None,
            animationend: part.animationend.clone(),
            animationcue: part.animationcue.clone(),
            transitionend: None,
            scroll_timeline: None,
            drag_timeline: None,
            anchor: None,
            overlay: None,
            focus: None,
            blur: None,
            roles: 0,
            run: false,
            joins: Vec::new(),
            exit_joins: Vec::new(),
            graphics_keys: Vec::new(),
            children: Vec::new(),
            tags: Vec::new(),
            app: None,
        })
    }

    /// Walks every deferred `svg` drawing once `animators()` and `headings()`
    /// have joined all animations targeting its `<svg>` element and inner parts.
    pub(super) fn finalize_svgs(&mut self) {
        let pending = std::mem::take(&mut self.pending_svgs);
        if pending.is_empty() {
            return;
        }
        // Group pending SVGs by component (preserving source order) so each
        // component's view is walked at most twice in O(view) linear time.
        let mut by_component: Vec<(usize, Vec<PendingSvg<'a>>)> = Vec::new();
        let mut comp_to_group: HashMap<usize, usize> = HashMap::new();
        for item in self.meter.each(pending) {
            if let Some(&group_idx) = comp_to_group.get(&item.component)
                && let Some((_, list)) = by_component.get_mut(group_idx)
            {
                list.push(item);
            } else {
                let group_idx = by_component.len();
                comp_to_group.insert(item.component, group_idx);
                by_component.push((item.component, vec![item]));
            }
        }
        for (component, mut items) in self.meter.each(by_component) {
            let mut span_to_idx: HashMap<Span, usize> = HashMap::new();
            for (idx, item) in self.meter.each(items.iter().enumerate()) {
                span_to_idx.insert(item.span, idx);
            }
            // Pass 1: read resolved animations/joins from each skeleton `<svg>`
            // and its parts back into `items[idx].read`.
            let mut svg_anims_all: Vec<Vec<Animation>> = vec![Vec::new(); items.len()]; // unmetered: one slot per pending svg
            if let Some(info) = self.components.get(component) {
                let mut stack: Vec<&ViewNode> = info.view.iter().rev().collect(); // unmetered: charged as popped
                while let Some(node) = stack.pop() {
                    self.meter.charge(1);
                    match node {
                        ViewNode::Element(el) => {
                            if let Some(&idx) = span_to_idx.get(&el.span)
                                && let Some(svg) = &el.svg
                                && let Some(item) = items.get_mut(idx)
                            {
                                let mut svg_anims = Vec::new();
                                if let Some(a) = &el.animation {
                                    svg_anims.push(a.clone());
                                }
                                if let Some(a) = &el.enter_animation {
                                    svg_anims.push(a.clone());
                                }
                                svg_anims.extend(self.meter.each(&el.joins).cloned());
                                if let Some(a) = &el.exit_animation {
                                    svg_anims.push(a.clone());
                                }
                                svg_anims.extend(self.meter.each(&el.exit_joins).cloned());
                                if let Some(slot) = svg_anims_all.get_mut(idx) {
                                    *slot = svg_anims;
                                }
                                sync_part_animations(&svg.parts, &item.read.roots, &mut item.read.parts, self.meter);
                            }
                            for child in self.meter.each(el.children.iter().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::If { then, otherwise, .. } => {
                            if let Some(otherwise) = otherwise {
                                stack.push(otherwise);
                            }
                            stack.push(then);
                        }
                        ViewNode::Match { cases, .. } => {
                            for case in self.meter.each(cases.iter().rev()) {
                                stack.push(&case.shows);
                            }
                        }
                        ViewNode::Use(used) => {
                            for child in self.meter.each(used.children.iter().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::For(row) => {
                            let children = if row.inline { &row.body } else { &row.row.children };
                            for child in self.meter.each(children.iter().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::Children { .. } => {}
                    }
                }
            }
            // Pass 2: recompute `part.keyed`, mark `fill-box` groups, and walk
            // each drawing into finalized `(parts, svg_keyed)`.
            self.meter.charge(items.len());
            let mut results: Vec<Option<(Vec<ElementDecl>, Vec<KeyedPaint>)>> = Vec::with_capacity(items.len()); // unmetered: charged above
            for (idx, item) in self.meter.each(items.iter_mut().enumerate()) {
                for at in self.meter.each(0..item.read.parts.len()) {
                    let anims: Vec<Animation> = item
                        .read
                        .parts
                        .get(at)
                        .map(|part| part.animation.iter().chain(&part.joins).chain(&part.exit_joins).cloned().collect()) // unmetered: charged as joined
                        .unwrap_or_default();
                    let mut keyed = Vec::new();
                    for anim in self.meter.each(&anims) {
                        for prop in self.meter.each(self.keyed_properties(anim)) {
                            if !keyed.contains(&prop) { // unmetered: few properties per part
                                keyed.push(prop);
                            }
                        }
                    }
                    if let Some(part) = item.read.parts.get_mut(at) {
                        part.keyed = keyed;
                    }
                }
                self.mark_fill_box_groups(&mut item.read);
                let svg_anims = svg_anims_all.get(idx).map_or(&[][..], Vec::as_slice);
                let drawn = self.svg_drawn(item.file, &item.read, item.view_box, svg_anims);
                results.push(drawn);
            }
            // Pass 3: write finalized `(parts, svg_keyed)` back into each `<svg>`
            // in `info.view` (or clear `el.svg` if the walk refused it).
            if let Some(info) = self.components.get_mut(component) {
                let mut stack: Vec<&mut ViewNode> = info.view.iter_mut().rev().collect(); // unmetered: charged as popped
                while let Some(node) = stack.pop() {
                    self.meter.charge(1);
                    match node {
                        ViewNode::Element(el) => {
                            if let Some(&idx) = span_to_idx.get(&el.span)
                                && let Some(slot) = results.get_mut(idx)
                            {
                                match slot.take() {
                                    Some((parts, keyed)) => {
                                        if let Some(svg) = &mut el.svg {
                                            svg.parts = parts;
                                            svg.keyed = keyed;
                                        }
                                    }
                                    None => {
                                        el.svg = None;
                                    }
                                }
                            }
                            for child in self.meter.each(el.children.iter_mut().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::If { then, otherwise, .. } => {
                            if let Some(otherwise) = otherwise {
                                stack.push(otherwise);
                            }
                            stack.push(then);
                        }
                        ViewNode::Match { cases, .. } => {
                            for case in self.meter.each(cases.iter_mut().rev()) {
                                stack.push(&mut case.shows);
                            }
                        }
                        ViewNode::Use(used) => {
                            for child in self.meter.each(used.children.iter_mut().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::For(row) => {
                            let children = if row.inline { &mut row.body } else { &mut row.row.children };
                            for child in self.meter.each(children.iter_mut().rev()) {
                                stack.push(child);
                            }
                        }
                        ViewNode::Children { .. } => {}
                    }
                }
            }
        }
    }

    /// Marks each unmoved static `fill-box` ancestor group that holds a
    /// keyed-`d` `path` beside another shape (or a second keyed-`d` `path`)
    /// so it takes its own moved node and `keyed_origin` wrapper nodes,
    /// keeping unkeyed siblings moving with the group (UNIV-8097).
    fn mark_fill_box_groups(&mut self, read: &mut SvgRead<'a>) {
        let count = read.parts.len();
        let mut keyed_d = vec![0usize; count]; // unmetered: one slot for each part read, each charged as it was read
        let mut other_shapes = vec![0usize; count]; // unmetered: as above
        for at in self.meter.each((0..count).rev()) {
            let Some(part) = read.parts.get(at) else { continue };
            let keys_d = part.tag == "path" && part.keyed.iter().any(|property| property == words::PATH_DATA); // unmetered: what its block keys, charged as the block was read
            if keys_d {
                if let Some(slot) = keyed_d.get_mut(at) {
                    *slot = slot.saturating_add(1);
                }
            } else if part.tag != words::SVG_GROUP
                && let Some(slot) = other_shapes.get_mut(at)
            {
                *slot = slot.saturating_add(1);
            }
            if let Some(parent) = part.parent {
                let (d_sub, other_sub) = (keyed_d.get(at).copied().unwrap_or(0), other_shapes.get(at).copied().unwrap_or(0));
                if let Some(slot) = keyed_d.get_mut(parent) {
                    *slot = slot.saturating_add(d_sub);
                }
                if let Some(slot) = other_shapes.get_mut(parent) {
                    *slot = slot.saturating_add(other_sub);
                }
            }
        }
        for at in self.meter.each(0..count) {
            let d_sub = keyed_d.get(at).copied().unwrap_or(0);
            let other_sub = other_shapes.get(at).copied().unwrap_or(0);
            if let Some(part) = read.parts.get_mut(at)
                && !part.moved()
                && part.moves.fill_box
                && part.moves.any()
                && d_sub > 0
                && (other_sub > 0 || d_sub > 1)
            {
                part.fill_box_moved = true;
            }
        }
    }

    /// Each property `animation`'s block keys, once each.
    pub(super) fn keyed_properties(&self, animation: &Animation) -> Vec<String> {
        if let Some(h) = animation.heading {
            debug_assert!(
                !self.is_heading_deferred(animation.keyframes, h),
                "keyed_properties read deferred heading ({}, {}) before undefer_heading",
                animation.keyframes,
                h
            );
        }
        let mut keyed: Vec<String> = Vec::new();
        let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else {
            return keyed;
        };
        for frame in self.meter.each(animation.keyed(block)) {
            for key in self.meter.each(&frame.keys) {
                self.meter.charge(keyed.len());
                if !keyed.contains(&key.property) { // unmetered: charged above
                    keyed.push(key.property.clone());
                }
            }
        }
        keyed
    }

    /// Where `read`'s drawing of `view_box` sits in a box of `size`, as
    /// SVG fits a `viewBox` by its `preserveAspectRatio`, each number held
    /// to what a 32-bit float holds.
    fn svg_placed(&mut self, file: usize, element: &'a syn::Element, read: &SvgRead<'a>, view_box: (f64, f64, f64, f64), size: (f64, f64)) -> Option<SvgPlaced> {
        let (left, top, across, down) = view_box;
        let (width, height) = size;
        let (scale, along) = match read.fit {
            SvgFit::Fill => ((width / across, height / down), (0.0, 0.0)),
            SvgFit::Scaled { x, y, slice } => {
                let (wide, tall) = (width / across, height / down);
                let scale = if slice { wide.max(tall) } else { wide.min(tall) };
                ((scale, scale), ((width - across * scale) * x, (height - down * scale) * y))
            }
        };
        // Each held to what the scene stores (`held_f32`): a scale or a
        // move past it is the largest it holds. A scale too near 0 for an
        // `f32` is the least one above 0 instead of 0, the one place a
        // drawing's tiny number is not 0: a scale of 0 would fold the
        // drawing to nothing and leave its transform with no inverse,
        // where a browser keeps the scale it works out. The numbers are worked out of a `viewBox` and a
        // size held already, so none is `NaN`; were one, the drawing is
        // refused as one its `viewBox` and size do not place.
        let held = rive_compiler_svg::held_f32;
        let least = f32::from_bits(1);
        let scaled = |by: f64| held(by).map(|held| if held == 0.0 && by > 0.0 { least } else { held });
        let numbers = (held(along.0 - left * scale.0), held(along.1 - top * scale.1), scaled(scale.0), scaled(scale.1));
        if let (Some(x), Some(y), Some(scale_x), Some(scale_y)) = numbers {
            return Some(SvgPlaced { x, y, scale_x, scale_y });
        }
        let at = read.view_box_at.unwrap_or(element.tag.span);
        let message = format!("this `{}` is not drawn as written: {}", words::SVG, walk_reason(SvgUnsupported::ViewBox));
        self.refuse(file, at, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
        None
    }

    /// The parts of `read`, an `svg`'s drawing, in `view_box`, walked into
    /// their shapes, each an element ([`ElementDecl::part`]), and the
    /// paints `keyed`, the `svg`'s own animation's, passes to them: none
    /// when a value of it is refused (`svg.value`).
    ///
    /// A part whose animation keys `rotate`, `scale` or `translate` carries
    /// its move on its node (UNIV-7827). It is walked as a drawing of its
    /// own: with the paint it takes from the parts above it and none of
    /// their moves, and its own `transform` and the move from its origin in
    /// its points. The moves above it, since the nearest moved part, are
    /// plain nodes above its own ([`SvgMoved::above`]), so CSS's
    /// `B · T(o) · translate · rotate · scale · transform · T(-o)` is drawn
    /// exactly whatever `B`, the product of those moves, is: nothing of `B`
    /// is in its points, and no inverse of it is taken. Every other part is
    /// walked with every move above it in its points, as it rests. Each
    /// part is walked once.
    pub(super) fn svg_drawn(&mut self, file: usize, read: &SvgRead<'a>, view_box: (f64, f64, f64, f64), svg_anims: &[Animation]) -> Option<(Vec<ElementDecl>, Vec<KeyedPaint>)> {
        if read.roots.is_empty() {
            return Some((Vec::new(), Vec::new()));
        }
        let (_, _, width, height) = view_box;
        let count = read.parts.len();
        let mut composed = vec![Composed::default(); count]; // unmetered: one slot for each part read, each charged as it was read
        // unmetered: the parts read, each charged as it was read
        for &root in &read.roots {
            compose(&read.parts, root, (width, height), view_box, &mut composed);
        }
        let mut root = drawn_in(view_box);
        // unmetered: the svg's own attributes, charged as they were read
        root.extend(read.paint.iter().map(|given| (given.name, given.value.clone())));
        let shaped = Shaped { parts: &read.parts, composed: &composed, set: &[], uncut: false };
        let mut drawn = self.drawing_walked(file, read, &shaped, &root)?;
        // Where each moved part's node sits, and each part's units, parents
        // first: a part is read before the parts beneath it.
        let mut frames = vec![IDENTITY; count]; // unmetered: as above
        let mut moved: Vec<Option<SvgMoved>> = vec![None; count]; // unmetered: as above
        for at in self.meter.each(0..count) {
            let Some(part) = read.parts.get(at) else { continue };
            let parent = part.parent.and_then(|parent| frames.get(parent).copied()).unwrap_or(IDENTITY);
            let mut frame = parent;
            if part.moved() {
                let Some(own) = composed.get(at) else { continue };
                let above = moves_above(&read.parts, &composed, at, self.meter);
                let (nodes, offset) = decomposed(above);
                let (translate, rotate, scale) = (own.translate, own.rotate, own.scale);
                let at_xy = (offset.0 + own.origin.0, offset.1 + own.origin.1);
                // When an `animator` state keys `translate` on a moved part
                // whose origin is non-zero, keep `at_xy` on a parent origin
                // node so the part's own `NodeBase` carries pure `translate`
                // and multi-layer `additive=true` / blend math never adds
                // `at_xy` twice.
                let separate_origin = (at_xy.0 != 0.0 || at_xy.1 != 0.0)
                    && self.meter.each(&part.joins).any(|anim| {
                        anim.state.is_some() && self.keyed_properties(anim).iter().any(|prop| prop == words::TRANSLATE) // unmetered: charged as read
                    });
                frame = product(&[parent, above, translation(own.origin.0 + translate.0, own.origin.1 + translate.1), turn(rotate.to_radians()), scaling(scale.0, scale.1)]);
                if let Some(slot) = moved.get_mut(at) {
                    *slot = Some(SvgMoved {
                        above: nodes,
                        at: at_xy,
                        reference: own.reference,
                        translate,
                        rotate,
                        scale,
                        separate_origin,
                        keyed_origin: None,
                    });
                }
            }
            if let Some(slot) = frames.get_mut(at) {
                *slot = frame;
            }
        }
        // The paints each animation keys: the drawing walked again with each
        // value a frame keys written on the element that keys it, the `svg`
        // first and then each part, a part before the parts beneath it.
        let mut svg_keyed = Vec::new();
        let mut part_keyed: Vec<Vec<KeyedPaint>> = vec![Vec::new(); count]; // unmetered: as above
        // Each shape's paint a key reaches, by the part and the paint: the
        // animations keying it (multiple `animator` states or normal+exit
        // may share a shape; any other pair is refused as `svg.paint_keyed_twice`).
        type KeyedPaintWriters<'k> = HashMap<(usize, &'static str), Vec<(Option<usize>, &'k Animation)>>;
        let mut keyed_on: KeyedPaintWriters<'_> = HashMap::new();
        let mut twice = false;
        // Each shape's paints as written, which a held record never changes.
        let as_written = drawn.clone(); // unmetered: one slot for each part read, each charged as it was walked
        // Each animation that keys the drawing and what it keys: the
        // `svg`'s, then each part's own and each it joins, a part before the
        // parts beneath it.
        let mut elements: Vec<(Option<usize>, &Animation, Vec<String>)> = Vec::new();
        for animation in self.meter.each(svg_anims) {
            elements.push((None, animation, self.keyed_properties(animation)));
        }
        for (at, part) in self.meter.each(read.parts.iter().enumerate()) {
            for animation in self.meter.each(part.animation.iter().chain(&part.joins).chain(&part.exit_joins)) {
                elements.push((Some(at), animation, self.keyed_properties(animation)));
            }
        }
        // A stroke draws only with a paint and a width above 0: each
        // element's first such stroke and width its animation keys, written
        // on it beside each walk of the other, so a key that brings in a
        // stroke, its own element's or one above or beneath it, is walked
        // with the other half it draws with.
        let mut strokes: Vec<(Option<usize>, &'static str, String)> = Vec::new();
        let mut widths: Vec<(Option<usize>, &'static str, String)> = Vec::new();
        let mut seen_stroke: HashSet<Option<usize>> = HashSet::new();
        let mut seen_width: HashSet<Option<usize>> = HashSet::new();
        for &(element, animation, _) in self.meter.each(&elements) {
            if !seen_stroke.contains(&element) {
                // unmetered: the values, charged as they were found
                let stroke = self.paint_values(animation, "stroke").into_iter().filter(|value| *value != PartValue::Paint(PartPaint::None)).find_map(attribute_text);
                if let Some(text) = stroke {
                    seen_stroke.insert(element);
                    strokes.push((element, "stroke", text));
                }
            }
            if !seen_width.contains(&element) {
                // unmetered: as above
                let width = self.paint_values(animation, "stroke-width").into_iter().filter(|value| matches!(value, PartValue::Width(width) if *width > 0.0)).find_map(attribute_text);
                if let Some(text) = width {
                    seen_width.insert(element);
                    widths.push((element, "stroke-width", text));
                }
            }
        }
        // A dash is walked beside both, so a dash keyed with the stroke it
        // dashes brought in by a key still reaches its shape, and is
        // refused there rather than dropped (`keyframes.dash_stroke_keyed`).
        let both: Vec<(Option<usize>, &'static str, String)> = strokes.iter().chain(&widths).cloned().collect(); // unmetered: two for each element at most
        let has_dash_key = self.meter.each(&elements).any(|(_, _, props)| {
            self.meter.each(props).any(|p| matches!(p.as_str(), "stroke-dasharray" | "stroke-dashoffset" | "trim-start" | "trim-end" | "trim-offset"))
        });
        let with_both = if has_dash_key && !both.is_empty() {
            let mut root_both = root.to_vec(); // unmetered: the svg's own attributes, charged as they were read
            let mut set_both = Vec::new();
            for (at, name, text) in &both { // unmetered: at most two for each element keyed, charged as found
                match at {
                    Some(at) => set_both.push((*at, *name, text.clone())),
                    None => {
                        root_both.retain(|(written, _)| *written != *name); // unmetered: svg's own attributes
                        root_both.push((*name, text.clone()));
                    }
                }
            }
            Some(self.drawing_walked(file, read, &Shaped { parts: shaped.parts, composed: shaped.composed, set: &set_both, uncut: true }, &root_both)?)
        } else {
            None
        };
        // Group paint animations by `(element, property)` in order of first
        // appearance so multiple `animator` states (or normal + exit) on the
        // same element merge into one `KeyedPaint` and share unique value walks.
        let mut groups: Vec<(Option<usize>, &'static str, Vec<&Animation>)> = Vec::new();
        let mut group_index: HashMap<(Option<usize>, &'static str), usize> = HashMap::new();
        for (element, animation, properties) in self.meter.each(&elements) {
            let (element, animation) = (*element, *animation);
            for property in self.meter.each(properties) {
                let Some(&property) = words::PART_PAINT_KEYED.iter().find(|paint| **paint == property.as_str()) else { continue }; // unmetered: a fixed list
                if let Some(&idx) = group_index.get(&(element, property))
                    && let Some((_, _, anims)) = groups.get_mut(idx)
                {
                    anims.push(animation);
                } else {
                    let idx = groups.len();
                    group_index.insert((element, property), idx);
                    groups.push((element, property, vec![animation]));
                }
            }
        }
        let mut has_keyed_trim = vec![false; count]; // unmetered: one slot for each part read, each charged as it was read
        for (element, property, anims) in self.meter.each(groups) {
            let mut values: Vec<PartValue> = Vec::new();
            for &animation in self.meter.each(&anims) {
                for value in self.meter.each(self.paint_values(animation, property)) {
                    self.meter.charge(values.len());
                    if !values.contains(&value) { // unmetered: charged above
                        values.push(value);
                    }
                }
            }
            let dash = matches!(property, "stroke-dasharray" | "stroke-dashoffset");
            let trim = matches!(property, "trim-start" | "trim-end" | "trim-offset");
            let companions: &[(Option<usize>, &'static str, String)] = match property {
                "stroke" => &widths,
                "stroke-width" => &strokes,
                "stroke-dasharray" | "stroke-dashoffset" => &both,
                _ => &[],
            };
            // For fill, stroke and stroke-width, walk twice with two
            // distinct marks to see which shapes the key reaches. For
            // dashes (`stroke-dasharray` / `stroke-dashoffset`) and stroke
            // trim (`trim-start` / `trim-end` / `trim-offset`), decide
            // reach directly from stroked shapes without synthetic stand-in
            // walks (UNIV-8101).
            let mut reach = Vec::new();
            if !dash && !trim {
                let marks = match property {
                    "stroke-width" => ["0.37", "0.73"],
                    _ => ["#010203", "#030201"],
                };
                for mark in marks { // unmetered: two walks, each charged as it was walked
                    reach.push(self.keyed_walk(file, read, &shaped, &root, element, (property, mark.to_owned()), companions)?);
                }
            }
            let mut walks = Vec::new();
            if !trim {
                for value in self.meter.each(&values) {
                    let Some(text) = attribute_text(*value) else { continue };
                    walks.push(self.keyed_walk(file, read, &shaped, &root, element, (property, text), companions)?);
                }
            }
            // Each shape from the element down the key reaches: refused
            // where an incompatible key above it reaches it too, and a
            // target otherwise, whatever its values.
            let mut shapes = Vec::new();
            let mut said = vec![false; anims.len()]; // unmetered: one flag per animation in group
            let mut waiting: Vec<usize> = match element {
                Some(at) => vec![at],
                None => read.roots.iter().rev().copied().collect(), // unmetered: the parts at the top, charged as they were read
            };
            while let Some(at) = waiting.pop() {
                self.meter.charge(walks.len().saturating_add(1));
                let Some(part) = read.parts.get(at) else { continue };
                waiting.extend(part.children.iter().rev()); // unmetered: each part once
                let stroked = |walk: &[Option<Walked>]| {
                    walk.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.as_ref()).is_some_and(|shape| shape.stroke.is_some())
                };
                let reached = if trim {
                    part.tag != words::SVG_GROUP && (stroked(&as_written) || with_both.as_ref().is_some_and(|walk| stroked(walk)))
                } else if dash {
                    (stroked(&as_written) || with_both.as_ref().is_some_and(|walk| stroked(walk))) && inherits_dash(&read.parts, element, at, property, self.meter)
                } else {
                    let marked = painted_by(&reach, at, property);
                    marked.first() != marked.last()
                };
                if !reached {
                    continue;
                }
                // Check against every animation already keying `(at, property)`:
                // distinct `animator` clocks (or normal + exit) may share a
                // shape; two writers on the same clock (e.g. a group and its
                // child in one state block) or non-animator pairs are refused.
                let mut ok_anims: Vec<usize> = Vec::new();
                for (anim_i, &animation) in self.meter.each(anims.iter().enumerate()) {
                    let conflict = keyed_on.get(&(at, property)).and_then(|existing| {
                        self.meter
                            .each(existing)
                            .find(|&&(_, above_anim)| {
                                above_anim.exit == animation.exit
                                    && (above_anim.clock == animation.clock || !(above_anim.state.is_some() && animation.state.is_some()))
                            })
                            .copied()
                    });
                    if let Some(above) = conflict {
                        if let Some(flag) = said.get_mut(anim_i)
                            && !*flag
                        {
                            self.keyed_twice(file, read, (element, animation), above, property);
                            *flag = true;
                        }
                        twice = true;
                    } else {
                        ok_anims.push(anim_i);
                        keyed_on.entry((at, property)).or_default().push((element, animation));
                    }
                }
                if ok_anims.is_empty() {
                    continue;
                }
                if trim {
                    let rest_num = match property {
                        "trim-start" => part.trim.map_or(0.0, |t| t.start),
                        "trim-end" => part.trim.map_or(1.0, |t| t.end),
                        _ => part.trim.map_or(0.0, |t| t.offset),
                    };
                    let rest = ShapePaint::Trim(rest_num);
                    if let Some(flag) = has_keyed_trim.get_mut(at) {
                        *flag = true;
                    }
                    // The trim emitter reads landed keys directly; leave `keyed` empty so we do not allocate a shapes-by-keys matrix.
                    shapes.push(PaintTarget { part: part.element.span, shape: 0, rest, keyed: Vec::new() });
                    continue;
                }
                let rest = resting_paint(as_written.get(at).and_then(Option::as_ref), property);
                let keyed = painted_by(&walks, at, property);
                if matches!(property, "stroke-dasharray" | "stroke-dashoffset") {
                    let tag = part.tag;
                    let written = as_written.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.as_ref()).and_then(|shape| shape.stroke);
                    // Reached only beside a key that brings the stroke
                    // in: the dashes would key a stroke the part does
                    // not draw as written.
                    let Some(written) = written else {
                        for &anim_i in self.meter.each(&ok_anims) {
                            if let Some(&animation) = anims.get(anim_i) {
                                self.dash_stroke_keyed(file, read, (element, animation), property);
                            }
                        }
                        twice = true;
                        continue;
                    };
                    let cap = written.cap;
                    let other = if property == "stroke-dasharray" { "stroke-dashoffset" } else { "stroke-dasharray" };
                    let mut dash_refused = false;
                    for &anim_i in self.meter.each(&ok_anims) {
                        let Some(&animation) = anims.get(anim_i) else { continue };
                        let other_conflict = keyed_on.get(&(at, other)).is_some_and(|existing| !existing.is_empty());
                        let refused = if other_conflict {
                            Some(format!("`{other}` is keyed on the same `{tag}` too, and a line's keyed dashes key one of the two"))
                        } else {
                            let anim_values = self.paint_values(animation, property);
                            let frames = self.meter.each(&anim_values).filter_map(|value| {
                                let paint = self.meter.each(&values).position(|known| known == value).and_then(|nth| keyed.get(nth))?;
                                let text = attribute_text(*value).unwrap_or_default();
                                let text = if text.contains(' ') { format!("\"{text}\"") } else { text };
                                Some((*paint, format!("at `{property}={text}`")))
                            });
                            // The values a curve eases past its keys to, between them.
                            let block = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref());
                            let eased = block.map(|block| eased_past(self.meter, animation, block, property, (&values, &keyed), rest)).unwrap_or_default();
                            dash_unkeyable(std::iter::once((rest, "as the part is written".to_owned())).chain(frames).chain(eased), cap)
                        };
                        if let Some(why) = refused {
                            self.dash_not_keyable(file, read, (element, animation), property, &why);
                            twice = true;
                            dash_refused = true;
                        }
                    }
                    if dash_refused {
                        continue;
                    }
                    if let Some(shape) = drawn.get_mut(at).and_then(Option::as_mut).and_then(|walked| walked.shape.as_mut()) {
                        shape.stroke_contours = None;
                        shape.dash_keyed = true;
                    }
                }
                held_drawn(&mut drawn, &as_written, &walks, at, property);
                shapes.push(PaintTarget { part: part.element.span, shape: 0, rest, keyed });
            }
            let paint = KeyedPaint { property: property.to_owned(), values, shapes };
            match element.and_then(|at| part_keyed.get_mut(at)) {
                Some(slot) => slot.push(paint),
                None => svg_keyed.push(paint),
            }
        }
        if twice {
            return None;
        }
        for at in self.meter.each(0..count) {
            let authored = read.parts.get(at).and_then(|part| part.trim);
            let keyed_trim = has_keyed_trim.get(at).copied().unwrap_or(false);
            if (authored.is_some() || keyed_trim)
                && let Some(shape) = drawn.get_mut(at).and_then(Option::as_mut).and_then(|walked| walked.shape.as_mut())
                && shape.stroke.is_some()
            {
                shape.trim = Some(authored.unwrap_or_default());
                // When a trimmed stroke is also statically dashed, emit runtime
                // `DashPathBase` alongside `TrimPathBase` on the untrimmed contours
                // instead of pre-baked `stroke_contours` so trim-then-dash order
                // matches keyed dashes consistently.
                if shape.dash.is_some() {
                    shape.stroke_contours = None;
                }
            }
        }
        let shaped = self.paths_keyed(file, read, view_box, (&composed, &root), &drawn, &mut moved)?;
        let mut assembled = Assembled { drawn, moved, frames, keyed: part_keyed, shaped };
        // unmetered: each part once
        let parts = read.roots.iter().filter_map(|&root| self.part_element(read, root, &mut assembled)).collect();
        Some((parts, svg_keyed))
    }

    /// Each `path` of `read` whose animation keys `d` (UNIV-7802), its
    /// shape under each `d` its frames key: the drawing as written with
    /// that `d` in place of the `path`'s own, its moves composed again and
    /// walked as [`Self::svg_drawn`] composes and walks the drawing
    /// ([`with_d`]), so every value worked out from the shapes, the box a
    /// `transform-box="fill-box"` move is measured in among them, is that
    /// `d`'s. Where a keyed `d` changes the box a moved part turns, scales
    /// or slides about (`transform-box="fill-box"` on it or on a static
    /// part above it), that moved part's [`SvgMoved::keyed_origin`] records
    /// its origin, enclosing offset and static percent `translate` at each
    /// landed frame of `d`'s clock (UNIV-8001). A `d` of other commands
    /// than the `path`'s own is refused (`keyframes.d_commands`), and so is
    /// one whose arcs draw other points, held command by command
    /// ([`rive_compiler_svg::path_point_order`]); a `path` whose stroke is
    /// dashed, at rest or once a key brings it in, is refused
    /// (`keyframes.d_dashed`). `composed` is each part's move as the
    /// drawing is written, `root` the `svg`'s attributes the walk reads,
    /// `painted` each part's shape as drawn, with the paints keys bring in,
    /// and `moved` each moved part's node pose. None when one is refused.
    fn paths_keyed(
        &mut self,
        file: usize,
        read: &SvgRead<'a>,
        view_box: (f64, f64, f64, f64),
        (composed, root): (&[Composed], &[(&'static str, String)]),
        painted: &[Option<Walked>],
        moved: &mut [Option<SvgMoved>],
    ) -> Option<Vec<Option<KeyedShape>>> {
        struct KeyedPath {
            at: usize,
            clock: usize,
            infinite: bool,
            state: Option<(usize, usize)>,
            exit: bool,
            span: Span,
            own: String,
            landed: Vec<(f32, Option<String>, Curve)>,
        }
        let count = read.parts.len();
        let mut keyed: Vec<Option<KeyedShape>> = vec![None; count]; // unmetered: one slot for each part read, each charged as it was read
        let mut keyed_paths: Vec<KeyedPath> = Vec::new();
        let mut refused = false;
        for at in self.meter.each(0..count) {
            let Some(part) = read.parts.get(at) else { continue };
            if part.tag != "path" || !part.keyed.iter().any(|property| property == words::PATH_DATA) { // unmetered: what its block keys, charged as the block was read
                continue;
            }
            let animations: Vec<Animation> = self
                .meter
                .each(part.animation.iter().chain(&part.joins).chain(&part.exit_joins))
                .filter(|animation| {
                    self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).is_some_and(|block| {
                        self.meter.each(animation.keyed(block)).any(|frame| self.meter.each(&frame.keys).any(|key| key.property == words::PATH_DATA))
                    })
                })
                .cloned()
                .collect();
            if animations.is_empty() {
                continue;
            }
            let own = part.given.iter().find(|given| given.name == words::PATH_DATA).map(|given| given.value.clone()).unwrap_or_default(); // unmetered: a part's attributes, charged as they were read
            self.meter.charge(own.len());
            // The shape as it is drawn, with any paint a key brings in.
            let resting = painted.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.as_ref());
            let commands = rive_compiler_svg::path_commands(&own).unwrap_or_default();
            let order = rive_compiler_svg::path_point_order(&own);
            // Unique `d` strings across all animations keying `d` on this `path`,
            // carrying the first animation's metadata for diagnostics.
            let mut unique_values: Vec<(String, f64, String, bool, Span)> = Vec::new();
            let mut any_valid = false;
            for animation in self.meter.each(&animations) {
                let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else { continue };
                let (name, timed) = (block.name.text.clone(), block.timed);
                let mut anim_values: Vec<(String, f64)> = Vec::new();
                let mut written: Vec<(f32, Option<String>, Curve)> = Vec::new();
                let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
                for frame in self.meter.each(animation.keyed(block)) {
                    for key in self.meter.each(&frame.keys) {
                        if let KeyValue::Path(text) = &key.value {
                            first = first.min(frame.at);
                            last = last.max(frame.at);
                            written.push((animation.key(block, frame.at), Some(text.clone()), frame.curve.unwrap_or(animation.curve)));
                            self.meter.charge(anim_values.len());
                            if !anim_values.iter().any(|(value, _)| value == text) { // unmetered: charged above
                                anim_values.push((text.clone(), frame.at));
                            }
                        }
                    }
                }
                if anim_values.is_empty() {
                    continue;
                }
                let end = block.length().unwrap_or(100.0);
                let duration = animation.frames(block).duration;
                if first > 0.0 {
                    written.insert(0, (0.0, None, animation.curve));
                }
                if last < end {
                    written.push((duration, None, Curve::Linear));
                }
                let mut landed: Vec<(f32, Option<String>, Curve)> = Vec::new();
                for key in self.meter.each(written) {
                    match landed.last_mut() {
                        Some(prev) if prev.0 == key.0 => *prev = key,
                        _ => landed.push(key),
                    }
                }
                // Dashed as written, its dashes laid along the path, or by keys
                // of its dashes, which are judged against the line it rests as.
                if resting.is_some_and(|shape| shape.stroke_contours.is_some() || shape.dash.is_some() || shape.dash_keyed) {
                    let message = format!("`{name}` keys `d` on this `path`, whose stroke is dashed, by `stroke-dasharray` or by keys of its dashes: its dashes are measured along the resting `d` when the file compiles");
                    self.refuse(file, animation.span, ids::KEYFRAMES_D_DASHED, message, ids::KEYFRAMES_D_DASHED.remedy());
                    refused = true;
                    continue;
                }
                // Each `d` is held to the `path`'s own twice: its commands, then
                // which of its commands draws each point.
                let mut differ = false;
                for (text, frame) in self.meter.each(&anim_values) {
                    self.meter.charge(text.len());
                    let theirs = rive_compiler_svg::path_commands(text).unwrap_or_default();
                    let when = super::motion::spelled_at(*frame, timed);
                    let message = if theirs != commands {
                        commands_differ(&name, &when, &commands, &theirs)
                    } else if rive_compiler_svg::path_point_order(text) != order {
                        format!(
                            "`{name}` keys `d` at `{when}` with the commands of this `path`'s own, and an arc in one turns through more quarters of its ellipse than in the other, so the two draw a different number of points"
                        )
                    } else {
                        continue;
                    };
                    self.refuse(file, animation.span, ids::KEYFRAMES_D_COMMANDS, message, ids::KEYFRAMES_D_COMMANDS.remedy());
                    refused = true;
                    differ = true;
                    break;
                }
                if differ {
                    continue;
                }
                any_valid = true;
                keyed_paths.push(KeyedPath {
                    at,
                    clock: animation.clock,
                    infinite: animation.infinite,
                    state: animation.state,
                    exit: animation.exit,
                    span: animation.span,
                    own: own.clone(),
                    landed,
                });
                for (text, frame) in self.meter.each(anim_values) {
                    self.meter.charge(unique_values.len());
                    if !unique_values.iter().any(|(existing, _, _, _, _)| existing == &text) { // unmetered: charged above
                        unique_values.push((text, frame, name.clone(), timed, animation.span));
                    }
                }
            }
            if !any_valid || unique_values.is_empty() {
                continue;
            }
            // A `path` that draws nothing, at rest or keyed, has no shape
            // to key.
            let Some(resting) = resting else { continue };
            let rest: &[SymbolContour] = resting.contours.as_slice();
            // Each `d` is walked with the paints the shape is drawn with,
            // keys' among them, written on the `path`, so its contours are
            // drawn as the resting shape's are: a fill alone closes them,
            // and a stroke alone parts its straight runs. Only its points
            // are read.
            let mut paints = Vec::new();
            if resting.fill.is_some() {
                paints.push((at, "fill", "#010203".to_owned()));
            }
            if resting.stroke.is_some() {
                paints.push((at, "stroke", "#010203".to_owned()));
                paints.push((at, "stroke-width", "1".to_owned()));
            }
            // The `path` and the parts above it, nearest first.
            let mut line = Vec::new();
            let mut up = Some(at);
            while let Some(index) = up {
                self.meter.charge(1);
                line.push(index);
                up = read.parts.get(index).and_then(|part| part.parent);
            }
            // From the nearest moved part at or above `at` up to the root,
            // every part keeps its resting `Composed` while walking `at`'s
            // vertices: any change to a moved part's origin is applied by
            // its keyed origin and inverse-origin wrapper nodes (UNIV-8001),
            // while non-moved parts strictly beneath it bake each frame's
            // own move directly into `at`'s points.
            // unmetered: the parts above the `path`, charged as they were found
            let placed = line.iter().position(|&index| read.parts.get(index).is_some_and(ReadPart::moved)).and_then(|from| line.get(from..)).unwrap_or_default();
            let mut drawn = Vec::new();
            let mut walk_failed = false;
            for (text, frame, name, timed, anim_span) in self.meter.each(&unique_values) {
                let when = super::motion::spelled_at(*frame, *timed);
                let (parts, mut moves) = with_d(&read.parts, &read.roots, view_box, (at, text), self.meter);
                for &index in self.meter.each(placed) {
                    if let (Some(written), Some(now)) = (composed.get(index), moves.get_mut(index)) {
                        *now = written.clone();
                    }
                }
                let walk = self.drawing_walked(file, read, &Shaped { parts: &parts, composed: &moves, set: &paints, uncut: false }, root)?;
                let contours = walk.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.as_ref()).map(|shape| shape.contours.clone()).unwrap_or_default();
                if !same_points(rest, &contours) {
                    let message = format!(
                        "`{name}` keys `d` at `{when}` with the commands of this `path`'s own, and an arc in one turns through more quarters of its ellipse than in the other, so the two draw a different number of points"
                    );
                    self.refuse(file, *anim_span, ids::KEYFRAMES_D_COMMANDS, message, ids::KEYFRAMES_D_COMMANDS.remedy());
                    refused = true;
                    walk_failed = true;
                    break;
                }
                drawn.push(contours);
            }
            if !walk_failed && let Some(slot) = keyed.get_mut(at) {
                // unmetered: the values, charged as they were found
                *slot = Some(KeyedShape { values: unique_values.into_iter().map(|(text, _, _, _, _)| text).collect(), contours: drawn });
            }
        }
        if refused {
            return None;
        }
        // Key each moved part whose origin, enclosing static `fill-box`
        // offset, or static percent `translate` changes under a keyed `d`
        // (UNIV-8001), grouped by the `d` animation's clock.
        if !keyed_paths.is_empty() && self.meter.each(moved.iter()).any(Option::is_some) {
            struct ClockGroup {
                clock: usize,
                infinite: bool,
                state: Option<(usize, usize)>,
                exit: bool,
                span: Span,
                group: Vec<usize>,
            }
            let mut clocks: Vec<ClockGroup> = Vec::new();
            for (idx, kp) in self.meter.each(keyed_paths.iter().enumerate()) {
                self.meter.charge(clocks.len());
                match clocks.iter_mut().find(|c| c.clock == kp.clock && c.state == kp.state && c.exit == kp.exit) { // unmetered: charged above
                    Some(existing) => existing.group.push(idx),
                    None => clocks.push(ClockGroup {
                        clock: kp.clock,
                        infinite: kp.infinite,
                        state: kp.state,
                        exit: kp.exit,
                        span: kp.span,
                        group: vec![idx],
                    }),
                }
            }
            struct PerClockOrigin {
                entry: KeyedOriginClock,
                changed: bool,
                paths: Vec<usize>,
                span: Span,
            }
            struct MovedOriginMeta {
                top: usize,
                has_above: bool,
                rest_above0: (f64, f64),
                turned: bool,
                translate_keyed: bool,
                linear: [f64; 4],
                rest_origin: (f64, f64),
                own_rest_origin: (f64, f64),
                own_rest_translate: (f64, f64),
                any_keys_above: bool,
                any_keys_origin: bool,
                any_keys_inverse: bool,
                any_keys_translate_rest: bool,
                per_clock: Vec<PerClockOrigin>,
            }
            let mut meta: Vec<Option<MovedOriginMeta>> = Vec::with_capacity(count); // unmetered: one slot per part, charged below
            for m in self.meter.each(0..count) {
                let entry = (|| {
                    let part = read.parts.get(m)?;
                    let svg_moved = moved.get(m).and_then(Option::as_ref)?;
                    if svg_moved.keyed_origin.is_some() {
                        return None;
                    }
                    let top = top_fill_box_ancestor(&read.parts, m, self.meter)?;
                    let own_rest = composed.get(m)?;
                    let above_rest = moves_above(&read.parts, composed, m, self.meter);
                    let (nodes_rest, offset_rest) = decomposed(above_rest);
                    let rest_above0 = nodes_rest.first().map_or((0.0, 0.0), |node| (node.x, node.y));
                    let turned = has_effective_turn(part);
                    let translate_keyed = part.keyed.iter().any(|property| property == words::TRANSLATE); // unmetered: as above
                    let linear = part.moves.transform.as_deref().map_or([1.0, 0.0, 0.0, 1.0], |written| {
                        let [a, b, c, d, _, _] = matrix_of(written);
                        [a, b, c, d]
                    });
                    let rest_origin = if translate_keyed {
                        (offset_rest.0 + own_rest.origin.0, offset_rest.1 + own_rest.origin.1)
                    } else {
                        (offset_rest.0 + own_rest.origin.0 + own_rest.translate.0, offset_rest.1 + own_rest.origin.1 + own_rest.translate.1)
                    };
                    Some(MovedOriginMeta {
                        top,
                        has_above: !nodes_rest.is_empty(),
                        rest_above0,
                        turned,
                        translate_keyed,
                        linear,
                        rest_origin,
                        own_rest_origin: own_rest.origin,
                        own_rest_translate: own_rest.translate,
                        any_keys_above: false,
                        any_keys_origin: false,
                        any_keys_inverse: false,
                        any_keys_translate_rest: false,
                        per_clock: Vec::new(),
                    })
                })();
                meta.push(entry);
            }
            let clean = |value: f64| if value == 0.0 { 0.0 } else { value };
            // Process one clock at a time so `composed_at` (`Vec<Composed>` per
            // frame) is dropped before moving to the next clock, bounding peak
            // memory to a single clock regardless of how many clocks exist.
            for cg in self.meter.each(&clocks) {
                let mut times: Vec<f32> = Vec::new();
                for &idx in self.meter.each(&cg.group) {
                    let Some(kp) = keyed_paths.get(idx) else { continue };
                    for &(t, _, _) in self.meter.each(&kp.landed) {
                        self.meter.charge(times.len());
                        if !times.contains(&t) { // unmetered: charged above
                            times.push(t);
                        }
                    }
                }
                self.meter.charge(times.len());
                times.sort_by(f32::total_cmp); // unmetered: charged above
                let mut composed_at: Vec<(f32, Vec<Composed>)> = Vec::new();
                for &t in self.meter.each(&times) {
                    let mut overrides: Vec<(usize, &str)> = Vec::new();
                    for &idx in self.meter.each(&cg.group) {
                        let Some(kp) = keyed_paths.get(idx) else { continue };
                        let active = kp.landed.iter().take_while(|(at, _, _)| *at <= t).last().and_then(|(_, d, _)| d.as_deref()).unwrap_or(kp.own.as_str()); // unmetered: charged as landed
                        overrides.push((kp.at, active));
                    }
                    let (_, moves) = with_ds(&read.parts, &read.roots, view_box, &overrides, self.meter);
                    composed_at.push((t, moves));
                }
                for m in self.meter.each(0..count) {
                    let Some(part) = read.parts.get(m) else { continue };
                    let Some(info) = meta.get_mut(m).and_then(Option::as_mut) else { continue };
                    let mut relevant: Vec<usize> = Vec::new();
                    let mut relevant_paths: Vec<usize> = Vec::new();
                    for &idx in self.meter.each(&cg.group) {
                        if let Some(kp) = keyed_paths.get(idx)
                            && is_under(&read.parts, info.top, kp.at, self.meter)
                        {
                            relevant.push(idx);
                            self.meter.charge(relevant_paths.len());
                            if !relevant_paths.contains(&kp.at) { // unmetered: charged above
                                relevant_paths.push(kp.at);
                            }
                        }
                    }
                    if relevant.is_empty() {
                        continue;
                    }
                    self.meter.charge(relevant_paths.len());
                    relevant_paths.sort_unstable(); // unmetered: charged above
                    let mut m_times: Vec<(f32, Curve)> = Vec::new();
                    for &idx in self.meter.each(&relevant) {
                        let Some(kp) = keyed_paths.get(idx) else { continue };
                        for &(t, _, curve) in self.meter.each(&kp.landed) {
                            self.meter.charge(m_times.len());
                            if !m_times.iter().any(|(known, _)| *known == t) { // unmetered: charged above
                                m_times.push((t, curve));
                            }
                        }
                    }
                    self.meter.charge(m_times.len());
                    m_times.sort_by(|a, b| a.0.total_cmp(&b.0)); // unmetered: charged above
                    let mut frames: Vec<OriginKey> = Vec::new();
                    for &(t, curve) in self.meter.each(&m_times) {
                        let Some((_, moves_t)) = composed_at.iter().find(|(at, _)| *at == t) else { continue }; // unmetered: bounded by times.len()
                        let Some(own_t) = moves_t.get(m) else { continue };
                        let above_t = moves_above_resting_parent(&read.parts, composed, moves_t, m, self.meter);
                        let (nodes_t, offset_t) = decomposed(above_t);
                        let above0_t = nodes_t.first().map_or((0.0, 0.0), |node| (node.x, node.y));
                        let eff_origin = if info.turned { own_t.origin } else { info.own_rest_origin };
                        let delta_o = (eff_origin.0 - info.own_rest_origin.0, eff_origin.1 - info.own_rest_origin.1);
                        let inv_t = (
                            clean(-(info.linear[0] * delta_o.0 + info.linear[2] * delta_o.1)),
                            clean(-(info.linear[1] * delta_o.0 + info.linear[3] * delta_o.1)),
                        );
                        let origin_t = if info.translate_keyed {
                            (offset_t.0 + eff_origin.0, offset_t.1 + eff_origin.1)
                        } else {
                            (offset_t.0 + eff_origin.0 + own_t.translate.0, offset_t.1 + eff_origin.1 + own_t.translate.1)
                        };
                        frames.push(OriginKey { at: t, curve, above: above0_t, origin: origin_t, inverse: inv_t, translate: own_t.translate });
                    }
                    let keys_above = info.has_above && self.meter.each(&frames).any(|frame| !same_xy(frame.above, info.rest_above0));
                    let keys_inverse = self.meter.each(&frames).any(|frame| !same_xy(frame.inverse, (0.0, 0.0)));
                    let keys_origin = keys_inverse || self.meter.each(&frames).any(|frame| !same_xy(frame.origin, info.rest_origin));
                    let keys_translate_rest = info.translate_keyed && self.meter.each(&frames).any(|frame| !same_xy(frame.translate, info.own_rest_translate));
                    let changed = keys_above || keys_origin || keys_inverse || keys_translate_rest;
                    let keys_own_translate = info.translate_keyed
                        && self
                            .meter
                            .each(part.animation.iter().chain(&part.joins).chain(&part.exit_joins))
                            .any(|anim| {
                                anim.clock == cg.clock
                                    && anim.state == cg.state
                                    && anim.exit == cg.exit
                                    && self.keyed_properties(anim).iter().any(|prop| prop == words::TRANSLATE) // unmetered: charged as read
                            });
                    info.any_keys_above |= keys_above;
                    info.any_keys_origin |= keys_origin;
                    info.any_keys_inverse |= keys_inverse;
                    info.any_keys_translate_rest |= keys_translate_rest;
                    info.per_clock.push(PerClockOrigin {
                        entry: KeyedOriginClock {
                            clock: cg.clock,
                            infinite: cg.infinite,
                            state: cg.state,
                            exit: cg.exit,
                            keys_own_translate,
                            frames,
                        },
                        changed,
                        paths: relevant_paths,
                        span: cg.span,
                    });
                }
            }
            let mut origin_refused_spans: Vec<Span> = Vec::new();
            for (m, entry) in self.meter.each(meta.into_iter().enumerate()) {
                let Some(info) = entry else { continue };
                let Some(part) = read.parts.get(m) else { continue };
                let Some(svg_moved) = moved.get_mut(m).and_then(Option::as_mut) else { continue };
                if info.per_clock.is_empty() {
                    continue;
                }
                let has_any_change = info.any_keys_above || info.any_keys_origin || info.any_keys_inverse || info.any_keys_translate_rest;
                // Conservative, sound multi-clock conflict rule for `fill-box`
                // boxes with an effective box-dependent transform: refuse any
                // two co-playing clocks keying `d` under `info.top` (keeping
                // mutually exclusive states on the same animator layer,
                // same-layer/same-path blends, and a separate exit clock).
                let mut origin_conflict = false;
                let mut keep_clock = vec![false; info.per_clock.len()]; // unmetered: bounded by per_clock.len()
                for is_exit in self.meter.each([false, true]) {
                    let group_indices: Vec<usize> = self
                        .meter
                        .each(info.per_clock.iter().enumerate())
                        .filter_map(|(idx, p)| (p.entry.exit == is_exit).then_some(idx))
                        .collect();
                    if group_indices.is_empty() {
                        continue;
                    }
                    let can_coplay = |idx_a: usize, idx_b: usize| -> bool {
                        if idx_a == idx_b {
                            return false;
                        }
                        if is_exit {
                            return true;
                        }
                        let (Some(a), Some(b)) = (info.per_clock.get(idx_a), info.per_clock.get(idx_b)) else {
                            return true;
                        };
                        match (a.entry.state, b.entry.state) {
                            (Some((la, pa)), Some((lb, pb))) if la == lb => pa == pb && a.paths != b.paths,
                            _ => true,
                        }
                    };
                    for (pos_a, &ia) in self.meter.each(group_indices.iter().enumerate()) {
                        for &ib in self.meter.each(group_indices.get(pos_a.saturating_add(1)..).unwrap_or_default()) {
                            if can_coplay(ia, ib) {
                                origin_conflict = true;
                                refused = true;
                                let offender_span = info.per_clock.get(ib).map_or(part.element.span, |p| p.span);
                                self.meter.charge(origin_refused_spans.len());
                                if !origin_refused_spans.contains(&offender_span) { // unmetered: charged above
                                    origin_refused_spans.push(offender_span);
                                    let message = format!(
                                        "two independent `d` animations move the bounding box of `{}` (`transform-box=\"fill-box\"`), so their origins would overwrite each other",
                                        part.tag
                                    );
                                    self.refuse(file, offender_span, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
                                }
                            }
                        }
                    }
                    if !origin_conflict && has_any_change {
                        for &g_idx in self.meter.each(&group_indices) {
                            if let Some(p) = info.per_clock.get(g_idx)
                                && (p.changed || p.entry.state.is_some() || p.entry.exit)
                                && let Some(slot) = keep_clock.get_mut(g_idx)
                            {
                                *slot = true;
                            }
                        }
                    }
                }
                if !origin_conflict && has_any_change && info.any_keys_translate_rest {
                    // A morph-only `d` clock whose `fill-box` percentage
                    // `translate` changes must write the part node's x/y;
                    // refuse if an independent (non-animator or different
                    // animator layer) clock also keys `translate` on this
                    // part so the two writers cannot overwrite each other.
                    let translate_anims: Vec<&Animation> = self
                        .meter
                        .each(part.animation.iter().chain(&part.joins).chain(&part.exit_joins))
                        .filter(|anim| self.keyed_properties(anim).iter().any(|prop| prop == words::TRANSLATE)) // unmetered: charged as read
                        .collect();
                    for (idx, p) in self.meter.each(info.per_clock.iter().enumerate()) {
                        if !keep_clock.get(idx).copied().unwrap_or(false) || p.entry.keys_own_translate {
                            continue;
                        }
                        let conflicts_translate = self.meter.each(&translate_anims).any(|t_anim| {
                            if t_anim.exit != p.entry.exit {
                                return false;
                            }
                            let same_layer = !p.entry.exit
                                && matches!(
                                    (p.entry.state, t_anim.state),
                                    (Some((layer_a, _)), Some((layer_b, _))) if layer_a == layer_b
                                );
                            !same_layer
                        });
                        if conflicts_translate {
                            origin_conflict = true;
                            refused = true;
                            self.meter.charge(origin_refused_spans.len());
                            if !origin_refused_spans.contains(&p.span) { // unmetered: charged above
                                origin_refused_spans.push(p.span);
                                let message = format!(
                                    "an independent `d` animation moves the percentage `translate` of `{}` (`transform-box=\"fill-box\"`) while another animation keys `translate` on it",
                                    part.tag
                                );
                                self.refuse(file, p.span, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
                            }
                        }
                    }
                }
                if origin_conflict || !has_any_change {
                    continue;
                }
                let active_clocks: Vec<KeyedOriginClock> = self
                    .meter
                    .each(info.per_clock.into_iter().enumerate())
                    .filter_map(|(idx, p)| keep_clock.get(idx).copied().unwrap_or(false).then_some(p.entry))
                    .collect();
                if !active_clocks.is_empty() {
                    svg_moved.keyed_origin = Some(KeyedOrigin {
                        keys_above: info.any_keys_above,
                        keys_origin: info.any_keys_origin,
                        keys_inverse: info.any_keys_inverse,
                        translate_keyed: info.translate_keyed,
                        keys_translate_rest: info.any_keys_translate_rest,
                        rest_origin: info.rest_origin,
                        clocks: active_clocks,
                    });
                }
            }
        }
        if refused {
            return None;
        }
        Some(keyed)
    }

    /// Each walk of `read`'s drawing in `shaped`'s form under an `svg` of
    /// `root`'s attributes, each part's shape by the part: the drawing with
    /// each moved part cut out, then each moved part as a drawing of its
    /// own. With every part at the top moved, the first is a drawing of
    /// nothing, and not walked. None, the drawing refused, when one does
    /// not walk.
    fn drawing_walked(&mut self, file: usize, read: &SvgRead<'a>, shaped: &Shaped<'_, 'a>, root: &[(&'static str, String)]) -> Option<Vec<Option<Walked>>> {
        let count = read.parts.len();
        let mut drawn: Vec<Option<Walked>> = vec![None; count]; // unmetered: one slot for each part read, each charged as it was read
        if !read.roots.iter().all(|&at| read.parts.get(at).is_some_and(ReadPart::moved)) { // unmetered: each part at the top once
            let tree = shaped.tree(root.to_vec(), Top::Roots(&read.roots));
            self.walk_drawing(file, &tree, read, &mut drawn, shaped.uncut)?;
        }
        for at in self.meter.each(0..count) {
            if read.parts.get(at).is_some_and(ReadPart::moved) {
                let tree = shaped.tree(root.to_vec(), Top::Moved(at)); // unmetered: the svg's own attributes, fewer than the walk that follows charges
                self.walk_drawing(file, &tree, read, &mut drawn, shaped.uncut)?;
            }
        }
        Some(drawn)
    }

    /// The drawing of `read` walked as [`Self::drawing_walked`] walks it,
    /// with `value`, an attribute, written on `element`, the `svg` as none,
    /// and each of `companions` on the element it names.
    #[allow(clippy::too_many_arguments)]
    fn keyed_walk(
        &mut self,
        file: usize,
        read: &SvgRead<'a>,
        shaped: &Shaped<'_, 'a>,
        root: &[(&'static str, String)],
        element: Option<usize>,
        value: (&'static str, String),
        companions: &[(Option<usize>, &'static str, String)],
    ) -> Option<Vec<Option<Walked>>> {
        let mut root = root.to_vec(); // unmetered: the svg's own attributes, charged as they were read
        let mut set = Vec::new();
        // unmetered: one companion for each element keyed, each charged as it was found
        for (at, name, text) in companions.iter().cloned().chain(std::iter::once((element, value.0, value.1))) {
            match at {
                Some(at) => set.push((at, name, text)),
                None => {
                    root.retain(|(written, _)| *written != name); // unmetered: the svg's own attributes, charged as they were read
                    root.push((name, text));
                }
            }
        }
        let uncut = matches!(value.0, "stroke-dasharray" | "stroke-dashoffset");
        self.drawing_walked(file, read, &Shaped { parts: shaped.parts, composed: shaped.composed, set: &set, uncut }, &root)
    }

    /// Each value of `property`, a paint, that `animation`'s frames key,
    /// once each, in the order first keyed: each one a walk writes.
    fn paint_values(&self, animation: &Animation, property: &str) -> Vec<PartValue> {
        let mut values: Vec<PartValue> = Vec::new();
        let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else {
            return values;
        };
        for frame in self.meter.each(animation.keyed(block)) {
            for key in self.meter.each(&frame.keys) {
                if key.property != property {
                    continue;
                }
                if let KeyValue::Part(value) = key.value
                    && attribute_text(value).is_some()
                {
                    self.meter.charge(values.len());
                    if !values.contains(&value) { // unmetered: charged above
                        values.push(value);
                    }
                }
            }
        }
        values
    }

    /// Refuses the animation of `element`, a part, or the `svg` with none,
    /// at its `animation=` for keying `property` on a shape `above_animation`,
    /// an animation of `above`, keys it on too (`svg.paint_keyed_twice`).
    fn keyed_twice(&mut self, file: usize, read: &SvgRead<'a>, (element, animation): (Option<usize>, &Animation), (above, above_animation): (Option<usize>, &Animation), property: &str) {
        let block = |checker: &Self, animation: &Animation| {
            checker.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).map(|block| block.name.text.clone()).unwrap_or_default()
        };
        let tag = |at: Option<usize>| at.and_then(|at| read.parts.get(at)).map_or(words::SVG, |part| part.tag);
        let (name, above_name) = (block(self, animation), block(self, above_animation));
        let (tag, above_tag) = (tag(element), tag(above));
        // A part a heading names, refused at its player's `animation=`, is
        // named by its heading.
        let part = element.and_then(|at| read.parts.get(at));
        let joined = part.filter(|part| !part.animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation)));
        let this = match joined.and_then(|part| part.id.as_ref()) {
            Some(id) => format!("`{}{}{}`", words::QUOTE, id.text, words::QUOTE),
            None => format!("this `{tag}`"),
        };
        let (message, fix) = if element == above {
            (
                format!("`{name}` keys `{property}` on {this}, and `{above_name}` already keys `{property}` on it: two animations key one paint"),
                format!("Key `{property}` in one of the two animations on {this}."),
            )
        } else {
            (
                format!("`{name}` keys `{property}` on {this}, and `{above_name}` keys `{property}` on the `{above_tag}` above it, which passes it down to {this}: two animations key one paint"),
                format!("Key `{property}` in one place: on {this} or on the `{above_tag}` above it. A part that writes its own `{property}` takes nothing from above, so its own animation alone keys it."),
            )
        };
        self.refuse(file, animation.span, ids::SVG_PAINT_KEYED_TWICE, message, Remedy::written(Written::SvgPaintKeyedTwice, fix));
    }

    /// Refuses the animation of `element`, a part, or the `svg` with none,
    /// at its `animation=` for keying `property`, a dash, on a shape whose
    /// dashes the engine does not draw as SVG does, and `why`
    /// (`keyframes.dash_not_keyable`).
    fn dash_not_keyable(&mut self, file: usize, read: &SvgRead<'a>, (element, animation): (Option<usize>, &Animation), property: &str, why: &str) {
        let name = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).map(|block| block.name.text.clone()).unwrap_or_default();
        let tag = element.and_then(|at| read.parts.get(at)).map_or(words::SVG, |part| part.tag);
        let message = format!("`{name}` keys `{property}` on this `{tag}`, and {why}");
        self.meter.charge(message.len());
        self.refuse(file, animation.span, ids::KEYFRAMES_DASH_NOT_KEYABLE, message, ids::KEYFRAMES_DASH_NOT_KEYABLE.remedy());
    }

    /// `animation` keys `property`, a dash, on a shape that draws no stroke
    /// as written, beside a key that brings one in (`keyframes.dash_stroke_keyed`).
    fn dash_stroke_keyed(&mut self, file: usize, read: &SvgRead<'a>, (element, animation): (Option<usize>, &Animation), property: &str) {
        let name = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).map(|block| block.name.text.clone()).unwrap_or_default();
        let tag = element.and_then(|at| read.parts.get(at)).map_or(words::SVG, |part| part.tag);
        let message = format!("`{name}` keys `{property}` on this `{tag}`, and as written it draws no stroke: a keyed `stroke` or `stroke-width` brings the stroke in");
        self.meter.charge(message.len());
        self.refuse(file, animation.span, ids::KEYFRAMES_DASH_STROKE_KEYED, message, ids::KEYFRAMES_DASH_STROKE_KEYED.remedy());
    }

    /// Walks `tree`, a drawing of `read`'s parts, into `drawn`, each part's
    /// shape by the part: none, the drawing refused where the walk found
    /// what it does not draw, when it does not walk. With `uncut`, dashes
    /// are read and not cut ([`WalkOptions::dashes_uncut`]).
    fn walk_drawing(&mut self, file: usize, tree: &[Node], read: &SvgRead<'a>, drawn: &mut [Option<Walked>], uncut: bool) -> Option<()> {
        let work = self.meter.work();
        let left = usize::try_from(work.budget.saturating_sub(work.spent)).unwrap_or(usize::MAX);
        let walked = walk_editable_svg_with(At { tree, index: 0 }, READ_IN, false, None, WalkOptions { capped: false, keeps_empty: true, work: left, dashes_uncut: uncut });
        let artwork = match walked {
            Ok(artwork) => artwork,
            Err(refusal) => {
                self.walk_refused(file, tree, read, refusal);
                return None;
            }
        };
        self.meter.charge(artwork.work);
        fn took<'t>(layer: SvgLayer<At<'t>>, tree: &[Node], meter: &Meter, drawn: &mut [Option<Walked>]) {
            meter.charge(1);
            let index = layer.node.index;
            if let Some(slot) = tree.get(index).and_then(|node| node.part).and_then(|part| drawn.get_mut(part)) {
                let computed = layer.shape.as_ref().map(|shape| shape.computed_stroke).unwrap_or_default();
                *slot = Some(Walked { shape: layer.shape.map(symbol_shape), faded_above: faded_above(tree, index), computed });
            }
            // unmetered: one layer for each node walked, charged above
            for child in layer.children {
                took(child, tree, meter, drawn);
            }
        }
        // unmetered: one layer for each node walked, charged in `took`
        for layer in artwork.layers {
            took(layer, tree, self.meter, drawn);
        }
        Some(())
    }

    /// The part at `at` of `read`, as an element of the drawing, its parts
    /// beneath it, taken from `assembled`.
    fn part_element(&self, read: &SvgRead<'a>, at: usize, assembled: &mut Assembled) -> Option<ElementDecl> {
        let part = read.parts.get(at)?;
        self.meter.charge(1);
        let walked = assembled.drawn.get_mut(at).and_then(Option::take);
        let alone = !paint_faded(&read.parts, at) && !walked.as_ref().is_some_and(|walked| walked.faded_above);
        let faded = part.opacity.as_ref().map(|(_, at, value)| SvgFade { at: *at, value: value.clone(), alone });
        // unmetered: each part once
        let parts = part.children.iter().filter_map(|&child| self.part_element(read, child, assembled)).collect();
        let drawn = SvgPart {
            opacity: part.opacity.as_ref().map_or(1.0, |(faded, _, _)| *faded),
            faded,
            shapes: walked.and_then(|walked| walked.shape).into_iter().collect(), // unmetered: one shape at most
            parts,
            moved: assembled.moved.get_mut(at).and_then(Option::take),
            keyed: assembled.keyed.get_mut(at).map(std::mem::take).unwrap_or_default(),
            shaped: assembled.shaped.get_mut(at).and_then(Option::take),
            frame: assembled.frames.get(at).copied().unwrap_or(IDENTITY),
        };
        Some(ElementDecl {
            span: part.element.span,
            tag: part.element.tag.clone(),
            id: part.id.clone(),
            shared_element: None,
            content: None,
            attributes: Vec::new(),
            class: None,
            disabled: None,
            press: None,
            swiperight: None,
            swipeleft: None,
            swipeup: None,
            swipedown: None,
            swipe_mode: crate::checked::SwipeMode::Tug,
            swipe_threshold: None,
            drag_cross_axis: None,
            scroll_axis: crate::checked::ScrollAxis::Y,
            scroll: None,
            input: None,
            toggle: None,
            slider: None,
            select: None,
            option: None,
            progress: None,
            appearance: None,
            scheme: None,
            status_bar: None,
            home_bar: None,
            picture: None,
            picture_placeholder: false,
            picture_choices: None,
            runtime_picture: None,
            video: None,
            canvas: None,
            shader: None,
            shader_effects: Vec::new(),
            shader_paint: None,
            model3d: None,
            scene3d: None,
            symbol: None,
            svg: None,
            part: Some(drawn),
            face: FaceDecl::Platform { italic: false },
            face_from: Vec::new(),
            raw_border_widths: Vec::new(),
            run_inherited: Vec::new(),
            run_own_attributes: Vec::new(),
            animation: part.animation.clone(),
            enter_animation: None,
            exit_animation: None,
            animationend: part.animationend.clone(),
            animationcue: part.animationcue.clone(),
            transitionend: None,
            scroll_timeline: None,
            drag_timeline: None,
            anchor: None,
            overlay: None,
            focus: None,
            blur: None,
            roles: 0,
            run: false,
            joins: part.joins.clone(),
            exit_joins: part.exit_joins.clone(),
            graphics_keys: Vec::new(),
            children: Vec::new(),
            tags: Vec::new(),
            app: None,
        })
    }

    /// Refuses what the walk of `read`'s drawing, in `tree`, found it does
    /// not draw, where the value it found is written. Every refusal of the
    /// walk is said: one of a part at the part, one of the drawing as a
    /// whole at its `viewBox`, or at its tag when it writes none. None is
    /// dropped, so a drawing is never left out of a program that compiles.
    fn walk_refused(&mut self, file: usize, tree: &[Node], read: &SvgRead<'a>, refusal: SvgRefusal<'_, At<'_>>) {
        let part = tree.get(refusal.node.index).and_then(|node| node.part).and_then(|part| read.parts.get(part));
        let (tag, at, own) = match part {
            Some(part) => (part.tag, part.element.tag.span, part.given.as_slice()),
            None => (words::SVG, read.view_box_at.unwrap_or(read.tag_at), read.paint.as_slice()),
        };
        if refusal.what == SvgUnsupported::PathComplexity {
            // Uncapped, the walk refuses a path only when its dashes take
            // more work than the program has left (their pattern read, or
            // the dashes made): the work budget is spent, and the refusal
            // says by which part's dashes.
            self.dashes_ran_out(file, tree, read, refusal.node.index);
            self.meter.charge(usize::MAX);
            return;
        }
        let given = refusal.attribute.and_then(|name| own.iter().find(|given| given.name == name)); // unmetered: a part's attributes, charged as they were read
        let mut fix = ids::SVG_VALUE.remedy();
        let (at, message) = match (refusal.what, given) {
            (SvgUnsupported::NonuniformStroke, _) => {
                fix = Remedy::written_ways(Written::SvgStretchedStroke, STRETCHED_STROKE.to_owned(), 2);
                (at, format!("this `{tag}` is scaled more one way than the other, which stretches its stroke wider one way than the other"))
            }
            // The walk holds every number past what the scene stores to the
            // largest it holds; it refuses one only when working out a
            // point from numbers past even what an `f64` holds leaves no
            // number at all, so no one attribute is to blame.
            (SvgUnsupported::NonfiniteCoordinates, _) => (at, format!("this `{tag}`'s numbers are too large to draw")),
            (_, Some(given)) => (given.at, value_message(given.name, &given.written, None)),
            (what, None) => (at, format!("this `{tag}` is not drawn as written: {}", walk_reason(what))),
        };
        debug_assert!(at != Span::default(), "a walk refusal with no place: {message}");
        self.refuse(file, at, ids::SVG_VALUE, message, fix);
    }

    /// Keeps the `limit.work` refusal of a drawing whose part at `index`
    /// of `tree` was dashed past the work left: it names the part, by its
    /// `id` or its tag and line, and its `stroke-dasharray`, where the
    /// part writes it, or at its tag when it takes it from above.
    fn dashes_ran_out(&mut self, file: usize, tree: &[Node], read: &SvgRead<'a>, index: usize) {
        let Some(part) = tree.get(index).and_then(|node| node.part).and_then(|part| read.parts.get(part)) else {
            return;
        };
        let mut pattern = None;
        let mut above = Some(index);
        // unmetered: each node above once, each charged as it was read
        while let Some(at) = above {
            let Some(node) = tree.get(at) else {
                break;
            };
            if let Some((_, value)) = node.attrs.iter().find(|(name, _)| *name == "stroke-dasharray") { // unmetered: a node's attributes, each charged as it was read
                pattern = Some(value.clone());
                break;
            }
            above = node.parent;
        }
        let own = part.given.iter().find(|given| given.name == "stroke-dasharray"); // unmetered: a part's attributes, each charged as it was read
        let at = own.map_or(part.element.tag.span, |given| given.at);
        let who = match &part.id {
            Some(id) => format!("`{}`, a `{}`", id.text, part.tag),
            None => format!("the `{}` on line {}", part.tag, part.element.span.start.line),
        };
        let (budget, bytes) = super::work_given(self.meter);
        let message = format!(
            "drawing the dashes of {who}, `stroke-dasharray=\"{}\"`, needs more than the {budget} units of work this program's {bytes} bytes give it",
            pattern.unwrap_or_default()
        );
        let fix = Remedy::written_ways(Written::SvgDashesWork, DASHES_WORK.to_owned(), 2);
        self.ran_out_at = Some(Raised::new(file, at, ids::LIMIT_WORK, message, fix));
    }

    /// `title "Streak"` directly under an `svg`: the words a screen reader
    /// says for it, written out.
    fn svg_title(&mut self, component: usize, file: usize, title: &'a syn::Element) -> Option<AttributeDecl> {
        let content = title.content.as_ref()?;
        if !matches!(content.kind, syn::ExprKind::Text(_)) {
            let message = format!("a drawing's `{}` is written out, and this one is worked out as the view runs", words::SVG_TITLE);
            self.refuse(file, content.span, ids::SVG_NOT_WRITTEN_OUT, message, Remedy::here(Written::SvgTitleWords, ids::SVG_TITLE_WORDS));
            return None;
        }
        let value = self.label(component, content);
        Some(AttributeDecl { span: title.span, name: syn::Name { text: words::LABEL.to_owned(), span: title.tag.span }, value, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() })
    }

    /// `node`, written under an `svg` or a `g`, read into `read`: the
    /// index of the part it is, when it is one.
    fn svg_node(&mut self, component: usize, file: usize, node: &'a syn::Node, parent: Option<usize>, read: &mut SvgRead<'a>, named: &mut Named<'a>) -> Option<usize> {
        let element = match node {
            syn::Node::Element(element) => element,
            _ => {
                let (at, word) = node_word(node);
                let message = format!("{} `{word}` inside an `{}` would draw its parts as the view runs, and a drawing is drawn when the file compiles", article(word), words::SVG);
                self.refuse(file, at, ids::SVG_NOT_WRITTEN_OUT, message, Remedy::here(Written::SvgIfInside, ids::SVG_IF_INSIDE));
                return None;
            }
        };
        let written = element.tag.text.as_str();
        // unmetered: a fixed list of words
        let Some(tag) = words::SVG_PARTS.iter().copied().find(|known| *known == written) else {
            if written == words::SVG_TITLE || written == words::SVG_DESC {
                return None;
            }
            self.svg_tag(file, element);
            return None;
        };
        let mut part = ReadPart {
            element,
            tag,
            id: None,
            given: Vec::new(),
            opacity: None,
            trim: None,
            moves: Moves::default(),
            children: Vec::new(),
            parent,
            animation: None,
            animationend: None,
            animationcue: None,
            keyed: Vec::new(),
            joins: Vec::new(),
            exit_joins: Vec::new(),
            fill_box_moved: false,
        };
        let (mut animation_at, mut animationend, mut animationcue, mut scroll_timeline_at, mut drag_timeline_at, mut animation_timeline_at, mut animation_range_at) = (None, None, None, None, None, None, None);
        if let Some(content) = &element.content {
            let message = format!("{} `{tag}` takes no words after its tag: it is drawn by its attributes", capital(article(tag)));
            self.refuse(file, content.span, ids::SVG_ATTRIBUTE, message, ids::SVG_ATTRIBUTE.remedy());
        }
        for style_part in self.meter.each(&element.parts) {
            self.part_refused(file, style_part, tag, false, false);
        }
        let mut seen: Named<'a> = Named::default();
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if seen.insert(name, ()).is_some() {
                let message = format!("`{name}` is given twice on this element");
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            match name {
                words::ID => part.id = self.element_id(file, &attribute.value, named),
                words::PRESS | words::SWIPERIGHT | words::SWIPELEFT => {
                    let message = format!("a part takes no `{name}=`");
                    self.refuse(file, attribute.name.span, ids::SVG_ATTRIBUTE, message, Remedy::here(Written::SvgPartPress, ids::SVG_PART_PRESS));
                }
                words::LABEL => {
                    let message = format!("`{name}` is not an attribute {} `{tag}` takes", article(tag));
                    self.refuse(file, attribute.name.span, ids::SVG_ATTRIBUTE, message, Remedy::here(Written::SvgPartLabel, ids::SVG_PART_LABEL));
                }
                words::CLASS => {
                    let message = format!("a part takes no `{}=`", words::CLASS);
                    self.refuse(file, attribute.name.span, ids::SVG_ATTRIBUTE, message, Remedy::here(Written::SvgPartClass, ids::SVG_PART_CLASS));
                }
                words::ANIMATION => animation_at = Some(attribute),
                words::EXIT_ANIMATION => {
                    let message = format!("`{}=` cannot go on a `{tag}` part of a drawing: a part does not leave on its own", words::EXIT_ANIMATION);
                    self.refuse(file, attribute.value.span, ids::EXIT_ANIMATION_PLACE, message, ids::EXIT_ANIMATION_PLACE.remedy());
                }
                words::ANIMATIONEND => animationend = Some((attribute.name.span, self.press(component, &attribute.value))),
                words::ANIMATIONCUE => animationcue = Some((attribute.name.span, self.press(component, &attribute.value))),
                words::SCROLL_TIMELINE => scroll_timeline_at = Some(attribute),
                words::DRAG_TIMELINE => drag_timeline_at = Some(attribute),
                words::ANIMATION_TIMELINE => animation_timeline_at = Some(attribute),
                words::ANIMATION_RANGE => animation_range_at = Some(attribute),
                "style" => {
                    let message = "`style` holds several properties in one, and a part takes each as an attribute of its own".to_owned();
                    self.refuse(file, attribute.name.span, ids::SVG_ATTRIBUTE, message, Remedy::here(Written::SvgStyleAttribute, ids::SVG_STYLE_ATTRIBUTE));
                }
                _ if takes(tag, name) => self.part_value(component, file, attribute, &mut part),
                _ => self.svg_attribute(file, tag, &attribute.name),
            }
        }
        // Its animation, read as an element's, keying only what a part
        // takes (`svg.part_property`), and what it runs when that ends.
        let id = part.id.as_ref().map(|id| id.text.clone());
        if let Some(attribute) = scroll_timeline_at {
            let _ = self.scroll_timeline(file, tag, attribute, crate::checked::ScrollAxis::Y);
        }
        if let Some(attribute) = drag_timeline_at {
            let _ = self.drag_timeline(file, tag, attribute, super::motion::DragPlace::SvgPart);
        }
        let followed = animation_timeline_at.is_some();
        let timeline = animation_timeline_at.and_then(|attribute| self.animation_timeline(file, attribute, animation_at.is_some()));
        let range = animation_range_at.and_then(|attribute| self.animation_range(file, attribute, followed));
        let follow = match (timeline, animation_range_at.is_some(), range) {
            (Some((span, name)), false, _) => Some(crate::checked::Follow {
                span,
                name,
                source: Span::default(),
                axis: crate::checked::FollowAxis::Y,
                unit: crate::checked::FollowRangeUnit::Fraction,
                range_start: 0.0,
                range_end: 1.0,
                default_range: true,
            }),
            (Some((span, name)), true, Some((unit, range_start, range_end))) => Some(crate::checked::Follow {
                span,
                name,
                source: Span::default(),
                axis: crate::checked::FollowAxis::Y,
                unit,
                range_start,
                range_end,
                default_range: false,
            }),
            _ => None,
        };
        part.animation = animation_at
            .and_then(|attribute| self.animation(file, attribute, tag, id.as_deref(), followed, follow))
            .filter(|animation| self.animation_fits(file, animation, tag, KeyedOn::Part));
        part.animationend = animationend.and_then(|(at, ends)| self.animation_ended(file, at, ends?, animation_at.is_some(), followed, part.animation.as_ref()));
        part.animationcue = animationcue.and_then(|(at, cued)| self.animation_cued(file, at, cued?, animation_at.is_some(), followed, part.animation.as_ref()));
        part.keyed = part.animation.as_ref().map(|animation| self.keyed_properties(animation)).unwrap_or_default();
        let index = read.parts.len();
        read.parts.push(part);
        for child in self.meter.each(&element.children) {
            if tag != words::SVG_GROUP {
                // A tag of its own fix under a shape, as SVG's `animate`
                // under a `circle`, is refused by that fix.
                if let syn::Node::Element(element) = child
                    && tag_fix(&element.tag.text, false).is_some()
                {
                    self.svg_tag(file, element);
                    continue;
                }
                let (at, _) = node_word(child);
                let message = format!("{} `{tag}` holds no parts: an `{}` and a `{}` hold a drawing's parts", capital(article(tag)), words::SVG, words::SVG_GROUP);
                self.refuse(file, at, ids::SVG_TAG, message, ids::SVG_TAG.remedy());
                break;
            }
            if let syn::Node::Element(element) = child
                && element.tag.text == words::SVG_TITLE
            {
                continue;
            }
            if let Some(child) = self.svg_node(component, file, child, Some(index), read, named)
                && let Some(part) = read.parts.get_mut(index)
            {
                part.children.push(child);
            }
        }
        Some(index)
    }

    /// Refuses `element`, written under an `svg` or a `g`, a tag a drawing
    /// does not hold (`svg.tag`), with the fix for that tag, or the nearest
    /// tag it does hold.
    fn svg_tag(&mut self, file: usize, element: &'a syn::Element) {
        let tag = element.tag.text.as_str();
        let message = format!("`{tag}` is not among the tags a drawing holds");
        let component = tag.starts_with(|c: char| c.is_ascii_uppercase());
        if let Some(fix) = tag_fix(tag, component) {
            self.refuse(file, element.tag.span, ids::SVG_TAG, message, fix);
            return;
        }
        let pick = self.pick(tag, |visit| {
            // unmetered: a fixed list of words, each charged by the visit
            for known in words::SVG_PARTS.iter().chain(&[words::SVG_TITLE, words::SVG_DESC]) {
                visit(known, What::Word("a tag a drawing holds"));
            }
        });
        self.not_in_set(file, element.tag.span, element.tag.span, ids::SVG_TAG, message, pick, ids::SVG_TAG.remedy(), |_| None);
    }

    /// Refuses `name`, written on a part of `tag`, an attribute it does not
    /// take (`svg.attribute`): with the one it meant, the geometry its tag
    /// takes when another part's is written, or the nearest it takes.
    fn svg_attribute(&mut self, file: usize, tag: &'static str, name: &'a syn::Name) {
        let attribute = name.text.as_str();
        let said = format!("`{attribute}` is not an attribute {} `{tag}` takes", article(tag));
        if let Some(meant) = meant(tag, attribute) {
            let message = format!("{said}; `{meant}` is");
            let write = Some(Edit { at: name.span, text: meant.to_owned() });
            self.raise(Raised { write, ..Raised::new(file, name.span, ids::SVG_ATTRIBUTE, message, ids::SVG_ATTRIBUTE.remedy()) });
            return;
        }
        let own = words::svg_geometry(tag);
        // unmetered: a fixed list of words
        if words::SVG_GEOMETRY.contains(&attribute) && !own.is_empty() {
            let message = format!("{said}: {} `{tag}` takes {}", article(tag), names_listed(own.iter().copied(), own.len())); // unmetered: the attributes a tag takes, a fixed list
            self.refuse(file, name.span, ids::SVG_ATTRIBUTE, message, ids::SVG_ATTRIBUTE.remedy());
            return;
        }
        let pick = self.pick(attribute, |visit| {
            // unmetered: fixed lists of words, each charged by the visit
            let trim = if tag == words::SVG_GROUP { &[][..] } else { words::SVG_TRIM };
            for known in own.iter().chain(words::SVG_PAINT).chain(words::SVG_PART_OWN).chain(trim).chain(&[words::ID]) {
                visit(known, What::Word("an attribute"));
            }
        });
        let pick = match pick {
            Pick::Many(one, _, _) => Pick::One(one, What::Word("an attribute")),
            pick => pick,
        };
        self.not_in_set(file, name.span, name.span, ids::SVG_ATTRIBUTE, said, pick, ids::SVG_ATTRIBUTE.remedy(), |_| None);
    }

    /// `attribute`, which the part takes, read into `part`: a value
    /// the walk is given, or a move.
    fn part_value(&mut self, component: usize, file: usize, attribute: &'a syn::Attribute, part: &mut ReadPart<'a>) {
        let Some((name, what)) = reads(&attribute.name.text) else {
            return;
        };
        let value = &attribute.value;
        if let Reads::Trim { clamped } = what {
            let Some(text) = self.written_out(component, file, name, value, false) else {
                return;
            };
            match read_trim(name, clamped, &text) {
                Ok(parsed) => {
                    let trim = part.trim.get_or_insert_with(SymbolTrim::default);
                    match name {
                        "trim-start" => trim.start = parsed,
                        "trim-end" => trim.end = parsed,
                        _ => trim.offset = parsed,
                    }
                }
                Err(message) => {
                    let message = message.unwrap_or_else(|| value_message(name, &shown(value), Some(what)));
                    self.refuse(file, value.span, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
                }
            }
            return;
        }
        let moved = match what {
            Reads::Rotate | Reads::Scale | Reads::Translate | Reads::Origin | Reads::Transform => true,
            Reads::Words(_) => name == "transform-box",
            _ => false,
        };
        if !moved {
            if let Some(given) = self.drawn_value(component, file, attribute, false) {
                match given.name {
                    "opacity" => part.opacity = opacity_of(&given.value).map(|faded| (faded, attribute.span, given.written)),
                    _ => part.given.push(given),
                }
            }
            return;
        }
        let Some(text) = self.written_out(component, file, name, value, false) else {
            return;
        };
        if what == Reads::Transform {
            // Its numbers held (`rive_compiler_svg::held_numbers`), once as
            // it is checked here and once in the walk.
            self.meter.charge(2 * text.len());
        }
        if read_move(what, &text, &mut part.moves).is_none() {
            let message = value_message(name, &shown(value), Some(what));
            self.refuse(file, value.span, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
        }
    }

    /// Whether `text`, written in quotes as the value of `name` on the
    /// `svg` itself when `root` and on a part otherwise, is read with
    /// nothing refused there: a token of the theme where a color goes is
    /// that token. The reading [`Self::reads_back`] gives an edit that
    /// quotes a part's value.
    pub(super) fn part_reads(&mut self, file: usize, at: Span, name: &str, text: &str, root: bool) -> bool {
        if name == words::PRESERVE_ASPECT_RATIO {
            return fit(text).is_some();
        }
        let Some((name, what)) = reads(name) else {
            return false;
        };
        let Ok(text) = self.painted(file, name, text) else {
            return false;
        };
        match what {
            Reads::Rotate | Reads::Scale | Reads::Translate | Reads::Origin | Reads::Transform => read_move(what, &text, &mut Moves::default()).is_some(),
            Reads::Words(_) if name == "transform-box" => read_move(what, &text, &mut Moves::default()).is_some(),
            Reads::Trim { clamped } => read_trim(name, clamped, &text).is_ok(),
            // Read as the checker reads it, then as the walk does: the walk
            // reads what it is given by `written_value_reads`, so the edit
            // offered is one the drawing draws.
            _ => rive_compiler_svg::written_value_reads(name, &text, root) && self.drawn_text(file, name, what, text, at, String::new()).is_some(),
        }
    }

    /// `attribute`, a value of a part of `tag` or of an `svg`'s drawing,
    /// as the walk is given it: written out, and of what it reads. `root`
    /// when it is the `svg`'s own.
    fn drawn_value(&mut self, component: usize, file: usize, attribute: &'a syn::Attribute, root: bool) -> Option<Given> {
        let (name, what) = reads(&attribute.name.text)?;
        let value = &attribute.value;
        let written = shown(value);
        let text = match (&value.kind, what) {
            // Path data and points are written in quotes, as SVG writes
            // them.
            (syn::ExprKind::Text(text), Reads::PathData | Reads::Points) => text.clone(),
            (_, Reads::PathData) => {
                let message = format!("this `d` starts with `{written}`, and path data starts with `M` or `m`");
                self.refuse(file, value.span, ids::SVG_PATH_DATA, message, ids::SVG_PATH_DATA.remedy());
                return None;
            }
            _ => self.written_out(component, file, name, value, root)?,
        };
        self.drawn_text(file, name, what, text, value.span, written)
    }

    /// `text`, the value of `name`, which reads `what`, written out at
    /// `at` as `written`, as the walk is given it; refused there when it
    /// is not what `name` reads.
    fn drawn_text(&mut self, file: usize, name: &'static str, what: Reads, text: String, at: Span, written: String) -> Option<Given> {
        if matches!(what, Reads::PathData | Reads::Points) {
            // The pass that holds its numbers past what the scene stores
            // (`rive_compiler_svg::held_numbers`), once as it is checked
            // here and once in the walk: a unit for each byte each time.
            self.meter.charge(2 * text.len());
        }
        let refused = match what {
            Reads::PathData => return self.path_data(file, at, text).map(|value| Given { name, value, at, written }),
            Reads::Points => {
                // Read by the walk's one number reader, numbers run
                // together included.
                match rive_compiler_svg::listed_numbers(&text) {
                    Some(count) if count % 2 == 0 => None,
                    Some(count) => Some(format!("`points` is pairs of numbers, and this one has {count} numbers")),
                    None => Some(value_message(name, &written, Some(what))),
                }
            }
            Reads::Length { at_least_zero } => match move_length(text.trim()) {
                Some(Length::Points(points) | Length::Percent(points)) if at_least_zero && points < 0.0 => {
                    Some(format!("`{name}` is `{}`, and a part's `{name}` is 0 or more", text.trim()))
                }
                Some(_) => None,
                None => Some(value_message(name, &written, Some(what))),
            },
            Reads::Opacity => {
                let opacity = text.trim().strip_suffix('%').map_or_else(|| number(text.trim()), |percent| number(percent).map(|percent| percent / 100.0));
                match opacity {
                    // An opacity past 0 or 1 is held there, as CSS holds it.
                    Some(opacity) => return Some(Given { name, value: spelled(opacity.clamp(0.0, 1.0)), at, written }),
                    None => Some(value_message(name, &written, Some(what))),
                }
            }
            Reads::Words(known) => (!known.contains(&text.trim())).then(|| value_message(name, &written, Some(what))),
            _ => None,
        };
        if let Some(message) = refused {
            self.refuse(file, at, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
            return None;
        }
        Some(Given { name, value: text, at, written })
    }

    /// `d`, written at `value`, when SVG reads it to its end; refused at
    /// the place it stops reading (`svg.path_data`) otherwise.
    pub(super) fn path_data(&mut self, file: usize, value: Span, d: String) -> Option<String> {
        self.meter.charge(d.len());
        let Some(at) = path_data_error(&d) else {
            return Some(d);
        };
        let chars: Vec<char> = d.chars().collect(); // unmetered: the path data, charged above
        let first = chars.iter().position(|c| !c.is_whitespace()).unwrap_or(0); // unmetered: the path data, charged above
        // The place inside the quotes, on the line the value starts on.
        let inside = |from: usize, length: usize| {
            let column = value.start.column.saturating_add(1).saturating_add(u32::try_from(from).unwrap_or(u32::MAX));
            along(Pos::new(value.start.line, column), u32::try_from(length).unwrap_or(u32::MAX).max(1))
        };
        let word = |from: usize| chars.get(from..).unwrap_or_default().iter().take_while(|c| !c.is_whitespace() && **c != ',').collect::<String>(); // unmetered: the path data, charged above
        let (span, message) = if at >= chars.len() {
            let letter = chars.iter().rev().find(|c| c.is_ascii_alphabetic()).map_or_else(String::new, char::to_string); // unmetered: the path data, charged above
            (value, format!("this `d` ends after `{letter}` without its numbers"))
        } else if at <= first && !matches!(chars.get(first), Some('M' | 'm')) {
            let found = word(first);
            (inside(first, found.chars().count()), format!("this `d` starts with `{found}`, and path data starts with `M` or `m`")) // unmetered: the path data, charged above
        } else {
            let found = word(at);
            let before = chars.get(..at).unwrap_or_default().iter().collect::<String>(); // unmetered: the path data, charged above
            let before = before.trim_end();
            let tail = before.char_indices().rev().nth(11).map_or(before, |(index, _)| &before[index..]);
            (inside(at, found.chars().count()), format!("this `d` reads up to `{tail}`, and `{found}` is not a command SVG reads there")) // unmetered: the path data, charged above
        };
        self.refuse(file, span, ids::SVG_PATH_DATA, message, ids::SVG_PATH_DATA.remedy());
        None
    }

    /// `value`, given to `name` of a drawing, as SVG writes it, when it is
    /// written out; refused where it is written otherwise. `root` when it
    /// is the `svg`'s own.
    fn written_out(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr, root: bool) -> Option<String> {
        self.written_out_in(Site::Component(component), file, name, value, root)
    }

    /// [`Self::written_out`], for a value read in `site`: a part's, in its
    /// component, or a frame's that keys a part, in its file.
    pub(super) fn written_out_in(&mut self, site: Site, file: usize, name: &str, value: &'a syn::Expr, root: bool) -> Option<String> {
        match self.svg_written(site, name, value) {
            Ok(text) => {
                self.meter.charge(text.len());
                Some(text)
            }
            Err(Bad::Bare(word)) => {
                self.part_unquoted(file, name, &word, value, root);
                None
            }
            Err(Bad::Runs) => {
                let message = format!("`{name}` is given a value worked out as the view runs, and a drawing is drawn when the file compiles");
                self.refuse(file, value.span, ids::SVG_NOT_WRITTEN_OUT, message, ids::SVG_NOT_WRITTEN_OUT.remedy());
                None
            }
            Err(Bad::Tones(token)) => {
                let message = format!("`{token}` is one color in light and another in dark, and a part's paint is one color");
                let fix = format!(
                    "Write `{name}=\"currentColor\"` on the part and give the `{svg}` `color=\"{token}\"`. For a drawing in two such colors, draw each color's parts in an `{svg}` of its own, the two in a `stack`, each `{svg}` with its own `color`.",
                    svg = words::SVG
                );
                self.refuse(file, value.span, ids::SVG_NOT_WRITTEN_OUT, message, Remedy::written(Written::SvgTwoTones, fix));
                None
            }
            Err(Bad::Rem) => {
                let message = format!("`{}` follows the person's text size or the screen, and a part's `{name}` is a number of the `viewBox`'s units", shown(value));
                self.refuse(file, value.span, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
                None
            }
            Err(Bad::Not) => {
                let what = reads(name).map(|(_, what)| what);
                self.refuse(file, value.span, ids::SVG_VALUE, value_message(name, &shown(value), what), ids::SVG_VALUE.remedy());
                None
            }
        }
    }

    /// A bare word, `word`, given to `name` at `value`, which a part takes
    /// in quotes: refused as unquoted (`value.unquoted`), with the edit
    /// that quotes it, when it is a value `name` takes, as a token of the
    /// theme is where a color goes, and as what `name` does not take
    /// (`svg.value`) otherwise. `root` when it is the `svg`'s own.
    fn part_unquoted(&mut self, file: usize, name: &str, word: &str, value: &syn::Expr, root: bool) {
        let token = reads(name).is_some_and(|(_, what)| what == Reads::Color) && self.visible_token(file, word).is_some();
        if token || self.reads_back(file, value.span, Reading::Part { name, text: word, root }) {
            self.unquoted(file, name, value.span, Reading::Part { name, text: word, root });
            return;
        }
        if name == words::VIEW_BOX {
            self.view_box_refused(file, value);
            return;
        }
        let what = reads(name).map(|(_, what)| what);
        self.refuse(file, value.span, ids::SVG_VALUE, value_message(name, &shown(value), what), ids::SVG_VALUE.remedy());
    }

    /// Refuses the `viewBox` written at `value`, which is not four numbers
    /// (`svg.view_box`).
    fn view_box_refused(&mut self, file: usize, value: &syn::Expr) {
        let message = format!("`{}` is not four numbers: a `viewBox` is its left, top, width and height, as `viewBox=\"0 0 24 24\"`", shown(value));
        self.refuse(file, value.span, ids::SVG_VIEW_BOX, message, ids::SVG_VIEW_BOX.remedy());
    }

    /// `text`, written in quotes as the value of `name`, as SVG writes it:
    /// where a color goes, a token of the theme is its color, and wins
    /// over a CSS color of the same name.
    fn painted(&self, file: usize, name: &str, text: &str) -> Result<String, Bad> {
        if reads(name).is_some_and(|(_, what)| what == Reads::Color)
            && let Some((_, token)) = self.visible_token(file, text)
        {
            let token = token.syntax;
            return match &token.dark {
                Some(dark) if dark.text != token.light.text => Err(Bad::Tones(text.to_owned())),
                _ => Ok(token.light.text.clone()),
            };
        }
        Ok(text.to_owned())
    }

    /// `value`, given to `name`, as SVG writes it: a number and `#` and
    /// hex written bare, and quoted text, where a token of the theme is
    /// its color when it is one color in light and in dark. A word, `none`
    /// too, a percent, and `rgb()` or `hsl()` of numbers, written bare, is
    /// written in quotes ([`Bad::Bare`]).
    fn svg_written(&mut self, site: Site, name: &str, value: &'a syn::Expr) -> Result<String, Bad> {
        Ok(match &value.kind {
            syn::ExprKind::Number(number) => spelled(*number),
            syn::ExprKind::Percent(percent) => return Err(Bad::Bare(format!("{}%", spelled(*percent)))),
            syn::ExprKind::Negative(inner) => match inner.kind {
                syn::ExprKind::Number(number) => spelled(-number),
                syn::ExprKind::Percent(percent) => return Err(Bad::Bare(format!("{}%", spelled(-percent)))),
                _ => return Err(Bad::Not),
            },
            syn::ExprKind::Text(text) => return self.painted(self.site_file(site), name, text),
            syn::ExprKind::Color(color) => color.clone(),
            syn::ExprKind::None => return Err(Bad::Bare(words::NONE.to_owned())),
            syn::ExprKind::Rem(_) => return Err(Bad::Rem),
            syn::ExprKind::Name(word) => {
                let cx = self.cx(site);
                if matches!(self.find(&cx, word, Space::Value), Found::Local(_) | Found::Member(_)) {
                    return Err(Bad::Runs);
                }
                return Err(Bad::Bare(word.clone()));
            }
            syn::ExprKind::Call { name, arguments } if matches!(name.text.as_str(), "rgb" | "rgba" | "hsl" | "hsla") => {
                let mut written = Vec::new();
                for argument in self.meter.each(arguments) {
                    if argument.name.is_some() || argument.spread.is_some() {
                        return Err(Bad::Runs);
                    }
                    // A signed number or percent is written out too, as a
                    // hue of `-30` is.
                    let (sign, kind) = match &argument.value.kind {
                        syn::ExprKind::Negative(inner) => (-1.0, &inner.kind),
                        kind => (1.0, kind),
                    };
                    match kind {
                        syn::ExprKind::Number(number) => written.push(spelled(sign * number)),
                        syn::ExprKind::Percent(percent) => written.push(format!("{}%", spelled(sign * percent))),
                        _ => return Err(Bad::Runs),
                    }
                }
                return Err(Bad::Bare(format!("{}({})", name.text, written.join(", ")))); // unmetered: the arguments, each charged as it was read
            }
            syn::ExprKind::Boolean(_) | syn::ExprKind::Duration { .. } | syn::ExprKind::Time { .. } | syn::ExprKind::TimeOfDay { .. } => return Err(Bad::Not),
            _ => return Err(Bad::Runs),
        })
    }

    /// An `svg`'s `viewBox` as written at `value`: four numbers, its width
    /// and height above 0; refused where it is written otherwise.
    fn view_box(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<(f64, f64, f64, f64)> {
        let text = self.written_out(component, file, words::VIEW_BOX, value, true)?;
        let numbers = listed(&text).map(number).collect::<Option<Vec<_>>>();
        let Some(&[x, y, width, height]) = numbers.as_deref() else {
            self.view_box_refused(file, value);
            return None;
        };
        for (side, length) in [("width", width), ("height", height)] { // unmetered: two sides
            if length <= 0.0 {
                let message = format!("this `viewBox`'s {side} is `{}`, and a drawing's width and height are above 0", spelled(length));
                self.refuse(file, value.span, ids::SVG_VIEW_BOX, message, ids::SVG_VIEW_BOX.remedy());
                return None;
            }
        }
        Some((x, y, width, height))
    }

    /// An `svg`'s `preserveAspectRatio` as written at `value`.
    fn aspect(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<SvgFit> {
        let text = self.written_out(component, file, words::PRESERVE_ASPECT_RATIO, value, true)?;
        let read = fit(&text);
        if read.is_none() {
            let message = format!(
                "`{}` is not a `{}`: it is `none`, or one of `xMinYMin` to `xMaxYMax` with `meet` or `slice` after it",
                shown(value),
                words::PRESERVE_ASPECT_RATIO
            );
            self.refuse(file, value.span, ids::SVG_VALUE, message, ids::SVG_VALUE.remedy());
        }
        read
    }
}

/// Whether SVG reads `text` as a transform list.
fn syn_transform(text: &str) -> bool {
    rive_compiler_svg::transform_reads(text)
}

/// `Article` with its first letter upper case.
fn capital(article: &str) -> String {
    let mut chars = article.chars(); // unmetered: a word's first character
    chars.next().map_or_else(String::new, |first| first.to_ascii_uppercase().to_string() + chars.as_str())
}

/// The fix for a drawing whose dashes spent the program's work.
const DASHES_WORK: &str = "Make the dashes and gaps longer, so the stroke has fewer of them, or leave `stroke-dasharray` out and draw the stroke whole.";

/// The fix for a part scaled more one way than the other, with a stroke.
const STRETCHED_STROKE: &str =
    "Scale both ways alike, or write the stretch into the shape's own numbers (`rx` and `ry`, `points`, `d`) and drop the uneven scale.";

/// Why the walk does not draw a part, for a refusal with no attribute of
/// the part to point at: the walk's own reason, in the program's words.
fn walk_reason(what: SvgUnsupported) -> String {
    match what {
        SvgUnsupported::Element => "its tag is not one a drawing reads".to_owned(),
        SvgUnsupported::Attribute => "an attribute of it is not one a drawing reads".to_owned(),
        SvgUnsupported::Length => "a length of it is not a number or a percent".to_owned(),
        SvgUnsupported::Opacity | SvgUnsupported::GroupOpacity | SvgUnsupported::OpacityWithFillAndStroke => {
            "its opacity is not a number from 0 to 1".to_owned()
        }
        SvgUnsupported::PaintRule => "its `fill-rule` is not `nonzero` or `evenodd`".to_owned(),
        SvgUnsupported::Points => "its `points` are not pairs of numbers".to_owned(),
        SvgUnsupported::PositionedRoot | SvgUnsupported::MissingViewport | SvgUnsupported::ViewBox | SvgUnsupported::EmptyBox => {
            "the drawing's `viewBox` and size do not place it".to_owned()
        }
        SvgUnsupported::TooLarge | SvgUnsupported::Complexity | SvgUnsupported::PathComplexity => "it holds more than a drawing draws".to_owned(),
        SvgUnsupported::AspectRatio => "its `preserveAspectRatio` is not one SVG reads".to_owned(),
        SvgUnsupported::Hidden => "it is hidden".to_owned(),
        SvgUnsupported::EmptyArtwork => "it draws nothing".to_owned(),
        SvgUnsupported::EmptyShape => "its outline is not one shape".to_owned(),
        SvgUnsupported::NonfiniteCoordinates => "its numbers are too large to draw".to_owned(),
        SvgUnsupported::PathData => "its `d` is not path data SVG reads".to_owned(),
        SvgUnsupported::Transform => "its `transform` is not one SVG reads".to_owned(),
        SvgUnsupported::Paint(name) => format!("its `{name}` is not a color"),
        SvgUnsupported::Effect(name) => format!("a drawing does not read `{name}`"),
        SvgUnsupported::DashArray => "its `stroke-dasharray` is not lengths of dash and gap".to_owned(),
        SvgUnsupported::NonuniformStroke => "it is scaled more one way than the other, which stretches its stroke".to_owned(),
    }
}

/// What `svg.value` says of `written`, given to `name`, which reads
/// `what`.
pub(super) fn value_message(name: &str, written: &str, what: Option<Reads>) -> String {
    let what = what.or_else(|| reads(name).map(|(_, what)| what));
    match what {
        Some(Reads::Length { .. }) => format!("`{written}` is not a length: a part's `{name}` is a number of the `viewBox`'s units, as `{name}=10`"),
        Some(Reads::Color) => format!(
            "`{written}` is not a color: a part is painted with a token of the theme, `#` and hex, a CSS color name, `rgb()`, `hsl()`, `currentColor` or `none`"
        ),
        Some(Reads::Opacity) => format!("`{written}` is not an opacity: an opacity is a number from 0 to 1, or a percent"),
        Some(Reads::Words(known)) => {
            let list = known.iter().map(|word| format!("`{word}`")).collect::<Vec<_>>(); // unmetered: a fixed list of words
            let list = match list.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")), // unmetered: a fixed list of words
                _ => list.join(""), // unmetered: a fixed list of words
            };
            format!("`{written}` is not a `{name}`: it is {list}")
        }
        Some(Reads::Points) => format!("`{written}` is not a list of points: `points` is pairs of numbers"),
        Some(Reads::Transform) => format!(
            "`{written}` is not a transform SVG reads: `matrix`, `translate`, `scale`, `rotate`, `skewX` and `skewY`, each with its numbers in parentheses"
        ),
        Some(Reads::Rotate | Reads::Scale | Reads::Translate) => format!(
            "`{written}` is not a `{name}`: `rotate` is an angle such as `-30` or `\"-30deg\"`; `scale` one or two numbers; `translate` one or two lengths"
        ),
        Some(Reads::Origin) => format!("`{written}` is not a `transform-origin`: one or two lengths, percents or keywords, as `\"12 4\"` or `\"center\"`"),
        Some(Reads::DashArray) => format!("`{written}` is not a `stroke-dasharray`: lengths of dash and gap, as `\"4 2\"`, each 0 or more"),
        Some(Reads::PathData) => format!("`{written}` is not path data SVG reads"),
        Some(Reads::Trim { clamped: true }) => format!("`{written}` is not a `{name}`: a trim fraction is a number from 0 to 1, or a percent from 0% to 100%"),
        Some(Reads::Trim { clamped: false }) => format!("`{written}` is not a `{name}`: a trim offset is a number or a percent"),
        None => format!("`{written}` is not a value `{name}` takes"),
    }
}

/// Works out the move of each part from `at` down, its children's first,
/// as the `transform` the walk is given: in `composed`, by part. A part
/// moves about its origin, in its reference box: the `viewBox`'s size from
/// 0, 0, `view`, or with `transform-box="fill-box"` the box its own shapes
/// fill, `view_box` giving the numbers they are walked in.
fn compose(parts: &[ReadPart<'_>], at: usize, view: (f64, f64), view_box: (f64, f64, f64, f64), composed: &mut [Composed]) {
    let Some(part) = parts.get(at) else {
        return;
    };
    // unmetered: each part once
    for &child in &part.children {
        compose(parts, child, view, view_box, composed);
    }
    let moves = &part.moves;
    // A part its animation moves turns about its origin even when it
    // writes no move of its own.
    if !moves.any() && !part.moved() {
        return;
    }
    let (left, top, width, height) = if moves.fill_box { filled(parts, at, view_box, composed) } else { (0.0, 0.0, view.0, view.1) };
    let (origin_x, origin_y) = moves.origin.map_or((left, top), |(x, y)| (x.along(left, width), y.along(top, height)));
    let translate = moves.translate.map_or((0.0, 0.0), |(x, y)| (x.along(0.0, width), y.along(0.0, height)));
    let css = moves.any().then(|| {
        let mut transform = format!("translate({origin_x} {origin_y})");
        if moves.translate.is_some() {
            transform.push_str(&format!(" translate({} {})", translate.0, translate.1));
        }
        if let Some(degrees) = moves.rotate {
            transform.push_str(&format!(" rotate({degrees})"));
        }
        if let Some((x, y)) = moves.scale {
            transform.push_str(&format!(" scale({x} {y})"));
        }
        if let Some(written) = &moves.transform {
            transform.push(' ');
            transform.push_str(written);
        }
        transform.push_str(&format!(" translate({} {})", -origin_x, -origin_y));
        transform
    });
    let own = match &moves.transform {
        Some(written) => format!("{written} translate({} {})", -origin_x, -origin_y),
        None => format!("translate({} {})", -origin_x, -origin_y),
    };
    if let Some(slot) = composed.get_mut(at) {
        *slot = Composed {
            css,
            own,
            origin: (origin_x, origin_y),
            reference: (width, height),
            translate,
            rotate: moves.rotate.unwrap_or(0.0),
            scale: moves.scale.unwrap_or((1.0, 1.0)),
        };
    }
}

/// `parts`, a drawing's parts with its tops at `roots`, with the `path` at
/// `at` drawing `d` in place of its own, and each part's move composed for
/// them as [`Checker::svg_drawn`] composes the parts as written: one copy
/// of the parts, charged to `meter`.
fn with_d<'a>(parts: &[ReadPart<'a>], roots: &[usize], view_box: (f64, f64, f64, f64), (at, d): (usize, &str), meter: &Meter) -> (Vec<ReadPart<'a>>, Vec<Composed>) {
    with_ds(parts, roots, view_box, &[(at, d)], meter)
}

/// [`with_d`] with several `(at, d)` overrides applied together.
fn with_ds<'a>(parts: &[ReadPart<'a>], roots: &[usize], view_box: (f64, f64, f64, f64), overrides: &[(usize, &str)], meter: &Meter) -> (Vec<ReadPart<'a>>, Vec<Composed>) {
    meter.charge(parts.len());
    let mut parts = parts.to_vec(); // unmetered: charged above
    for &(at, d) in meter.each(overrides) {
        // unmetered: a part's attributes, charged as they were read
        if let Some(given) = parts.get_mut(at).and_then(|part| part.given.iter_mut().find(|given| given.name == words::PATH_DATA)) {
            given.value = d.to_owned();
        }
    }
    let (_, _, width, height) = view_box;
    let mut composed = vec![Composed::default(); parts.len()]; // unmetered: charged above
    // unmetered: the parts at the top, charged as they were read
    for &root in roots {
        compose(&parts, root, (width, height), view_box, &mut composed);
    }
    (parts, composed)
}

/// Whether two `(x, y)` coordinates are equal.
fn same_xy(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 == b.0 && a.1 == b.1
}

/// Whether `part` has a non-identity linear transform (`rotate`, `scale`, or
/// `transform` with non-identity linear part, or keyed `rotate`/`scale`) whose
/// effect depends on `part`'s `transform-origin`.
fn has_effective_turn(part: &ReadPart<'_>) -> bool {
    let eps = 1e-9;
    let rotated = part.moves.rotate.is_some_and(|deg| (deg % 360.0).abs() > eps);
    let scaled = part.moves.scale.is_some_and(|(sx, sy)| (sx - 1.0).abs() > eps || (sy - 1.0).abs() > eps);
    let transformed = part.moves.transform.as_deref().is_some_and(|written| {
        let [a, b, c, d, _, _] = matrix_of(written);
        (a - 1.0).abs() > eps || b.abs() > eps || c.abs() > eps || (d - 1.0).abs() > eps
    });
    rotated
        || scaled
        || transformed
        || part.keyed.iter().any(|property| matches!(property.as_str(), "rotate" | "scale")) // unmetered: few properties on a part
}

/// Whether `part` uses `transform-box="fill-box"` with a move whose effective
/// transform depends on its bounding box (non-identity turn/scale/matrix or
/// non-zero percentage `translate`).
fn has_box_dependent_move(part: &ReadPart<'_>) -> bool {
    if !part.moves.fill_box {
        return false;
    }
    let percent_translate = part.moves.translate.is_some_and(|(tx, ty)| {
        matches!(tx, Length::Percent(p) if p != 0.0) || matches!(ty, Length::Percent(p) if p != 0.0)
    });
    has_effective_turn(part) || percent_translate
}

/// The highest part at or above `at` (stopping before any moved ancestor)
/// whose `fill-box` reference box actually contributes to an effective move on
/// `at` or an unmoved ancestor above it: only a keyed `d` beneath this part
/// can affect `at`'s `above`, `origin`, or `translate`.
fn top_fill_box_ancestor(parts: &[ReadPart<'_>], at: usize, meter: &Meter) -> Option<usize> {
    let mut top = parts.get(at).filter(|part| has_box_dependent_move(part)).map(|_| at);
    let mut cur = at;
    while let Some(parent) = parts.get(cur).and_then(|part| part.parent) {
        meter.charge(1);
        let Some(p) = parts.get(parent) else { break };
        if p.moved() {
            break;
        }
        if p.moves.any() && has_box_dependent_move(p) {
            top = Some(parent);
        }
        cur = parent;
    }
    top
}

/// Whether `descendant` is `ancestor` or a part beneath it in `parts`.
fn is_under(parts: &[ReadPart<'_>], ancestor: usize, descendant: usize, meter: &Meter) -> bool {
    let mut at = Some(descendant);
    while let Some(index) = at {
        meter.charge(1);
        if index == ancestor {
            return true;
        }
        at = parts.get(index).and_then(|part| part.parent);
    }
    false
}

/// A part's move as CSS composes it ([`compose`]).
#[derive(Clone, Default)]
struct Composed {
    /// The whole of it, as the walk is given it when it rests in the
    /// part's points: `translate(o) translate rotate scale transform
    /// translate(-o)`; none when the part writes no move.
    css: Option<String>,
    /// What stays in a moved part's points: its `transform`, then the
    /// move back from its origin.
    own: String,
    /// Its `transform-origin`, worked out in its reference box, and that
    /// box's width and height.
    origin: (f64, f64),
    reference: (f64, f64),
    /// What it writes, each CSS's initial value when it writes none, its
    /// `translate` worked out in points.
    translate: (f64, f64),
    rotate: f64,
    scale: (f64, f64),
}

/// A part as a walk drew it: its shape, whether a node above it gives it a
/// `fill-opacity` or `stroke-opacity` ([`faded_above`]), and its `stroke`
/// and `stroke-width` as each computes, drawn or not, as the walk resolves
/// them ([`rive_compiler_svg::ComputedStroke`]).
#[derive(Clone)]
struct Walked {
    shape: Option<SymbolShape>,
    faded_above: bool,
    computed: ComputedStroke,
}

/// What each part is made of once every walk is done, by the part.
struct Assembled {
    drawn: Vec<Option<Walked>>,
    moved: Vec<Option<SvgMoved>>,
    frames: Vec<[f64; 6]>,
    keyed: Vec<Vec<KeyedPaint>>,
    shaped: Vec<Option<KeyedShape>>,
}

/// The matrix that moves nothing, as SVG's `a b c d e f`.
const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `matrices` multiplied in order, the first outermost.
fn product(matrices: &[[f64; 6]]) -> [f64; 6] {
    let mut whole = IDENTITY;
    // unmetered: a fixed few
    for &[a, b, c, d, e, f] in matrices {
        let [wa, wb, wc, wd, we, wf] = whole;
        whole = [wa * a + wc * b, wb * a + wd * b, wa * c + wc * d, wb * c + wd * d, wa * e + wc * f + we, wb * e + wd * f + wf];
    }
    whole
}

fn translation(x: f64, y: f64) -> [f64; 6] {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

/// A turn of `radians`, clockwise on the screen, as SVG's `rotate` and the
/// engine's rotation turn.
fn turn(radians: f64) -> [f64; 6] {
    let (sin, cos) = radians.sin_cos();
    [cos, sin, -sin, cos, 0.0, 0.0]
}

fn scaling(x: f64, y: f64) -> [f64; 6] {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}

/// A transform list as SVG reads it, as a matrix: the identity for one
/// the walk refuses, which it refuses before any of this is read.
fn matrix_of(written: &str) -> [f64; 6] {
    rive_compiler_svg::SvgTransform::parse(written).map_or(IDENTITY, |m| [m.a, m.b, m.c, m.d, m.e, m.f])
}

/// Whether `property` (`stroke-dasharray` or `stroke-dashoffset`) set on
/// `from` (`None` for the `svg`, `Some(idx)` for a part) inherits to `at`
/// without being overridden by `at` or any part strictly between `from` and
/// `at`.
fn inherits_dash(parts: &[ReadPart<'_>], from: Option<usize>, at: usize, property: &str, meter: &Meter) -> bool {
    let mut cursor = Some(at);
    while let Some(index) = cursor {
        meter.charge(1);
        if Some(index) == from {
            return true;
        }
        let Some(part) = parts.get(index) else { return false };
        if part.given.iter().any(|given| given.name == property) { // unmetered: a part's attributes, charged as they were read
            return false;
        }
        cursor = part.parent;
    }
    from.is_none()
}

/// The product of the moves above the moved part at `at`, from the
/// nearest moved part above it, whose own `transform` and move back from
/// its origin come first, or the drawing's top, down to its parent.
fn moves_above(parts: &[ReadPart<'_>], composed: &[Composed], at: usize, meter: &Meter) -> [f64; 6] {
    moves_above_resting_parent(parts, composed, composed, at, meter)
}

/// Like [`moves_above`], using `resting` for the nearest moved ancestor's
/// `own` (whose inverse-origin wrapper node already accounts for any change
/// to its origin) and `current` for static ancestors between it and `at`.
fn moves_above_resting_parent(parts: &[ReadPart<'_>], resting: &[Composed], current: &[Composed], at: usize, meter: &Meter) -> [f64; 6] {
    let mut above = Vec::new();
    let mut up = parts.get(at).and_then(|part| part.parent);
    while let Some(index) = up {
        meter.charge(1);
        let Some(part) = parts.get(index) else { break };
        if part.moved() {
            if let Some(composed) = resting.get(index) {
                above.push(matrix_of(&composed.own));
            }
            break;
        }
        if let Some(composed) = current.get(index) {
            above.push(composed.css.as_deref().map_or(IDENTITY, matrix_of));
        }
        up = part.parent;
    }
    above.reverse();
    product(&above)
}

/// `matrix` as the engine's plain nodes, each a move, a turn and a scale:
/// none when it moves alone, its move then given back to add to the
/// node beneath; else its move, a turn, an uneven scale and a second turn,
/// `T · R1 · S · R2`, the singular values of its linear part, which holds
/// every matrix, a skew and a mirror among them, with no inverse taken.
fn decomposed(matrix: [f64; 6]) -> (Vec<NodeMove>, (f64, f64)) {
    let [a, b, c, d, e, f] = matrix;
    if a == 1.0 && b == 0.0 && c == 0.0 && d == 1.0 {
        return (Vec::new(), (e, f));
    }
    let (mean, half) = ((a + d) / 2.0, (a - d) / 2.0);
    let (shear, spin) = ((b + c) / 2.0, (b - c) / 2.0);
    let (q, r) = (mean.hypot(spin), half.hypot(shear));
    let (scale_x, scale_y) = (q + r, q - r);
    let (first, second) = (shear.atan2(half), spin.atan2(mean));
    let (after, before) = ((second + first) / 2.0, (second - first) / 2.0);
    if r == 0.0 || before == 0.0 {
        // One turn: an even scale turns with it, so the two turns add.
        let rotation = if r == 0.0 { after + before } else { after };
        return (vec![NodeMove { x: e, y: f, rotation, scale_x, scale_y }], (0.0, 0.0));
    }
    (vec![NodeMove { x: e, y: f, rotation: after, scale_x, scale_y }, NodeMove { x: 0.0, y: 0.0, rotation: before, scale_x: 1.0, scale_y: 1.0 }], (0.0, 0.0))
}

/// The box the shapes of part `at` fill, in the numbers its own move is
/// worked in: its parts' moves worked in already, its own left out. Its
/// shapes are measured unpainted, as a part is kept whatever its paint
/// ([`At::retains_unpainted`]), so no stroke or dash is drawn to measure.
fn filled(parts: &[ReadPart<'_>], at: usize, view_box: (f64, f64, f64, f64), composed: &[Composed]) -> (f64, f64, f64, f64) {
    let mut root = drawn_in(view_box);
    root.extend([("fill", "none".to_owned()), ("stroke", "none".to_owned())]); // unmetered: two attributes
    let tree = Shaped { parts, composed, set: &[], uncut: false }.tree(root, Top::Measured(at));
    // Measured unpainted, so no dash is read or drawn: no work beyond
    // what is written.
    let options = WalkOptions { capped: false, keeps_empty: true, work: 0, dashes_uncut: false };
    let Ok(artwork) = walk_editable_svg_with(At { tree: &tree, index: 0 }, READ_IN, false, None, options) else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let mut extent: Option<(f64, f64, f64, f64)> = None;
    fn of<N>(layer: &SvgLayer<N>, extent: &mut Option<(f64, f64, f64, f64)>) {
        if let Some(shape) = &layer.shape {
            reach(&shape.contours, extent);
        }
        // unmetered: each layer once
        for child in &layer.children {
            of(child, extent);
        }
    }
    // unmetered: each layer once
    for layer in &artwork.layers {
        of(layer, &mut extent);
    }
    extent.map_or((0.0, 0.0, 0.0, 0.0), |(left, top, right, bottom)| (left, top, right - left, bottom - top))
}

/// The root the walk reads a drawing of `view_box` in: its own numbers,
/// from 0, 0, one to a unit. The walk leaves them as written, and the
/// drawing's node places the `viewBox`'s origin and scale
/// (`emit::scene::svg_records`), so a part's numbers are the drawing's.
fn drawn_in(view_box: (f64, f64, f64, f64)) -> Vec<(&'static str, String)> {
    let (_, _, width, height) = view_box;
    vec![("viewBox", format!("0 0 {width} {height}")), ("width", format!("{width}")), ("height", format!("{height}"))]
}

/// Grows `extent`, left, top, right and bottom, to hold `contours`, each
/// curve by where it turns.
fn reach(contours: &[VectorContour], extent: &mut Option<(f64, f64, f64, f64)>) {
    let mut hold = |x: f64, y: f64| {
        let (left, top, right, bottom) = extent.get_or_insert((x, y, x, y));
        *left = left.min(x);
        *top = top.min(y);
        *right = right.max(x);
        *bottom = bottom.max(y);
    };
    // unmetered: each vertex once
    for contour in contours {
        let vertices = &contour.vertices;
        for (index, from) in vertices.iter().enumerate() { // unmetered: each vertex the walk drew, from path data charged as it was read
            hold(from.x, from.y);
            let to = match vertices.get(index + 1) {
                Some(to) => to,
                None if contour.closed => match vertices.first() {
                    Some(to) => to,
                    None => continue,
                },
                None => continue,
            };
            let start = (from.x, from.y);
            let out = (from.x + from.out_distance * from.out_rotation.cos(), from.y + from.out_distance * from.out_rotation.sin());
            let inward = (to.x + to.in_distance * to.in_rotation.cos(), to.y + to.in_distance * to.in_rotation.sin());
            let end = (to.x, to.y);
            let at = |t: f64| {
                let u = 1.0 - t;
                let point = |a: f64, b: f64, c: f64, d: f64| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
                (point(start.0, out.0, inward.0, end.0), point(start.1, out.1, inward.1, end.1))
            };
            for (a, b, c, d) in [(start.0, out.0, inward.0, end.0), (start.1, out.1, inward.1, end.1)] { // unmetered: two axes
                // Where the curve turns on this axis: the roots of its
                // derivative, a quadratic.
                let (qa, qb, qc) = (-a + 3.0 * b - 3.0 * c + d, 2.0 * (a - 2.0 * b + c), b - a);
                let mut turns = [None, None];
                if qa.abs() < 1e-12 {
                    if qb.abs() > 1e-12 {
                        turns[0] = Some(-qc / qb);
                    }
                } else {
                    let disc = qb * qb - 4.0 * qa * qc;
                    if disc >= 0.0 {
                        let root = disc.sqrt();
                        turns = [Some((-qb + root) / (2.0 * qa)), Some((-qb - root) / (2.0 * qa))];
                    }
                }
                for t in turns.into_iter().flatten() { // unmetered: at most two
                    if t > 0.0 && t < 1.0 {
                        let (x, y) = at(t);
                        hold(x, y);
                    }
                }
            }
        }
    }
}

/// One element of a drawing as the walk reads it: its tag, its
/// attributes, the elements beneath it and above it, and the part it is.
struct Node {
    name: &'static str,
    attrs: Vec<(&'static str, String)>,
    children: Vec<usize>,
    parent: Option<usize>,
    part: Option<usize>,
}

/// What the trees the walk reads are made of: the parts read, each one's
/// move, and the attributes a walk for a key writes on parts in place of
/// what they write ([`Checker::svg_drawn`]).
struct Shaped<'s, 'a> {
    parts: &'s [ReadPart<'a>],
    composed: &'s [Composed],
    /// Attributes written on parts in place of their own, each by its
    /// part, for a walk of a keyed value.
    set: &'s [(usize, &'static str, String)],
    /// Whether the walk reads dashes and does not cut them, for a keyed
    /// dash, which the engine's dash object draws
    /// ([`WalkOptions::dashes_uncut`]): its work then does not grow with
    /// how many dashes a value would cut.
    uncut: bool,
}

/// Which parts a tree the walk reads holds, under its `svg`.
#[derive(Clone, Copy)]
enum Top<'r> {
    /// The parts from these, each moved part cut out with the parts
    /// beneath it.
    Roots(&'r [usize]),
    /// A moved part and the parts beneath it, but those moved, with the
    /// paint of the parts above it on groups above it that move nothing,
    /// and only its own `transform` and the move back from its origin.
    Moved(usize),
    /// A part and the parts beneath it, unpainted and with no move of its
    /// own, to measure the box they fill ([`filled`]).
    Measured(usize),
}

/// How a part is placed in a tree the walk reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placing {
    /// With its whole move.
    Whole,
    /// A moved part with what stays in its points ([`Composed::own`]).
    Own,
    /// Unpainted, and with no move when it is the part measured.
    Measured { top: bool },
}

impl Shaped<'_, '_> {
    /// The tree of `top`, under an `svg` of `root`'s attributes.
    fn tree(&self, root: Vec<(&'static str, String)>, top: Top<'_>) -> Vec<Node> {
        let mut tree = vec![Node { name: words::SVG, attrs: root, children: Vec::new(), parent: None, part: None }];
        match top {
            Top::Roots(roots) => {
                // unmetered: each part once
                for &at in roots {
                    // A moved part is walked as a drawing of its own, at the
                    // top as beneath a group.
                    if self.parts.get(at).is_some_and(ReadPart::moved) {
                        continue;
                    }
                    self.add(at, 0, Placing::Whole, &mut tree);
                }
            }
            Top::Moved(at) => {
                let mut above = Vec::new();
                let mut up = self.parts.get(at).and_then(|part| part.parent);
                // unmetered: each part above once, each charged as it was read
                while let Some(index) = up {
                    above.push(index);
                    up = self.parts.get(index).and_then(|part| part.parent);
                }
                let mut parent = 0;
                // unmetered: as above
                for &index in above.iter().rev() {
                    let Some(part) = self.parts.get(index) else { continue };
                    let node = tree.len();
                    let mut attrs: Vec<(&'static str, String)> = part.given.iter().map(|given| (given.name, given.value.clone())).collect(); // unmetered: a part's attributes, charged as they were read
                    self.written(index, &mut attrs);
                    tree.push(Node { name: words::SVG_GROUP, attrs, children: Vec::new(), parent: Some(parent), part: None });
                    if let Some(above) = tree.get_mut(parent) {
                        above.children.push(node);
                    }
                    parent = node;
                }
                self.add(at, parent, Placing::Own, &mut tree);
            }
            Top::Measured(at) => self.add(at, 0, Placing::Measured { top: true }, &mut tree),
        }
        tree
    }

    /// The part at `at` under the node at `parent` of `tree`, placed so,
    /// and the parts beneath it.
    fn add(&self, at: usize, parent: usize, placing: Placing, tree: &mut Vec<Node>) {
        let Some(part) = self.parts.get(at) else {
            return;
        };
        let index = tree.len();
        let measured = matches!(placing, Placing::Measured { .. });
        let mut attrs = Vec::new();
        // unmetered: each attribute of a part, charged as it was read
        for given in &part.given {
            let paint = words::SVG_PAINT.contains(&given.name) || given.name == "opacity";
            if !measured || !paint {
                attrs.push((given.name, given.value.clone()));
            }
        }
        if !measured {
            self.written(at, &mut attrs);
        }
        let composed = self.composed.get(at);
        let transform = match placing {
            Placing::Whole | Placing::Measured { top: false } => composed.and_then(|composed| composed.css.clone()),
            Placing::Own => composed.map(|composed| composed.own.clone()),
            Placing::Measured { top: true } => None,
        };
        if let Some(transform) = transform {
            attrs.push(("transform", transform));
        }
        tree.push(Node { name: part.tag, attrs, children: Vec::new(), parent: Some(parent), part: Some(at) });
        if let Some(parent) = tree.get_mut(parent) {
            parent.children.push(index);
        }
        let below = if measured { Placing::Measured { top: false } } else { Placing::Whole };
        // unmetered: each part once
        for &child in &part.children {
            // A moved part is walked as a drawing of its own.
            if !measured && self.parts.get(child).is_some_and(ReadPart::moved) {
                continue;
            }
            self.add(child, index, below, tree);
        }
    }

    /// `attrs`, the part at `at`'s, with the attribute this walk writes on
    /// it in place of its own, when this walk writes one there.
    fn written(&self, at: usize, attrs: &mut Vec<(&'static str, String)>) {
        // unmetered: a value and one companion for each element keyed, each charged as it was found
        for (part, name, value) in self.set {
            if *part == at {
                attrs.retain(|(written, _)| written != name); // unmetered: an element's attributes, charged as they were read
                attrs.push((name, value.clone()));
            }
        }
    }
}

/// `value`, a paint a frame keys, as a part's attribute writes it, for a
/// walk to read as it reads one written: a color as `#rrggbb`, or
/// `rgba()` when it is not opaque, a width as its number.
fn attribute_text(value: PartValue) -> Option<String> {
    Some(match value {
        PartValue::Paint(PartPaint::None) => "none".to_owned(),
        PartValue::Paint(PartPaint::Current) => "currentColor".to_owned(),
        PartValue::Paint(PartPaint::Color(color)) => {
            let [a, r, g, b] = color.to_be_bytes();
            if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("rgba({r}, {g}, {b}, {})", f64::from(a) / 255.0) }
        }
        PartValue::Width(width) | PartValue::Offset(width) => format!("{width}"),
        PartValue::Dashes(dash, None) => format!("{dash}"),
        PartValue::Dashes(dash, Some(gap)) => format!("{dash} {gap}"),
        PartValue::Trim(value) => format!("{value}"),
    })
}

/// How `shape`, a walk's, draws `property`, a paint: a width of 0 where it
/// draws no stroke, as a stroke 0 wide draws nothing.
fn shape_paint(shape: Option<&SymbolShape>, property: &str) -> ShapePaint {
    let stroke = shape.and_then(|shape| shape.stroke);
    match property {
        "fill" => shape.and_then(|shape| shape.fill).map_or(ShapePaint::None, ShapePaint::Paint),
        "stroke" => stroke.map_or(ShapePaint::None, |stroke| ShapePaint::Paint(stroke.paint)),
        "stroke-dasharray" | "stroke-dashoffset" => ShapePaint::Dash(shape_dash(shape)),
        _ => ShapePaint::Width(stroke.map_or(0.0, |stroke| stroke.width)),
    }
}

/// The dashes `shape`, a walk's, strokes with: none where it draws no
/// stroke or no dashes.
fn shape_dash(shape: Option<&SymbolShape>) -> ShapeDash {
    let dash = shape.filter(|shape| shape.stroke.is_some()).and_then(|shape| shape.dash.as_ref());
    let pattern = match dash.map(|dash| dash.lengths.as_slice()) {
        None => DashPattern::None,
        Some([dash, gap]) => DashPattern::Pair(*dash, *gap),
        Some(lengths) => DashPattern::Other(lengths.len()),
    };
    ShapeDash {
        pattern,
        offset: dash.map_or(0.0, |dash| dash.offset),
        contours: dash.map_or(0, |dash| dash.contour_lengths.len()),
        length: dash.and_then(|dash| dash.contour_lengths.first().copied()).unwrap_or(0.0),
    }
}

/// The resting value of `property`, a paint, on `walked`, a part as the
/// walk as written drew it: a fill as drawn, and a stroke's paint and
/// width each as it computes, whether or not the two draw a stroke
/// ([`Walked::computed`]); a width the walk could not scale, as drawn.
fn resting_paint(walked: Option<&Walked>, property: &str) -> ShapePaint {
    let computed = walked.map(|walked| walked.computed).unwrap_or_default();
    let paint = |paint: rive_compiler_svg::VectorPaint| SymbolPaint { color: paint.color, current: paint.current_color };
    match (property, computed.width) {
        ("stroke", _) => computed.paint.map_or(ShapePaint::None, |stroke| ShapePaint::Paint(paint(stroke))),
        ("stroke-width", Some(width)) => ShapePaint::Width(width),
        _ => shape_paint(walked.and_then(|walked| walked.shape.as_ref()), property),
    }
}

/// The shape of the part at `at` in `drawn`, given the record `property`,
/// a paint keyed on it, lands in where it draws none at rest: a fill as
/// clear; a stroke as one of `walks` strokes it, its contours, dashes
/// included, with its paint and its width each at its own resting value
/// in `written`, the walk as written ([`Walked::computed`]), the paint
/// clear for `none`, beside the fill the shape has. A shape the walk as
/// written left out is the first walk's that has it. Its opacity stays its
/// own, so a key of a paint drawn clear at rest draws as keyed. A stroke
/// is built from the resting values alone, so it is the same whichever
/// paint keyed it first.
fn held_drawn(drawn: &mut [Option<Walked>], written: &[Option<Walked>], walks: &[Vec<Option<Walked>>], at: usize, property: &str) {
    let shape_of = |walk: &Vec<Option<Walked>>| walk.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.clone());
    let written = written.get(at).and_then(Option::as_ref);
    let Some(slot) = drawn.get_mut(at) else { return };
    let faded_above = slot.as_ref().is_some_and(|walked| walked.faded_above);
    let computed = written.map(|walked| walked.computed).unwrap_or_default();
    let resting = slot.as_ref().and_then(|walked| walked.shape.clone());
    let resting_has_stroke = resting.as_ref().is_some_and(|shape| shape.stroke.is_some());
    let clear = SymbolPaint { color: 0, current: false };
    let shape = match (property, resting) {
        ("fill", Some(shape)) if shape.fill.is_some() => return,
        ("fill", Some(mut shape)) => {
            shape.fill = Some(clear);
            shape
        }
        ("fill", None) => {
            // unmetered: one for each walk, each charged as it was walked
            let Some(mut shape) = walks.iter().find_map(shape_of) else { return };
            shape.fill = Some(clear);
            shape
        }
        // A stroke the walk as written draws, or already added by an earlier
        // animation on the same shape, rests as drawn.
        _ if written.and_then(|walked| walked.shape.as_ref()).is_some_and(|shape| shape.stroke.is_some()) || resting_has_stroke => return,
        (_, resting) => {
            // unmetered: one for each walk, each charged as it was walked
            let Some(mut shape) = walks.iter().filter_map(shape_of).find(|shape| shape.stroke.is_some()) else { return };
            shape.fill = resting.and_then(|resting| resting.fill);
            let paint = computed.paint.map_or(clear, |paint| SymbolPaint { color: paint.color, current: paint.current_color });
            shape.stroke = shape.stroke.map(|stroke| SymbolStroke { paint, width: computed.width.unwrap_or(0.0), ..stroke });
            shape
        }
    };
    *slot = Some(Walked { shape: Some(shape), faded_above, computed });
}

/// Why `theirs`, the commands of the `d` the block `name` keys at `when`,
/// are not `own`, the `path`'s: their numbers, or the first that differs.
fn commands_differ(name: &str, when: &str, own: &[char], theirs: &[char]) -> String {
    let said = |count: usize| if count == 1 { "1 command".to_owned() } else { format!("{count} commands") };
    if own.is_empty() {
        return format!("`{name}` keys `d` at `{when}` on this `path`, which draws no `d` of its own: a `d` is keyed between paths of the same commands");
    }
    if own.len() != theirs.len() {
        return format!(
            "`{name}` keys `d` at `{when}` with {}, and this `path`'s own `d` has {}: a `d` is keyed between paths of the same commands",
            said(theirs.len()),
            said(own.len())
        );
    }
    let nth = own.iter().zip(theirs).position(|(one, other)| one != other).unwrap_or(0); // unmetered: the path data, charged as it was read
    let (one, other) = (own.get(nth).copied().unwrap_or('M'), theirs.get(nth).copied().unwrap_or('M'));
    format!("`{name}` keys `d` at `{when}` whose command {} is `{other}`, and this `path`'s own `d` has `{one}` there: a `d` is keyed between paths of the same commands", nth + 1)
}

/// Whether `one` and `other`, a `path`'s contours under two `d`, draw the
/// same points: as many contours, each as many vertices. Whether each is
/// closed is not asked: their commands, alike, close the same contours,
/// and a fill drawn alone closes a contour without a point of its own.
fn same_points(one: &[SymbolContour], other: &[SymbolContour]) -> bool {
    one.len() == other.len() && one.iter().zip(other).all(|(a, b)| a.vertices.len() == b.vertices.len()) // unmetered: the contours, charged as they were walked
}

/// How each of `walks` drew `property`, a paint, on the shape of the part
/// at `at`.
fn painted_by(walks: &[Vec<Option<Walked>>], at: usize, property: &str) -> Vec<ShapePaint> {
    walks.iter().map(|walk| shape_paint(walk.get(at).and_then(Option::as_ref).and_then(|walked| walked.shape.as_ref()), property)).collect() // unmetered: one for each walk, each charged as it was walked
}

/// A value a frame keys on a part, read from `text` by SVG's grammar
/// (UNIV-7827): `Err` with the message when it is no such value, or with
/// none for the one [`value_message`] gives. A `fill` or `stroke` is one
/// the walk reads as a part's attribute
/// ([`rive_compiler_svg::written_value_reads`]), since each value keyed is
/// walked so.
pub(super) fn part_value(property: &str, text: &str) -> Result<PartValue, Option<String>> {
    let trimmed = text.trim();
    if matches!(property, "fill" | "stroke") && !rive_compiler_svg::written_value_reads(property, trimmed, false) {
        return Err(None);
    }
    match property {
        "fill" | "stroke" => match trimmed {
            "none" => Ok(PartValue::Paint(PartPaint::None)),
            "currentColor" => Ok(PartValue::Paint(PartPaint::Current)),
            _ => rive_compiler_svg::parse_color(trimmed).map(|color| PartValue::Paint(PartPaint::Color(color))).ok_or(None),
        },
        "stroke-width" => match number(trimmed.strip_suffix("px").unwrap_or(trimmed)) {
            Some(width) if width < 0.0 => Err(Some(format!("`stroke-width` is `{trimmed}`, and a part's `stroke-width` is 0 or more"))),
            Some(width) => Ok(PartValue::Width(width)),
            None => Err(None),
        },
        "stroke-dashoffset" => number(trimmed.strip_suffix("px").unwrap_or(trimmed)).map(PartValue::Offset).ok_or(None),
        "stroke-dasharray" => {
            let lengths: Vec<Option<f64>> = dash_lengths(trimmed).map(|length| number(length.strip_suffix("px").unwrap_or(length))).collect();
            match lengths.as_slice() {
                [Some(dash)] if *dash >= 0.0 => Ok(PartValue::Dashes(*dash, None)),
                [Some(dash), Some(gap)] if *dash >= 0.0 && *gap >= 0.0 => Ok(PartValue::Dashes(*dash, Some(*gap))),
                [_] | [_, _] => Err(Some(format!("`stroke-dasharray` is `{trimmed}`: lengths of dash and gap, each 0 or more"))),
                _ => Err(None),
            }
        }
        "trim-start" | "trim-end" => read_trim(property, true, trimmed).map(PartValue::Trim),
        "trim-offset" => read_trim(property, false, trimmed).map(PartValue::Trim),
        _ => Err(None),
    }
}

/// Parses a stroke-trim value (`trim-start`, `trim-end`, `trim-offset`): a
/// unitless finite float or a percentage (`50%` -> `0.5`). When `clamped` is
/// true (`trim-start` / `trim-end`), values outside `0..=1` are refused.
fn read_trim(name: &str, clamped: bool, text: &str) -> Result<f64, Option<String>> {
    let trimmed = text.trim();
    let parsed = trimmed
        .strip_suffix('%')
        .map_or_else(|| number(trimmed), |percent| number(percent).map(|p| p / 100.0))
        .ok_or(None)?;
    if clamped && !(0.0..=1.0).contains(&parsed) {
        return Err(Some(format!("`{name}` is `{trimmed}`, and a trim fraction is from 0 to 1")));
    }
    Ok(parsed)
}

/// Why the engine's dash object cannot draw a stroke's keyed dashes as
/// SVG draws them, each of `dashes` a value they take and where: none
/// when it can. It draws one line, dashed from its start, its pattern
/// one dash and one gap, its dash `dash - offset` and its gap as written
/// (the frame test `publisher-wasm/tests/keyed_dash_frames.rs`): exact
/// for one contour, the offset from 0 to the dash, and the gap reaching
/// past the line's end, within a thousandth of the line. A dash 0 long
/// with a round or square `cap` is a dot in SVG and nothing in the
/// engine. Each condition holds between two keys where it holds at both.
fn dash_unkeyable(dashes: impl Iterator<Item = (ShapePaint, String)>, cap: u32) -> Option<String> {
    // A length to a hundredth, as the message shows it.
    let near = |length: f64| spelled((length * 100.0).round() / 100.0);
    // unmetered: one for each value keyed, each charged as it was walked
    for (paint, at) in dashes {
        let ShapePaint::Dash(dash) = paint else { continue };
        if dash.contours > 1 {
            return Some(format!("this part draws {} lines, where keyed dashes draw one line on from its start", dash.contours));
        }
        let (length, offset) = (dash.length, dash.offset);
        if !dash_stored(&dash) {
            return Some(format!("{at} a length of its dashes, as the drawing scales it, is past the largest the scene stores"));
        }
        let why = match dash.pattern {
            DashPattern::None => format!("{at} it has no `stroke-dasharray`, so it rests undashed; write on it the dashes it rests at"),
            DashPattern::Other(count) => format!("{at} its `stroke-dasharray` has {count} lengths, and keyed dashes are one dash and one gap"),
            DashPattern::Pair(_, _) if offset < 0.0 => format!("{at} the offset, {}, is below 0, which slides the dash toward the line's far end", near(offset)),
            DashPattern::Pair(on, _) if offset > on => format!("{at} the offset, {}, is past the dash, {} long", near(offset), near(on)),
            DashPattern::Pair(on, off) if on - offset + off < length * 0.999 => {
                format!("{at} its dash and gap end {} along a line {} long, so the next dash shows", near(on - offset + off), near(length))
            }
            DashPattern::Pair(on, _) if on == 0.0 && cap != 0 => format!("{at} its dash is 0 long, which a round or square `stroke-linecap` draws as a dot"),
            DashPattern::Pair(_, _) => continue,
        };
        return Some(why);
    }
    None
}

/// The dashes a stroke's keyed `property` eases to past its keys: where a
/// `cubic-bezier()` with a time control outside 0 to 1 eases a segment
/// past either of its two keys, the dashes at the farthest it reaches on
/// each side and where the dash or the gap reaches 0 between, as SVG draws
/// them (the dash and the gap held at 0 or more, the offset not). Each key's dashes are `keyed`'s, the one for its value
/// in `values`, and a frame the block leaves to the resting value takes
/// `rest`'s; the segments are the scene's, between keys landed on its
/// frames, each eased along its first key's curve (`emit::motion`'s
/// `part_animated`).
fn eased_past(meter: &Meter, animation: &Animation, block: &KeyframesDecl, property: &str, (values, keyed): (&[PartValue], &[ShapePaint]), rest: ShapePaint) -> Vec<(ShapePaint, String)> {
    // Each key at the frame the scene lands it on, a millisecond, in the
    // order written: `(at, frame, dashes, curve)`.
    let mut written: Vec<(f64, f32, ShapePaint, Curve)> = Vec::new();
    for frame in meter.each(animation.keyed(block)) {
        for key in meter.each(&frame.keys).filter(|key| key.property == property) {
            let KeyValue::Part(value) = &key.value else { continue };
            // A value with no dashes of its own is refused by itself.
            let Some(paint) = values.iter().position(|known| known == value).and_then(|at| keyed.get(at)) else { return Vec::new() }; // unmetered: charged as the values were found
            written.push((frame.at, animation.key(block, frame.at), *paint, frame.curve.unwrap_or(animation.curve)));
        }
    }
    let first = written.iter().map(|key| key.0).fold(f64::INFINITY, f64::min); // unmetered: charged above
    let last = written.iter().map(|key| key.0).fold(f64::NEG_INFINITY, f64::max); // unmetered: charged above
    if written.is_empty() {
        return Vec::new();
    }
    if first > 0.0 {
        written.insert(0, (0.0, 0.0, rest, animation.curve));
    }
    if last < block.length().unwrap_or(100.0) {
        written.push((last, animation.frames(block).duration, rest, Curve::Linear));
    }
    // Keys less than a frame apart land on one, the later holding it, as
    // the scene writes them (`emit::motion`'s `landed`).
    let mut landed: Vec<(f32, ShapePaint, Curve)> = Vec::new();
    // unmetered: one for each key, charged above
    for (_, frame, paint, curve) in written {
        match landed.last_mut() {
            Some(last) if last.0 == frame => *last = (frame, paint, curve),
            _ => landed.push((frame, paint, curve)),
        }
    }
    let mut past = Vec::new();
    // unmetered: one for each key, charged above
    for pair in landed.windows(2) {
        let [(_, from, curve), (_, to, _)] = pair else { continue };
        let Curve::Cubic { y1, y2, .. } = *curve else { continue };
        let (ShapePaint::Dash(from), ShapePaint::Dash(to)) = (*from, *to) else { continue };
        let (DashPattern::Pair(on, off), DashPattern::Pair(on_to, off_to)) = (from.pattern, to.pattern) else { continue };
        let (least, most) = crate::emit::bound::reach(f64::from(y1), f64::from(y2));
        // The dash and the gap are held at 0 past their keys, so what the
        // curve reaches turns there too: judged at its two ends and where
        // either length reaches 0 between them.
        let zero = |a: f64, b: f64| (a != b).then(|| a / (a - b));
        let kinks = [zero(on, on_to), zero(off, off_to)].into_iter().flatten().filter(|share| (least..=most).contains(share)); // unmetered: two at most
        for share in [least, most].into_iter().chain(kinks).filter(|share| !(0.0..=1.0).contains(share)) { // unmetered: four at most
            let along = |a: f64, b: f64| a + (b - a) * share;
            let dash = ShapeDash { pattern: DashPattern::Pair(along(on, on_to).max(0.0), along(off, off_to).max(0.0)), offset: along(from.offset, to.offset), ..from };
            past.push((ShapePaint::Dash(dash), "where its curve eases past its keys,".to_owned()));
        }
    }
    past
}

/// Whether each length of `dash`, its offset and its pattern's, is a
/// number the scene stores: an `f32`, which a length scaled past it, or
/// one past any number, is not.
fn dash_stored(dash: &ShapeDash) -> bool {
    let stored = |length: f64| length.abs() <= f64::from(f32::MAX);
    stored(dash.offset) && match dash.pattern {
        DashPattern::Pair(on, off) => stored(on) && stored(off),
        DashPattern::None | DashPattern::Other(_) => true,
    }
}

/// The lengths `text`, a `stroke-dasharray`, is written with.
pub(super) fn dash_lengths(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_ascii_whitespace() || c == ',').filter(|length| !length.is_empty())
}

/// An element of a drawing's tree, as the walk reads one.
#[derive(Clone, Copy)]
struct At<'t> {
    tree: &'t [Node],
    index: usize,
}

impl<'t> At<'t> {
    fn node(self) -> Option<&'t Node> {
        self.tree.get(self.index)
    }
}

impl<'t> SvgElement<'t> for At<'t> {
    fn name(self) -> &'t str {
        self.node().map_or("", |node| node.name)
    }

    fn attr(self, name: &str) -> Option<&'t str> {
        self.node()?.attrs.iter().find(|(known, _)| *known == name).map(|(_, value)| value.as_str()) // unmetered: an element's attributes, charged as they were read
    }

    fn attrs(self) -> impl Iterator<Item = (&'t str, &'t str)> {
        self.node().into_iter().flat_map(|node| node.attrs.iter().map(|(name, value)| (*name, value.as_str()))) // unmetered: an element's attributes, charged as they were read
    }

    fn elements(self) -> impl Iterator<Item = Self> {
        let tree = self.tree;
        self.node().into_iter().flat_map(move |node| node.children.iter().map(move |&index| At { tree, index })) // unmetered: an element's parts, each charged as it was read
    }

    fn parent(self) -> Option<Self> {
        self.node()?.parent.map(|index| At { tree: self.tree, index })
    }

    /// A part is kept whatever its paint and its opacity: it is a node of
    /// the scene by its `id`.
    fn retains_unpainted(self) -> bool {
        true
    }
}

/// An opacity as SVG writes one, a number or a percent, held from 0 to 1:
/// none when it is neither, which the walk's own read refuses first.
fn opacity_of(value: &str) -> Option<f64> {
    let value = value.trim();
    let read = match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f64>().ok().map(|percent| percent / 100.0),
        None => value.parse::<f64>().ok(),
    }?;
    read.is_finite().then(|| read.clamp(0.0, 1.0))
}

/// Whether a node above the one at `at` of `tree`, a part or the `svg`,
/// gives the parts beneath it a `fill-opacity` or `stroke-opacity`.
fn faded_above(tree: &[Node], at: usize) -> bool {
    let mut above = tree.get(at).and_then(|node| node.parent);
    // unmetered: each node above once, each charged as it was read
    while let Some(index) = above {
        let Some(node) = tree.get(index) else {
            return false;
        };
        if node.attrs.iter().any(|(name, _)| matches!(*name, "fill-opacity" | "stroke-opacity")) { // unmetered: a node's attributes, each charged as it was read
            return true;
        }
        above = node.parent;
    }
    false
}

/// Copies resolved `animation`, `joins`, and `exit_joins` from the checked
/// skeleton `ElementDecl` part hierarchy back into `ReadPart` slots before
/// [`Checker::svg_drawn`] walks the drawing.
fn sync_part_animations(skeleton: &[ElementDecl], indices: &[usize], read_parts: &mut [ReadPart<'_>], meter: &Meter) {
    for (el, &idx) in meter.each(skeleton.iter().zip(indices.iter())) {
        let child_indices = if let Some(part) = read_parts.get_mut(idx) {
            part.animation = el.animation.clone();
            part.joins = el.joins.clone();
            part.exit_joins = el.exit_joins.clone();
            part.children.clone()
        } else {
            continue;
        };
        if let Some(drawn) = &el.part {
            sync_part_animations(&drawn.parts, &child_indices, read_parts, meter);
        }
    }
}

/// Whether the part at `at` of `parts`, or any part beneath it, writes its
/// own `fill-opacity` or `stroke-opacity`.
fn paint_faded(parts: &[ReadPart<'_>], at: usize) -> bool {
    parts.get(at).is_some_and(|part| {
        // unmetered: a part's attributes and its parts, each charged as it was read
        part.given.iter().any(|given| matches!(given.name, "fill-opacity" | "stroke-opacity")) || part.children.iter().any(|child| paint_faded(parts, *child))
    })
}
