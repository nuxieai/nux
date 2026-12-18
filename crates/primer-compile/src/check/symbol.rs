//! The icon a `symbol` draws (UNIV-7118). Its content names a drawing
//! handed in beside the source files ([`crate::Drawing`]), as an `image`'s
//! names a file of the folder: one of the language's bare names
//! ([`words::SYMBOL_NAMES`]), which draws the Lucide icon it stands for,
//! or a set and a name it has, `lucide:x`. The compiler holds the bare
//! names and the six sets' names, and no drawing: a set's names are the
//! drawings handed in, and a name with none is refused as unknown. A name
//! is read as [`crate::symbols_named`] reads it, so a host can hand in
//! only the drawings a program names.
//!
//! Every mistake of the name is refused at the name (`symbol.unknown`): a
//! bare name that is not one, with the bare name it reads as or spells
//! ([`Checker::bare_meant`]), else the nearest by spelling; a set that is
//! not one of the six; a name its set has no drawing of, with the nearest
//! the set has; a name that is not written out in quotes; no name; and
//! anything held beneath it. Its box is its `width` and `height`, numbers
//! of points the compiler works out (`symbol.size`), the side not written
//! following the drawing's shape, and 24 by 24 with neither.

use super::Checker;
use super::types::is_poison;
use super::near::{Pick, What};
use crate::checked::{AttributeDecl, Expr, ExprKind, Shown, Symbol, SymbolContour, SymbolShape};
use crate::refusals::{self as ids, Edit, Raised, Remedy, Written};
use crate::symbols::{SymbolName, symbol_name};
use crate::syntax::{self as syn, Span};
use crate::words;

/// A drawing read, before its box is known: its set and name, its view
/// box, and its shapes.
pub(super) struct Drawn {
    set: String,
    name: String,
    view: (f64, f64),
    shapes: Vec<SymbolShape>,
}

impl<'a> Checker<'a> {
    /// The drawing a `symbol` names by `written`, its content: quoted text,
    /// a bare name or `set:name`, whose drawing was handed in and reads.
    /// Each mistake is refused at the name (`symbol.unknown`).
    pub(super) fn symbol_drawing(&mut self, file: usize, written: &'a syn::Expr) -> Option<Drawn> {
        let syn::ExprKind::Text(named) = &written.kind else {
            let message = format!("A `{}`'s name is written out in quotes: write a `{}` under each side of an `{}`.", words::SYMBOL, words::SYMBOL, words::IF);
            self.unknown_symbol(file, written.span, message);
            return None;
        };
        self.meter.charge(named.len());
        // Reading the name walks a fixed list of sets and a fixed table of
        // bare names, charged above by the name's length.
        let (set, name) = match symbol_name(named) {
            SymbolName::Drawing { set, name } => (set, name),
            SymbolName::NoSet(set) => {
                self.unknown_symbol(file, written.span, format!("`{set}` is not an icon set."));
                return None;
            }
            SymbolName::NotBare => {
                let message = match self.bare_meant(named) {
                    Some(near) => format!("No icon is named `{named}`. The nearest is `{near}`."),
                    None => {
                        let pick = self.pick(named, |visit| {
                            for (bare, _) in words::SYMBOL_NAMES { // unmetered: a fixed table, each charged by the visit
                                visit(bare, What::Word("an icon"));
                            }
                        });
                        match pick {
                            Pick::One(near, _) | Pick::Many(near, _, _) => format!("No icon is named `{named}`. The nearest is `{near}`."),
                            Pick::Nothing => format!("No icon is named `{named}`."),
                        }
                    }
                };
                self.unknown_symbol(file, written.span, message);
                return None;
            }
        };
        let drawings = self.drawings;
        // A binary search of the drawings, kept in the order of their sets
        // and names.
        self.meter.charge(named.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(drawings.len().leading_zeros())).unwrap_or(usize::MAX)));
        let found = drawings.partition_point(|drawing| (drawing.set, drawing.name) < (set, name));
        let Some(drawing) = drawings.get(found).filter(|drawing| drawing.set == set && drawing.name == name) else {
            // The names the set has: the drawings of the set, together.
            let first = drawings.partition_point(|drawing| drawing.set < set);
            let past = drawings.partition_point(|drawing| drawing.set <= set);
            let of_set = drawings.get(first..past).unwrap_or_default();
            let pick = self.pick(name, |visit| {
                for drawing in of_set { // unmetered: each charged by the visit
                    visit(drawing.name, What::Word("an icon of the set"));
                }
            });
            let message = match pick {
                Pick::One(near, _) | Pick::Many(near, _, _) => format!("The set `{set}` has no icon `{name}`. The nearest is `{near}`."),
                Pick::Nothing => format!("The set `{set}` has no icon `{name}`."),
            };
            self.unknown_symbol(file, written.span, message);
            return None;
        };
        // A drawing named is read as a file is: what it holds adds to the
        // budget, and reading it is charged by its length.
        self.meter.read(drawing.body.len());
        self.meter.charge(drawing.body.len());
        let shapes = match drawing.shapes() {
            Ok(shapes) => shapes,
            Err(why) => {
                self.meter.charge(why.len());
                self.unknown_symbol(file, written.span, format!("The icon `{set}:{name}` cannot be drawn: {why}."));
                return None;
            }
        };
        self.meter.charge(pieces(&shapes));
        Some(Drawn { set: set.to_owned(), name: name.to_owned(), view: (drawing.width, drawing.height), shapes })
    }

    /// The bare name an author meant who wrote `named`, which is none: the
    /// first of, in turn, `named` lowercased with `.`, `_` and spaces read
    /// as `-` (`chevron.right` is `chevron-right`) when that is a bare
    /// name; that with a filled or outlined icon's ending taken off
    /// ([`words::SYMBOL_STYLE_ENDINGS`], `heart-fill` is `heart`); the bare
    /// name either of them is the drawing of (`x` is `close`); and the bare
    /// name either is another spelling of ([`words::SYMBOL_SPELLINGS`],
    /// `xmark` is `close`). None when it is none of them, and the nearest
    /// by spelling is offered instead.
    fn bare_meant(&self, named: &str) -> Option<&'static str> {
        self.meter.charge(named.len());
        let read: String = named.chars().map(|c| if matches!(c, '.' | '_' | ' ') { '-' } else { c.to_ascii_lowercase() }).collect(); // unmetered: charged above
        // unmetered: a fixed list of endings
        let plain = words::SYMBOL_STYLE_ENDINGS.iter().find_map(|ending| read.strip_suffix(ending)).filter(|plain| !plain.is_empty());
        let forms: Vec<&str> = core::iter::once(read.as_str()).chain(plain).collect(); // unmetered: at most two
        let is_bare = |form: &str| words::SYMBOL_NAMES.iter().find(|(bare, _)| *bare == form).map(|(bare, _)| *bare); // unmetered: a fixed table
        is_bare(&read)
            .or_else(|| plain.and_then(is_bare))
            // unmetered: a fixed table, for each of at most two forms
            .or_else(|| forms.iter().find_map(|form| words::SYMBOL_NAMES.iter().find(|(_, drawn)| drawn == form).map(|(bare, _)| *bare)))
            // unmetered: a fixed table, for each of at most two forms
            .or_else(|| forms.iter().find_map(|form| words::SYMBOL_SPELLINGS.iter().find(|(_, spellings)| spellings.contains(form)).map(|(bare, _)| *bare)))
    }

    /// Refuses a `symbol`'s name at `at` (`symbol.unknown`), saying
    /// `message`.
    fn unknown_symbol(&mut self, file: usize, at: Span, message: String) {
        self.refuse(file, at, ids::SYMBOL_UNKNOWN, message, ids::SYMBOL_UNKNOWN.remedy());
    }

    /// The icon `drawn` in its box: each side its `width` or `height`
    /// among `attributes` as placed, and each limit of it, `min-width`,
    /// `max-width`, `min-height` and `max-height`, written on `element` or
    /// given by the style its `class=` chooses, any number of points the
    /// compiler works out (written out, a `calc()` of numbers, a style's
    /// value). A side or limit known only as the view runs
    /// (a percent of its container, a length that reads the phone, a value
    /// read from state, a style chosen as the view runs) is refused
    /// (`symbol.size`), and so is a padding or border on a side written
    /// that is: where it is written on the element, or at the `class=` for
    /// one its style gives, once. A token of the theme is a color, and is
    /// refused where a size goes before this (`style.value`). With one
    /// side known the other follows the drawing's shape; with neither the
    /// drawing's box is 24 by 24. A side written holds the padding and
    /// border on it, and the drawing has what is left; a side not written
    /// is the drawing's and them, whatever they hold as the view runs. A
    /// side is then limited as CSS limits it, its `max-` first and its
    /// `min-` winning, and a side not written follows the one a limit
    /// moved. The drawing is always whole and centered in its box, never
    /// stretched.
    pub(super) fn symbol_sized(&mut self, file: usize, element: &'a syn::Element, drawn: Drawn, attributes: &[AttributeDecl]) -> Option<Symbol> {
        let fitted = self.drawing_sized(file, element, Sizing::Symbol, Some(drawn.view), attributes)?;
        Some(Symbol { set: drawn.set, name: drawn.name, view: drawn.view, size: fitted.size, least: fitted.least, written: fitted.written, shapes: drawn.shapes })
    }

    /// The box of a drawing `sizing` names, of `view`'s shape when it has
    /// one, as [`Self::symbol_sized`] works out a `symbol`'s; each mistake
    /// refused under its own id (`symbol.size`, `svg.size`). An `svg`
    /// writes at least one side, both with no `viewBox`, whose numbers are
    /// then its box's own: refused at its tag otherwise (`svg.size`).
    pub(super) fn drawing_sized(&mut self, file: usize, element: &'a syn::Element, sizing: Sizing, view: Option<(f64, f64)>, attributes: &[AttributeDecl]) -> Option<Fitted> {
        let (tag, kind) = match sizing {
            Sizing::Symbol => (words::SYMBOL, ids::SYMBOL_SIZE),
            Sizing::Svg => (words::SVG, ids::SVG_SIZE),
        };
        // Its sides and their limits, each a number the compiler knows,
        // in the order of [`SIDES`].
        let mut sides: [Option<f64>; 6] = [None; 6];
        // Each value refused: its message, its remedy, where it is given,
        // and whether it is written on the element rather than given by
        // its style.
        let mut refused: Vec<(String, Remedy, Span, bool)> = Vec::new();
        // Whether a value here was refused already, as a value its
        // property does not take (`width=ink`, a token where a length
        // goes): that refusal is the author's one, and the box is not
        // worked out.
        let mut refused_before = false;
        for attribute in self.meter.each(attributes) {
            let side = attribute.name.text.as_str();
            // unmetered: six words
            let Some(at) = SIDES.iter().position(|known| *known == side).and_then(|at| sides.get_mut(at)) else { continue };
            match &attribute.value {
                Shown::Fixed(Expr { kind: ExprKind::Number(points), .. }) => *at = Some(*points),
                Shown::Bound(expr) | Shown::Fixed(expr) if is_poison(&expr.ty) => refused_before = true,
                _ => {
                    // A limit's message carries its fix: the limit as a
                    // number.
                    let such = if side.starts_with("min-") || side.starts_with("max-") { format!(", such as `{side}=24`") } else { String::new() };
                    let message = format!("{} `{tag}`'s `{side}` is a number of points the compiler can work out{such}.", article(tag));
                    refused.push((message, kind.remedy(), attribute.span, self.on_the_tag(element, side)));
                }
            }
        }
        let [width, height, min_width, max_width, min_height, max_height] = sides;
        let limits = Limits { width, height, min_width, max_width, min_height, max_height };
        // A side written, or a limit of it, holds its padding and border,
        // so they are known when the plan is made too.
        let (across_held, down_held) = (limits.across(), limits.down());
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            let (side, what) = match name {
                "padding-left" | "padding-right" => (across_held, "padding"),
                "padding-top" | "padding-bottom" => (down_held, "padding"),
                "border-left-width" | "border-right-width" => (across_held, "border"),
                "border-top-width" | "border-bottom-width" => (down_held, "border"),
                "border-width" => (across_held.or(down_held), "border"),
                _ => continue,
            };
            let Some(side) = side else { continue };
            match &attribute.value {
                Shown::Fixed(Expr { kind: ExprKind::Number(_), .. }) => continue,
                Shown::Bound(expr) | Shown::Fixed(expr) if is_poison(&expr.ty) => {
                    refused_before = true;
                    continue;
                }
                _ => {}
            }
            // With the side taken off, the icon is 24 points, or follows
            // the other side when that is written; a drawing keeps its own
            // size.
            let other = if across_held == Some(side) { down_held.is_some() } else { across_held.is_some() };
            // An `svg` with neither side written is refused (`svg.size`),
            // so taking its only side off is no way to follow the fix.
            let (drawing, then, by) = match sizing {
                Sizing::Symbol => ("icon", Some(if other { "keeps its own size" } else { "stays 24 points" }), Written::SymbolPadding),
                Sizing::Svg => ("drawing", other.then_some("follows its other side"), Written::SvgPadding),
            };
            let (message, fix) = match then {
                Some(then) => (
                    format!(
                        "{} `{tag}` with a `{side}` takes {what} the compiler can work out. Take the `{side}` off and the {drawing} {then} with the {what} around it, or write the {what} as a number.",
                        article(tag)
                    ),
                    Remedy::one_of(by, "", &[format!("take the `{side}` off and the {drawing} {then} with the {what} around it"), format!("write the {what} as a number")], "."),
                ),
                None => (
                    format!("{} `{tag}` with a `{side}` takes {what} the compiler can work out. Write the {what} as a number.", article(tag)),
                    Remedy::written(by, format!("Write the {what} as a number.")),
                ),
            };
            refused.push((message, fix, attribute.span, self.on_the_tag(element, name)));
        }
        if refused_before && refused.is_empty() {
            return None;
        }
        if refused.is_empty() {
            return self.drawing_boxed(file, element, sizing, view, attributes, &limits);
        }
        // Once at each place: the sides of one `padding` share its place,
        // and every value a style gives is refused at the `class=`.
        let class = self.meter.each(&element.attributes).find(|written| written.name.text == words::CLASS).map(|class| class.span);
        let mut places: Vec<Span> = Vec::new();
        for (message, fix, given, written) in self.meter.each(refused) {
            let at = if written { given } else { class.unwrap_or(given) };
            if places.contains(&at) { // unmetered: the few values of one symbol
                continue;
            }
            places.push(at);
            self.refuse(file, at, kind, message, fix);
        }
        None
    }

    /// Whether `name` is written on `element`, itself or as a side of the
    /// shorthand that holds it (`padding`), rather than given by its style.
    fn on_the_tag(&self, element: &syn::Element, name: &str) -> bool {
        self.meter.each(&element.attributes).any(|written| {
            written.name.text == name || words::longhands(&written.name.text).is_some_and(|sides| sides.contains(&name)) // unmetered: four sides
        })
    }

    /// A drawing of `view`'s shape in its box, its sides and their limits
    /// known or not written, and its padding and border on a side written,
    /// or limited, known. An `svg` with neither side written, or with no
    /// `viewBox` and one side, is refused at its tag (`svg.size`).
    fn drawing_boxed(&mut self, file: usize, element: &syn::Element, sizing: Sizing, view: Option<(f64, f64)>, attributes: &[AttributeDecl], limits: &Limits) -> Option<Fitted> {
        if sizing == Sizing::Svg && (limits.width.is_none() || limits.height.is_none()) {
            let at = element.tag.span;
            match view {
                Some((across, _)) if limits.width.is_none() && limits.height.is_none() => {
                    let side = spelled(across);
                    let message = format!("This `{}` has no `width` or `height`, and its drawing is fitted to the side written.", words::SVG);
                    let fix = Remedy::written(Written::SvgUnsized, format!("Write `width={side}`, the `viewBox`'s own width, or the width it shows at."));
                    let write = Some(Edit { at: syn::along(at.end, 0), text: format!(" width={side}") });
                    self.raise(Raised { write, ..Raised::new(file, at, ids::SVG_SIZE, message, fix) });
                    return None;
                }
                Some(_) => {}
                None => {
                    let (across, down) = (limits.width.unwrap_or(300.0), limits.height.unwrap_or(150.0));
                    let message = format!("This `{}` has no `viewBox`, so both its `width` and `height` are its drawing's numbers.", words::SVG);
                    let fix = Remedy::written(
                        Written::SvgNoViewBox,
                        format!("Write the `viewBox`, as `viewBox=\"0 0 {} {}\"`, or write both `width` and `height`.", spelled(across), spelled(down)),
                    );
                    self.refuse(file, at, ids::SVG_SIZE, message, fix);
                    return None;
                }
            }
        }
        // With no `viewBox`, both sides are written: the drawing's shape is
        // its box's.
        let (across, down) = view.unwrap_or((limits.width.unwrap_or(1.0), limits.height.unwrap_or(1.0)));
        if across <= 0.0 || down <= 0.0 {
            return None;
        }
        // A side written is its box's whole, padding and border with it,
        // as every box's is (`border-box`), and so is a limit: the drawing
        // has what is left. Each is known on a side written or limited
        // ([`Self::symbol_sized`]); on a side neither, it takes nothing
        // here, and the engine sizes the box around the drawing.
        let known = |name: &str| match self.meter.each(attributes).find(|attribute| attribute.name.text == name).map(|attribute| &attribute.value) {
            Some(Shown::Fixed(Expr { kind: ExprKind::Number(points), .. })) => *points,
            _ => 0.0,
        };
        let border = known("border-width") * 2.0;
        let taken = (
            known("padding-left") + known("padding-right") + known("border-left-width") + known("border-right-width") + border,
            known("padding-top") + known("padding-bottom") + known("border-top-width") + known("border-bottom-width") + border,
        );
        // A box's side as CSS limits it, its `max-` first and then its
        // `min-`, which wins; and what the drawing has of it.
        let limited = |size: f64, min: Option<f64>, max: Option<f64>| {
            let capped = max.map_or(size, |max| size.min(max));
            min.map_or(capped, |min| capped.max(min))
        };
        let inner = |outer: f64, taken: f64| (outer - taken).max(0.0);
        // The drawing's side across, and down, from its box's written as
        // limited, or from the drawing's own and its padding as limited.
        let across_of = |written: Option<f64>, content: f64| inner(limited(written.unwrap_or(content + taken.0), limits.min_width, limits.max_width), taken.0);
        let down_of = |written: Option<f64>, content: f64| inner(limited(written.unwrap_or(content + taken.1), limits.min_height, limits.max_height), taken.1);
        let size = match (limits.width, limits.height) {
            (Some(width), Some(height)) => (across_of(Some(width), 0.0), down_of(Some(height), 0.0)),
            // The side not written follows the drawing's shape, then its
            // own limits.
            (Some(width), None) => {
                let wide = across_of(Some(width), 0.0);
                (wide, down_of(None, wide * down / across))
            }
            (None, Some(height)) => {
                let tall = down_of(Some(height), 0.0);
                (across_of(None, tall * across / down), tall)
            }
            // 24 by 24, a square: a side a limit moves takes the other
            // with it, and that one's limits have the last word.
            (None, None) => {
                let wide = across_of(None, words::SYMBOL_SIDE);
                let tall = down_of(None, wide);
                if tall.to_bits() == wide.to_bits() { (wide, tall) } else { (across_of(None, tall), tall) }
            }
        };
        // The least its box may be: the drawing's box and the padding and
        // border known around it, which a `min-` of it is in already. On
        // a side whose padding or border is worked out as the view runs
        // (only on a side neither written nor limited), none: the
        // engine's automatic minimum, the box's content, holds it at the
        // drawing and whatever they are then.
        let runs = |name: &str| {
            self.meter
                .each(attributes)
                .any(|attribute| attribute.name.text == name && !matches!(&attribute.value, Shown::Fixed(Expr { kind: ExprKind::Number(_), .. })))
        };
        let border_runs = runs("border-width");
        let least = (
            (!(border_runs || runs("border-left-width") || runs("border-right-width") || runs("padding-left") || runs("padding-right"))).then_some(size.0 + taken.0),
            (!(border_runs || runs("border-top-width") || runs("border-bottom-width") || runs("padding-top") || runs("padding-bottom"))).then_some(size.1 + taken.1),
        );
        Some(Fitted { size, least, written: (limits.width.is_some(), limits.height.is_some()) })
    }
}

/// Which drawing in a box is sized: a `symbol`'s icon, 24 by 24 with no
/// side written, or an `svg`'s drawing, which writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sizing {
    Symbol,
    Svg,
}

/// A drawing's box as [`Checker::drawing_sized`] works it out: what
/// [`Symbol::size`], [`Symbol::least`] and [`Symbol::written`] hold.
pub(super) struct Fitted {
    pub(super) size: (f64, f64),
    pub(super) least: (Option<f64>, Option<f64>),
    pub(super) written: (bool, bool),
}

/// `a` or `an` before `tag`.
fn article(tag: &str) -> &'static str {
    if tag == words::SVG { "An" } else { "A" }
}

/// `number` as a value is written: whole numbers with no point.
pub(super) fn spelled(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 { format!("{}", number as i64) } else { format!("{number}") }
}

/// The sides of a `symbol`'s box and their limits, in the order
/// [`Limits`] holds them.
const SIDES: [&str; 6] = ["width", "height", "min-width", "max-width", "min-height", "max-height"];

/// A `symbol`'s sides and their limits, each a number of points the
/// compiler knows, or none written.
struct Limits {
    width: Option<f64>,
    height: Option<f64>,
    min_width: Option<f64>,
    max_width: Option<f64>,
    min_height: Option<f64>,
    max_height: Option<f64>,
}

impl Limits {
    /// The first property written across, its `width` or a limit of it,
    /// which holds its padding and border across.
    fn across(&self) -> Option<&'static str> {
        [(self.width, "width"), (self.max_width, "max-width"), (self.min_width, "min-width")].into_iter().find_map(|(side, name)| side.map(|_| name)) // unmetered: three
    }

    /// The first property written down, its `height` or a limit of it.
    fn down(&self) -> Option<&'static str> {
        [(self.height, "height"), (self.max_height, "max-height"), (self.min_height, "min-height")].into_iter().find_map(|(side, name)| side.map(|_| name)) // unmetered: three
    }
}

/// How many pieces `shapes` hold, each a unit of the work of copying
/// them: a shape, and each contour and vertex of it, of its stroke and of
/// its clips.
fn pieces(shapes: &[SymbolShape]) -> usize {
    let contours = |contours: &[SymbolContour]| -> usize {
        // unmetered: charged by its caller, which this counts for
        contours.iter().fold(0usize, |all, contour| all.saturating_add(contour.vertices.len()).saturating_add(1))
    };
    // unmetered: as above
    shapes.iter().fold(0usize, |all, shape| {
        let stroke = shape.stroke_contours.as_deref().map_or(0, contours);
        // unmetered: as above
        let clips = shape.clips.iter().fold(0usize, |all, clip| all.saturating_add(contours(&clip.contours)));
        all.saturating_add(1).saturating_add(contours(&shape.contours)).saturating_add(stroke).saturating_add(clips)
    })
}
