//! Theme tokens, colors, length expressions, fonts and element style attributes.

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

/// `ink = light-dark(#432D25, #F3E9E0)`: a color of the theme, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenDecl {
    pub name: Name,
    pub colors: Colors,
}

/// A color with one value, or one for light and one for dark: what a
/// token of the theme holds, and a color written in a style or on a tag
/// (`#0d1214`, `light-dark(#f6f8f7, #0d1214)`). The one form the checker
/// gives for a color, whatever it was written as.
#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    /// The color in light, as written: `#432D25`.
    pub light: String,
    /// The color in dark, as written, when it differs from `light`;
    /// otherwise it is `light` in both.
    pub dark: Option<String>,
}

impl Colors {
    /// `light` in light and `dark` in dark: one value when they are the
    /// same color, written alike.
    pub fn new(light: String, dark: String) -> Colors {
        let dark = (!light.eq_ignore_ascii_case(&dark)).then_some(dark);
        Colors { light, dark }
    }

    /// One color in both.
    pub fn one(color: String) -> Colors {
        Colors { light: color, dark: None }
    }

    /// The color in `scheme`.
    pub fn of(&self, scheme: Scheme) -> &str {
        match (scheme, &self.dark) {
            (Scheme::Dark, Some(dark)) => dark,
            _ => &self.light,
        }
    }

    /// The one color it is under `scheme`, a scheme fixed by `color-scheme`
    /// or none, where it follows the environment: `None` for a color with
    /// two values that follows it, which the machine works out.
    pub fn fixed(&self, scheme: Option<Scheme>) -> Option<&str> {
        match (scheme, &self.dark) {
            (_, None) => Some(&self.light),
            (Some(scheme), Some(_)) => Some(self.of(scheme)),
            (None, Some(_)) => None,
        }
    }
}

/// A value of the look that the environment may decide: the one form the
/// emitter asks whether a value is one constant where it is drawn, and,
/// when it is not, works out a body for that reads the environment
/// (`emit::look::written_out`, `emit::view`'s `environed`). Every value
/// that reads the environment is one of these, so each has one path from
/// the checker to its binding and one place the one-writer check sees it.
#[derive(Debug, Clone, Copy)]
pub enum Environed<'s> {
    /// A color, with one value or a light and a dark one; or a gradient's
    /// text, chosen between light and dark as a color is.
    Color(&'s Colors),
    /// A length that reads the safe area's insets or the person's text
    /// size.
    Length(&'s Calc),
}

impl<'s> Environed<'s> {
    /// The one value it is under `scheme`, a scheme fixed by
    /// `color-scheme` or none: `None` where the machine works it out from
    /// the environment as the view runs.
    pub fn fixed(self, scheme: Option<Scheme>) -> Option<&'s str> {
        match self {
            Environed::Color(colors) => colors.fixed(scheme),
            // The insets and the text size are the client's: known only
            // as the view runs.
            Environed::Length(_) => None,
        }
    }
}

impl Shown {
    /// What `self` reads of the environment, a token's colors found among
    /// `tokens`: `None` for a value that reads none of it, or a token the
    /// theme does not hold.
    pub fn environed<'s>(&'s self, tokens: &'s [TokenDecl]) -> Option<Environed<'s>> {
        match self {
            // A gradient's or shadow's text in light and in dark, chosen as a color is.
            Shown::Color(colors)
            | Shown::Gradient(colors)
            | Shown::Shadow(colors)
            | Shown::InsetShadow(colors)
            | Shown::Filter(colors)
            | Shown::BackdropFilter(colors) => Some(Environed::Color(colors)),
            Shown::Token(token) => tokens.get(token.0).map(|token| Environed::Color(&token.colors)),
            Shown::Length(tree) => Some(Environed::Length(&**tree)),
            _ => None,
        }
    }
}

/// The tree of a length that reads an inset or the text size, as the
/// checker read it once: every element, side and style that takes the
/// length holds this one tree, so a copy is a pointer's however large the
/// `calc()`.
///
/// Two are equal (`==`) when they hold the same arithmetic, so two checks
/// of one program give equal results. The one tree is known by where it is
/// held, at the cost of a pointer's comparison however large the
/// `calc()`; two trees read apart are walked together, which no meter
/// pays for. So the checker never compares two trees with `==`: where it
/// asks whether two values agree it asks `check::look`'s `same`, which
/// knows the one tree the same way and walks two read apart a unit a node,
/// charged to its meter. Each walk `==` makes is counted on its thread
/// ([`trees_walked`]), so a test can require that a check made none. A
/// tree is never copied by what it holds: [`Calc`] has no `Clone`.
#[derive(Clone)]
pub struct Tree(Arc<Calc>);

/// A tree prints as the arithmetic it holds.
impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

thread_local! {
    /// How many times `==` has walked two trees read apart on this thread.
    static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times `==` has walked two length trees read apart on this
/// thread, a count that only grows: the walks no meter pays for. A check
/// makes none, and a test that checks a program can require it by reading
/// this before and after.
pub fn trees_walked() -> u64 {
    WALKED.with(std::cell::Cell::get)
}

impl Tree {
    /// The tree of `calc`, read once.
    pub fn new(calc: Calc) -> Self {
        Self(Arc::new(calc))
    }

    /// Whether `other` is this one tree: what `==` asks.
    pub fn is(&self, other: &Tree) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq for Tree {
    fn eq(&self, other: &Self) -> bool {
        if self.is(other) {
            return true;
        }
        WALKED.with(|walked| walked.set(walked.get().saturating_add(1)));
        holds_same(&self.0, &other.0)
    }
}

/// Whether two trees hold the same arithmetic, node by node, unmetered:
/// only `Tree`'s `==` asks it. The reader bounds how deep a tree goes, so
/// the walk's stack is bounded.
fn holds_same(one: &Calc, other: &Calc) -> bool {
    match (one, other) {
        (Calc::Points(one), Calc::Points(other)) => one == other,
        (Calc::Inset(one), Calc::Inset(other)) => one == other,
        (Calc::Width, Calc::Width)
        | (Calc::Height, Calc::Height)
        | (Calc::KeyboardInsetHeight, Calc::KeyboardInsetHeight)
        | (Calc::BottomInset, Calc::BottomInset) => true,
        (Calc::Rem(one), Calc::Rem(other)) => one == other,
        (Calc::StyleSize(one), Calc::StyleSize(other)) | (Calc::StyleWeight(one), Calc::StyleWeight(other)) => one == other,
        (Calc::Add(left, right), Calc::Add(other_left, other_right)) | (Calc::Subtract(left, right), Calc::Subtract(other_left, other_right)) => {
            holds_same(left, other_left) && holds_same(right, other_right)
        }
        (Calc::Multiply(length, by), Calc::Multiply(other_length, other_by)) | (Calc::Divide(length, by), Calc::Divide(other_length, other_by)) => {
            by == other_by && holds_same(length, other_length)
        }
        _ => false,
    }
}

impl std::ops::Deref for Tree {
    type Target = Calc;

    fn deref(&self) -> &Calc {
        &self.0
    }
}

/// A length worked out from the safe area's insets, the person's text
/// size and numbers of points: `env(safe-area-inset-top)`, `1.5rem`, or a
/// `calc()` that reads one (`calc(env(safe-area-inset-top) + 64)`,
/// `calc(2.36rem + 12)`); or one of the phone's text styles' size or
/// weight, alone. A `calc()` that reads neither is worked out by
/// the checker, and is the number it gives. It is neither
/// cloned nor compared itself: one is held in a [`Tree`], shared, and
/// compared through it.
#[derive(Debug)]
pub enum Calc {
    /// A number of points.
    Points(f64),
    /// One of the safe area's insets, as the client says it.
    Inset(Inset),
    /// The presented surface's width, in points (`env(width)`).
    Width,
    /// The presented surface's height, in points (`env(height)`).
    Height,
    /// The live height of the visible soft keyboard from the screen's bottom edge (`env(keyboard-inset-height)`).
    KeyboardInsetHeight,
    /// `max(safe-area-inset-bottom, keyboard-inset-height)` (`env(bottom-inset)`).
    BottomInset,
    /// A number of the person's text size, as the client says it: `1rem`
    /// is their body text size.
    Rem(f64),
    /// One of the phone's text styles' size, as the client says it:
    /// `font-size=title1`, and the size `font=title1` gives.
    StyleSize(TextStyle),
    /// One of the phone's text styles' weight, as the client says it: the
    /// weight `font=title1` gives. A number, not a length, read as one is.
    StyleWeight(TextStyle),
    Add(Box<Calc>, Box<Calc>),
    Subtract(Box<Calc>, Box<Calc>),
    /// A length times a number.
    Multiply(Box<Calc>, f64),
    /// A length divided by a number other than 0.
    Divide(Box<Calc>, f64),
}

impl Calc {
    /// The number of points it is when it reads no inset, no text size
    /// and no text style; `None` when it reads one, and the machine works
    /// it out.
    pub fn folded(&self) -> Option<f64> {
        Some(match self {
            Calc::Points(points) => *points,
            Calc::Inset(_)
            | Calc::Width
            | Calc::Height
            | Calc::KeyboardInsetHeight
            | Calc::BottomInset
            | Calc::Rem(_)
            | Calc::StyleSize(_)
            | Calc::StyleWeight(_) => return None,
            Calc::Add(left, right) => left.folded()? + right.folded()?,
            Calc::Subtract(left, right) => left.folded()? - right.folded()?,
            Calc::Multiply(length, number) => length.folded()? * *number,
            Calc::Divide(length, number) => length.folded()? / *number,
        })
    }
}

/// One of the safe area's insets: the room an edge of the screen keeps
/// clear of the status bar, the home indicator or the sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inset {
    Top,
    Right,
    Bottom,
    Left,
}

impl Inset {
    /// Each inset, in the order of [`crate::words::SAFE_AREA_INSETS`].
    pub const ALL: [Inset; 4] = [Inset::Top, Inset::Right, Inset::Bottom, Inset::Left];

    /// The inset `env()` names `name`.
    pub fn named(name: &str) -> Option<Inset> {
        let at = crate::words::SAFE_AREA_INSETS.iter().position(|known| *known == name)?;
        Inset::ALL.get(at).copied()
    }
}

/// `color-scheme="dark"`: the scheme an element and everything in it is
/// drawn in, whatever the environment's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Light,
    Dark,
}

/// The face a text draws in ([`ElementDecl::face`]).
#[derive(Debug, Clone, PartialEq)]
pub enum FaceDecl {
    /// The phone's own font, upright or italic.
    Platform { italic: bool },
    /// A face of a font declared with `font`, by its file's path in the
    /// Experience's folder.
    File(String),
    /// A face whose weight or slant is worked out as the view runs, and
    /// that may draw in more than one face: each face it may switch to,
    /// once each, the upright ones first and then the italic ones, each
    /// lightest first; and its `font-style`, its own or its style's,
    /// `None` where none is given. Each weight and slant the machine
    /// writes draws in the face a weight and slant written out would
    /// ([`primer_plan::property::look::nearest`]).
    Running { files: Vec<FaceFile>, slant: Option<AttributeDecl> },
}

/// A face a text whose face is worked out as the view runs may switch to
/// ([`FaceDecl::Running`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FaceFile {
    /// The weights it draws, the lightest first.
    pub weights: (f64, f64),
    /// Whether it draws italic text.
    pub italic: bool,
    /// Its path in the Experience's folder, or `None` for the phone's own
    /// face of its slant.
    pub path: Option<String>,
}

impl FaceDecl {
    /// The phone's own upright face: a text's with no `font-family` and
    /// no `font-style`.
    pub const UPRIGHT: FaceDecl = FaceDecl::Platform { italic: false };
}

/// Where an attribute's `value` is written ([`AttributeDecl::from`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeFrom {
    /// On the element itself, in its component's view.
    Element,
    /// By the style its `class=` takes, which may be another file's.
    Style,
}

/// `name=value` on an element, or from the style it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeDecl {
    /// Where it is written: on the element, or in its style.
    pub span: Span,
    pub name: Name,
    pub value: Shown,
    /// Whether `value` is written on the element or given by its style.
    /// A `span` in a style is in the style's own file, so this, not where
    /// `span` falls, says which.
    pub from: AttributeFrom,
    /// Its value while the element is disabled, from the `:disabled` part
    /// of its style, on an element with `disabled=`: `None` when that
    /// part gives it nothing, so it shows `value` then too.
    pub disabled: Option<Shown>,
    /// The line of a style `value` and `disabled` each show, worked out
    /// with them: none where what shows is written on the element.
    pub lines: StyleLines,
}

/// A line of a style: the file that declares the style, and where the
/// line is written there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StyleLine {
    pub file: usize,
    pub span: Span,
}

/// The line of a style each value of an attribute shows
/// ([`AttributeDecl::lines`]): none where the value chooses as the view
/// runs, by a `class=` choice or a part's state, since no one line shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyleLines {
    pub value: Option<StyleLine>,
    pub disabled: Option<StyleLine>,
    /// Whether a style's `:checked` part can replace the value: the
    /// element's `checked=` is not written out as `false`, and a style it
    /// takes gives the property, or the `font` that fills it, in that part.
    pub checked: bool,
    /// The style's base line for the property (outside `:checked` and
    /// `:disabled`), kept even when a state part replaces `value`.
    pub base: Option<StyleLine>,
    /// The style's `:checked` line for the property when `checked` holds.
    pub checked_line: Option<StyleLine>,
}

impl AttributeDecl {
    /// Whether a style's `:disabled` part can replace what the attribute
    /// shows on an element whose `disabled=` is `disabled`.
    pub fn disabled_parted(&self, disabled: Option<&Shown>) -> bool {
        let (shown, part) = self.held(disabled);
        part.is_some() || self.disabled.as_ref().is_some_and(|held| std::ptr::eq(held, shown))
    }

    /// Whether a style's `:checked` or `:disabled` part can replace what
    /// the attribute shows on an element whose `disabled=` is `disabled`.
    pub fn parted(&self, disabled: Option<&Shown>) -> bool {
        self.lines.checked || self.disabled_parted(disabled)
    }

    /// The line of a style the attribute shows on an element whose
    /// `disabled=` is `disabled`, as [`Self::held`] chooses its value: its
    /// `:disabled` part's where that shows, and its value's otherwise.
    /// None where what shows chooses as the view runs, by a `disabled=`
    /// worked out as it runs or by a value that chooses.
    pub fn shown_line(&self, disabled: Option<&Shown>) -> Option<StyleLine> {
        let (shown, part) = self.held(disabled);
        if part.is_some() || matches!(shown, Shown::Chosen { .. }) {
            return None;
        }
        match &self.disabled {
            Some(part) if std::ptr::eq(part, shown) => self.lines.disabled,
            _ => self.lines.value,
        }
    }

    /// What the attribute shows on an element whose `disabled=` is
    /// `disabled`: its `:disabled` part alone where that is `true`, its
    /// own value alone where it is `false` or not given, and else its own
    /// value with the condition and the part it shows while that holds.
    pub fn held<'e>(&'e self, disabled: Option<&'e Shown>) -> (&'e Shown, Option<(&'e Expr, &'e Shown)>) {
        match (disabled, &self.disabled) {
            (Some(Shown::Bound(condition) | Shown::Fixed(condition)), Some(part)) => match condition.kind {
                ExprKind::Boolean(true) => (part, None),
                ExprKind::Boolean(false) => (&self.value, None),
                _ => (&self.value, Some((condition, part))),
            },
            _ => (&self.value, None),
        }
    }
}

/// What an attribute gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// Read as the view runs: it reads a prop, a state or a derive of the
    /// component. Its type is its own: no table fixes one.
    Bound(Expr),
    /// Fixed when the plan is made: what is written out, a literal, an
    /// enum value, or a list or shape of them.
    Fixed(Expr),
    /// A length written as a share of its container: `50%`, as `50`.
    Percent(f64),
    /// A color written out: `#1d1d1f`, or `light-dark(#f6f8f7, #0d1214)`.
    Color(Colors),
    /// A gradient behind a box, written out: `"linear-gradient(90deg,
    /// ink, #ff8a00)"`, in the one form `primer_plan::property::gradient::text` writes,
    /// each color `#` and its hex digits, once in light and once in dark
    /// where a stop's color differs between them, with the stops that keep
    /// the engine's mix between two alphas on CSS's
    /// (`primer_plan::property::gradient::premultiplied`) written in both.
    Gradient(Colors),
    /// A shadow under a box, written out: `"0 4 12 #00000040"` or `"none"`,
    /// in the one form `primer_plan::property::shadow::text` writes, its color `#` and
    /// its hex digits, once in light and once in dark where the color
    /// differs between them.
    Shadow(Colors),
    /// An `inset` shadow (`profile = "app"` only), carrying the same canonical
    /// `shadow::text` geometry/color without changing `primer-plan`'s outer
    /// shadow parser for `profile = "experience"`.
    InsetShadow(Colors),
    /// A CSS element `filter:` chain in canonical CSS text (once for light and
    /// once for dark when a `drop-shadow(...)` color differs by scheme).
    Filter(Colors),
    /// A CSS `backdrop-filter:` chain in canonical CSS text.
    BackdropFilter(Colors),
    /// A length that reads the safe area or the person's text size:
    /// `env(safe-area-inset-top)`, `1.5rem`, or a `calc()` over one. The
    /// machine works it out as the view runs and writes it as a number.
    /// The tree is shared: each element, side and style that takes it
    /// holds the one the checker read ([`Tree`]).
    Length(Tree),
    /// A word a property takes, written bare or quoted: `center`.
    Keyword(String),
    /// A token of the theme: `ink`.
    Token(TokenId),
    /// The sides of a box, written quoted: `"64 24 34"`, each part in
    /// order, as CSS reads one to four. The checker places each side on
    /// its own longhand, as it does [`Shown::Apart`]'s, so no element or
    /// use the checker gives holds one.
    Sides(Vec<Length>),
    /// The sides of a box, written quoted, where one or more reads the
    /// safe area (`"calc(env(safe-area-inset-top) + 24) 24 24"`): each part
    /// in order, as it is written alone. The checker places each side on
    /// its own longhand (`padding-top`, ...) where the property is placed,
    /// so no element or use the checker gives holds one.
    Apart(Vec<Shown>),
    /// What one of two styles gives, chosen as the view runs: `class=(if
    /// on then CardOn else Card)`, for a property they do not agree on.
    Chosen { condition: Expr, then: Box<Shown>, otherwise: Box<Shown> },
    /// Nothing: the style chosen does not set the property, so it is the
    /// element's own default, as it is with no style.
    Unset,
    /// `transition="opacity 200ms ease-out, scale 400ms -primer-spring(0.3)"`:
    /// how a change of each property it covers eases, in the order
    /// written; empty for `none`.
    Transition(Vec<Eased>),
}

/// One part of a value of several: a number of points or a percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Points(f64),
    Percent(f64),
}
