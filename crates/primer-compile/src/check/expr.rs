//! Expressions: what each name denotes, and the type of every expression.
//!
//! A value is typed once, where it is written, against the type its place
//! needs when the place says (`want`). Every form with parts hands a type
//! on to each part, by one table ([`Checker::typed`]). `none` and an empty
//! list take their type from their place, and so does a form that only
//! hands its place's type on, when every part does (`placeless`). Where
//! two values sit side by side (`==`, the comparisons, arithmetic)
//! and one of them takes its type from its place, the other is typed
//! first and gives it. Values that must agree with no declared type (a
//! list's items, an `if`'s branches, a `match`'s cases) are typed with
//! those that give their own type first, and joined, so their order
//! changes nothing (`agree`).
//!
//! Each function here recurses once a level of the expression tree, which
//! the reader built no deeper than [`crate::limits::MAX_DEPTH`].

use crate::hashed::{HashMap, HashSet};
use std::borrow::Cow;

use super::expected::{Condition, Expected, Need, Operand, Part, Plain, Set, Want};
use super::names::ValueWord;
use super::router::{Handed, holds_router, router_held, row_entry};
use super::near::{Missing, Needs, Pick, Reads, Role, Said, Stray, Takes, Unknown, Verdict, What, given_each, listed};
use super::scope::Matched;
use super::steps::Awaits;
use super::types::{Fit, Use, bare, fits, is_poison, may_use, optional, poison};
use super::{Checker, Class, Cx, Item, Member, Site};
use crate::checked::{self as out, Call, EntryField, EnumId, Expr, ExprKind, Key, Read, RouterCall, To, Ty};
use crate::refusals::{self as ids, Kind, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Operator, Side, Span};
use crate::limits::{MAX_LISTED, MAX_NAME_BYTES};
use crate::words;
use primer_plan::limits::MAX_ARMS;

/// What a name read in an expression denotes, found without refusing.
#[derive(Debug, Clone, Copy)]
pub(super) enum Found {
    Local(usize),
    Member(Member),
    Item(Item),
    Nothing,
}

/// What is written where a place wants one of an enum's values, and is
/// none of them ([`Checker::not_member`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum NotMember<'w> {
    /// A bare word that names nothing in reach.
    Bare(&'w str),
    /// Quoted text, where the place needs the enum.
    Quoted(&'w str),
    /// Quoted text compared with a value of the enum.
    Compared(&'w str),
}

/// What an attribute that takes one of a few quoted words is given in
/// place of one of them ([`Checker::attribute_word`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoWord {
    /// Refused where it is written.
    Refused,
    /// A value worked out, which the attribute refuses itself: the plan
    /// fixes its word, so the word is written out.
    WorkedOut,
}

/// Which declared names a lookup is among, by where the name is written
/// ([`super::names`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum Space {
    /// Where a value or a line is written: every declared name.
    Value,
    /// Where a type is written: the shapes.
    Type,
}

/// What a call's arguments are handed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Callee {
    Function(usize),
    Extern(usize),
    Send(usize),
    /// An event, whose values a test's `event` step gives by name.
    Event(usize),
}

/// The read [`Checker::source_read_line`] writes for a source named bare.
enum SourceLine {
    /// `resource who: Customer = customer()`, the shape it states, and
    /// the field to read, `who.plan`.
    Shape { line: String, shape: String, read: String },
    /// `resource pro = access("pro")`, and the read, `pro`.
    Named { line: String, read: String },
}

/// Where one argument goes.
#[derive(Debug, Clone)]
enum Target<'a> {
    Parameter(usize),
    /// A value written in order past the last parameter.
    Overflow,
    /// A name that is no parameter.
    /// The name it may have been meant to be is in the pick.
    Unknown(&'a str, Pick<'a>),
    Twice(&'a str),
}

/// A call's arguments, bound.
pub(super) struct Bound {
    pub arguments: Vec<out::Argument>,
}

impl<'a> Checker<'a> {
    /// An expression, checked against the type its place needs, for the
    /// reason `expected` gives.
    pub(super) fn value(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, want: &Ty, expected: Expected<'a>) -> Expr {
        self.value_used(cx, expr, want, Use::Value, expected)
    }

    /// As [`Self::value`], used as `used` says.
    pub(super) fn value_used(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, want: &Ty, used: Use, expected: Expected<'a>) -> Expr {
        let got = self.used(cx, expr, Some(Want::new(want, expected)), used);
        if self.fit(cx, want, &got, Some(expr), &expected) {
            return turned(want, got);
        }
        got
    }

    /// A condition: a boolean.
    pub(super) fn condition(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, condition: Condition) -> Expr {
        self.value(cx, expr, &Ty::Boolean, Expected::by(Plain::Condition(condition)))
    }

    /// Whether a plain value where `want` is wanted must be wrapped in
    /// `some(…)`: `want` is an option and the place does not take a plain
    /// value.
    pub(super) fn needs_some(&self, want: &Ty, expected: &Expected<'_>) -> bool {
        matches!(want, Ty::Optional(_)) && !expected.takes_plain(&|file| self.files.get(file).is_some_and(|info| info.is_library()))
    }

    /// Whether a plain value written where `want` is wanted must be wrapped
    /// in `some(…)`.
    fn want_needs_some(&self, want: Option<Want<'_, '_>>) -> bool {
        match want {
            Some(Want::Need(need)) => self.needs_some(need.ty, &need.expected),
            Some(Want::StrictHint(ty)) => matches!(ty, Ty::Optional(_)),
            Some(Want::Hint(_)) | None => false,
        }
    }

    /// Refuses a value that does not fit its place, with what the place
    /// expects and why ([`Expected`]). `written` is the value as written,
    /// when the place has it. Whether it fits.
    pub(super) fn fit(&mut self, cx: &Cx<'a>, want: &Ty, got: &Expr, written: Option<&syn::Expr>, expected: &Expected<'a>) -> bool {
        // A plain value where an option is wanted is written `some(…)`.
        if let Ty::Optional(inner) = want {
            let plain = !matches!(got.ty, Ty::Optional(_)) && !is_poison(&got.ty);
            if plain && self.fits_value(inner, &got.ty) == Fit::Yes && self.needs_some(want, expected) {
                self.value_needed(cx.file(), got.span, want, false);
                return false;
            }
        }
        let (kind, maybe) = match self.fits_value(want, &got.ty) {
            Fit::Yes => return true,
            Fit::Unguarded => (ids::OPTIONAL_UNGUARDED, true),
            Fit::No => (ids::TYPE_MISMATCH, false),
        };
        if *want == Ty::Boolean && self.empty_asked(cx.file(), got) {
            return false;
        }
        let refused = self.expected(expected, want, &got.ty, cx.file(), written, maybe, cx.quoted());
        let fix = self.typed_where_declared(cx, want, got).unwrap_or(refused.fix);
        let mut found = Raised::new(cx.file(), got.span, kind, refused.message, fix);
        found.write = refused.write;
        found.also.extend(refused.also); // unmetered: at most one
        found.path = refused.path;
        self.raise(found);
        false
    }

    /// Refuses a plain value at `at` where an option, `want`, is wanted, or
    /// one `compared` with an option (`option.value_needed`): it is
    /// written `some(…)`, which the edit writes around it when it is on
    /// one line.
    fn value_needed(&mut self, file: usize, at: Span, want: &Ty, compared: bool) {
        use words::{NONE, SOME};
        let shown = self.show(want);
        let a = super::article(&shown);
        let written = self.written_at(file, at).filter(|text| !text.contains('\n'));
        let message = match (compared, written) {
            (true, Some(text)) => format!("this is compared with {a} `{shown}`, which is `{SOME}(…)` or `{NONE}`, and `{text}` is neither"),
            (true, None) => format!("this is compared with {a} `{shown}`, which is `{SOME}(…)` or `{NONE}`, and this value is neither"),
            (false, Some(text)) => format!("{a} `{shown}` is `{SOME}(…)` or `{NONE}`, and `{text}` is neither"),
            (false, None) => format!("{a} `{shown}` is `{SOME}(…)` or `{NONE}`, and this value is neither"),
        };
        let by = if compared { Written::ComparedNeedsSome } else { Written::ValueNeeded };
        let fix = match written {
            Some(text) => Remedy::written(by, format!("Write `{SOME}({text})` in place of `{text}`.")),
            None => ids::OPTION_VALUE_NEEDED.remedy(),
        };
        let write = written.map(|text| ids::Edit { at, text: format!("{SOME}({text})") });
        self.raise(Raised { write, ..Raised::new(file, at, ids::OPTION_VALUE_NEEDED, message, fix) });
    }

    /// The fix of a state read where an enum is wanted, whose type was
    /// worked out from its start, quoted text one of the enum's values:
    /// the type written where the state is declared, with its start, as
    /// `state plan: enum<"annual", "monthly"> = "annual"`. None for any
    /// other value, which keeps the place's own fix.
    fn typed_where_declared(&self, cx: &Cx<'a>, want: &Ty, got: &Expr) -> Option<Remedy> {
        let (&Ty::Enum(of), Ty::Text, ExprKind::Read(Read::State(state))) = (want, &got.ty, &got.kind) else { return None };
        let info = cx.component().and_then(|component| self.components.get(component))?;
        let syntax = info.state_syntax.get(*state).copied()?;
        let syn::ExprKind::Text(start) = &syntax.value.kind else { return None };
        if syntax.is.is_some() || self.member_of(of, start).is_none() {
            return None;
        }
        let (name, shown) = (syntax.name.text.as_str(), self.show(want));
        let start = words::quoted(start)?;
        let state_word = words::STATE;
        Some(Remedy::written(Written::MismatchAtDeclaration, format!("Write the type where `{name}` is declared: `{state_word} {name}: {shown} = {start}`.")))
    }

    /// A type as an author writes it, for a message.
    pub(super) fn show(&self, ty: &Ty) -> String {
        match ty {
            Ty::Number => words::NUMBER.to_string(),
            Ty::Boolean => words::BOOLEAN.to_string(),
            Ty::Text => words::STRING.to_string(),
            Ty::Duration => words::DURATION.to_string(),
            Ty::Moment => words::MOMENT.to_string(),
            // In the order written at the place that holds it.
            Ty::Enum(enumeration) => {
                let members: Vec<String> = self
                    .meter
                    .each(self.written_members(*enumeration))
                    .map(|member| {
                        self.meter.charge(member.len());
                        words::quoted(member).unwrap_or_default()
                    })
                    .collect();
                format!("{}{}{}{}", words::ENUM, words::ENUM_OPEN, members.join(", "), words::ENUM_CLOSE) // unmetered: each member charged as it is quoted
            }
            Ty::Shape(shape) => self.shapes.get(shape.0).map_or_else(String::new, |info| info.syntax.name.text.clone()),
            Ty::TaggedEnum(decl) => self.tagged_enums.get(decl.0).map_or_else(String::new, |info| info.syntax.name.text.clone()),
            Ty::List(inner) => format!("{}[]", self.show(inner)),
            Ty::Optional(inner) => format!("{}{}{}{}", words::OPTION, words::ENUM_OPEN, self.show(inner), words::ENUM_CLOSE),
            Ty::Map { key, value } => {
                let Key::Enum(enumeration) = key;
                let key = self.show(&Ty::Enum(*enumeration));
                format!("{}({key}, {})", words::MAP, self.show(value))
            }
            Ty::Action(takes) => match takes.as_slice() {
                [] => words::ACTION.to_string(),
                takes => {
                    let takes: Vec<String> = takes.iter().map(|take| self.show(take)).collect(); // unmetered: at most one value
                    format!("{}({})", words::ACTION, takes.join(", ")) // unmetered: at most one value
                }
            },
            Ty::Router => words::ROUTER_TYPE.to_string(),
            Ty::Place => words::LOCATION.to_string(),
            Ty::Entry => words::ENTRY_TYPE.to_string(),
            Ty::Params => "params".to_string(),
            Ty::Stated => "a shape the call states".to_string(),
            // Never shown: a message about a refused value is not given.
            Ty::Refused => String::new(),
        }
    }

    /// An expression, typed, used as a value. `want` is the type its place
    /// needs, when the place says; the caller checks the fit.
    pub(super) fn expr(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, want: Option<Want<'_, 'a>>) -> Expr {
        self.used(cx, expr, want, Use::Value)
    }

    /// An expression, typed, and refused when it is an action used as
    /// [`may_use`] does not allow. Every expression the checker types comes
    /// through here, each part of one too, so no action is used as a value
    /// anywhere. What is refused stands for itself, typed as refused.
    ///
    /// Each expression typed charges the meter one unit; once it is spent,
    /// an expression stands for what was refused and nothing in it is
    /// typed.
    ///
    /// Every expression is the one gate for how deep a type worked out
    /// from a value is: one whose deepest value is more levels deep than a
    /// value may be is refused (`limit.type_nesting`, [`Self::too_deep`])
    /// where it is written, and stands for what was refused. Its parts
    /// came through here first, so only its own level can pass the bound:
    /// a `some`, a list written out, a shape made, a call's result, the
    /// one type of an `if`'s branches or a `match`'s cases, an
    /// item, a field and a read each ask it here.
    ///
    /// Every expression is also the one gate for where an entry of the
    /// stack or a router comes from: a value whose type holds one, however
    /// deep, is refused (`entry.value`, `router.value`) unless its kind is
    /// one that may give one ([`origin`]). A host's value is not one. And it is where a router held in a list, an
    /// optional or a map is refused (`router.value`), at the innermost
    /// value that holds it: a router is handed by itself.
    pub(super) fn used(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, want: Option<Want<'_, 'a>>, used: Use) -> Expr {
        self.meter.note_span(cx.file(), expr.span);
        if !self.meter.charge(1) {
            return super::poisoned(expr.span);
        }
        self.typing = self.typing.saturating_add(1);
        let got = self.typed(cx, expr, want);
        self.typing = self.typing.saturating_sub(1);
        if let Some(message) = self.too_deep(&got.ty) {
            self.refuse(cx.file(), got.span, ids::LIMIT_TYPE_NESTING, message, ids::LIMIT_TYPE_NESTING.remedy());
            return super::poisoned(got.span);
        }
        if !is_poison(&got.ty) && origin(&got.kind) == Origin::Never {
            let router = holds_router(&got.ty);
            if router || self.holds_entry(&got.ty) {
                self.handed_refused(cx.file(), got.span, router, Handed::Taken);
                return super::poisoned(got.span);
            }
        }
        // A location stands only where one is handed: a change of the
        // router, a prop, what an action receives.
        if got.ty == Ty::Place && !want.is_some_and(|want| *want.ty() == Ty::Place) {
            self.ruled(cx.file(), got.span, ids::LOCATION_VALUE, ids::LOCATION_VALUE.remedy());
            return super::poisoned(got.span);
        }
        if router_held(&got.ty) && !is_poison(&got.ty) {
            let mut inner = false;
            got.each_part(&mut |part| inner |= router_held(&part.ty));
            if !inner {
                self.handed_refused(cx.file(), got.span, true, Handed::Held);
            }
            return super::poisoned(got.span);
        }
        if may_use(&got.ty, used) {
            return got;
        }
        let message = "this is an action: a line runs it and a route's row hands one on, and nothing else is done with one".to_string();
        self.refuse(cx.file(), got.span, ids::ACTION_HELD, message, ids::ACTION_HELD.remedy());
        Expr { ty: poison(), ..got }
    }

    /// Types one expression against `want`, what its place hands it when
    /// the place says: a type it requires ([`Want::Need`]), or one handed
    /// on only to help type a value that takes its type from its place
    /// ([`Want::Hint`]), which nothing is refused against. This is the one
    /// table of what each form hands its parts (PROVISIONAL, UNIV-6445). A
    /// part that is the value of the place is handed `want` as it came, a
    /// need with the part added to its path; a part whose type is not the
    /// form's own is handed a hint at most:
    ///
    /// - a list `[a, b]`: each item the element of `want` (`T` of a `T[]`
    ///   or `option<T[]>`), a need for an item; with none, the items agree
    ///   ([`Self::agree`]).
    /// - `c ? a : b` and each case of a `match`: each branch
    ///   `want`, a need for a branch or a case; with none, they agree.
    /// - `some(a)`: a hint of `want` without its option.
    /// - `a == b`, `a != b` and the orderings: the side that gives its own
    ///   type is typed first, in either order, and the other is handed a
    ///   hint of it; `==` and `!=` then refuse a side written `none` beside
    ///   a value that is never `none`.
    /// - `+ - * / %`: a hint of `want` to the left and of the left's type
    ///   to the right, or the other way round when only the left takes its
    ///   place's type; `-a`: a hint of `want` to `a`. Their result is
    ///   another type than their parts' (a moment less a moment is a
    ///   duration), so what the place needs is never a part's need: the
    ///   operator's own table refuses the parts.
    /// - a call: each argument its parameter's type, a handed enum's named
    ///   arguments that enum ([`Self::arguments`]); a shape written out:
    ///   each field value its field's type.
    /// - `m[k]`: `k` the map's key enum, or a number for a list.
    /// - `not a`, `a and b`, `a or b`: each a boolean.
    /// - `a.b` and a template's values: nothing; each gives its own type.
    ///
    /// The places that start it: a state start, an assignment, a prop or
    /// route fill, a function's body and a call's argument hand their
    /// declared type; an optional place hands its whole type, and its
    /// inner type reaches each part through [`bare`]. The match below has
    /// no arm for "anything else", and neither has [`Self::placeless`], so
    /// a new form is written into both.
    fn typed(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, want: Option<Want<'_, 'a>>) -> Expr {
        let span = expr.span;
        let typed = |ty: Ty, kind: ExprKind| Expr { span, ty, kind };
        match &expr.kind {
            syn::ExprKind::Number(number) => typed(Ty::Number, ExprKind::Number(*number)),
            syn::ExprKind::Boolean(value) => typed(Ty::Boolean, ExprKind::Boolean(*value)),
            // Quoted text where an enum is wanted is one of its members.
            // Where the place needs the enum, any other text is refused
            // (`enum.not_member`); where it only hints it, the text is
            // text, and the form around it says whether text fits.
            syn::ExprKind::Text(text) => match want.map(|want| bare(want.ty())) {
                Some(&Ty::Enum(of)) => match self.member_of(of, text) {
                    Some(value) => typed(Ty::Enum(of), ExprKind::Read(Read::Value { of, value })),
                    None => match want {
                        Some(Want::Need(need)) => {
                            // The place by its name, where the value is the
                            // whole of what the declaration sets.
                            let whole = need.expected.path().next().is_none();
                            let place = need.expected.declaration().filter(|_| whole).map(|(_, name)| format!("`{}`", name.text));
                            let wrap = self.needs_some(need.ty, &need.expected);
                            self.not_member(cx.file(), span, NotMember::Quoted(text), of, place, wrap);
                            super::poisoned(span)
                        }
                        _ => typed(Ty::Text, ExprKind::Text(text.clone())),
                    },
                },
                _ => typed(Ty::Text, ExprKind::Text(text.clone())),
            },
            syn::ExprKind::Duration { count, unit } => {
                let duration = syn::Duration { span, count: *count, unit: *unit };
                typed(Ty::Duration, ExprKind::Duration(duration))
            }
            syn::ExprKind::Time { .. } => self.refused_with(
                cx,
                span,
                ids::NUMBER_INTO_WORD,
                "a length of time here is a whole number and its unit, such as `1500ms` or `2s`".to_string(),
                ids::NUMBER_INTO_WORD.remedy(),
            ),
            syn::ExprKind::Percent(_) => self.refused(cx, span, ids::VALUE_MISPLACED, "a percent is a length in a view; a number here is written `0.5`"),
            syn::ExprKind::Rem(rems) => {
                let message = format!("`{rems}{}` is a length of the look, written in quotes as a length's value in a style or on a tag: logic cannot read it", words::REM);
                self.refused_with(cx, span, ids::ENV_IN_LOGIC, message, ids::ENV_IN_LOGIC.remedy())
            }
            syn::ExprKind::Color(_) => self.refused(cx, span, ids::VALUE_MISPLACED, "a color is read only in a view"),
            syn::ExprKind::TimeOfDay { .. } => {
                let message = format!("a time of day is read only in `{}({} …)`", words::AFTER, words::NEXT);
                self.refused(cx, span, ids::VALUE_MISPLACED, &message)
            }
            syn::ExprKind::Lambda { .. } => self.refused(cx, span, ids::VALUE_MISPLACED, "a value with `=>` is read only in a view"),
            syn::ExprKind::Template(parts) => self.template(cx, span, parts),
            syn::ExprKind::None => self.none_expr(cx, span, want),
            syn::ExprKind::Name(name) => self.read_name(cx, span, name, want, None),
            syn::ExprKind::List(items) => self.list(cx, span, items, want),
            syn::ExprKind::Field { of, name, optional } => self.field(cx, expr, of, name, *optional),
            // The key its map's enum; the value is the map's.
            syn::ExprKind::Index { of, index, at } => self.index(cx, span, of, index, *at),
            // Each argument its parameter's type; the value is the callee's.
            // `path(…)` where a location is handed, as a prop or what an
            // action receives.
            syn::ExprKind::Call { name, arguments } if name.text == words::PATH && want.is_some_and(|want| *want.ty() == Ty::Place) && self.router_name().is_some() && !self.authors_own(cx, words::PATH) => {
                self.path_call(cx, span, arguments).unwrap_or_else(|| super::poisoned(span))
            }
            // `some(v)` and `first(xs)`, where no name of the author's own
            // takes the word.
            syn::ExprKind::Call { name, arguments } if self.option_word(cx, &name.text) => {
                self.option_call(cx, span, name, arguments, want)
            }
            syn::ExprKind::Call { name, arguments } => self.call(cx, span, name, arguments, want),
            syn::ExprKind::QualifiedCall { target, name, arguments } => self.qualified_call(cx, span, target, name, arguments),
            syn::ExprKind::Is { value, qualifier, variant } => self.is_variant_expr(cx, span, value, qualifier.as_deref(), variant),
            syn::ExprKind::Not(inner) => {
                let inner = self.condition(cx, inner, Condition::Not);
                typed(Ty::Boolean, ExprKind::Not(Box::new(inner)))
            }
            syn::ExprKind::Negative(inner) => self.negative_expr(cx, span, inner, want),
            syn::ExprKind::Binary { operator, left, right } => self.binary(cx, span, *operator, left, right, want),
            syn::ExprKind::If { condition, then, otherwise } => self.if_expr(cx, span, condition, then, otherwise, want),
            syn::ExprKind::Match { value, cases, chooser } => self.matching(cx, span, value, cases, chooser, want),
        }
    }

    #[inline(never)]
    fn none_expr(&mut self, cx: &mut Cx<'a>, span: Span, want: Option<Want<'_, 'a>>) -> Expr {
        match want {
            Some(want) if matches!(want.ty(), Ty::Optional(_)) || is_poison(want.ty()) => Expr { span, ty: want.ty().clone(), kind: ExprKind::None },
            Some(Want::Need(need)) => {
                let shown = self.show(need.ty);
                let a = super::article(&shown);
                let message = format!("`{}` stands only where a value may be none, and {a} `{shown}` is needed here", words::NONE);
                let fix = Remedy::written(Written::NoneNever, format!("Write {a} `{shown}` here: this place is never `{}`.", words::NONE));
                let mut found = Raised::new(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
                found.also.extend(self.declared_also(&need.expected)); // unmetered: at most one
                found.path = need.expected.path().collect();
                self.raise(found);
                super::poisoned(span)
            }
            // A hint of a type that is never `none`: `none` is the
            // optional of it, and the form around it says whether a
            // value that may be `none` stands there.
            Some(Want::Hint(ty) | Want::StrictHint(ty)) => Expr { span, ty: optional(ty.clone()), kind: ExprKind::None },
            None => {
                let message = format!("write the type where this is declared: `{}` takes the type of its place, and this place gives none", words::NONE);
                self.refused(cx, span, ids::TYPE_NEEDED, &message)
            }
        }
    }

    #[inline(never)]
    fn negative_expr(&mut self, cx: &mut Cx<'a>, span: Span, inner: &'a syn::Expr, want: Option<Want<'_, 'a>>) -> Expr {
        let inner = self.expr(cx, inner, want.map(Want::hint));
        let ty = match &inner.ty {
            Ty::Number | Ty::Duration => inner.ty.clone(),
            ty if is_poison(ty) => poison(),
            Ty::Optional(_) => {
                self.fit(cx, bare(&inner.ty), &inner, None, &Expected::by(Plain::Operand(Operand::Negative)));
                poison()
            }
            ty => {
                let shown = self.show(ty);
                let message = format!("`-` goes before a number or a duration, and this is {} `{shown}`", super::article(&shown));
                let fix = Remedy::one_of(Written::NegativeType, "Put `-` before ", &[format!("a `{}`", words::NUMBER), format!("a `{}`", words::DURATION)], &format!("; a `{shown}` has no negative."));
                self.refuse(cx.file(), inner.span, ids::TYPE_MISMATCH, message, fix);
                poison()
            }
        };
        Expr { span, ty, kind: ExprKind::Negative(Box::new(inner)) }
    }

    #[inline(never)]
    fn if_expr(&mut self, cx: &mut Cx<'a>, span: Span, condition: &'a syn::Expr, then: &'a syn::Expr, otherwise: &'a syn::Expr, want: Option<Want<'_, 'a>>) -> Expr {
        let condition_expr = self.condition(cx, condition, Condition::Value);
        let branches: [&'a syn::Expr; 2] = [then, otherwise];
        // Each branch is the value of the place, held to what it
        // expects; one that does not fit leaves the `if` refused.
        let mut fit = true;
        let mut branches_typed = match want {
            Some(Want::Need(need)) => {
                let mut out = Vec::new();
                for branch in self.meter.each(branches) {
                    let (value, fits) = self.branch_value(cx, branch, need.within(Part::Branch));
                    fit &= fits;
                    out.push(value);
                }
                out
            }
            Some(hint @ (Want::Hint(_) | Want::StrictHint(_))) => {
                let mut out = Vec::new();
                for branch in self.meter.each(branches) {
                    out.push(self.expr(cx, branch, Some(hint)));
                }
                out
            }
            None => self.agree(cx, &branches, &[], |checker, cx, index, want| match branches.get(index) {
                Some(branch) => checker.expr(cx, branch, want),
                None => super::poisoned(span),
            }),
        };
        let ty = if !fit {
            poison()
        } else {
            self.joined(cx.file(), &branches_typed, |checker, so_far, this| {
                let (so_far, this) = (checker.show(so_far), checker.show(this));
                let (a_so_far, a_this) = (super::article(&so_far), super::article(&this));
                let message = format!("the two branches give {a_so_far} `{so_far}` and {a_this} `{this}`, and an `if` gives one type");
                (message, Remedy::one_of(Written::BranchesOneType, "Give both branches one type: ", &[format!("make this `{this}` {a_so_far} `{so_far}`"), format!("make the other {a_this} `{this}`")], "."))
            })
        };
        if !matches!(want, Some(Want::Need(_))) {
            self.plain_beside_option(cx.file(), &branches_typed, &ty);
        }
        // Each branch turned to the one type the `if` gives.
        let otherwise = turned(&ty, branches_typed.pop().unwrap_or_else(|| super::poisoned(span)));
        let then = turned(&ty, branches_typed.pop().unwrap_or_else(|| super::poisoned(span)));
        Expr {
            span,
            ty,
            kind: ExprKind::If {
                condition: Box::new(condition_expr),
                then: Box::new(then),
                otherwise: Box::new(otherwise),
            },
        }
    }

    /// Refuses what is written here with `kind` and its general remedy,
    /// and stands in for it.
    fn refused(&mut self, cx: &Cx<'a>, span: Span, kind: Kind, message: &str) -> Expr {
        self.refused_with(cx, span, kind, message.to_string(), kind.remedy())
    }

    /// Refuses what is written here with `kind` and the remedy of this
    /// place, and stands in for it.
    pub(super) fn refused_with(&mut self, cx: &Cx<'a>, span: Span, kind: Kind, message: String, fix: Remedy) -> Expr {
        self.refuse(cx.file(), span, kind, message, fix);
        super::poisoned(span)
    }

    fn template(&mut self, cx: &mut Cx<'a>, span: Span, parts: &'a [syn::TemplatePart]) -> Expr {
        let mut out = Vec::new();
        for part in self.meter.each(parts) {
            match part {
                syn::TemplatePart::Text(text) => out.push(out::Part::Text(text.clone())),
                syn::TemplatePart::Value(value) => {
                    let spelled = path_key(value);
                    // What is written in a part is written inside the
                    // template's quotes.
                    cx.quote();
                    let value = self.expr(cx, value, None);
                    cx.unquote();
                    // A template shows no router or entry: what it shows,
                    // or what identifies it.
                    let joined = if holds_router(&value.ty) {
                        Some(true)
                    } else {
                        self.holds_entry(&value.ty).then_some(false)
                    };
                    if let Some(router) = joined {
                        self.handed_refused(cx.file(), value.span, router, Handed::Compared);
                        out.push(out::Part::Value(super::poisoned(value.span)));
                        continue;
                    }
                    match &value.ty {
                        Ty::Number | Ty::Text | Ty::Boolean | Ty::Enum(_) | Ty::Duration | Ty::Moment => {}
                        ty if is_poison(ty) => {}
                        Ty::Optional(_) => {
                            self.fit(cx, bare(&value.ty), &value, None, &Expected::by(Plain::Operand(Operand::Template)));
                        }
                        ty => {
                            let shown = self.show(ty);
                            let message = format!("a template shows a number, a string, a boolean, an enum value or a duration, and this is {} `{shown}`", super::article(&shown));
                            // A field a template shows (text or a number,
                            // `template.not_text`), when the value has one;
                            // and always a function that works out the text.
                            let field = match ty {
                                Ty::Shape(shape) => self.shapes.get(shape.0).and_then(|info| {
                                    info.fields.iter().find(|field| matches!(field.ty, Ty::Text | Ty::Number)).map(|field| field.name.text.as_str()) // unmetered: a shape's own fields, walked once at a refusal
                                }),
                                _ => None,
                            };
                            let mut ways = Vec::new();
                            if let Some(field) = field {
                                let read = spelled.as_deref().map_or_else(|| format!(".{field}"), |spelled| format!("{spelled}.{field}"));
                                ways.push(format!("show one of its fields that is text or a number, such as `${{{read}}}`"));
                            }
                            ways.push(format!("show what a `{}` that takes the `{shown}` and gives a `{}` works out from it", words::FN, words::STRING));
                            let fix = Remedy::one_of(Written::TemplateShowsWhole, "", &ways, ".");
                            self.refuse(cx.file(), value.span, ids::TYPE_MISMATCH, message, fix);
                        }
                    }
                    out.push(out::Part::Value(value));
                }
            }
        }
        Expr { span, ty: Ty::Text, kind: ExprKind::Template(out) }
    }

    fn list(&mut self, cx: &mut Cx<'a>, span: Span, items: &'a [syn::Expr], want: Option<Want<'_, 'a>>) -> Expr {
        // The item type the place hands on: a need of each item, held to
        // what the place expects, or a hint.
        let element = want.and_then(|want| match bare(want.ty()) {
            Ty::List(inner) => Some((inner.as_ref().clone(), want)),
            ty if is_poison(ty) => Some((poison(), want)),
            _ => None,
        });
        if items.is_empty() && element.is_none() {
            return self.refused(cx, span, ids::TYPE_NEEDED, "write the type where this is declared: an empty list takes the type of its place, and this place gives none");
        }
        let held = matches!(element, Some((_, Want::Need(_))));
        let (out, element) = match element {
            // The place gives each item its type.
            Some((element, Want::Need(need))) => {
                let expected = need.expected.within(Part::Item);
                let mut out = Vec::new();
                for item in self.meter.each(items) {
                    out.push(self.value(cx, item, &element, expected));
                }
                (out, element)
            }
            // Each item is handed the hint; the list holds it when every
            // item fits it, and otherwise what the items agree on.
            Some((element, hint @ (Want::Hint(_) | Want::StrictHint(_)))) => {
                let item_hint = match hint {
                    Want::StrictHint(_) => Want::StrictHint(&element),
                    _ => Want::Hint(&element),
                };
                let mut out = Vec::new();
                for item in self.meter.each(items) {
                    out.push(self.expr(cx, item, Some(item_hint)));
                }
                // unmetered: the items were typed and charged just above
                let all_fit = out.iter().all(|item| matches!(self.fits_value(&element, &item.ty), Fit::Yes));
                if all_fit {
                    (out, element)
                } else {
                    let joined = self.joined(cx.file(), &out, |checker, so_far, this| {
                        let (so_far, this) = (checker.show(so_far), checker.show(this));
                        let (a_this, a_so_far) = (super::article(&this), super::article(&so_far));
                        let message = format!("a list holds one type, and this is {a_this} `{this}` where the others are {a_so_far} `{so_far}`");
                        (message, Remedy::written(Written::ListOneType, format!("Write every item of the list as {a_so_far} `{so_far}`.")))
                    });
                    (out, joined)
                }
            }
            // The items agree among themselves.
            None => {
                let written: Vec<&'a syn::Expr> = self.meter.each(items.iter()).collect();
                let out = self.agree(cx, &written, &[], |checker, cx, index, want| match written.get(index) {
                    Some(item) => checker.expr(cx, item, want),
                    None => super::poisoned(span),
                });
                let element = self.joined(cx.file(), &out, |checker, so_far, this| {
                    let (so_far, this) = (checker.show(so_far), checker.show(this));
                    let (a_this, a_so_far) = (super::article(&this), super::article(&so_far));
                    let message = format!("a list holds one type, and this is {a_this} `{this}` where the others are {a_so_far} `{so_far}`");
                    (message, Remedy::written(Written::ListOneTypeHint, format!("Write every item of the list as {a_so_far} `{so_far}`.")))
                });
                (out, element)
            }
        };
        // An item no place held to the list's type is `some(…)` or `none`
        // beside an option.
        if !held {
            self.plain_beside_option(cx.file(), &out, &element);
        }
        // A list of what was refused is refused too, so a chain of lists
        // built on a refusal does not grow.
        if is_poison(&element) {
            return Expr { span, ty: poison(), kind: ExprKind::List(out) };
        }
        // Each item turned to the one type the list holds.
        let out = self.meter.each(out).map(|item| turned(&element, item)).collect();
        // Its depth is asked where every expression is ([`Self::used`]).
        Expr { span, ty: Ty::List(Box::new(element)), kind: ExprKind::List(out) }
    }

    /// What a declared name written at `cx` denotes, without refusing: the
    /// one resolver, which holds declared names only ([`super::names`]: a
    /// word is matched by the place that takes it, and nothing is named
    /// one). The scopes, innermost first: a value the action or function
    /// receives, then in a component its own names (its members and routes
    /// among them), then the file's names and what its `use`s bring in. A
    /// value of an enum is quoted text, never a name. Every place that
    /// gives a declared name a meaning calls this, then says which kinds it
    /// takes there and refuses any other where the name is written.
    ///
    /// Where a type is written ([`Space::Type`]) only shapes are names: the
    /// file's shapes.
    ///
    /// A function's body reads only its parameters and the shapes and
    /// functions of its file.
    ///
    /// Not a scope: a name given to a callee or a row (`id=…`, `ok=…`,
    /// `close=…`), a field read (`product.title`), and a `match` case are
    /// each looked up in that thing's own names.
    ///
    /// A scope whose refused lines may have declared names the reader did
    /// not read (a component's member lines, or the lines at the top of a
    /// file and its `use`s: [`syn::Broken::more`]) hides every scope
    /// outside it: a name not found in it or nearer is broken, whatever an
    /// outer scope holds, since an unread line may have declared it there.
    /// A word of the language is never hidden, and is always itself.
    pub(super) fn find(&self, cx: &Cx<'a>, name: &str, space: Space) -> Found {
        let component = cx.component().and_then(|component| self.components.get(component));
        let file = self.files.get(cx.names());
        let component_lost = component.is_some_and(|info| info.lost);
        let file_lost = file.is_some_and(|info| info.lost || info.brings_broken);
        if let Space::Type = space {
            if component_lost || component.is_some_and(|info| info.broken.contains(name)) {
                return Found::Item(Item::Broken);
            }
            return match file.and_then(|info| info.scope.get(name)) {
                Some(item @ (Item::Shape(_) | Item::TaggedEnum(_) | Item::TypeAlias(_) | Item::Broken)) => Found::Item(*item),
                Some(_) => Found::Nothing,
                None if file_lost => Found::Item(Item::Broken),
                None => Found::Nothing,
            };
        }
        if let Some(&local) = cx.locals.get(name) {
            return Found::Local(local);
        }
        if cx.refused.iter().any(|refused| *refused == name) { // unmetered: an action's few parameters written with no type
            return Found::Item(Item::Broken);
        }
        if let Some(member) = component.and_then(|info| info.members.get(name)) {
            return Found::Member(*member);
        }
        // A member whose line the reader refused.
        if component.is_some_and(|info| info.broken.contains(name)) {
            return Found::Item(Item::Broken);
        }
        // A word is never a declared name, so nothing hides it.
        let hidden = || self.word(cx, name).is_none();
        // An unread member line may have declared the name, which would
        // come before everything outside.
        if component_lost && hidden() {
            return Found::Item(Item::Broken);
        }
        let in_function = matches!(cx.site(), Site::Function(_));
        if let Some(item) = file.and_then(|info| info.scope.get(name)) {
            if !in_function || self.class(*item).is_none_or(function_reads) {
                return Found::Item(*item);
            }
            return Found::Nothing;
        }
        // An unread line at the top may have declared the name.
        if file_lost && hidden() {
            return Found::Item(Item::Broken);
        }
        Found::Nothing
    }

    /// The enum a bare word written where `want` is wanted would be a value
    /// of, quoted: the enum `want` is, or holds as an optional, when the
    /// word is one of its members.
    fn member_written_bare(&self, name: &str, want: Option<&Ty>) -> Option<EnumId> {
        let Some(&Ty::Enum(enumeration)) = want.map(bare) else { return None };
        self.member_of(enumeration, name).map(|_| enumeration)
    }

    /// `value.unquoted` at `at`: `word`, a value of the enum `of`, written
    /// bare where `of` is wanted. The edit quotes it, and wraps it in
    /// `some(…)` when `wrap` is true (an `option<enum<…>>` place that
    /// takes no plain value).
    pub(super) fn value_unquoted(&mut self, cx: &Cx<'a>, at: Span, word: &str, of: EnumId, wrap: bool) -> Expr {
        let shown = self.show(&Ty::Enum(of));
        let quoted = words::quoted(word).unwrap_or_default();
        let text = if wrap { format!("{}({quoted})", words::SOME) } else { quoted };
        let message = if wrap {
            format!("`{word}` is no name here: a value of an `{shown}` is quoted text, and an option of one is `{text}`")
        } else {
            format!("`{word}` is no name here: a value of an `{shown}` is quoted text, `{text}`")
        };
        let fix = Remedy::written(Written::ValueUnquoted, format!("Write `{text}`."));
        let write = Some(ids::Edit { at, text });
        self.raise(Raised { write, ..Raised::new(cx.file(), at, ids::VALUE_UNQUOTED, message, fix) });
        super::poisoned(at)
    }

    /// `enum.not_member` at `at`: what is `written` there is none of the
    /// values of the enum `of`, which the place wants. `place` is what the
    /// message calls the place, "`plan`", or "this value" when `None`. The
    /// message lists every value; with one value spelled near what is
    /// written, the edit writes it, quoted (wrapped in `some(…)` when
    /// `wrap` is true), and otherwise the fix names the first. A value of
    /// more than [`MAX_NAME_BYTES`] bytes is spelled near nothing.
    pub(super) fn not_member(&mut self, file: usize, at: Span, written: NotMember<'_>, of: EnumId, place: Option<String>, wrap: bool) {
        let members: Vec<String> = self.written_members(of).to_vec(); // unmetered: charged as each is quoted below
        let quoted: Vec<String> = self
            .meter
            .each(&members)
            .map(|member| {
                self.meter.charge(member.len());
                words::quoted(member).unwrap_or_default()
            })
            .collect();
        let list = match quoted.split_last() {
            None => String::new(),
            Some((last, [])) => last.clone(),
            Some((last, before)) => format!("{} and {last}", before.join(", ")), // unmetered: each member charged as it is quoted
        };
        let place = place.unwrap_or_else(|| "this value".to_string());
        let (word, message) = match written {
            NotMember::Bare(word) => (word, format!("{place} is one of {list}, each quoted, and `{word}` is none of them")),
            NotMember::Quoted(text) => (text, format!("{place} is one of {list}, and `{}` is not one of them", words::quoted(text).unwrap_or_default())),
            NotMember::Compared(text) => (
                text,
                format!("{place} is one of {list}, and `{}` is not one of them, so the two are never equal", words::quoted(text).unwrap_or_default()),
            ),
        };
        let judged = word.len() <= MAX_NAME_BYTES;
        let mut near_members = self.meter.each(members.iter().zip(quoted.iter())).filter(|(member, _)| judged && super::near::near(word, member)); // unmetered: walked through `each`
        let near_one = match (near_members.next(), near_members.next()) {
            (Some((_, one)), None) => Some(one.clone()),
            _ => None,
        };
        let kind = ids::ENUM_NOT_MEMBER;
        let by = match written {
            NotMember::Bare(_) => Written::ValueNotMember,
            NotMember::Quoted(_) => Written::TextNotMember,
            NotMember::Compared(_) => Written::CompareNotMember,
        };
        let wrapped = |value: String| if wrap { format!("{}({value})", words::SOME) } else { value };
        let (fix, write) = match (near_one, quoted.first()) {
            (Some(near), _) => {
                let text = wrapped(near);
                (Remedy::written(by, format!("Write `{text}`.")), Some(ids::Edit { at, text }))
            }
            (None, Some(first)) => {
                let text = wrapped(first.clone());
                (Remedy::written(by, format!("Write one of them, such as `{text}`.")), None)
            }
            (None, None) => (kind.remedy(), None),
        };
        self.raise(Raised { write, ..Raised::new(file, at, kind, message, fix) });
    }

    /// Whether `word` is spelled near a value of the enum `of`, each value
    /// looked over charged. A word of more than [`MAX_NAME_BYTES`] bytes is
    /// spelled near nothing.
    pub(super) fn near_a_member(&self, of: EnumId, word: &str) -> bool {
        word.len() <= MAX_NAME_BYTES && self.meter.each(self.written_members(of)).any(|member| super::near::near(word, member))
    }

    /// The word `value` gives `worded`, an attribute that takes one of a
    /// few words as quoted text, `fit="cover"`. Quoted text that is none of
    /// them is refused (`enum.not_member`). A bare name that names nothing
    /// in reach of `cx` (a shape's rule, with no `cx`, reads nothing): one
    /// of the words is refused with the edit that quotes it
    /// (`value.unquoted`), and any other word as none of them
    /// (`enum.not_member`). A bare name of one of the words that names
    /// something in reach is read as that, and refused with how to give
    /// the word (`type.mismatch`). Bare `none`, where `"none"` is one of the
    /// words, is the empty value, and refused with the edit that quotes it.
    /// Anything else is worked out, for the attribute to refuse.
    pub(super) fn attribute_word(&mut self, file: usize, cx: Option<&mut Cx<'a>>, worded: words::Worded, value: &'a syn::Expr) -> Result<&'static str, NoWord> {
        let one = |word: &str| worded.position(word).and_then(|at| worded.words.get(at).copied());
        match &value.kind {
            syn::ExprKind::Text(text) => {
                self.meter.charge(text.len());
                match one(text) {
                    Some(word) => Ok(word),
                    None => {
                        self.attribute_not_member(file, value.span, worded, NotMember::Quoted(text), None, true);
                        Err(NoWord::Refused)
                    }
                }
            }
            syn::ExprKind::None if one(words::NONE).is_some() => {
                let message = format!("`{}` takes quoted text, and `{}` here is the empty value, not the word", worded.name, words::NONE);
                let fix = Remedy::written(Written::AttributeNoneUnquoted, format!("Write `{}`.", worded.written(words::NONE)));
                let write = words::quoted(words::NONE).map(|text| ids::Edit { at: value.span, text });
                self.raise(Raised { write, ..Raised::new(file, value.span, ids::VALUE_UNQUOTED, message, fix) });
                Err(NoWord::Refused)
            }
            syn::ExprKind::Name(name) => {
                self.meter.charge(name.len());
                let Some(cx) = cx else { return Err(self.attribute_bare(file, value.span, worded, name)) };
                if self.word(cx, name).is_some() {
                    return Err(NoWord::WorkedOut);
                }
                let found = self.find(cx, name, Space::Value);
                if let Found::Nothing = found {
                    // An unread line may have declared it.
                    if self.refused_may_declare(cx, name) {
                        return Err(NoWord::Refused);
                    }
                    return Err(self.attribute_bare(file, value.span, worded, name));
                }
                if one(name).is_none() {
                    return Err(NoWord::WorkedOut);
                }
                // One of the words, bare, is the name in reach it reads.
                let before = self.refusals.len();
                let read = self.expr(cx, value, None);
                if self.refusals.len() > before {
                    return Err(NoWord::Refused);
                }
                let what = self.denotes(found);
                let what = what.strip_prefix("an ").or_else(|| what.strip_prefix("a ")).unwrap_or(what);
                let mut message = format!("`{}` takes one of {}, and `{name}` is the {what} `{name}`", worded.name, worded.listed("and"));
                if !is_poison(&read.ty) {
                    let shown = self.show(&read.ty);
                    message.push_str(&format!(", {} `{shown}`", super::article(&shown)));
                }
                let fix = Self::attribute_names_value(worded, name);
                self.refuse(file, value.span, ids::TYPE_MISMATCH, message, fix);
                Err(NoWord::Refused)
            }
            _ => Err(NoWord::WorkedOut),
        }
    }

    /// `name`, written bare at `at` where `worded` takes one of its words,
    /// naming nothing in reach: one of them is quoted (`value.unquoted`),
    /// and any other word is none of them (`enum.not_member`).
    fn attribute_bare(&mut self, file: usize, at: Span, worded: words::Worded, name: &str) -> NoWord {
        if worded.position(name).is_some() {
            self.attribute_unquoted(file, at, worded, name, name);
        } else {
            self.attribute_not_member(file, at, worded, NotMember::Bare(name), None, true);
        }
        NoWord::Refused
    }

    /// `value.unquoted` at `at`: `word`, one of the words `worded` takes,
    /// written bare there as `written`. The edit quotes it.
    pub(super) fn attribute_unquoted(&mut self, file: usize, at: Span, worded: words::Worded, word: &str, written: &str) {
        let message = format!("`{}` takes quoted text, and `{written}` is written bare", worded.name);
        let fix = Remedy::written(Written::AttributeUnquoted, format!("Write `{}`.", worded.written(word)));
        let write = words::quoted(word).map(|text| ids::Edit { at, text });
        self.raise(Raised { write, ..Raised::new(file, at, ids::VALUE_UNQUOTED, message, fix) });
    }

    /// `enum.not_member` at `at`: what is `written` there is none of the
    /// words `worded` takes. The message lists them. When `alone`, what is
    /// written is the whole value, and with `near`, or else with the one
    /// word spelled near it, the edit writes that word quoted; otherwise
    /// the fix names the first. A word of more than [`MAX_NAME_BYTES`]
    /// bytes is spelled near nothing.
    pub(super) fn attribute_not_member(&mut self, file: usize, at: Span, worded: words::Worded, written: NotMember<'_>, near: Option<&'static str>, alone: bool) {
        let (word, shown) = match written {
            NotMember::Bare(word) => (word, word.to_string()),
            NotMember::Quoted(text) | NotMember::Compared(text) => (text, words::quoted(text).unwrap_or_default()),
        };
        self.meter.charge(word.len());
        let message = if worded.name == words::DETENT {
            // A height is also a number of points or a percent.
            let quoted: Vec<String> = worded.words.iter().map(|word| words::quoted(word).unwrap_or_default()).collect(); // unmetered: a fixed list of words
            format!("a `{}` height is {}, points or a percent, and `{shown}` is none of them", worded.name, quoted.join(", "))
        } else {
            match written {
                NotMember::Bare(_) => format!("`{}` is one of {}, in quotes, and `{shown}` is none of them", worded.name, worded.listed("and")),
                NotMember::Quoted(_) | NotMember::Compared(_) => format!("`{}` is one of {}, and `{shown}` is not one of them", worded.name, worded.listed("and")),
            }
        };
        let judged = alone && word.len() <= MAX_NAME_BYTES;
        let near = near.filter(|_| alone).or_else(|| {
            let mut close = worded.words.iter().filter(|known| judged && super::near::near(word, known)); // unmetered: a fixed list of words
            match (close.next(), close.next()) {
                (Some(one), None) => Some(*one),
                _ => None,
            }
        });
        let (said, write) = match near {
            Some(near) => (format!("Write `{}`.", worded.written(near)), words::quoted(near).map(|text| ids::Edit { at, text })),
            None => (format!("Write one of them, such as `{}`.", worded.example()), None),
        };
        let fix = Remedy::written(Written::AttributeNotMember, said);
        self.raise(Raised { write, ..Raised::new(file, at, ids::ENUM_NOT_MEMBER, message, fix) });
    }

    /// The fix for `name`, one of the words `worded` takes, written bare
    /// where it reads the value of that name in reach: quote it.
    pub(super) fn attribute_names_value(worded: words::Worded, name: &str) -> Remedy {
        Remedy::written(Written::AttributeNamesValue, format!("To give the word, quote it: `{}`.", worded.written(name)))
    }

    /// The word `side` is written as, when it is a bare name and a value
    /// of the enum `other` holds: a name in reach read where the value was
    /// meant.
    fn bare_member<'s>(&self, side: &'s syn::Expr, other: &Ty) -> Option<&'s str> {
        let syn::ExprKind::Name(word) = &side.kind else { return None };
        let Ty::Enum(of) = bare(other) else { return None };
        self.member_of(*of, word).map(|_| word.as_str())
    }

    /// What `found` is, for a refusal that names it: "a state".
    pub(super) fn denotes(&self, found: Found) -> &'static str {
        match found {
            Found::Local(_) => "a value this receives",
            Found::Member(member) => match member {
                Member::Prop(_) => "a prop",
                Member::State(_) => "a state",
                Member::Derive(_) => "a derive",
                Member::Action(_) => "an action",
                Member::Task(_) => "a task",
                Member::Mutation(_) => "a mutation",
                Member::Read(_) => "a resource that asks a source",
            },
            Found::Item(item) => self.class(item).map_or("what was refused", super::denotes_class),
            Found::Nothing => "nothing in reach",
        }
    }

    /// What `name`, written where a declared name is taken, is, for a
    /// refusal: what `found` is, or the word it is when nothing declared is
    /// named so.
    pub(super) fn named(&self, cx: &Cx<'a>, name: &str, found: Found) -> &'static str {
        match (found, self.word(cx, name)) {
            (Found::Nothing, Some(word)) => word.what(),
            _ => self.denotes(found),
        }
    }

    /// A name read as a value: `field` is the field read of it, when one
    /// is.
    fn read_name(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a str, want: Option<Want<'_, 'a>>, field: Option<&'a str>) -> Expr {
        let read = |ty: Ty, read: Read| Expr { span, ty, kind: ExprKind::Read(read) };
        let want_ty = want.map(|want| want.ty());
        let wrap_some = self.want_needs_some(want);
        if let Some(word) = self.word(cx, name) {
            let (message, fix) = match word {
                ValueWord::Since => (
                    format!("`{name}` is called with a moment or a fact, and is not read alone: `{name}(last_seen)`"),
                    Remedy::written(Written::SinceAlone, format!("Call `{name}` with a moment or a fact, in brackets: `{name}(last_seen)`.")),
                ),
                word => (
                    format!("`{name}` is {}, and is not a value", word.what()),
                    Remedy::written(Written::WordNotValue, format!("Read a declared value here, such as a state, a derive or a prop; `{name}` is a word of Nux.")),
                ),
            };
            return self.refused_with(cx, span, ids::NAME_WRONG_ROLE, message, fix);
        }
        let found = self.find(cx, name, Space::Value);
        let verdict = self.read_verdict(cx, span, name, found, field);
        if self.refuse_verdict(cx, span, name, found, verdict) {
            return super::poisoned(span);
        }
        if let Found::Nothing = found {
            // Contextual bare enum case (never shadowing any visible binding):
            if let Some(&Ty::TaggedEnum(enum_id)) = want_ty.map(bare)
                && let Some(expr) = self.bare_tagged_variant_unit(cx, span, name, enum_id)
            {
                return expr;
            }
            // A value of the enum the place wants, written bare: it is
            // quoted text, and a bare word is a name.
            if let Some(of) = self.member_written_bare(name, want_ty) {
                return self.value_unquoted(cx, span, name, of, wrap_some);
            }
        }
        let expr = match found {
            // A local a `case some(v)` declares reads the value matched.
            Found::Local(local) if cx.matched(local).is_some() => return self.read_matched(cx, span, local),
            Found::Local(local) => {
                let ty = cx.local_types.get(local).cloned().unwrap_or_else(poison);
                // In an action, its `let`s follow the values it receives.
                if cx.component().is_some() && local >= cx.received() {
                    read(ty, Read::Let(local.saturating_sub(cx.received())))
                } else {
                    read(ty, Read::Parameter(local))
                }
            }
            Found::Member(member) => {
                if let Some(comp_idx) = cx.component()
                    && !matches!(member, Member::Action(_) | Member::Task(_))
                {
                    let sym = self.member_to_symbol(comp_idx, member);
                    self.record_ref_in_scope(cx.file(), cx.names(), span, sym, crate::refs::RefKind::Read, Some(name));
                }
                let component = cx.component().and_then(|component| self.components.get(component));
                match member {
                    Member::Prop(prop) => {
                        let ty = component.and_then(|info| info.props.get(prop)).map_or_else(poison, |field| field.ty.clone());
                        read(ty, Read::Prop(prop))
                    }
                    Member::State(state) if cx.component().is_some_and(|component| self.is_router_state(component, state)) => read(Ty::Router, Read::State(state)),
                    Member::State(state) => {
                        let ty = component.and_then(|info| info.state_types.get(state)).cloned().flatten();
                        read(ty.unwrap_or_else(poison), Read::State(state))
                    }
                    Member::Derive(derive) => {
                        let ty = component.and_then(|info| info.derive_types.get(derive)).cloned().flatten();
                        if component.and_then(|info| info.derive_server.get(derive)).copied().unwrap_or(false) {
                            cx.server = true;
                        }
                        if !self.in_non_production
                            && let Some(comp_idx) = cx.component()
                            && comp_idx != self.root
                        {
                            let owner = self.capability_owner(cx);
                            self.derive_reads.push((owner, comp_idx, derive));
                        }
                        read(ty.unwrap_or_else(poison), Read::Derive(derive))
                    }
                    Member::Mutation(mutation) => {
                        let ty = component.and_then(|info| info.mutations.get(mutation)).map_or_else(poison, |held| held.ty.clone());
                        let ty = if is_poison(&ty) { ty } else { optional(ty) };
                        read(ty, Read::Mutation(mutation))
                    }
                    Member::Read(asked) => {
                        let answer = component.and_then(|info| info.read_types.get(asked)).cloned().unwrap_or_else(poison);
                        let ty = super::types::read_value(&answer).ty;
                        // What its `when` and arguments read is read too, as
                        // a derive's body is.
                        if component.and_then(|info| info.read_server.get(asked)).copied().unwrap_or(false) {
                            cx.server = true;
                        }
                        read(ty, Read::Asked(asked))
                    }
                    // What a read refuses by what it is ([`Self::read_role`]).
                    Member::Action(_) | Member::Task(_) => return super::poisoned(span),
                }
            }
            Found::Item(item) => match item {
                Item::Fact(fact) => {
                    self.record_ref_in_scope(
                        cx.file(),
                        cx.names(),
                        span,
                        crate::refs::SymbolId::Fact(out::FactId(fact)),
                        crate::refs::RefKind::Read,
                        Some(name),
                    );
                    let info = self.facts.get(fact);
                    if info.is_some_and(|info| info.server) {
                        cx.server = true;
                    }
                    let ty = info.and_then(|info| info.ty.clone());
                    if !self.in_non_production {
                        let owner = self.capability_owner(cx);
                        self.fact_reads.push((owner, fact));
                    }
                    read(ty.unwrap_or_else(poison), Read::Fact(out::FactId(fact)))
                }
                Item::Resource(resource) => {
                    self.record_ref_in_scope(
                        cx.file(),
                        cx.names(),
                        span,
                        crate::refs::SymbolId::HostResource(out::ResourceId(resource)),
                        crate::refs::RefKind::Read,
                        Some(name),
                    );
                    if self.is_app_resource(resource) {
                        if matches!(cx.site(), Site::Steps(_)) {
                            self.steps_reach(cx, span, &format!("`{name}`, which asks where the person is,"));
                            return super::poisoned(span);
                        }
                        if matches!(cx.site(), Site::Operation(_)) {
                            let message = format!("`{name}` is not available inside an `export operation`");
                            return self.refused_with(cx, span, ids::OPERATION_BODY, message, ids::OPERATION_BODY.remedy());
                        }
                        let Some(ty) = self.resources.get(resource).and_then(|info| info.ty.clone()) else {
                            return super::poisoned(span);
                        };
                        return read(ty, Read::Resource(out::ResourceId(resource)));
                    }
                    let info = self.resources.get(resource);
                    if info.is_some_and(|info| info.side == Side::Server) {
                        cx.server = true;
                    }
                    let Some(ty) = info.and_then(|info| info.ty.clone()) else {
                        return super::poisoned(span);
                    };
                    if !self.in_non_production {
                        let owner = self.capability_owner(cx);
                        self.resource_reads.push((owner, cx.file(), span, resource));
                    }
                    read(ty, Read::Resource(out::ResourceId(resource)))
                }
                // What a read refuses by what it is ([`Self::read_role`]).
                Item::Broken
                | Item::Function(_)
                | Item::Shape(_)
                | Item::TaggedEnum(_)
                | Item::TypeAlias(_)
                | Item::Extern(_)
                | Item::Send(_)
                | Item::Event(_)
                | Item::Style(_)
                | Item::Tag(_)
                | Item::Component(_) => return super::poisoned(span),
            },
            // `pending`, `failed` and `failure` read alone, with nothing
            // of that name in reach: each is called with a mutation.
            Found::Nothing if asked_word(name) => {
                let (message, fix) = if name == words::CURRENT {
                    (
                        format!("`{name}` is called with a resource that asks a source, and is not read alone: `{name}(free)`"),
                        format!("Call `{name}` with a resource of the root that asks a source: `{name}(free)`."),
                    )
                } else {
                    (
                        format!("`{name}` is called with a mutation or a resource, and is not read alone: `{name}(bought)`"),
                        format!("Call `{name}` with a mutation of the root: `{name}(bought)`."),
                    )
                };
                let fix = Remedy::written(Written::PendingAlone, fix);
                return self.refused_with(cx, span, ids::NAME_WRONG_ROLE, message, fix);
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    // A word that is none of the values of the enum the
                    // place wants, written bare: spelled near one of them,
                    // that one; otherwise a name in reach spelled near it,
                    // or none of them.
                    let wanted = match want_ty.map(bare) {
                        Some(&Ty::Enum(of)) => Some(of),
                        _ => None,
                    };
                    if let Some(of) = wanted.filter(|&of| checker.near_a_member(of, name)) {
                        checker.not_member(cx.file(), span, NotMember::Bare(name), of, None, wrap_some);
                        return Unknown::Answered;
                    }
                    if checker.foreign(cx.file(), name, || crate::foreign::name(name, span, None)) {
                        return Unknown::Answered;
                    }
                    if checker.visible_token(cx.file(), name).is_some() {
                        let (message, fix) = checker.theme_color_read(cx, name);
                        return Unknown::Whole(message, fix);
                    }
                    let message = if matches!(cx.site(), Site::Function(_)) {
                        format!("nothing a function reads is named `{name}`: a function reads its parameters and other functions")
                    } else if cx.runs_later() {
                        format!(
                            "nothing in reach is named `{name}`: this runs later, on its own, and reads only the component's own members, not what the action it is written in receives"
                        )
                    } else {
                        format!("nothing in reach is named `{name}`")
                    };
                    let fix = checker.unknown_remedy(cx, Takes::Read, name);
                    match wanted {
                        Some(of) => Unknown::NotMember(message, fix, of, wrap_some),
                        None => Unknown::Near(message, fix),
                    }
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.read_verdict(cx, span, near, found, field);
                self.unknown_name(cx, span, name, &[Reads::Name(Takes::Read)], answer, verdict, |_| None);
                return super::poisoned(span);
            }
        };
        expr
    }

    /// A token of the theme read as a value, `token`: a token is written
    /// by its name, in quotes, where a property takes a color, and is no
    /// value an expression reads. The fix names the tag's property when
    /// the read is in a value a tag gives a color ([`Cx::given`]), and
    /// otherwise says where a color goes.
    fn theme_color_read(&self, cx: &Cx<'a>, token: &str) -> (String, Remedy) {
        let quoted = words::quoted(token).unwrap_or_default();
        let message = format!("`{token}` is a theme color, written in quotes where a property takes a color, `{quoted}`; it is not a value an expression can read");
        let fix = match cx.given.as_ref() {
            Some(given) => format!("Write the color in quotes as the property's whole value: `{}={quoted}`.", given.property),
            None => format!("Write `{quoted}` where a property takes a color, in a style or on a tag."),
        };
        (message, Remedy::written(Written::ThemeColorRead, fix))
    }

    /// What a read of `name` at `cx`, at `span`, where the resolver finds
    /// `found`, gives it ([`Verdict`]): in steps, what is out of their
    /// reach ([`Self::steps_read_said`]); then a name of a kind no read
    /// takes ([`Self::read_role`]); anything else is read.
    pub(super) fn read_verdict(&self, cx: &Cx<'a>, span: Span, name: &str, found: Found, field: Option<&str>) -> Verdict {
        if matches!(cx.site(), Site::Steps(_))
            && let Some(said) = self.steps_read_said(span, name, found)
        {
            return Verdict::Refused(said);
        }
        self.read_role(cx, name, found, field).map_or(Verdict::Takes, Verdict::Role)
    }

    /// What a read of `name` at `cx`, where the resolver finds `found`,
    /// says of a name of a kind no read takes ([`Role`]), with `field` the
    /// field read of it, when one is. None for a name a read takes.
    pub(super) fn read_role(&self, cx: &Cx<'a>, name: &str, found: Found, field: Option<&str>) -> Option<Role> {
        let role = |does: String, fix: Remedy| Some(Role { kind: ids::NAME_WRONG_ROLE, does, fix });
        match found {
            Found::Member(Member::Action(_)) => role(
                ": a line of an action runs it, or a stack's row hands it to a prop".to_string(),
                Remedy::one_of(Written::ActionRead, "", &[format!("run `{name}` on a line of an action"), "hand it on where a prop takes an action".to_string()], "; read a value here."),
            ),
            Found::Member(Member::Task(_)) => role(
                ", and a task is not read".to_string(),
                Remedy::written(Written::TaskRead, format!("Read a value here: `{name}` runs its action on its schedule, and holds no value.")),
            ),
            Found::Item(Item::Function(_) | Item::Shape(_)) => {
                role(format!(": it is called, not read: `{name}(…)`"), Remedy::written(Written::CallableRead, format!("Call it with what it takes: `{name}(…)`.")))
            }
            Found::Item(Item::TaggedEnum(decl)) => {
                let example = self.tagged_enums.get(decl).and_then(|info| info.variants.first()).map_or("case", |v| v.syntax.name.text.as_str());
                role(
                    format!(": it is an `{}`, not a value; write one of its cases such as `{name}.{example}`", words::ENUM),
                    ids::NAME_WRONG_ROLE.remedy(),
                )
            }
            Found::Item(Item::Extern(declared)) if self.is_source(declared) => {
                let asked = source_asked();
                // A source that takes nothing answers the same to every
                // resource that asks it: one the root holds, in reach
                // here, is read.
                if let Some(held) = self.held_answer(cx, declared, field) {
                    let read = field.map_or_else(|| held.to_string(), |field| format!("{held}{}{field}", words::DOT));
                    let fix = Remedy::written(Written::SourceReadHeld, format!("Read `{read}` here: `{held}` asks `{name}` in the root."));
                    return Some(Role { kind: ids::NAME_WRONG_ROLE, does: asked, fix });
                }
                Some(match self.source_read_line(declared, name, field) {
                    Some(SourceLine::Shape { line, shape, read }) => Role {
                        kind: ids::NAME_WRONG_ROLE,
                        does: asked,
                        fix: Remedy::written(
                            Written::SourceReadShape,
                            format!("Declare `{} {shape}` with the fields you read, ask it from a resource of the root, `{line}`, and read `{read}` here.", words::SHAPE),
                        ),
                    },
                    Some(SourceLine::Named { line, read }) => Role {
                        kind: ids::NAME_WRONG_ROLE,
                        does: asked,
                        fix: Remedy::written(Written::SourceReadNamed, format!("Ask it from a resource of the root, `{line}`, and read `{read}` here.")),
                    },
                    None => Role {
                        kind: ids::NAME_WRONG_ROLE,
                        does: asked,
                        fix: Remedy::written(
                            Written::SourceRead,
                            format!("Ask it from a resource of the root, `{} free = {name}({})`, and read the resource.", words::RESOURCE, self.source_given(declared)),
                        ),
                    },
                })
            }
            Found::Item(Item::Extern(_)) => role(
                ": it is sent into a mutation, which holds its answer".to_string(),
                Remedy::written(Written::ExternRead, format!("Send it on a line of an action in the root, `{} bought = {name}(…)`, and read the mutation it lands in.", words::SEND)),
            ),
            Found::Item(Item::Send(_)) => role(
                ": a line of an action makes it, and it gives no value".to_string(),
                Remedy::written(Written::SendRead, format!("Make `{name}(…)` on a line of an action in the root, and read a value here.")),
            ),
            Found::Item(Item::Event(_)) => role(
                format!(": the root hears it on an `{}` line, and it is not a value", words::ON),
                Remedy::written(Written::EventRead, format!("Hear `{name}` in the root, `{} {name}` with an action beneath it, and read a value here.", words::ON)),
            ),
            Found::Item(Item::Style(_)) => role(
                format!(": an element takes it with `class={name}`"),
                Remedy::written(Written::StyleRead, format!("Give `{name}` to an element with `class={name}`, and read a value here.")),
            ),
            Found::Item(Item::Component(_)) => role(
                ": a route presents it".to_string(),
                Remedy::written(Written::ComponentRead, format!("Present `{name}` through a route of the root, and read a value here.")),
            ),
            Found::Item(Item::Tag(_)) => role(
                ": it is a tag of the view, written on a line of a view, and it holds no value".to_string(),
                Remedy::written(Written::TagRead, format!("Write `{name}` on a line of a view, with its attributes, and read a value here.")),
            ),
            _ => None,
        }
    }

    /// The parameters of the source declared at `declared`, given by name
    /// as a resource asks it: `ios=…, android=…`.
    fn source_given(&self, declared: usize) -> String {
        // One more than are listed, so that the rest is said as `…`.
        let parameters = self.externs.get(declared).map_or(&[][..], |info| info.syntax.parameters.as_slice());
        let names: Vec<String> = parameters.iter().take(MAX_LISTED.saturating_add(1)).map(|parameter| parameter.name.text.clone()).collect(); // unmetered: at most MAX_LISTED and one more
        given_each(&names)
    }

    /// The resource of the root, in reach at `cx` by its name, that asks
    /// the source `declared` when that source takes nothing, so its answer
    /// is the source's, and that has `field`, when one is read, by the
    /// lookup a read of a field makes ([`Self::shape_field`]): `who`, for
    /// `resource who: Customer = customer()` with `plan` among `Customer`'s
    /// fields. The first such, in the order the resources are written.
    fn held_answer(&self, cx: &Cx<'a>, declared: usize, field: Option<&str>) -> Option<&'a str> {
        let info = self.externs.get(declared)?;
        if !info.signature.parameters.is_empty() {
            return None;
        }
        let root = self.components.get(self.root)?;
        let asks = root.read_syntax.iter().zip(&root.read_sources).zip(&root.read_types).enumerate(); // unmetered: walked through `each` below
        self.meter.each(asks).find_map(|(index, ((asked, source), answer))| {
            let name = asked.name.text.as_str();
            let asks = *source == Some(declared) && matches!(self.find(cx, name, Space::Value), Found::Member(Member::Read(read)) if read == index);
            let has = field.is_none_or(|field| match bare(&super::types::read_value(answer).ty) {
                Ty::Shape(shape) => self.shape_field(shape.0, field).is_some(),
                _ => false,
            });
            (asks && has).then_some(name)
        })
    }

    /// The field of the shape `shape` named `field`, by its place: the one
    /// lookup of a field read by name (`shape.unknown_field` where there is
    /// none).
    fn shape_field(&self, shape: usize, field: &str) -> Option<usize> {
        self.shapes.get(shape).and_then(|info| info.by_name.get(field)).copied()
    }

    /// The name an edit gives the value inside `case some(…)` for a value
    /// matched written `subject`, where `cx` reads. It is [`case_name`]'s,
    /// the last name of its path or `value`, and else that name with
    /// `_value` after it, `here_value` for `r.here`: the first of the two
    /// that is no word of the language, is not `avoid`, and is the value
    /// matched itself or names nothing in reach. None when neither is, and
    /// then no edit is written.
    pub(super) fn case_name_in(&self, cx: &Cx<'a>, subject: &str, avoid: Option<&str>) -> Option<String> {
        let first = case_name(subject);
        let second = format!("{first}_value");
        [first, second].into_iter().find(|name| { // unmetered: two names
            let word = super::names::reserved_for_any().any(|word| word == name) || self.word(cx, name).is_some(); // unmetered: a fixed list of words
            let taken = name != subject && !matches!(self.find(cx, name, Space::Value), Found::Nothing);
            !word && !taken && avoid != Some(name.as_str())
        })
    }

    /// The read to write in the root for a source named bare, `name`, of
    /// the source declared at `declared`, with `field` read of it: for a
    /// source that does not say what it answers and takes nothing, a read
    /// that states a shape, `resource who: Customer = customer()`, and its
    /// field; for one that takes one name as text and answers a value that is no
    /// shape, a read of that name,
    /// `resource pro = access("pro")`. None for any other source, or with
    /// no field read.
    fn source_read_line(&self, declared: usize, name: &str, field: Option<&str>) -> Option<SourceLine> {
        let info = self.externs.get(declared)?;
        let field = field?;
        let parameters = &info.signature.parameters;
        match (&info.answer, parameters.as_slice()) {
            (None, []) => {
                let shipped = self.files.get(info.file).is_some_and(|file| file.shipped && (file.path, name) == crate::library::CUSTOMER);
                let read = if shipped { crate::library::CUSTOMER_READ.to_string() } else { format!("{name}_answer") };
                let shape = super::shape_named_for(name, &[]);
                let line = format!("{} {read}: {shape} = {name}()", words::RESOURCE);
                Some(SourceLine::Shape { line, shape, read: format!("{read}{}{field}", words::DOT) })
            }
            // unmetered: one field's name, read once.
            (Some(answer), [only]) if only.ty == Ty::Text && !matches!(answer, Ty::Shape(_)) && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                Some(SourceLine::Named { line: format!("{} {field} = {name}(\"{field}\")", words::RESOURCE), read: field.to_string() })
            }
            _ => None,
        }
    }

    /// What a field or an index is read of: `field` is the field's name,
    /// for a field.
    pub(super) fn part(&mut self, cx: &mut Cx<'a>, of: &'a syn::Expr, field: Option<&'a str>) -> Expr {
        match &of.kind {
            syn::ExprKind::Name(name) => self.read_name(cx, of.span, name, None, field),
            _ => self.expr(cx, of, None),
        }
    }

    #[inline(never)]
    fn field(
        &mut self,
        cx: &mut Cx<'a>,
        expr: &'a syn::Expr,
        of: &'a syn::Expr,
        name: &'a syn::Name,
        optional_dot: bool,
    ) -> Expr {
        let span = expr.span;
        let written = of;
        // Qualified enum unit variant (`Panel.closed` or `Sheet.closed` through an alias).
        if !optional_dot
            && let Some(enum_id) = self.resolve_tagged_enum_target(cx, of)
        {
            if let syn::ExprKind::Name(qname) = &of.kind {
                self.record_tagged_enum_qualifier(cx, of.span, qname);
            }
            return self.qualified_tagged_variant_unit(cx, span, enum_id, name);
        }
        let of = self.part(cx, of, Some(name.text.as_str()));
        if optional_dot {
            if is_poison(&of.ty) {
                return super::poisoned(span);
            }
            if let Ty::TaggedEnum(enum_id) = of.ty {
                return self.refuse_tagged_enum_field(cx, span, written, enum_id, name.text.as_str());
            }
            if !matches!(of.ty, Ty::Optional(_)) {
                self.question_dot_never(cx, span, written, name);
                return super::poisoned(span);
            }
        }
        // `app.open` from `nux/app` lowers directly to the built-in `AppOpen`
        // presence fact (`Read::AppOpen`), readable on both client and server
        // and accepted by `since(app.open)`.
        if !optional_dot
            && matches!(of.kind, ExprKind::Read(Read::Resource(res)) if self.is_app_resource(res.0))
            && name.text == crate::library::APP_OPEN_FIELD
        {
            return Expr { span, ty: Ty::Boolean, kind: ExprKind::Read(Read::AppOpen) };
        }
        let maybe = matches!(of.ty, Ty::Optional(_));
        if maybe && !optional_dot {
            let subject = super::expected::spelled(written).unwrap_or_else(|| "…".to_string());
            let message = format!("this may be `{}`: take it apart with `{}` before reading `.{}`", words::NONE, words::MATCH, name.text);
            let case = case_name(&subject);
            let fix = Remedy::written(
                Written::OptionalField,
                format!(
                    "Write `{} {subject} {{ {c} {}({case}) => {case}.{}, {c} {none} => … }}`, with the value to use when it is `{none}`.",
                    words::MATCH,
                    words::SOME,
                    name.text,
                    c = words::CASE,
                    none = words::NONE
                ),
            );
            self.refuse(cx.file(), of.span, ids::OPTIONAL_UNGUARDED, message, fix);
        }
        let field_name = name.text.as_str();
        let (field, ty) = match bare(&of.ty) {
            ty if is_poison(ty) => return super::poisoned(span),
            Ty::Shape(shape) => {
                let info = self.shapes.get(shape.0);
                let Some(index) = self.shape_field(shape.0, field_name) else {
                    if self.incomplete_shape(shape.0) {
                        return super::poisoned(span);
                    }
                    let message = format!("`{}` has no field `{field_name}`", self.show(&Ty::Shape(*shape)));
                    let pick = self.pick(field_name, |visit| self.fields_of(shape.0, visit));
                    let at = name.span;
                    let fix = self.unknown_field_fix(*shape, field_name);
                    self.not_in_set(cx.file(), at, at, ids::SHAPE_UNKNOWN_FIELD, message, pick, fix, |checker| checker.fields_listed(shape.0));
                    return super::poisoned(span);
                };
                let ty = info.and_then(|info| info.fields.get(index)).map_or_else(poison, |field| field.ty.clone());
                self.record_ref(
                    cx.file(),
                    name.span,
                    crate::refs::SymbolId::ShapeField { shape: *shape, index },
                    crate::refs::RefKind::Read,
                    None,
                );
                (out::Field::Shape { shape: *shape, index }, ty)
            }
            Ty::Entry => match self.entry_field(cx, name) {
                Some((out::Field::Entry(out::EntryField::Params), _)) if optional_dot => {
                    let message = format!("`?.{field_name}` cannot produce an optional route `params`; take the entry apart with `{}` first", words::MATCH);
                    return self.refused_with(cx, span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                Some(found) => {
                    if matches!(found.0, out::Field::Entry(out::EntryField::Name))
                        && let Some(refs) = self.symbol_refs.as_mut()
                    {
                        refs.record_entry_name_read(cx.file(), span);
                    }
                    found
                }
                None => return super::poisoned(span),
            },
            Ty::Params => match self.entry_param(cx, name, row_entry(cx, &of)) {
                Some(found) => found,
                None => return super::poisoned(span),
            },
            Ty::TaggedEnum(enum_id) => {
                return self.refuse_tagged_enum_field(cx, span, written, *enum_id, field_name);
            }
            ty => {
                let shown = self.show(ty);
                let a = super::article(&shown);
                let message = format!("{a} `{shown}` has no fields");
                let fix = match ty {
                    // A list is read by item: an item past its end is
                    // `none`, which is how a list is asked whether it is
                    // empty.
                    Ty::List(_) => {
                        let has_first = self.option_word(cx, words::FIRST);
                        match super::expected::spelled(written) {
                            Some(list) => {
                                let text = if has_first {
                                    format!(
                                        "Read an item of `{list}` with `{first}({list})` or `{list}.{at}(i)`, each `{none}` past the end: `{first}({list}) == {none}` asks whether it is empty.",
                                        first = words::FIRST,
                                        at = words::AT,
                                        none = words::NONE
                                    )
                                } else {
                                    format!(
                                        "Read an item of `{list}` with `{list}.{at}(i)`, `{none}` past the end: `{list}.{at}(0) == {none}` asks whether it is empty.",
                                        at = words::AT,
                                        none = words::NONE
                                    )
                                };
                                Remedy::written(Written::ListFieldSpelled, text)
                            }
                            None => {
                                let text = if has_first {
                                    format!("Read an item of the list with `{}(…)` or `.{}(i)`, each `{}` past the end.", words::FIRST, words::AT, words::NONE)
                                } else {
                                    format!("Read an item of the list with `.{}(i)`, `{}` past the end.", words::AT, words::NONE)
                                };
                                Remedy::written(Written::ListFieldUnspelled, text)
                            }
                        }
                    }
                    _ => Remedy::written(Written::NoFields, format!("Read `.{field_name}` of a shape; {a} `{shown}` is read whole.")),
                };
                return self.refused_with(cx, span, ids::TYPE_MISMATCH, message, fix);
            }
        };
        if optional_dot {
            return self.optional_field(of, span, field, ty);
        }
        let ty = if maybe { optional(ty) } else { ty };
        Expr { span, ty, kind: ExprKind::Field { of: Box::new(of), field } }
    }

    /// Lowers `of?.field` into nested `match` expressions, flattening chained
    /// `?.` reads into the innermost `some` arm so intermediate receivers keep
    /// direct field paths (for `export operation` and compact bytecode).
    #[inline(never)]
    fn optional_field(&mut self, mut base: Expr, span: Span, field: out::Field, ty: Ty) -> Expr {
        let result_ty = optional(ty.clone());
        let wrap_field = |receiver: Expr| -> Expr {
            let field_read = Expr { span, ty: ty.clone(), kind: ExprKind::Field { of: Box::new(receiver), field } };
            if matches!(ty, Ty::Optional(_)) {
                field_read
            } else {
                Expr { span, ty: result_ty.clone(), kind: ExprKind::As(Box::new(field_read)) }
            }
        };
        let mut cursor = &mut base;
        loop {
            if !self.meter.charge(1) {
                return super::poisoned(span);
            }
            let is_opt_match = matches!(
                &cursor.kind,
                ExprKind::Match { cases, .. }
                    if matches!(
                        cases.as_slice(),
                        [
                            out::Case { pattern: out::Pattern::None | out::Pattern::NotGiven, value: Expr { kind: ExprKind::None, .. }, .. },
                            out::Case { pattern: out::Pattern::Else, .. },
                        ]
                    )
            );
            if !is_opt_match {
                break;
            }
            cursor.span = span;
            cursor.ty = result_ty.clone();
            let ExprKind::Match { cases, .. } = &mut cursor.kind else {
                return super::poisoned(span);
            };
            let [none_case, some_case] = cases.as_mut_slice() else {
                return super::poisoned(span);
            };
            none_case.span = span;
            none_case.value.span = span;
            none_case.value.ty = result_ty.clone();
            some_case.span = span;
            cursor = &mut some_case.value;
        }
        let leaf = std::mem::replace(cursor, Expr { span, ty: result_ty.clone(), kind: ExprKind::None });
        *cursor = match leaf.kind {
            ExprKind::None => Expr { span, ty: result_ty, kind: ExprKind::None },
            ExprKind::As(inner) if !matches!(inner.ty, Ty::Optional(_)) => wrap_field(*inner),
            _ => {
                let id = self.matched.len();
                self.matched.push(None);
                let inner_ty = bare(&leaf.ty).clone();
                let matched_read = Expr { span: leaf.span, ty: inner_ty, kind: ExprKind::Read(Read::Matched(id)) };
                let some_value = wrap_field(matched_read);
                let none_pattern = if !is_poison(&leaf.ty) && self.asked_given(&leaf.ty) {
                    out::Pattern::NotGiven
                } else {
                    out::Pattern::None
                };
                let none_value = Expr { span, ty: result_ty.clone(), kind: ExprKind::None };
                Expr {
                    span,
                    ty: result_ty,
                    kind: ExprKind::Match {
                        value: Box::new(leaf),
                        cases: vec![
                            out::Case { span, pattern: none_pattern, value: none_value, declares: None, bindings: Vec::new() },
                            out::Case { span, pattern: out::Pattern::Else, value: some_value, declares: Some(id), bindings: Vec::new() },
                        ],
                    },
                }
            }
        };
        base
    }

    /// One-line text of `expr` in `file` for lifting into an edit at a new
    /// place: adds parentheses around non-atomic expressions so the lifted
    /// expression keeps its precedence regardless of where it lands.
    pub(super) fn lifted_expr(&self, file: usize, expr: &syn::Expr) -> Option<String> {
        let text = self.written_at(file, expr.span).filter(|text| !text.contains('\n'))?;
        Some(if is_atomic(expr) { text.to_string() } else { format!("({text})") })
    }

    /// Refuses `x?.f` when `x` is never `none` (`option.question_dot`),
    /// offering the `.f` edit when on one line.
    fn question_dot_never(&mut self, cx: &Cx<'a>, span: Span, of: &'a syn::Expr, name: &'a syn::Name) {
        use words::NONE;
        let file = cx.file();
        let line = |checker: &Self, at: Span| checker.written_at(file, at).filter(|text| !text.contains('\n'));
        let subject_shown = self.lifted_expr(file, of);
        let read = subject_shown.as_ref().map(|subject| format!("{subject}.{}", name.text));
        let was = line(self, span);
        let (message, fix) = match (&read, was, &subject_shown) {
            (Some(read), Some(was), Some(subject)) => (
                format!("`{subject}` is never `{NONE}`: read its field with `.` instead of `?.`"),
                format!("Write `{read}` in place of `{was}`: `{subject}` is never `{NONE}`."),
            ),
            (_, _, Some(subject)) => (
                format!("`{subject}` is never `{NONE}`: read its field with `.` instead of `?.`"),
                format!("Read the field with `.`: `{subject}` is never `{NONE}`."),
            ),
            _ => (
                format!("this value is never `{NONE}`: read its field with `.` instead of `?.`"),
                format!("Read the field with `.`: this value is never `{NONE}`."),
            ),
        };
        let fix = Remedy::written(Written::QuestionDotNever, fix);
        let write = read.filter(|_| was.is_some()).map(|text| ids::Edit { at: span, text });
        self.raise(Raised { write, ..Raised::new(file, span, ids::OPTION_QUESTION_DOT, message, fix) });
    }

    fn refuse_tagged_enum_field(
        &mut self,
        cx: &Cx<'a>,
        span: Span,
        written: &'a syn::Expr,
        enum_id: out::TaggedEnumId,
        field_name: &str,
    ) -> Expr {
        let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str()).to_string();
        let carriers: Vec<String> = self
            .tagged_enums
            .get(enum_id.0)
            .map(|info| {
                self.meter
                    .each(&info.variants)
                    .filter(|v| self.meter.each(&v.fields).any(|f| f.name.text == field_name))
                    .map(|v| {
                        let params: Vec<&str> = self.meter.each(&v.fields).map(|f| f.name.text.as_str()).collect();
                        self.meter.charge(params.len());
                        format!("{}({})", v.syntax.name.text, params.join(", ")) // unmetered: charged above
                    })
                    .collect()
            })
            .unwrap_or_default();
        let subject = super::expected::spelled(written).unwrap_or_else(|| "value".to_string());
        let message = if !carriers.is_empty() {
            let first = carriers.first().map(String::as_str).unwrap_or("…");
            self.meter.charge(carriers.len());
            format!(
                "`{enum_name}` is an `{}` and has no direct field `.{field_name}` (only {} carries `{field_name}`); narrow with `{} {} {first} = {subject}` or `{} {subject}`",
                words::ENUM,
                carriers.join(", "), // unmetered: charged above
                words::IF,
                words::CASE,
                words::MATCH,
            )
        } else {
            format!(
                "`{enum_name}` is an `{}` and has no field `.{field_name}`; inspect cases with `{} {}` or `{}`",
                words::ENUM,
                words::IF,
                words::CASE,
                words::MATCH,
            )
        };
        self.refused_with(cx, span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy())
    }

    /// Refuses a read of an item of `of`, an option, written `form`
    /// (`[ ]`, `.at( )` or `first( )`), at `of` (`optional.unguarded`): it
    /// is taken apart with `match` first. `read` is how the list inside is
    /// read in `case some(xs)` (`xs.at(…)`, `first(xs)`); `None` for a
    /// map. No edit: the value to use when it is `none` is the author's.
    fn optional_list_read(&mut self, file: usize, of: &Expr, written: &'a syn::Expr, form: &str, read: Option<String>) {
        use words::{CASE, MATCH, NONE, SOME};
        let message = format!("this may be `{NONE}`: take it apart with `{MATCH}` before reading it with `{form}`");
        let subject = super::expected::spelled(written).unwrap_or_else(|| "…".to_string());
        let way = match read {
            None => format!("Take it apart first: `{MATCH} {subject} {{ {CASE} {SOME}(m) => m[…], {CASE} {NONE} => … }}`, with the value to use when it is `{NONE}`."),
            Some(read) => format!("Write `{MATCH} {subject} {{ {CASE} {SOME}(xs) => {read}, {CASE} {NONE} => {NONE} }}`."),
        };
        let fix = Remedy::written(Written::OptionalIndex, way);
        self.refuse(file, of.span, ids::OPTIONAL_UNGUARDED, message, fix);
    }

    /// Whether `shape` is `nux/store`'s `Product`.
    pub(super) fn is_store_product(&self, shape: out::ShapeId) -> bool {
        self.shapes.get(shape.0).is_some_and(|info| {
            self.files
                .get(info.file)
                .is_some_and(|file| file.shipped && (file.path, info.syntax.name.text.as_str()) == crate::library::PRODUCT)
        })
    }

    /// The fix for an unknown field `field_name` on `shape`: when `shape`
    /// is `nux/store`'s `Product` and the field is `trial_days`, teach
    /// the introductory offer fields to read for a free trial.
    pub(super) fn unknown_field_fix(&self, shape: out::ShapeId, field_name: &str) -> Remedy {
        if field_name == crate::library::TRIAL_DAYS && self.is_store_product(shape) {
            Remedy::here(
                Written::ProductTrialField,
                "Read a free trial from the product's introductory offer with `offer == some(\"free_trial\")`. Its length is `offer_periods` periods, each `offer_units` of `offer_period` (`\"day\"`, `\"week\"`, `\"month\"` or `\"year\"`), so one week free is `\"week\"`, `1`, `1`, and `offer_eligible == some(true)` says this person can take it.",
            )
        } else {
            ids::SHAPE_UNKNOWN_FIELD.remedy()
        }
    }

    /// `of[index]`, or `of.at(index)` (`at`): an item of a list, an
    /// option, or the value of a map at a key, read with `[ ]` alone: a map
    /// read with `.at` is refused ([`Self::map_at`]).
    fn index(&mut self, cx: &mut Cx<'a>, span: Span, of: &'a syn::Expr, index: &'a syn::Expr, at: bool) -> Expr {
        let (written, key) = (of, index);
        let of = self.part(cx, of, None);
        if matches!(of.ty, Ty::Optional(_)) {
            let form = if at { format!(".{}( )", words::AT) } else { "[ ]".to_string() };
            let read = if matches!(bare(&of.ty), Ty::Map { .. }) { None } else { Some(format!("xs.{}(…)", words::AT)) };
            self.optional_list_read(cx.file(), &of, written, &form, read);
        }
        let (index, ty) = match bare(&of.ty).clone() {
            ty if is_poison(&ty) => return super::poisoned(span),
            Ty::List(element) => {
                let index_typed = self.value(cx, index, &Ty::Number, Expected::by(Plain::ListIndex));
                // An option of a list is refused once, above, with a fix
                // that reads the list inside with `.at`.
                if !at && !matches!(of.ty, Ty::Optional(_)) {
                    self.list_index(cx, span, written, key);
                }
                (index_typed, optional(*element))
            }
            Ty::Map { key: Key::Enum(enumeration), value } => {
                // The key is checked first, so a mistake in it is refused
                // whether or not the map is read with `.at`.
                let index = self.value(cx, index, &Ty::Enum(enumeration), Expected::by(Plain::MapKey));
                if at {
                    return self.map_at(cx, span, written, key);
                }
                (index, *value)
            }
            ty => {
                let shown = self.show(&ty);
                let a = super::article(&shown);
                let (form, read) = if at { (format!(".{}( )", words::AT), "a list") } else { ("[ ]".to_string(), "a list or a map") };
                let message = format!("`{form}` reads {read}, and this is {a} `{shown}`");
                let fix = Remedy::written(Written::NotIndexable, format!("Read `{form}` of {read}; {a} `{shown}` is read whole."));
                return self.refused_with(cx, span, ids::TYPE_MISMATCH, message, fix);
            }
        };
        Expr { span, ty, kind: ExprKind::Index { of: Box::new(of), index: Box::new(index) } }
    }

    /// `xs[i]` on a list, written at `span` with the list `list` and the
    /// place `index` (`list.index`): an item of a list is read as an
    /// option, `first(xs)` for `xs[0]` when `first` is not shadowed by the
    /// author's own declaration, and `xs.at(i)` otherwise. The message and
    /// fix omit `first` when the author declared their own. The edit writes
    /// it so when it is on one line.
    fn list_index(&mut self, cx: &Cx<'a>, span: Span, list: &'a syn::Expr, index: &'a syn::Expr) {
        let file = cx.file();
        let line = |checker: &Self, at: Span| checker.written_at(file, at).filter(|text| !text.contains('\n'));
        let has_first = self.option_word(cx, words::FIRST);
        let read = match (line(self, list.span), self.lifted_expr(file, list), line(self, index.span)) {
            (Some(xs), _, Some("0")) if has_first => Some(format!("{}({xs})", words::FIRST)),
            (_, Some(xs), Some(i)) => Some(format!("{xs}.{}({i})", words::AT)),
            _ => None,
        };
        let message = if has_first {
            format!("a list is read with `{}(xs)` or `xs.{}(i)`, each an option, and brackets read a map", words::FIRST, words::AT)
        } else {
            format!("a list is read with `xs.{}(i)`, an option, and brackets read a map", words::AT)
        };
        let was = line(self, span);
        let fix_text = match (&read, was) {
            (Some(read), Some(was)) => Some(format!("Write `{read}` in place of `{was}`.")),
            _ if !has_first => Some(format!("Write `xs.{}(i)` in place of `xs[i]`.", words::AT)),
            _ => None,
        };
        let fix = match fix_text {
            Some(text) => Remedy::written(Written::ListIndex, text),
            None => ids::LIST_INDEX.remedy(),
        };
        let write = read.filter(|_| was.is_some()).map(|text| ids::Edit { at: span, text });
        self.raise(Raised { write, ..Raised::new(file, span, ids::LIST_INDEX, message, fix) });
    }

    /// `m.at(k)` on a map (`map.no_at`), written `map` and `key`: a map
    /// holds a value for every key, so it is read `m[k]`, which the fix
    /// writes with the program's own text. The edit writes `m[k]` in place
    /// when `m.at(k)` is written so on one line; whether it is offered is
    /// decided once the program is checked, by checking it again with the
    /// edit in place ([`super::edits_hold`]).
    fn map_at(&mut self, cx: &Cx<'a>, span: Span, map: &'a syn::Expr, key: &'a syn::Expr) -> Expr {
        let file = cx.file();
        let Some((m, k)) = self.lifted_expr(file, map).zip(self.written_at(file, key.span)) else { // unmetered: two texts, each charged as it is taken
            let message = format!("A map has no `{}`; `m[k]` reads it", words::AT);
            return self.refused_with(cx, span, ids::MAP_NO_AT, message, ids::MAP_NO_AT.remedy());
        };
        let message = format!("A map has no `{}`; `{m}[{k}]` reads it", words::AT);
        let fix = Remedy::written(Written::MapNoAt, format!("Read it with `{m}[{k}]`."));
        let read = format!("{m}[{k}]");
        let write = (self.written_at(file, span) == Some(format!("{m}.{}({k})", words::AT).as_str())).then(|| ids::Edit { at: span, text: read });
        self.raise(Raised { write, ..Raised::new(file, span, ids::MAP_NO_AT, message, fix) });
        super::poisoned(span)
    }

    /// Whether a call of `name` is `some(v)` or `first(xs)`: it is one of
    /// the two, and no function, action, action prop or shape of the
    /// author's own takes the word.
    fn option_word(&self, cx: &Cx<'a>, name: &str) -> bool {
        [words::SOME, words::FIRST].contains(&name) && !self.authors_own(cx, name) && !matches!(self.find(cx, name, Space::Value), Found::Item(Item::Shape(_)))
    }

    /// `some(v)`, an option that holds `v`, and `first(xs)`, the first item
    /// of the list `xs`, an option: each takes one value, in order. `some`
    /// of a value that may be `none` is refused (`option.nested`), `first`
    /// of an option of a list as `xs.at(i)` is (`optional.unguarded`), and
    /// `first` of anything else but a list (`type.mismatch`). `some(v)` is `v`
    /// held as the option, as a value is wherever an option takes it, so
    /// it is written as that is ([`ExprKind::As`]); `first(xs)` is the item
    /// at place 0.
    fn option_call(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a syn::Name, arguments: &'a [syn::Argument], want: Option<Want<'_, 'a>>) -> Expr {
        let word = name.text.as_str();
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{word}`")) {
            return super::poisoned(span);
        }
        let [syn::Argument { name: None, value, .. }] = arguments else {
            let message = format!("`{word}` takes one value, in parentheses: `{word}(…)`");
            return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
        };
        if word == words::FIRST {
            let list = self.part(cx, value, None);
            return match bare(&list.ty).clone() {
                ty if is_poison(&ty) => super::poisoned(span),
                Ty::List(element) => {
                    // An option of a list is refused as `xs.at(i)` on it
                    // is, and read on as the item it would give.
                    if matches!(list.ty, Ty::Optional(_)) {
                        let form = format!("{word}( )");
                        self.optional_list_read(cx.file(), &list, value, &form, Some(format!("{word}(xs)")));
                    }
                    let place = Expr { span, ty: Ty::Number, kind: ExprKind::Number(0.0) };
                    Expr { span, ty: optional(*element), kind: ExprKind::Index { of: Box::new(list), index: Box::new(place) } }
                }
                _ => {
                    let shown = self.show(&list.ty);
                    let a = super::article(&shown);
                    let message = format!("`{word}` gives the first item of a list, and this is {a} `{shown}`");
                    let fix = Remedy::written(Written::FirstNotList, format!("Hand `{word}` a list; {a} `{shown}` has no items."));
                    self.refused_with(cx, value.span, ids::TYPE_MISMATCH, message, fix)
                }
            };
        }
        // The place's type, its option left out, hints the value's.
        let before = self.refusals.len();
        let inner = want.map(|want| bare(want.ty()).clone());
        let held = self.expr(cx, value, inner.as_ref().map(Want::Hint));
        if is_poison(&held.ty) {
            return super::poisoned(span);
        }
        if matches!(held.ty, Ty::Optional(_)) {
            let message = format!("`{word}` holds a value that is never `{}`, and this may be `{0}`: it is an option already", words::NONE);
            let fix = Remedy::written(Written::SomeOfOption, format!("Write the value without `{word}( )`: it is an option already."));
            return self.refused_with(cx, value.span, ids::OPTION_NESTED, message, fix);
        }
        if self.collect_redundant_some
            && !self.edits_off
            && !self.files.get(cx.file()).is_some_and(|file| file.is_library())
            && self.refusals.len() == before
            && let Some(Want::Need(need)) = want
            && let Ty::Optional(inner_ty) = need.ty
            && !is_poison(inner_ty)
            && !matches!(inner_ty.as_ref(), Ty::Stated | Ty::Place)
            && need
                .expected
                .takes_plain(&|file| self.files.get(file).is_some_and(|info| info.is_library()))
            && self.fits_value(inner_ty, &held.ty) == Fit::Yes
        {
            self.redundant_somes.push(out::RedundantSome {
                file: out::FileId(cx.file()),
                call_span: span,
                inner_span: value.span,
                needs_parens: !is_atomic(value),
            });
        }
        Expr { span, ty: optional(held.ty.clone()), kind: ExprKind::As(Box::new(held)) }
    }

    /// A read of the local numbered `local` that a `case some(v)` of a
    /// value or a view declares ([`Matched`]): a read of its id, of the
    /// type of the value matched with its `?` left out. Nothing is
    /// checked again and nothing is copied: the emitter reads the value
    /// the `match` worked out ([`Read::Matched`]).
    fn read_matched(&self, cx: &Cx<'a>, span: Span, local: usize) -> Expr {
        match cx.matched(local) {
            Some(matched) if !matched.refused => Expr { span, ty: matched.ty.clone(), kind: ExprKind::Read(Read::Matched(matched.id)) },
            _ => super::poisoned(span),
        }
    }

    /// Refuses any `..base` spread argument passed to a non-shape call.
    pub(super) fn refuse_spread_arguments(&mut self, file: usize, arguments: &[syn::Argument], what: &str) -> bool {
        let mut refused = false;
        for argument in self.meter.each(arguments) {
            if let Some(spread_span) = argument.spread {
                refused = true;
                let message = format!("`{}` spread is only supported on a `shape` literal, not {what}", words::SPREAD);
                let fix = Remedy::of_form(format!("Remove `{}` and pass explicit arguments to {what}.", words::SPREAD));
                self.refuse(file, spread_span, ids::CALL_ARGUMENTS, message, fix);
            }
        }
        refused
    }

    /// Whether `name` in expression call position resolves to one of the
    /// bounded collection primitives (`find`, `any`, `all`, `count`,
    /// `contains`, `remove`): resolves before `call_verdict` whenever no
    /// callable `fn`, `shape`, or `extern` of that name is in scope, so
    /// `state count = 0`, `derive all`, or `action remove` do not shadow
    /// builtin calls while `nuxie/person::count` and user `fn`/`shape` keep
    /// full precedence.
    fn collection_builtin_word(&self, cx: &Cx<'a>, name: &str) -> Option<&'static str> {
        let builtin = match name {
            words::app::BUILTIN_FIND => words::app::BUILTIN_FIND,
            words::app::BUILTIN_ANY => words::app::BUILTIN_ANY,
            words::app::BUILTIN_ALL => words::app::BUILTIN_ALL,
            words::app::BUILTIN_COUNT => words::app::BUILTIN_COUNT,
            words::app::BUILTIN_CONTAINS => words::app::BUILTIN_CONTAINS,
            words::app::BUILTIN_REMOVE => words::app::BUILTIN_REMOVE,
            words::app::BUILTIN_APPEND => words::app::BUILTIN_APPEND,
            words::app::BUILTIN_TOGGLE => words::app::BUILTIN_TOGGLE,
            _ => return None,
        };
        if matches!(
            self.find(cx, name, Space::Value),
            Found::Item(Item::Function(_) | Item::Shape(_) | Item::Extern(_) | Item::Broken)
        ) {
            return None;
        }
        Some(builtin)
    }

    /// A call that gives a value: a function, a shape written out, a bounded
    /// collection builtin, or `pending(x)`, `failed(x)` or `failure(x)` of a mutation.
    fn call(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a syn::Name, arguments: &'a [syn::Argument], want: Option<Want<'_, 'a>>) -> Expr {
        let text = name.text.as_str();
        if let Some(expr) = self.router_call(cx, span, name, arguments) {
            return expr;
        }
        if let Some(word) = self.word(cx, text) {
            let (message, fix) = match word {
                ValueWord::Since if matches!(cx.site(), Site::Steps(_)) => {
                    self.steps_reach(cx, span, &format!("`{text}`, which reads the person's clock,"));
                    return super::poisoned(span);
                }
                ValueWord::Since if matches!(cx.site(), Site::Operation(_)) => {
                    let message = format!("`{text}` is not available inside an `export operation`");
                    return self.refused_with(cx, span, ids::OPERATION_BODY, message, ids::OPERATION_BODY.remedy());
                }
                ValueWord::Since => return self.since(cx, span, arguments),
                ValueWord::Exit => (
                    format!("`{text}` is {}: it is a line of an action, and gives no value", word.what()),
                    Remedy::written(Written::RequestAsValue, format!("Write `{text}` alone as a line of an action; a value here comes from a function, a shape or a name read.")),
                ),
            };
            return self.refused_with(cx, span, ids::NAME_WRONG_ROLE, message, fix);
        }
        if let Some(builtin) = self.collection_builtin_word(cx, text) {
            return self.collection_builtin_call(cx, span, builtin, arguments, want);
        }
        let found = self.find(cx, text, Space::Value);
        let verdict = self.call_verdict(cx, span, name.span, text, found, arguments);
        if self.refuse_verdict(cx, span, text, found, verdict) {
            return super::poisoned(span);
        }
        match found {
            Found::Item(Item::Function(function)) => {
                self.record_ref_in_scope(
                    cx.file(),
                    cx.names(),
                    name.span,
                    crate::refs::SymbolId::Function(out::FunctionId(function)),
                    crate::refs::RefKind::Call,
                    Some(text),
                );
                self.function_call(cx, span, function, arguments)
            }
            Found::Item(Item::Shape(shape)) => {
                self.record_ref_in_scope(
                    cx.file(),
                    cx.names(),
                    name.span,
                    crate::refs::SymbolId::Shape(out::ShapeId(shape)),
                    crate::refs::RefKind::Construct,
                    Some(text),
                );
                self.shape_literal(cx, span, shape, arguments)
            }
            Found::Item(Item::Broken) => super::poisoned(span),
            // `pending`, `failed` and `failure` are the language's only
            // where nothing called so is in reach.
            _ if asked_word(text) => self.asked(cx, span, text, arguments),
            // `valid` and `problem` read a shape's rules where nothing
            // called so is in reach ([`super::rules`]).
            Found::Nothing if text == words::VALID => self.valid(cx, span, arguments),
            Found::Nothing if text == words::PROBLEM => self.problem(cx, span, arguments),
            Found::Nothing if matches!(text, words::PARSE_DIGITS | words::PARSE_INT | words::PARSE_NUMBER) => {
                self.parse_builtin_call(cx, span, text, arguments)
            }
            Found::Nothing if text == words::LIGHT_DARK => {
                let message = format!(
                    "`{text}()` is a color of the look, written in quotes as the whole of a color's value in a style, on a tag or as a token's: it gives no value here"
                );
                self.refused_with(cx, span, ids::COLOR_LIGHT_DARK, message, ids::COLOR_LIGHT_DARK.remedy())
            }
            Found::Nothing if text == words::ENV => self.env_expr(cx, span, arguments),
            Found::Nothing if text == words::HAS_SLOT => self.has_slot_call(cx, span, arguments),
            Found::Nothing
                if matches!(
                    text,
                    words::app::BUILTIN_LENGTH
                        | words::app::BUILTIN_ABS
                        | words::app::BUILTIN_MAP
                        | words::app::BUILTIN_FILTER
                ) =>
            {
                self.app_builtin_call(cx, span, text, arguments, want)
            }
            Found::Nothing
                if matches!(cx.site(), Site::Operation(_))
                    && matches!(
                        text,
                        words::app::BUILTIN_ROUND
                            | words::app::BUILTIN_SUM
                            | words::app::BUILTIN_SORT_BY
                    ) =>
            {
                self.operation_builtin_call(cx, span, text, arguments)
            }
            Found::Nothing if text == words::CALC => {
                let message = format!("`{text}()` is a length of the look, written in quotes as the whole of a length's value in a style or on a tag: logic cannot read it");
                self.refused_with(cx, span, ids::ENV_IN_LOGIC, message, ids::ENV_IN_LOGIC.remedy())
            }
            Found::Nothing => {
                // Contextual bare enum payload constructor (never shadowing any visible binding or builtin).
                if let Some(&Ty::TaggedEnum(enum_id)) = want.map(|w| bare(w.ty()))
                    && self.tagged_enums.get(enum_id.0).is_some_and(|info| info.by_name.contains_key(text))
                {
                    return self.tagged_variant_call(cx, span, enum_id, name, arguments);
                }
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), text, || crate::foreign::name(text, name.span, first_name(arguments))) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{text}`"), checker.unknown_remedy(cx, Takes::Call, text))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.call_verdict(cx, span, name.span, near, found, arguments);
                self.unknown_name(cx, name.span, text, &[Reads::Name(Takes::Call)], answer, verdict, |_| None);
                super::poisoned(span)
            }
            // Refused by its verdict above.
            _ => super::poisoned(span),
        }
    }

    /// What a call of `name` for a value at `cx`, at `span` with its name
    /// at `named`, where the resolver finds `found`, gives it
    /// ([`Verdict`]), in the order the call is checked: in steps, the
    /// steps' rules (for their last line where they answer,
    /// [`Self::answer_said`], and for the whole of a `let`'s value,
    /// [`Self::awaits`], the rules those lines act on; then
    /// [`Self::steps_call_said`]); a
    /// function, a shape or a word that waits for an ask is called; a
    /// source handed more than it takes is refused as it is
    /// ([`Self::source_handed_more`]); then a name of a kind no such call
    /// takes ([`Self::call_role`]).
    pub(super) fn call_verdict(&self, cx: &Cx<'a>, span: Span, named: Span, name: &str, found: Found, arguments: &'a [syn::Argument]) -> Verdict {
        if matches!(cx.site(), Site::Operation(_))
            && let Some(said) = self.operation_call_said(span, name, found)
        {
            return Verdict::Refused(said);
        }
        if matches!(cx.site(), Site::Steps(_)) {
            if let Some((at, send, ty)) = &cx.answering
                && *at == span
                && let Some(said) = self.answer_said(span, name, found, send, ty)
            {
                return Verdict::Refused(said);
            }
            if cx.awaited == Some(span) {
                match self.awaits(span, name, found) {
                    Awaits::Waits(_) => return Verdict::Takes,
                    Awaits::Refused(said) => return Verdict::Refused(said),
                    Awaits::Not => {}
                }
            }
            if let Some(said) = self.steps_call_said(span, name, found) {
                return Verdict::Refused(said);
            }
        }
        match found {
            Found::Nothing | Found::Item(Item::Function(_) | Item::Shape(_) | Item::Broken) => Verdict::Takes,
            _ if asked_word(name) => Verdict::Takes,
            Found::Item(Item::Extern(declared)) if self.is_source(declared) && self.handed_more(declared, arguments) => {
                Verdict::Refused(self.source_handed_more(cx, span, declared, arguments))
            }
            found => self.call_role(cx, span, named, name, found, arguments).map_or(Verdict::Takes, Verdict::Role),
        }
    }

    /// What a call of `name` for a value, at `span` with its name at
    /// `named`, where the resolver finds `found`, says of a name of a kind
    /// no such call takes ([`Role`]). The call as written is read for what
    /// it is handed, with `name` in place of what is written at `named`.
    /// None for a name a call takes, or one refused already.
    pub(super) fn call_role(&self, cx: &Cx<'a>, span: Span, named: Span, name: &str, found: Found, arguments: &'a [syn::Argument]) -> Option<Role> {
        let role = |does: String, fix: Remedy| Some(Role { kind: ids::NAME_WRONG_ROLE, does, fix });
        match found {
            Found::Nothing | Found::Item(Item::Function(_) | Item::Shape(_) | Item::Broken) => None,
            Found::Item(Item::Extern(declared)) if self.is_count(declared) => {
                let handed = self.written_at(cx.file(), Span::new(named.end, span.end)).unwrap_or(words::REST);
                let read = self.count_read_name(cx, arguments);
                self.meter.charge(name.len().saturating_add(handed.len()).saturating_add(read.len().saturating_mul(2)));
                role(source_asked(), Remedy::written(Written::CountCalled, format!("Read it in the root, `{} {read} = {name}{handed}`, and write `{read}` here.", words::RESOURCE)))
            }
            Found::Item(Item::Extern(declared)) if self.is_source(declared) => {
                // A source that does not say what it answers is read with
                // the type written after the read's name.
                let untyped = self.externs.get(declared).is_some_and(|info| info.answer.is_none());
                let read = if untyped { "free: Free" } else { "free" };
                let given = self.source_given(declared);
                role(
                    source_asked(),
                    Remedy::written(Written::SourceCalled, format!("Ask it from a resource of the root, `{} {read} = {name}({given})`, and read the resource here.", words::RESOURCE)),
                )
            }
            Found::Item(Item::Extern(_) | Item::Send(_)) | Found::Member(Member::Action(_) | Member::Prop(_)) => role(
                ": it runs on a line of an action, and gives no value".to_string(),
                Remedy::written(Written::RunsCalled, format!("Run `{name}(…)` on a line of an action; a value here comes from a function or a shape.")),
            ),
            Found::Item(Item::TaggedEnum(decl)) => {
                let example = self.tagged_enums.get(decl).and_then(|info| info.variants.first()).map_or("case", |v| v.syntax.name.text.as_str());
                role(
                    format!(": it is an `{}`, not a function; write one of its cases such as `{name}.{example}`", words::ENUM),
                    ids::NAME_WRONG_ROLE.remedy(),
                )
            }
            _ => role(
                ", and only a function or a shape is called for a value".to_string(),
                Remedy::one_of(Written::NotCallable, "", &[format!("read `{name}` without `( )`"), "call a function or a shape here".to_string()], "."),
            ),
        }
    }

    /// The name a fix gives a read of a count written as a call: the name
    /// it counts, written out, when that reads as a name and nothing in
    /// reach has it (`count("offer_shown")` is read as `offer_shown`),
    /// else `counted`.
    fn count_read_name(&self, cx: &Cx<'a>, arguments: &'a [syn::Argument]) -> String {
        const COUNTED: &str = "counted";
        let event = arguments.iter().find(|argument| argument.name.as_ref().is_none_or(|name| name.text == crate::library::COUNT_PARAMETERS[0])); // unmetered: its first argument is taken
        let Some(syn::ExprKind::Text(event)) = event.map(|argument| &argument.value.kind) else { return COUNTED.to_string() };
        self.meter.charge(event.len());
        let mut chars = event.chars(); // unmetered: charged above
        let named = chars.next().is_some_and(|first| first.is_ascii_lowercase() || first == '_')
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && super::names::value_word(event).is_none()
            && !super::names::READER_WORDS.contains(&event.as_str()); // unmetered: a fixed list of words
        if named && matches!(self.find(cx, event, Space::Value), Found::Nothing) { event.clone() } else { COUNTED.to_string() }
    }

    /// Whether a call of the source `declared`, which does not say what it
    /// answers, is handed more than it declares: more values in order than
    /// it has parameters, or a value by a name it has none of. What else it
    /// was handed is what its reads state, after the read's name.
    fn handed_more(&self, declared: usize, arguments: &[syn::Argument]) -> bool {
        let Some(info) = self.externs.get(declared) else { return false };
        if info.answer.is_some() {
            return false;
        }
        let taken = &info.signature.by_name;
        let in_order = arguments.iter().filter(|argument| argument.name.is_none()).count(); // unmetered: a call's arguments, each checked beside this
        in_order > info.signature.parameters.len() || arguments.iter().any(|argument| argument.name.as_ref().is_some_and(|name| !taken.contains_key(name.text.as_str()))) // unmetered: the same
    }

    /// `call.arguments`: a source that does not say what it answers,
    /// called with what a read of it states. The message says what it
    /// takes, and the read to write with what it was handed: the type an
    /// argument names, after the read's name, and the call with the values
    /// it takes alone.
    fn source_handed_more(&self, cx: &Cx<'a>, span: Span, declared: usize, arguments: &'a [syn::Argument]) -> Said {
        let Some(info) = self.externs.get(declared) else { return handed_more_said(span, String::new(), String::new()) };
        let source = info.syntax.name.text.as_str();
        let declared_in = self.files.get(info.file).map(|file| (file.path, file.is_library()));
        let names: Vec<&'a str> = info.syntax.parameters.iter().map(|parameter| parameter.name.text.as_str()).collect(); // unmetered: a declaration's parameters
        let file = cx.file();
        // What it takes: in a library, said as the library's own, `the
        // experiment's name`; in a program's own file, by its names.
        let takes = if self.is_assigned(declared) {
            format!("the experiment's name, with optional `{}=` and `{}=`", crate::library::ASSIGNED_SPLIT, crate::library::ASSIGNED_HOLDOUT)
        } else {
            match (declared_in, names.as_slice()) {
                (_, []) => "nothing".to_string(),
                (Some((path, true)), names) => {
                    let owner = path.rsplit('/').next().unwrap_or(path);
                    let owner = owner.strip_suffix('s').unwrap_or(owner);
                    format!("the {owner}'s {} alone", names.join(" and ")) // unmetered: a declaration's parameters
                }
                (_, names) => format!("{} alone", names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(" and ")), // unmetered: a declaration's parameters
            }
        };
        // What it was handed apart from what it takes: a type it names is
        // what the read states.
        let required = info.signature.required;
        let mut in_order = 0usize;
        let mut kept: Vec<&'a str> = Vec::new();
        // The call's line, read once: each argument kept on it is sliced
        // from it, so the work is the line's length and not that times the
        // arguments.
        let line = if span.start.line == span.end.line { self.line_at(file, span.start.line) } else { None };
        let mut stated: Option<&'a str> = None;
        for argument in self.meter.each(arguments) {
            let takes_it = match &argument.name {
                Some(name) => self.externs.get(declared).is_some_and(|info| info.signature.by_name.contains_key(name.text.as_str())),
                None => {
                    in_order = in_order.saturating_add(1);
                    in_order <= required
                }
            };
            if takes_it {
                let on_line = argument.span.start.line == span.start.line && argument.span.end.line == span.start.line;
                let written = match &line {
                    Some((text, starts)) if on_line => super::sliced(text, starts, argument.span),
                    _ => self.written_at(file, argument.span),
                };
                kept.push(written.unwrap_or("…"));
                continue;
            }
            if stated.is_some() || argument.name.is_some() {
                continue;
            }
            if let syn::ExprKind::Name(name) = &argument.value.kind {
                if let Found::Item(Item::Shape(_)) = self.find(cx, name, Space::Type) {
                    stated = Some(name.as_str());
                }
            }
        }
        let call = format!("{source}({})", kept.join(", ")); // unmetered: the arguments, each charged above
        // `response` reads back a form: its read states an optional of a
        // shape, the one handed here or one the program declares.
        if self.is_response(declared) {
            let shape = match stated {
                Some(shape) => shape.to_string(),
                None => self.example_shape(source),
            };
            let read = format!(
                "`{} {}: {}{}{shape}{} = {call}`",
                words::RESOURCE,
                super::read_named_for(&shape),
                words::OPTION,
                words::ENUM_OPEN,
                words::ENUM_CLOSE
            );
            let message = format!("`{source}` takes {takes}. Say which form by its shape, as an option, where the answer is read: {read}.");
            return handed_more_said(span, message, format!("Ask it from a resource of the root, {read}, and read the resource here."));
        }
        if self.is_assigned(declared) {
            let read = super::read_named_for(&super::shape_named_for(source, &arguments.iter().collect::<Vec<_>>())); // unmetered: a call's arguments
            let versions = format!(
                "{}{}\"calm\", \"sleep\"{}",
                words::ENUM,
                words::ENUM_OPEN,
                words::ENUM_CLOSE
            );
            let read_line = format!("`{} {read}: {versions} = {call}`", words::RESOURCE);
            let message = format!(
                "`{source}` takes {takes}. Say the versions where the answer is read, {read_line}, or `{}{}{versions}{}` with `{}=`.",
                words::OPTION,
                words::ENUM_OPEN,
                words::ENUM_CLOSE,
                crate::library::ASSIGNED_HOLDOUT
            );
            return handed_more_said(span, message, format!("Ask it from a resource of the root, {read_line}, and read the resource here."));
        }
        let (ty, say) = match stated {
            Some(ty) =>(ty.to_string(), format!("Say the shape where the answer is read: `{} {}: {ty} = {call}`.", words::RESOURCE, super::read_named_for(ty))),
            None => {
                let ty = super::shape_named_for(source, &arguments.iter().collect::<Vec<_>>()); // unmetered: a call's arguments
                let read = super::read_named_for(&ty);
                let say = format!(
                    "Say what it answers where the answer is read, `{} {read}: {ty} = {call}`, with `{ty}` a `{}` you declare, or the values it holds written in its place inside `{}{}` and `{}`, each in quotes.",
                    words::RESOURCE,
                    words::SHAPE,
                    words::ENUM,
                    words::ENUM_OPEN,
                    words::ENUM_CLOSE
                );
                (ty.clone(), say)
            }
        };
        let message = format!("`{source}` takes {takes}. {say}");
        let fix = format!(
            "Ask it from a resource of the root with the values it takes, `{} {}: {ty} = {call}`, and read the resource here.",
            words::RESOURCE,
            super::read_named_for(&ty)
        );
        handed_more_said(span, message, fix)
    }

    /// `pending(bought)`, `failed(bought)` or `failure(bought)`, as
    /// `word` says: of one mutation of the root, or of one resource of the
    /// root that asks a source, by its name. `current(free)`: of such a
    /// resource alone.
    fn asked(&mut self, cx: &mut Cx<'a>, span: Span, word: &str, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{word}`")) {
            return super::poisoned(span);
        }
        let current = word == words::CURRENT;
        let expected = if current {
            format!("`{word}` takes one resource of the root that asks a source, by its name, such as `{word}(free)`")
        } else {
            format!("`{word}` takes one mutation, or one resource that asks a source, of the root, by its name, such as `{word}(bought)`")
        };
        let [only] = arguments else { return self.refused(cx, span, ids::PENDING_ARGUMENT, &expected) };
        let syn::ExprKind::Name(name) = &only.value.kind else { return self.refused(cx, span, ids::PENDING_ARGUMENT, &expected) };
        if only.name.is_some() {
            return self.refused(cx, span, ids::PENDING_ARGUMENT, &expected);
        }
        let takes = if current { Takes::Asked } else { Takes::Pending };
        let found = self.find(cx, name, Space::Value);
        let verdict = self.waits_verdict(cx, only.value.span, name, found, current, &expected);
        if self.refuse_verdict(cx, only.value.span, name, found, verdict) {
            return super::poisoned(span);
        }
        match found {
            Found::Member(Member::Read(asked)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref_in_scope(
                        cx.file(),
                        cx.names(),
                        only.value.span,
                        crate::refs::SymbolId::Resource { component: out::ComponentId(comp_idx), index: asked },
                        crate::refs::RefKind::Read,
                        Some(name),
                    );
                }
                // Whether it is waiting, has failed or is current follows
                // what its `when` and arguments read, as its answer does.
                if cx.component().and_then(|component| self.components.get(component)).and_then(|info| info.read_server.get(asked)).copied().unwrap_or(false) {
                    cx.server = true;
                }
                let (ty, call) = if current {
                    (Ty::Boolean, Call::Current(asked))
                } else if word == words::PENDING {
                    (Ty::Boolean, Call::ReadPending(asked))
                } else if word == words::FAILED {
                    (Ty::Boolean, Call::ReadFailed(asked))
                } else {
                    let failure = self.failure_ty();
                    let ty = if is_poison(&failure) { failure } else { optional(failure) };
                    (ty, Call::ReadFailure(asked))
                };
                Expr { span, ty, kind: ExprKind::Call(call) }
            }
            Found::Member(Member::Mutation(mutation)) if !current => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref_in_scope(
                        cx.file(),
                        cx.names(),
                        only.value.span,
                        crate::refs::SymbolId::Mutation { component: out::ComponentId(comp_idx), index: mutation },
                        crate::refs::RefKind::Read,
                        Some(name),
                    );
                }
                let (ty, call) = if word == words::PENDING {
                    (Ty::Boolean, Call::Pending(mutation))
                } else if word == words::FAILED {
                    (Ty::Boolean, Call::Failed(mutation))
                } else {
                    let failure = self.failure_ty();
                    let ty = if is_poison(&failure) { failure } else { optional(failure) };
                    (ty, Call::Failure(mutation))
                };
                Expr { span, ty, kind: ExprKind::Call(call) }
            }
            Found::Item(Item::Broken) => super::poisoned(span),
            Found::Nothing if self.word(cx, name).is_none() => {
                let at = only.value.span;
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), name, || crate::foreign::name(name, at, None)) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(cx, takes, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.waits_verdict(cx, at, near, found, current, &expected);
                self.unknown_name(cx, at, name, &[Reads::Name(takes)], answer, verdict, |_| None);
                super::poisoned(span)
            }
            // Refused by its verdict above.
            _ => super::poisoned(span),
        }
    }

    /// What the name handed to `pending`, `failed`, `failure` or, as
    /// `current` says, `current`, at `at`, where the resolver finds
    /// `found`, gives it ([`Verdict`]): a read of the root that asks a
    /// source, or a mutation (not of `current`), is taken; a count read is
    /// `count.not_asked`; anything else is `pending.argument`, `expected`
    /// saying what the word takes.
    fn waits_verdict(&self, cx: &Cx<'a>, at: Span, name: &str, found: Found, current: bool, expected: &str) -> Verdict {
        match found {
            Found::Member(Member::Read(asked)) if cx.component().is_some_and(|component| self.is_count_read(component, asked)) => Verdict::Refused(count_waiting_said(at, name)),
            Found::Member(Member::Read(_)) | Found::Item(Item::Broken) => Verdict::Takes,
            Found::Member(Member::Mutation(_)) if !current => Verdict::Takes,
            Found::Nothing if self.word(cx, name).is_none() => Verdict::Takes,
            found => Verdict::Refused(Said {
                at,
                kind: ids::PENDING_ARGUMENT,
                message: format!("`{name}` is {}: {expected}", self.named(cx, name, found)),
                fix: ids::PENDING_ARGUMENT.remedy(),
            }),
        }
    }

    /// `since(x)`: how long ago a moment was, or how long ago a fact last
    /// became true. Of a `moment`, a `duration`; of an `option<moment>`, an
    /// `option<duration>`, `none` where the moment is; of a fact (`here`, a
    /// boolean `resource` from the server, a boolean `derive` outside any
    /// component), an `option<duration>`, `none` while it never was true.
    fn since(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        let since = words::SINCE;
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{since}`")) {
            return super::poisoned(span);
        }
        let only = match arguments {
            [only] if only.name.is_none() => only,
            _ => {
                let message = format!("`{since}` takes one value, unnamed: a moment, such as `{since}(last_seen)`, or a fact, such as `{since}(app.open)`");
                let fix = Remedy::written(Written::SinceForm, format!("Hand `{since}` one moment or one fact, in its brackets: `{since}(last_seen)`."));
                return self.refused_with(cx, span, ids::SINCE_ARGUMENT, message, fix);
            }
        };
        let value = self.expr(cx, &only.value, None);
        let at = value.span;
        let ty = match &value.ty {
            ty if is_poison(ty) => return super::poisoned(span),
            Ty::Moment => Ty::Duration,
            Ty::Optional(inner) if **inner == Ty::Moment => optional(Ty::Duration),
            Ty::Boolean if self.is_fact(&value) => optional(Ty::Duration),
            Ty::Boolean => {
                let message = format!(
                    "`{since}` of a boolean reads a fact, which keeps the moment it last became true, and this is worked out where it is read and keeps no moment"
                );
                if let Some((fix, write)) = self.since_case_name(cx, &only.value, &value) {
                    self.raise(Raised { write, ..Raised::new(cx.file(), at, ids::SINCE_ARGUMENT, message, fix) });
                    return super::poisoned(span);
                }
                let fix = Remedy::one_of(
                    Written::SinceNotFact,
                    "",
                    &[
                        format!("hand `{since}` a fact: `app.open`, a `{}` at the top of a file, or a boolean `{}` the server answers", words::DERIVE, words::RESOURCE),
                        format!("hand `{since}` a moment, such as `{since}(last_seen)`"),
                    ],
                    ".",
                );
                return self.refused_with(cx, at, ids::SINCE_ARGUMENT, message, fix);
            }
            Ty::Duration | Ty::Optional(_) if matches!(bare(&value.ty), Ty::Duration) => {
                let message = format!("`{since}` takes a moment or a fact, and this is already a length of time: `{since}` gives one, to compare with it");
                let fix = Remedy::written(
                    Written::SinceLength,
                    format!("Compare what `{since}` gives with the length of time, as in `away >= 3d`."),
                );
                return self.refused_with(cx, at, ids::SINCE_ARGUMENT, message, fix);
            }
            other => {
                let shown = self.show(other);
                let message = format!("`{since}` takes a moment or a fact, and this is {} `{shown}`", super::article(&shown));
                let fix = Remedy::written(Written::SinceType, format!("Hand `{since}` a `moment`, such as a resource that holds one, or a fact, such as `app.open`."));
                return self.refused_with(cx, at, ids::SINCE_ARGUMENT, message, fix);
            }
        };
        Expr { span, ty, kind: ExprKind::Call(Call::Since(Box::new(value))) }
    }

    /// Global pure ASCII number-parsing builtins: `parse_digits(text, width)`,
    /// `parse_int(text)`, and `parse_number(text)`, each returning `option<number>`.
    fn parse_builtin_call(&mut self, cx: &mut Cx<'a>, span: Span, name: &str, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return super::poisoned(span);
        }
        let opt_num = optional(Ty::Number);
        match name {
            words::PARSE_DIGITS => {
                let [syn::Argument { name: None, value: text_arg, .. }, syn::Argument { name: None, value: width_arg, .. }] = arguments else {
                    let message = format!("`{name}` takes two arguments: `{name}(text, width)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let text = self.part(cx, text_arg, None);
                let width = self.part(cx, width_arg, None);
                if is_poison(&text.ty) || is_poison(&width.ty) {
                    return super::poisoned(span);
                }
                if text.ty != Ty::Text {
                    let shown = self.show(&text.ty);
                    let message = format!("`{name}` takes a `string` first, and this is `{shown}`");
                    return self.refused_with(cx, text_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                if width.ty != Ty::Number {
                    let shown = self.show(&width.ty);
                    let message = format!("`{name}` takes a `number` width second, and this is `{shown}`");
                    return self.refused_with(cx, width_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                Expr {
                    span,
                    ty: opt_num,
                    kind: ExprKind::Call(Call::BuiltinParseDigits {
                        text: Box::new(text),
                        width: Box::new(width),
                    }),
                }
            }
            words::PARSE_INT | words::PARSE_NUMBER => {
                let [syn::Argument { name: None, value: text_arg, .. }] = arguments else {
                    let message = format!("`{name}` takes one string argument: `{name}(text)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let text = self.part(cx, text_arg, None);
                if is_poison(&text.ty) {
                    return super::poisoned(span);
                }
                if text.ty != Ty::Text {
                    let shown = self.show(&text.ty);
                    let message = format!("`{name}` takes a `string`, and this is `{shown}`");
                    return self.refused_with(cx, text_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                let call = if name == words::PARSE_INT {
                    Call::BuiltinParseInt(Box::new(text))
                } else {
                    Call::BuiltinParseNumber(Box::new(text))
                };
                Expr { span, ty: opt_num, kind: ExprKind::Call(call) }
            }
            _ => super::poisoned(span),
        }
    }

    /// Bounded collection primitives (compile-only): `find`, `any`, `all`,
    /// `count`, `contains`, and `remove`.
    fn collection_builtin_call(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        name: &'static str,
        arguments: &'a [syn::Argument],
        want: Option<Want<'_, 'a>>,
    ) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return super::poisoned(span);
        }
        match name {
            words::app::BUILTIN_FIND
            | words::app::BUILTIN_ANY
            | words::app::BUILTIN_ALL
            | words::app::BUILTIN_COUNT => {
                let [syn::Argument { name: None, value: list_arg, .. }, syn::Argument { name: None, value: fn_arg, .. }] = arguments else {
                    let message = format!("`{name}` takes a list and a predicate lambda: `{name}(xs, x => …)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let list = self.part(cx, list_arg, None);
                let unguarded = matches!(list.ty, Ty::Optional(_));
                let elem_ty = match bare(&list.ty).clone() {
                    ty if is_poison(&ty) => return super::poisoned(span),
                    Ty::List(elem_ty) => {
                        if unguarded {
                            let form = format!("{name}( )");
                            self.optional_list_read(cx.file(), &list, list_arg, &form, Some(format!("{name}(xs, x => …)")));
                        }
                        *elem_ty
                    }
                    _ => {
                        let shown = self.show(&list.ty);
                        let message = format!("`{name}` takes a list first, and this is `{shown}`");
                        return self.refused_with(cx, list_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                    }
                };
                let syn::ExprKind::Lambda { receives, value: body_syn } = &fn_arg.kind else {
                    let message = format!("`{name}` takes a lambda second, such as `x => …`");
                    return self.refused_with(cx, fn_arg.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                self.not_reserved(cx.file(), receives, super::Declares::Value);
                let item_id = self.matched.len();
                self.matched.push(None);
                let matched = super::scope::Matched {
                    subject: list_arg,
                    ty: elem_ty.clone(),
                    id: item_id,
                    refused: false,
                    fact: None,
                };
                cx.declare_matched(receives.text.as_str(), matched);
                let body = self.condition(cx, body_syn, Condition::Value);
                cx.leave_matched();
                if unguarded || is_poison(&body.ty) {
                    return super::poisoned(span);
                }
                match name {
                    words::app::BUILTIN_FIND => Expr {
                        span,
                        ty: optional(elem_ty),
                        kind: ExprKind::Call(Call::BuiltinFind { list: Box::new(list), item_id, body: Box::new(body) }),
                    },
                    words::app::BUILTIN_ANY => Expr {
                        span,
                        ty: Ty::Boolean,
                        kind: ExprKind::Call(Call::BuiltinAny { list: Box::new(list), item_id, body: Box::new(body) }),
                    },
                    words::app::BUILTIN_ALL => Expr {
                        span,
                        ty: Ty::Boolean,
                        kind: ExprKind::Call(Call::BuiltinAll { list: Box::new(list), item_id, body: Box::new(body) }),
                    },
                    _ => Expr {
                        span,
                        ty: Ty::Number,
                        kind: ExprKind::Call(Call::BuiltinCount { list: Box::new(list), item_id, body: Box::new(body) }),
                    },
                }
            }
            words::app::BUILTIN_CONTAINS
            | words::app::BUILTIN_REMOVE
            | words::app::BUILTIN_APPEND
            | words::app::BUILTIN_TOGGLE => {
                let is_contains = name == words::app::BUILTIN_CONTAINS;
                let needs_eq = name != words::app::BUILTIN_APPEND;
                let [syn::Argument { name: None, value: list_arg, .. }, syn::Argument { name: None, value: val_arg, .. }] = arguments else {
                    let message = format!("`{name}` takes a list and a value: `{name}(xs, val)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let list_hint = if !is_contains
                    && want.is_some_and(|w| matches!(bare(w.ty()), Ty::List(_)))
                {
                    want.map(Want::hint)
                } else {
                    None
                };
                let is_empty_list_lit = matches!(&list_arg.kind, syn::ExprKind::List(items) if items.is_empty());
                let (list, val) = if is_empty_list_lit && list_hint.is_none() {
                    let val = self.expr(cx, val_arg, None);
                    if is_poison(&val.ty) {
                        return super::poisoned(span);
                    }
                    let elem_ok = if needs_eq {
                        self.check_collection_comparable(cx.file(), span, &val.ty)
                    } else {
                        self.check_collection_storable(cx.file(), span, &val.ty)
                    };
                    if !elem_ok {
                        return super::poisoned(span);
                    }
                    let list_ty = Ty::List(Box::new(val.ty.clone()));
                    let list = self.expr(cx, list_arg, Some(Want::Hint(&list_ty)));
                    if is_poison(&list.ty) {
                        return super::poisoned(span);
                    }
                    (list, val)
                } else {
                    let list = match &list_arg.kind {
                        syn::ExprKind::Name(_) if list_hint.is_none() => self.part(cx, list_arg, None),
                        _ => self.expr(cx, list_arg, list_hint),
                    };
                    let unguarded = matches!(list.ty, Ty::Optional(_));
                    let elem_ty = match bare(&list.ty).clone() {
                        ty if is_poison(&ty) => return super::poisoned(span),
                        Ty::List(elem_ty) => {
                            if unguarded {
                                let form = format!("{name}( )");
                                self.optional_list_read(cx.file(), &list, list_arg, &form, Some(format!("{name}(xs, val)")));
                            }
                            *elem_ty
                        }
                        _ => {
                            let shown = self.show(&list.ty);
                            let message = format!("`{name}` takes a list first, and this is `{shown}`");
                            return self.refused_with(cx, list_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                        }
                    };
                    let elem_ok = if needs_eq {
                        self.check_collection_comparable(cx.file(), span, &elem_ty)
                    } else {
                        self.check_collection_storable(cx.file(), span, &elem_ty)
                    };
                    if !elem_ok {
                        return super::poisoned(span);
                    }
                    let val = self.value(cx, val_arg, &elem_ty, Expected::by(Plain::CollectionValue(name)));
                    if unguarded || is_poison(&val.ty) {
                        return super::poisoned(span);
                    }
                    (list, val)
                };
                match name {
                    words::app::BUILTIN_CONTAINS => Expr {
                        span,
                        ty: Ty::Boolean,
                        kind: ExprKind::Call(Call::BuiltinContains { list: Box::new(list), value: Box::new(val) }),
                    },
                    words::app::BUILTIN_REMOVE => {
                        let ty = list.ty.clone();
                        Expr {
                            span,
                            ty,
                            kind: ExprKind::Call(Call::BuiltinRemove { list: Box::new(list), value: Box::new(val) }),
                        }
                    }
                    words::app::BUILTIN_APPEND => {
                        let ty = list.ty.clone();
                        Expr {
                            span,
                            ty,
                            kind: ExprKind::Call(Call::BuiltinAppend { list: Box::new(list), value: Box::new(val) }),
                        }
                    }
                    _ => {
                        let ty = list.ty.clone();
                        Expr {
                            span,
                            ty,
                            kind: ExprKind::Call(Call::BuiltinToggle { list: Box::new(list), value: Box::new(val) }),
                        }
                    }
                }
            }
            _ => super::poisoned(span),
        }
    }

    /// Rejects element types that cannot be stored in a list (`Router`, `Action`, `Place`)
    /// for `append`.
    fn check_collection_storable(&mut self, file: usize, span: Span, elem_ty: &Ty) -> bool {
        if holds_router(elem_ty) {
            self.handed_refused(file, span, true, Handed::Held);
            return false;
        }
        if holds_action(elem_ty) {
            let message = "actions cannot be kept in a list".to_string();
            self.refuse(file, span, ids::ACTION_HELD, message, ids::ACTION_HELD.remedy());
            return false;
        }
        if matches!(bare(elem_ty), Ty::Place) {
            self.ruled(file, span, ids::LOCATION_VALUE, ids::LOCATION_VALUE.remedy());
            return false;
        }
        true
    }

    /// Rejects non-comparable element types (`Router`, `Entry`, `Action`, `Location`)
    /// in `contains` and `remove` with the same diagnostics as `==`.
    fn check_collection_comparable(&mut self, file: usize, span: Span, elem_ty: &Ty) -> bool {
        if holds_router(elem_ty) {
            self.handed_refused(file, span, true, Handed::Compared);
            return false;
        }
        if self.holds_entry(elem_ty) {
            self.ruled(file, span, ids::ENTRY_COMPARED, ids::ENTRY_COMPARED.remedy());
            return false;
        }
        if holds_action(elem_ty) {
            let message = "actions cannot be compared for equality".to_string();
            self.refuse(file, span, ids::ACTION_HELD, message, ids::ACTION_HELD.remedy());
            return false;
        }
        if matches!(bare(elem_ty), Ty::Place) {
            self.ruled(file, span, ids::LOCATION_VALUE, ids::LOCATION_VALUE.remedy());
            return false;
        }
        true
    }

    /// Pure built-in helpers admitted only under `profile = "app"`:
    /// `length(list)`, `abs(number)`, `map(list, x => expr)`, and
    /// `filter(list, x => pred)`.
    fn app_builtin_call(&mut self, cx: &mut Cx<'a>, span: Span, name: &str, arguments: &'a [syn::Argument], want: Option<Want<'_, 'a>>) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return super::poisoned(span);
        }
        match name {
            words::app::BUILTIN_LENGTH => {
                let [syn::Argument { name: None, value, .. }] = arguments else {
                    let message = format!("`{name}` takes one list argument: `{name}(xs)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let list = self.part(cx, value, None);
                if is_poison(&list.ty) {
                    return super::poisoned(span);
                }
                if !matches!(list.ty, Ty::List(_)) {
                    let shown = self.show(&list.ty);
                    let message = format!("`{name}` takes a list, and this is `{shown}`");
                    return self.refused_with(cx, value.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                Expr { span, ty: Ty::Number, kind: ExprKind::Call(Call::BuiltinLength(Box::new(list))) }
            }
            words::app::BUILTIN_ABS => {
                let [syn::Argument { name: None, value, .. }] = arguments else {
                    let message = format!("`{name}` takes one number argument: `{name}(x)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let num = self.value(cx, value, &Ty::Number, Expected::by(Plain::Operand(Operand::Negative)));
                if is_poison(&num.ty) {
                    return super::poisoned(span);
                }
                Expr { span, ty: Ty::Number, kind: ExprKind::Call(Call::BuiltinAbs(Box::new(num))) }
            }
            words::app::BUILTIN_MAP | words::app::BUILTIN_FILTER => {
                let is_filter = name == words::app::BUILTIN_FILTER;
                let [syn::Argument { name: None, value: list_arg, .. }, syn::Argument { name: None, value: fn_arg, .. }] = arguments else {
                    let message = format!("`{name}` takes a list and a lambda: `{name}(xs, x => …)`");
                    return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                let list = self.part(cx, list_arg, None);
                if is_poison(&list.ty) {
                    return super::poisoned(span);
                }
                let Ty::List(elem_ty) = &list.ty else {
                    let shown = self.show(&list.ty);
                    let message = format!("`{name}` takes a list first, and this is `{shown}`");
                    return self.refused_with(cx, list_arg.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                };
                let syn::ExprKind::Lambda { receives, value: body_syn } = &fn_arg.kind else {
                    let message = format!("`{name}` takes a lambda second, such as `x => …`");
                    return self.refused_with(cx, fn_arg.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                };
                self.not_reserved(cx.file(), receives, super::Declares::Value);
                let item_id = self.matched.len();
                self.matched.push(None);
                let matched = super::scope::Matched {
                    subject: list_arg,
                    ty: (**elem_ty).clone(),
                    id: item_id,
                    refused: false,
                    fact: None,
                };
                cx.declare_matched(receives.text.as_str(), matched);
                let map_need = if !is_filter {
                    match want {
                        Some(Want::Need(need)) => match bare(need.ty) {
                            Ty::List(expected_elem) if !is_poison(expected_elem) => {
                                Some((expected_elem.as_ref().clone(), need.expected.within(Part::Item)))
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                } else {
                    None
                };
                let (body, fit_ok) = if is_filter {
                    (self.condition(cx, body_syn, Condition::Value), true)
                } else if let Some((ref expected_elem, expected)) = map_need {
                    let got = self.used(
                        cx,
                        body_syn,
                        Some(Want::new(expected_elem, expected)),
                        Use::Value,
                    );
                    if is_poison(&got.ty) {
                        (got, false)
                    } else if self.fit(cx, expected_elem, &got, Some(body_syn), &expected) {
                        (turned(expected_elem, got), true)
                    } else {
                        (got, false)
                    }
                } else {
                    let (hint_elem, strict) = match want {
                        Some(Want::StrictHint(ty)) => match bare(ty) {
                            Ty::List(elem) if !is_poison(elem) => (Some(elem.as_ref().clone()), true),
                            _ => (None, false),
                        },
                        Some(Want::Hint(ty)) => match bare(ty) {
                            Ty::List(elem) if !is_poison(elem) => (Some(elem.as_ref().clone()), false),
                            _ => (None, false),
                        },
                        _ => (None, false),
                    };
                    let body_hint = hint_elem.as_ref().map(|ty| if strict { Want::StrictHint(ty) } else { Want::Hint(ty) });
                    (self.expr(cx, body_syn, body_hint), true)
                };
                cx.leave_matched();
                if !fit_ok || is_poison(&body.ty) {
                    return super::poisoned(span);
                }
                if is_filter {
                    let ty = list.ty.clone();
                    Expr { span, ty, kind: ExprKind::Call(Call::BuiltinFilter { list: Box::new(list), item_id, body: Box::new(body) }) }
                } else {
                    let ty = match map_need {
                        Some((expected_elem, _)) => Ty::List(Box::new(expected_elem)),
                        None => Ty::List(Box::new(body.ty.clone())),
                    };
                    Expr { span, ty, kind: ExprKind::Call(Call::BuiltinMap { list: Box::new(list), item_id, body: Box::new(body) }) }
                }
            }
            _ => super::poisoned(span),
        }
    }

    /// `env(width)`, `env(height)`, `env(locale)`, `env(platform)` in an
    /// expression. `width` and `height` are refused inside `derive`s
    /// (`size.in_derive`), and all `env(...)` calls in non-component logic
    /// (root, top-level functions, steps) or with safe-area inset names are
    /// refused with `env.in_logic`.
    fn env_expr(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{}`", words::ENV)) {
            return super::poisoned(span);
        }
        let named = match arguments {
            [argument] if argument.name.is_none() => match &argument.value.kind {
                syn::ExprKind::Name(name) => Some(name.as_str()),
                _ => None,
            },
            _ => None,
        };
        let in_client_component = match cx.site() {
            Site::Component(component) => self.components.get(component).is_some_and(|info| !info.root),
            _ => false,
        };
        if let Some(name) = named {
            self.meter.charge(name.len());
            if name == words::ENV_WIDTH
                || name == words::ENV_HEIGHT
                || name == words::ENV_KEYBOARD_INSET_HEIGHT
                || name == words::ENV_BOTTOM_INSET
            {
                if cx.in_derive {
                    let message = format!(
                        "`{}({name})` depends on where a component is shown, so a `derive` cannot read it",
                        words::ENV
                    );
                    return self.refused_with(cx, span, ids::SIZE_IN_DERIVE, message, ids::SIZE_IN_DERIVE.remedy());
                }
                if !in_client_component {
                    let message = format!(
                        "`{}({name})` is only available inside a component view: logic cannot read it",
                        words::ENV
                    );
                    return self.refused_with(cx, span, ids::ENV_IN_LOGIC, message, ids::ENV_IN_LOGIC.remedy());
                }
                let field = if name == words::ENV_WIDTH {
                    primer_plan::EnvField::Width
                } else if name == words::ENV_HEIGHT {
                    primer_plan::EnvField::Height
                } else if name == words::ENV_KEYBOARD_INSET_HEIGHT {
                    primer_plan::EnvField::KeyboardInsetHeight
                } else {
                    primer_plan::EnvField::BottomInset
                };
                return Expr { span, ty: Ty::Number, kind: ExprKind::Call(Call::Env(field)) };
            }
            if name == words::ENV_LOCALE || name == words::ENV_PLATFORM {
                if !in_client_component {
                    let message = format!(
                        "`{}({name})` is only available inside a component: root logic cannot read it",
                        words::ENV
                    );
                    return self.refused_with(cx, span, ids::ENV_IN_LOGIC, message, ids::ENV_IN_LOGIC.remedy());
                }
                let field = if name == words::ENV_LOCALE {
                    primer_plan::EnvField::Locale
                } else {
                    primer_plan::EnvField::Platform
                };
                return Expr { span, ty: Ty::Text, kind: ExprKind::Call(Call::Env(field)) };
            }
        }
        let message = format!(
            "`{}()` is a length of the look, written in quotes as the whole of a length's value in a style or on a tag: logic cannot read it",
            words::ENV
        );
        self.refused_with(cx, span, ids::ENV_IN_LOGIC, message, ids::ENV_IN_LOGIC.remedy())
    }

    /// `has_slot()` / `has_slot(<name>)`: compile-time boolean folded during
    /// call-site slot specialization.
    fn has_slot_call(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{}`", words::HAS_SLOT)) {
            return super::poisoned(span);
        }
        let Some(component) = cx.component() else {
            let message = format!("`{}` can only be used inside a component", words::HAS_SLOT);
            return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
        };
        let slot_arg: Option<(&'a str, Span)> = match arguments {
            [] => None,
            [syn::Argument { name: None, value: syn::Expr { kind: syn::ExprKind::Name(slot_name), span: arg_span, .. }, .. }] => {
                Some((slot_name.as_str(), *arg_span))
            }
            _ => {
                let message = format!(
                    "`{}` takes no arguments for the default slot or one slot name: `{}()` or `{}(name)`",
                    words::HAS_SLOT,
                    words::HAS_SLOT,
                    words::HAS_SLOT
                );
                return self.refused_with(cx, span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
            }
        };
        let incomplete = self.incomplete_component(component);
        let declared = self.components.get(component).is_some_and(|info| match slot_arg {
            None => info.slot.is_some(),
            Some((name, _)) => info.named_slots.contains_key(name),
        });
        if !declared && !incomplete {
            let comp_name = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
            let (at, message) = match slot_arg {
                None => (
                    span,
                    format!(
                        "`{}()` checks the unnamed `{}`, and `{comp_name}` declares none",
                        words::HAS_SLOT,
                        words::SLOT
                    ),
                ),
                Some((name, arg_span)) => (
                    arg_span,
                    format!("`{comp_name}` declares no `{} {name}`", words::SLOT),
                ),
            };
            return self.refused_with(cx, at, ids::VIEW_SLOT_UNKNOWN, message, ids::VIEW_SLOT_UNKNOWN.remedy());
        }
        if self.components.get(component).is_some_and(|info| info.syntax.transferable.is_some()) {
            let comp_name = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
            let message = format!(
                "`{comp_name}` is `{}`, so it can't call `{}`",
                words::TRANSFERABLE,
                words::HAS_SLOT
            );
            return self.refused_with(cx, span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
        }
        if let Some(info) = self.components.get_mut(component) {
            info.uses_has_slot = true;
        }
        Expr {
            span,
            ty: Ty::Boolean,
            kind: ExprKind::Call(Call::HasSlot(slot_arg.map(|(n, _)| n.to_owned()))),
        }
    }

    /// The fix of `since.argument` when `since` is handed the name a
    /// `case some(v)` gives, written `written`, and its `match` matched
    /// `some` of a fact: the name holds the value the fact had when it was
    /// matched, which keeps no moment, so the fix names the fact. The edit
    /// writes the fact in place of the name when the `match` wrote it as a
    /// plain name that reads the same fact where `since` is; with the
    /// fact's name hidden there, or written otherwise, the fix still names
    /// it and no edit is offered. `None` for any other argument.
    fn since_case_name(&self, cx: &Cx<'a>, written: &'a syn::Expr, value: &Expr) -> Option<(Remedy, Option<ids::Edit>)> {
        let ExprKind::Read(Read::Matched(_)) = &value.kind else { return None };
        let syn::ExprKind::Name(case_name) = &written.kind else { return None };
        let Found::Local(local) = self.find(cx, case_name, Space::Value) else { return None };
        let matched = cx.matched(local)?;
        let fact = matched.fact.as_ref()?;
        let own = match fact {
            Read::AppOpen => "app.open",
            Read::Fact(id) => self.facts.get(id.0)?.syntax.name.text.as_str(),
            Read::Resource(id) => self.resources.get(id.0)?.syntax.name.text.as_str(),
            Read::Prop(_)
            | Read::State(_)
            | Read::Derive(_)
            | Read::Parameter(_)
            | Read::Value { .. }
            | Read::Mutation(_)
            | Read::Asked(_)
            | Read::Let(_)
            | Read::Matched(_) => return None,
        };
        // The fact as the `match` wrote it, inside its `some(…)`, when that
        // is a plain name (or `<app>.open`) that reads the same fact here.
        let mut written_app_base: Option<&str> = None;
        let plain: Option<String> = match &matched.subject.kind {
            syn::ExprKind::Call { name, arguments } if name.text == words::SOME => match arguments.as_slice() {
                [syn::Argument { name: None, value: inner, .. }] => match &inner.kind {
                    syn::ExprKind::Name(plain) if self.reads_here(cx, plain).as_ref() == Some(fact) => Some(plain.clone()),
                    syn::ExprKind::Field { of, name, optional: false }
                        if *fact == Read::AppOpen && name.text == crate::library::APP_OPEN_FIELD =>
                    {
                        match &of.kind {
                            syn::ExprKind::Name(base) => {
                                written_app_base = Some(base.as_str());
                                if matches!(self.find(cx, base, Space::Value), Found::Item(Item::Resource(res)) if self.is_app_resource(res)) {
                                    Some(format!("{base}.{}", name.text))
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let since = words::SINCE;
        let fix_text = if let Some(plain_expr) = plain.as_deref() {
            format!("`{case_name}` holds the value `{plain_expr}` had when it was matched, not the fact. Hand `{since}` the fact by its own name: `{since}({plain_expr})`.")
        } else if *fact == Read::AppOpen {
            if let Some(base) = written_app_base {
                let shown = format!("{base}.{}", crate::library::APP_OPEN_FIELD);
                if case_name == base {
                    format!("`{case_name}` holds the value `{shown}` had when it was matched, not the fact, and hides `{base}` here. Rename `{case_name}` first, then hand `{since}` `{shown}` directly.")
                } else {
                    format!("`{case_name}` holds the value `{shown}` had when it was matched, not the fact, and `{base}` is hidden here. Rename the shadowing binding first, then hand `{since}` `{shown}` directly.")
                }
            } else if matches!(self.find(cx, crate::library::APP.1, Space::Value), Found::Item(Item::Resource(res)) if self.is_app_resource(res)) {
                format!("`{case_name}` holds the value `{own}` had when it was matched, not the fact. Hand `{since}` the fact by its own name: `{since}({own})`.")
            } else {
                format!("`{case_name}` holds the value the `nux/app` presence flag had when it was matched, not the fact. Rename any shadowing binding first, then hand `{since}` `<app>.{}` directly.", crate::library::APP_OPEN_FIELD)
            }
        } else if self.reads_here(cx, own).as_ref() != Some(fact) {
            if case_name == own {
                format!("`{case_name}` holds the value `{own}` had when it was matched, not the fact, and hides `{own}` here. Rename `{case_name}` first, then hand `{since}` `{own}` directly.")
            } else {
                format!("`{case_name}` holds the value `{own}` had when it was matched, not the fact, and `{own}` is hidden here. Rename the shadowing binding first, then hand `{since}` `{own}` directly.")
            }
        } else {
            format!("`{case_name}` holds the value `{own}` had when it was matched, not the fact. Hand `{since}` the fact by its own name: `{since}({own})`.")
        };
        let fix = Remedy::written(Written::SinceCaseName, fix_text);
        let write = plain.map(|plain| ids::Edit { at: value.span, text: plain });
        Some((fix, write))
    }

    /// The fact the plain name `name` reads where `cx` is: a fact or a
    /// resource. `None` when it reads anything else, or nothing.
    fn reads_here(&self, cx: &Cx<'a>, name: &str) -> Option<Read> {
        match self.find(cx, name, Space::Value) {
            Found::Item(Item::Fact(fact)) => Some(Read::Fact(out::FactId(fact))),
            Found::Item(Item::Resource(resource)) => Some(Read::Resource(out::ResourceId(resource))),
            Found::Item(Item::Shape(_) | Item::TaggedEnum(_) | Item::TypeAlias(_) | Item::Extern(_) | Item::Send(_) | Item::Function(_) | Item::Component(_) | Item::Style(_) | Item::Event(_) | Item::Tag(_) | Item::Broken) => None,
            Found::Local(_) | Found::Member(_) | Found::Nothing => None,
        }
    }

    /// Whether a boolean value is a fact, which keeps the moment it last
    /// became true: `app.open`, a `resource` the server answers, or a `derive`
    /// outside any component.
    fn is_fact(&self, value: &Expr) -> bool {
        match &value.kind {
            ExprKind::Read(read) => match read {
                Read::AppOpen | Read::Fact(_) => true,
                Read::Resource(resource) => self.resources.get(resource.0).is_some_and(|info| info.side == Side::Server),
                // What `case some(v)` takes apart is an option, and a fact
                // never is: what was matched is no fact, so its case name
                // is none.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Value { .. }
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_) => false,
            },
            _ => false,
        }
    }

    fn function_call(&mut self, cx: &mut Cx<'a>, span: Span, function: usize, arguments: &'a [syn::Argument]) -> Expr {
        let Some(info) = self.functions.get(function) else { return super::poisoned(span) };
        let returns = info.returns.clone();
        let refs: Vec<&'a syn::Argument> = self.meter.each(arguments.iter()).collect();
        let bound = self.arguments(cx, span, Callee::Function(function), &refs);
        let call = Call::Function { function: out::FunctionId(function), arguments: bound.arguments };
        Expr { span, ty: returns, kind: ExprKind::Call(call) }
    }

    /// Where a value is not written out, or `None` when it is: a literal,
    /// an enum value, `none`, or a list or shape of them, with a `-`
    /// before a number or a length of time part of its literal. The one
    /// rule of what is written out, and exactly the values the emitter
    /// makes a constant of ([`crate::emit`]'s `fixed`): what a test gives
    /// and compares with (`test.value_not_fixed`), so the test says what
    /// the value is and works nothing out the way the program does, and
    /// what a view's element shows fixed ([`out::Shown::Fixed`]). What was
    /// refused already counts as written out, so it is not refused again.
    pub(super) fn not_written_out(&self, expr: &Expr) -> Option<syn::Span> {
        if !self.meter.charge(1) {
            return None;
        }
        match &expr.kind {
            ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::Text(_)
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::Refused => None,
            ExprKind::Read(read) => match read {
                Read::Value { .. } => None,
                // A read, written as a name: never written out, whatever
                // it reads. A case name is one too, whatever was matched.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_) => Some(expr.span),
            },
            ExprKind::Negative(inner) if matches!(inner.kind, ExprKind::Number(_) | ExprKind::Duration(_)) => None,
            // A value written out, turned to its place's type.
            ExprKind::As(inner) => self.not_written_out(inner),
            ExprKind::Template(parts) => self.meter.each(parts.iter()).find_map(|part| match part {
                out::Part::Text(_) => None,
                out::Part::Value(value) => Some(value.span),
            }),
            ExprKind::List(items) => self.meter.each(items.iter()).find_map(|item| self.not_written_out(item)),
            ExprKind::Call(Call::Shape { spread, fields, .. }) => {
                spread.as_deref().and_then(|base| self.not_written_out(base)).or_else(|| {
                    self.meter.each(fields.iter()).find_map(|field| match field {
                        out::ShapeField::Explicit(expr) => self.not_written_out(expr),
                        out::ShapeField::Copied { .. } => None,
                    })
                })
            }
            ExprKind::Call(Call::TaggedVariant { arguments, .. }) => {
                self.meter.each(arguments.iter()).find_map(|arg| self.not_written_out(arg))
            }
            _ => Some(expr.span),
        }
    }

    /// Where a value first reads something that is not fixed when the plan
    /// is made, or `None` when all it reads is fixed: what is written out,
    /// an enum value or an enum, and what is built only from those,
    /// calls of functions included. With `props`,
    /// a prop of the component counts as fixed too. What was refused
    /// already counts as fixed, so it is not refused again. Walked iteratively
    /// with a work list so nested `match` subjects cannot overflow the stack.
    pub(super) fn unfixed(&self, expr: &Expr, props: bool) -> Option<Span> {
        let mut work: Vec<(&Expr, Option<Span>)> = vec![(expr, None)];
        while let Some((expr, outer_span)) = work.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let report = || Some(outer_span.unwrap_or(expr.span));
            match &expr.kind {
                ExprKind::Number(_)
                | ExprKind::Boolean(_)
                | ExprKind::Text(_)
                | ExprKind::None
                | ExprKind::Duration(_)
                | ExprKind::Refused => {}
                ExprKind::Template(parts) => {
                    for part in self.meter.each(parts.iter().rev()) {
                        if let out::Part::Value(value) = part {
                            work.push((value, outer_span));
                        }
                    }
                }
                ExprKind::List(items) => {
                    for item in self.meter.each(items.iter().rev()) {
                        work.push((item, outer_span));
                    }
                }
                ExprKind::Read(read) => match read {
                    Read::Value { .. } => {}
                    Read::Prop(_) if props => {}
                    // Fixed when what was matched is.
                    Read::Matched(id) => {
                        if let Some(subject) = self.matched_subject(*id) {
                            work.push((subject, outer_span.or(Some(expr.span))));
                        }
                    }
                    Read::Prop(_)
                    | Read::State(_)
                    | Read::Derive(_)
                    | Read::Parameter(_)
                    | Read::Fact(_)
                    | Read::Resource(_)
                    | Read::AppOpen
                    | Read::Mutation(_)
                    | Read::Asked(_)
                    | Read::Let(_) => return report(),
                },
                ExprKind::Field { of, .. }
                | ExprKind::Unwrap(of)
                | ExprKind::Not(of)
                | ExprKind::Negative(of)
                | ExprKind::IsVariant { value: of, .. }
                | ExprKind::As(of)
                | ExprKind::Given { value: of, .. } => work.push((of, outer_span)),
                ExprKind::Index { of, index } => {
                    work.push((index, outer_span));
                    work.push((of, outer_span));
                }
                ExprKind::Call(Call::Shape { spread, fields, .. }) => {
                    for field in self.meter.each(fields.iter().rev()) {
                        if let out::ShapeField::Explicit(expr) = field {
                            work.push((expr, outer_span));
                        }
                    }
                    if let Some(base) = spread.as_deref() {
                        work.push((base, outer_span));
                    }
                }
                ExprKind::Call(Call::TaggedVariant { arguments, .. }) => {
                    for arg in self.meter.each(arguments.iter().rev()) {
                        work.push((arg, outer_span));
                    }
                }
                ExprKind::Call(
                    Call::Valid { of, .. }
                    | Call::Problem { of, .. }
                    | Call::BuiltinLength(of)
                    | Call::BuiltinAbs(of)
                    | Call::BuiltinParseInt(of)
                    | Call::BuiltinParseNumber(of)
                    | Call::BuiltinRound { value: of, .. }
                    | Call::BuiltinSum { list: of, .. }
                    | Call::BuiltinSortBy { list: of, .. },
                ) => work.push((of, outer_span)),
                ExprKind::Call(Call::BuiltinParseDigits { text, width }) => {
                    work.push((width, outer_span));
                    work.push((text, outer_span));
                }
                ExprKind::Call(
                    Call::BuiltinMap { list, body, .. }
                    | Call::BuiltinFilter { list, body, .. }
                    | Call::BuiltinFind { list, body, .. }
                    | Call::BuiltinAny { list, body, .. }
                    | Call::BuiltinAll { list, body, .. }
                    | Call::BuiltinCount { list, body, .. },
                ) => {
                    work.push((body, outer_span));
                    work.push((list, outer_span));
                }
                ExprKind::Call(
                    Call::BuiltinContains { list, value }
                    | Call::BuiltinRemove { list, value }
                    | Call::BuiltinAppend { list, value }
                    | Call::BuiltinToggle { list, value },
                ) => {
                    work.push((value, outer_span));
                    work.push((list, outer_span));
                }
                // A function's body reads only what it is handed, so a call is
                // fixed when what it is handed is.
                ExprKind::Call(Call::Function { arguments, .. }) => {
                    for argument in self.meter.each(arguments.iter().rev()) {
                        work.push((&argument.value, outer_span));
                    }
                }
                ExprKind::Call(Call::HasSlot(_)) if props => {}
                ExprKind::Call(
                    Call::Pending(_)
                    | Call::Failed(_)
                    | Call::Failure(_)
                    | Call::ReadPending(_)
                    | Call::ReadFailed(_)
                    | Call::ReadFailure(_)
                    | Call::Current(_)
                    | Call::Since(_)
                    | Call::Env(_)
                    | Call::HasSlot(_),
                ) => return report(),
                // The router's start is fixed; what it holds changes.
                ExprKind::Call(Call::Router(out::RouterCall::New)) => {}
                ExprKind::Call(Call::Router(out::RouterCall::Path { values, .. })) => {
                    for value in self.meter.each(values.iter().rev()) {
                        work.push((value, outer_span));
                    }
                }
                ExprKind::Call(Call::Router(out::RouterCall::Top { router } | out::RouterCall::Depth { router })) => {
                    work.push((router, outer_span));
                }
                ExprKind::Call(Call::Router(out::RouterCall::Query { entry, .. })) => work.push((entry, outer_span)),
                ExprKind::Call(Call::Router(out::RouterCall::Change { router, place, .. })) => {
                    if let Some(place) = place.as_deref() {
                        work.push((place, outer_span));
                    }
                    work.push((router, outer_span));
                }
                ExprKind::Binary { left, right, .. } => {
                    work.push((right, outer_span));
                    work.push((left, outer_span));
                }
                ExprKind::If { condition, then, otherwise } => {
                    work.push((otherwise, outer_span));
                    work.push((then, outer_span));
                    work.push((condition, outer_span));
                }
                ExprKind::Match { value, cases } => {
                    for case in self.meter.each(cases.iter().rev()) {
                        work.push((&case.value, outer_span));
                    }
                    work.push((value, outer_span));
                }
            }
        }
        None
    }

    /// A shape written out, with optional leading `..base` spread for
    /// same-shape copy/update or cross-shape projection. Names are copied
    /// only into a refusal's message: each literal reads its fields' names
    /// in place.
    fn shape_literal(&mut self, cx: &mut Cx<'a>, span: Span, shape: usize, arguments: &'a [syn::Argument]) -> Expr {
        let count = self.shapes.get(shape).map_or(0, |info| info.fields.len());
        // A slot for each field, however few are written: the product of
        // a shape's fields and the times it is written out.
        self.meter.charge(count);
        let mut fields: Vec<Option<Expr>> = vec![None; count]; // unmetered: charged above
        // The fields a name not among them was meant to be: one for each
        // suggestion, so at most `MAX_LOOKUPS`.
        let mut meant_fields: Vec<usize> = Vec::new();
        let mut strays: Vec<Stray<'a>> = Vec::new();
        let declared: Option<(&'a syn::Shape, usize)> = self.shapes.get(shape).map(|info| (info.syntax, info.file));
        // The shape's name as written, read in place.
        let shape_name: &'a str = declared.map_or("", |(syntax, _)| syntax.name.text.as_str());

        let mut spread_arg: Option<(Span, &'a syn::Expr)> = None;
        let mut spread_refused = false;
        for (arg_idx, argument) in self.meter.each(arguments.iter().enumerate()) {
            if let Some(spread_span) = argument.spread {
                if argument.name.is_some() {
                    spread_refused = true;
                    let message = format!(
                        "a spread `{}base` cannot be named; write `{}base` first without a field name",
                        words::SPREAD,
                        words::SPREAD
                    );
                    let fix = Remedy::of_form(format!(
                        "Write `{shape_name}({}base, …)` with the spread first and unnamed.",
                        words::SPREAD
                    ));
                    self.refuse(cx.file(), argument.span, ids::CALL_ARGUMENTS, message, fix);
                } else if arg_idx != 0 {
                    spread_refused = true;
                    let (message, fix_text) = if spread_arg.is_some() {
                        (
                            format!("`{shape_name}` takes at most one leading `{}base` spread", words::SPREAD),
                            format!("Keep a single leading `{}base` spread in `{shape_name}(…)`.", words::SPREAD),
                        )
                    } else {
                        (
                            format!("a spread `{}base` must appear first in `{shape_name}(…)`", words::SPREAD),
                            format!("Move `{}base` to the first argument of `{shape_name}(…)`.", words::SPREAD),
                        )
                    };
                    self.refuse(cx.file(), spread_span, ids::CALL_ARGUMENTS, message, Remedy::of_form(fix_text));
                } else {
                    spread_arg = Some((spread_span, &argument.value));
                }
                continue;
            }
            let (name_text, name_span) = match &argument.name {
                Some(name) => (name.text.as_str(), name.span),
                None => match &argument.value.kind {
                    syn::ExprKind::Name(bare) => (bare.as_str(), argument.value.span),
                    _ => {
                        let message = format!("name each field of `{shape_name}`: `id=…`");
                        let first = self.shapes.get(shape).and_then(|info| info.syntax.fields.first()).map_or("", |field| field.name.text.as_str());
                        let fix = Remedy::written(Written::ShapeUnnamedField, format!("Write each value as `field=value`, with the names `{shape_name}` declares, such as `{first}=…`."));
                        self.refuse(cx.file(), argument.span, ids::CALL_ARGUMENTS, message, fix);
                        continue;
                    }
                },
            };
            let index = self.shapes.get(shape).and_then(|info| info.by_name.get(name_text)).copied();
            let Some(index) = index else {
                if self.incomplete_shape(shape) {
                    continue;
                }
                let said = format!("`{shape_name}` has no field `{name_text}`");
                let pick = self.pick(name_text, |visit| self.fields_of(shape, visit));
                // The field it was meant to be is not refused as left out
                // too: the one mistake is the one refusal.
                if let Pick::One(_, What::Field(_, meant)) = pick {
                    meant_fields.push(meant);
                }
                let listing = self.fields_listed(shape);
                let fix = self.unknown_field_fix(out::ShapeId(shape), name_text);
                strays.push(Stray { at: name_span, word: name_text, kind: ids::SHAPE_UNKNOWN_FIELD, said, pick, fix, listing });
                continue;
            };
            let field_sym = crate::refs::SymbolId::ShapeField { shape: out::ShapeId(shape), index };
            if argument.name.is_some() {
                self.record_ref(cx.file(), name_span, field_sym, crate::refs::RefKind::PropArg, None);
            } else {
                self.record_shorthand_prop(cx.file(), name_span, field_sym, name_text);
            }
            let ty = self.shapes.get(shape).and_then(|info| info.fields.get(index)).map_or_else(poison, |field| field.ty.clone());
            let field = declared.and_then(|(syntax, file)| Some((syntax, syntax.fields.get(index)?, file)));
            let value = match field {
                Some((syntax, field, file)) => {
                    let set = Set::Field { shape: &syntax.name.text };
                    self.value(cx, &argument.value, &ty, Expected::declared(set, file, &field.name))
                }
                // A field the checker holds and the shape's text does not:
                // its declaration was refused.
                None => self.expr(cx, &argument.value, Some(Want::Hint(&ty))),
            };
            match fields.get_mut(index) {
                Some(slot @ None) => *slot = Some(value),
                _ => {
                    let message = format!("`{name_text}` is given twice");
                    let fix = Remedy::written(Written::ShapeFieldTwice, format!("Give `{name_text}` once: a shape holds one value for each field."));
                    self.refuse(cx.file(), name_span, ids::CALL_ARGUMENTS, message, fix);
                }
            }
        }

        // Resolve the optional leading `..base` spread expression.
        let spread_source: Option<(Span, out::ShapeId, Expr, &'a syn::Expr)> = if let Some((spread_span, base_syn)) = spread_arg {
            let base_expr = self.part(cx, base_syn, None);
            match &base_expr.ty {
                Ty::Shape(src_shape) => Some((spread_span, *src_shape, base_expr, base_syn)),
                ty if is_poison(ty) => {
                    spread_refused = true;
                    None
                }
                Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Shape(_)) => {
                    spread_refused = true;
                    let subject = super::expected::spelled(base_syn).unwrap_or_else(|| "…".to_string());
                    let message = format!(
                        "this may be `{}`: take it apart with `{}` before spreading `{}` into `{shape_name}`",
                        words::NONE,
                        words::MATCH,
                        words::SPREAD
                    );
                    let fix = Remedy::of_form(format!(
                        "Take `{subject}` apart with `{} {subject}` (`{} {}(v)`) before spreading `{}v` into `{shape_name}`.",
                        words::MATCH,
                        words::CASE,
                        words::SOME,
                        words::SPREAD
                    ));
                    self.refuse(cx.file(), base_expr.span, ids::OPTIONAL_UNGUARDED, message, fix);
                    None
                }
                other => {
                    spread_refused = true;
                    let shown = self.show(other);
                    let a = super::article(&shown);
                    let message = format!(
                        "`{}` spreads a `{}` value into `{shape_name}`, and this is {a} `{shown}`",
                        words::SPREAD,
                        words::SHAPE
                    );
                    let fix = Remedy::of_form(format!(
                        "Spread a value whose type is a declared `{}`.",
                        words::SHAPE
                    ));
                    self.refuse(cx.file(), base_expr.span, ids::TYPE_MISMATCH, message, fix);
                    None
                }
            }
        } else {
            None
        };

        // What is left out, which the strays may say.
        let mut needs = Needs::nothing();
        let mut out: Vec<out::ShapeField> = Vec::new();
        let mut copied_count = 0usize;
        let mut cross_shape_mismatch = false;
        let record_cross_spread = self.collect_refs
            && spread_source
                .as_ref()
                .is_some_and(|(_, src_shape, _, _)| src_shape.0 != shape);
        let mut spread_copied_fields: Vec<String> = Vec::new();
        let mut spread_explicit_overrides: Vec<String> = Vec::new();
        for (index, slot) in self.meter.each(fields.into_iter().enumerate()) {
            let Some((dst_name, field_ty)) = self
                .shapes
                .get(shape)
                .and_then(|info| info.fields.get(index))
                .map(|field| (field.name.text.clone(), field.ty.clone()))
            else {
                continue;
            };
            match slot {
                Some(value) => {
                    if record_cross_spread {
                        spread_explicit_overrides.push(dst_name);
                    }
                    out.push(out::ShapeField::Explicit(value));
                }
                None => {
                    if let Some((_, src_shape, ref base_expr, base_syn)) = spread_source
                        && let Some(src_index) = self
                            .shapes
                            .get(src_shape.0)
                            .and_then(|info| info.by_name.get(dst_name.as_str()))
                            .copied()
                    {
                        let src_ty = self
                            .shapes
                            .get(src_shape.0)
                            .and_then(|info| info.fields.get(src_index))
                            .map_or_else(poison, |f| f.ty.clone());
                        if src_shape.0 == shape || src_ty == field_ty {
                            copied_count = copied_count.saturating_add(1);
                            if record_cross_spread {
                                spread_copied_fields.push(dst_name.clone());
                            }
                            out.push(out::ShapeField::Copied {
                                src_shape,
                                src_index,
                                field_name: dst_name,
                            });
                            continue;
                        }
                        cross_shape_mismatch = true;
                        if !is_poison(&src_ty) && !is_poison(&field_ty) {
                            let src_name = self
                                .shapes
                                .get(src_shape.0)
                                .map_or("", |info| info.syntax.name.text.as_str());
                            let src_shown = self.show(&src_ty);
                            let dst_shown = self.show(&field_ty);
                            let base_label = super::expected::spelled(base_syn).unwrap_or_else(|| "base".to_string());
                            let message = format!(
                                "cannot copy field `{dst_name}` from `{src_name}` (`{src_shown}`) into `{shape_name}` (`{dst_shown}`): cross-shape spread requires exact type identity"
                            );
                            let fix = Remedy::of_form(format!(
                                "Override `{dst_name}` explicitly: `{shape_name}({}{base_label}, {dst_name}=…)`.",
                                words::SPREAD
                            ));
                            self.refuse(cx.file(), base_expr.span, ids::TYPE_MISMATCH, message, fix);
                        }
                        out.push(out::ShapeField::Explicit(super::poisoned(span)));
                        continue;
                    }
                    if let Some(default_expr) = self
                        .shapes
                        .get(shape)
                        .and_then(|info| info.defaults.get(index))
                        .and_then(Option::as_ref)
                        .cloned()
                    {
                        out.push(out::ShapeField::Explicit(self.instantiate_default_expr(cx.file(), &default_expr, span)));
                    } else if matches!(field_ty, Ty::Optional(_)) {
                        out.push(out::ShapeField::Explicit(Expr { span, ty: field_ty, kind: ExprKind::None }));
                    } else if meant_fields.contains(&index) || spread_refused || self.incomplete_shape(shape) {
                        // unmetered: at most MAX_LOOKUPS
                        out.push(out::ShapeField::Explicit(super::poisoned(span)));
                    } else if let Some(syntax) = declared.and_then(|(syntax, _)| syntax.fields.get(index)) {
                        needs.names.push(syntax.name.text.clone());
                    }
                }
            }
        }
        if record_cross_spread
            && !spread_refused
            && !cross_shape_mismatch
            && copied_count > 0
            && let Some((spread_span, src_shape, _, _)) = &spread_source
            && let Some(refs) = self.symbol_refs.as_mut()
        {
            refs.record_implicit_spread_copy(crate::refs::ImplicitSpreadCopy {
                file: out::FileId(cx.file()),
                spread_span: *spread_span,
                dst_shape: out::ShapeId(shape),
                src_shape: *src_shape,
                copied_fields: spread_copied_fields,
                explicit_overrides: spread_explicit_overrides,
            });
        }
        // Refuse zero-overlap cross-shape spreads (`src_shape != dst_shape` with 0 copied fields).
        if let Some((spread_span, src_shape, _, _)) = &spread_source
            && src_shape.0 != shape
            && copied_count == 0
            && !cross_shape_mismatch
            && !spread_refused
            && !self.incomplete_shape(shape)
            && !self.incomplete_shape(src_shape.0)
        {
            let src_name = self
                .shapes
                .get(src_shape.0)
                .map_or("", |info| info.syntax.name.text.as_str());
            let message = format!("`{}` from `{src_name}` copies no fields into `{shape_name}`", words::SPREAD);
            let fix = Remedy::of_form(format!(
                "Remove the unused `{}` spread, or spread a shape that shares unoverridden matching fields with `{shape_name}`.",
                words::SPREAD
            ));
            self.refuse(cx.file(), *spread_span, ids::CALL_ARGUMENTS, message, fix);
        }
        // Said only for a shape written with a mistake in its names.
        if let (Some((syntax, file)), false) = (declared, strays.is_empty() && needs.names.is_empty()) {
            needs.owner = format!("`{shape_name}`");
            needs.declared = Some(Seen { file, at: syntax.name.span, note: format!("`{shape_name}` is declared here") });
        }
        if let Some(first) = needs.names.first() {
            let names = listed(needs.names.iter().map(String::as_str), needs.names.len()); // unmetered: at most MAX_LISTED taken
            let message = format!("`{shape_name}` needs {names}");
            let fix = if needs.names.len() == 1 {
                Remedy::written(Written::ShapeNeedsOne, format!("Give `{first}` a value: `{shape_name}({first}=…)`, beside the fields given."))
            } else {
                Remedy::written(Written::ShapeNeedsMany, format!("Give each a value: `{shape_name}({})`, beside the fields given.", given_each(&needs.names)))
            };
            let also = needs.declared.as_ref().map(|seen| Seen { file: seen.file, at: seen.at, note: seen.note.clone() }).into_iter().collect(); // unmetered: at most one
            needs.missing = Some(Missing { at: span, kind: ids::CALL_ARGUMENTS, message, fix, also });
        }
        self.given_by_name(cx.file(), strays, needs);
        Expr {
            span,
            ty: Ty::Shape(out::ShapeId(shape)),
            kind: ExprKind::Call(Call::Shape {
                shape: out::ShapeId(shape),
                spread: spread_source.map(|(_, _, base_expr, _)| Box::new(base_expr)),
                fields: out,
            }),
        }
    }

    /// Binds a call's arguments to what it is handed to: each in order to
    /// a parameter, and each by name to the parameter of that name.
    ///
    /// The work is in the arguments written; only a call that leaves out a
    /// parameter, which is refused, also looks over the callee's
    /// parameters, to name the one left out.
    pub(super) fn arguments(&mut self, cx: &mut Cx<'a>, span: Span, callee: Callee, arguments: &[&'a syn::Argument]) -> Bound {
        let callee_name = self.callee_name(callee);
        let mut had_spread = false;
        for argument in self.meter.each(arguments) {
            if let Some(spread_span) = argument.spread {
                had_spread = true;
                let message = format!("`{}` spread is only supported on a `shape` literal, not `{callee_name}`", words::SPREAD);
                let fix = Remedy::of_form(format!("Remove `{}` and pass explicit arguments to `{callee_name}`.", words::SPREAD));
                self.refuse(cx.file(), spread_span, ids::CALL_ARGUMENTS, message, fix);
            }
        }
        if had_spread {
            return Bound { arguments: Vec::new() };
        }
        let callee_file = self.callee_declared(callee).map(|(file, _)| file);
        // `unset_customer("plan", "goal")`: several bare strings in order
        // where one list of names is expected. Check each argument once; if
        // every one is a string, offer wrapping them in one list, otherwise
        // keep the first checked value for the normal loop so nothing is
        // checked twice.
        let mut prechecked_first: Option<Expr> = None;
        if matches!(callee, Callee::Send(send) if self.is_shipped(send, crate::library::UNSET_CUSTOMER))
            && arguments.len() > 1
            && self.meter.each(arguments.iter()).all(|argument| argument.name.is_none())
            && arguments.first().is_some_and(|first| !matches!(first.value.kind, syn::ExprKind::List(_)))
        {
            let mut parts: Vec<String> = Vec::new();
            let mut all_text = true;
            let mut all_written = true;
            for (position, argument) in self.meter.each(arguments.iter().enumerate()) {
                let value = self.expr(cx, &argument.value, Some(Want::Hint(&Ty::Text)));
                if !matches!(value.ty, Ty::Text) {
                    all_text = false;
                }
                if position == 0 {
                    prechecked_first = Some(value);
                }
                match self.written_at(cx.file(), argument.value.span).filter(|text| !text.contains('\n')) {
                    Some(text) => parts.push(text.to_owned()),
                    None => all_written = false,
                }
            }
            if all_text {
                let listed = if all_written { format!("[{}]", parts.join(", ")) } else { "[…]".to_string() }; // unmetered: the call's arguments, charged above
                let message = format!(
                    "`{callee_name}` takes one list of property names (`{}[]`), not {} separate arguments",
                    words::STRING,
                    arguments.len()
                );
                let fix = Remedy::written(Written::UnsetCustomerMany, format!("Put the names in one list: `{callee_name}({listed})`."));
                let at = match (arguments.first(), arguments.last()) {
                    (Some(first), Some(last)) => Span::new(first.span.start, last.span.end),
                    _ => span,
                };
                let write = all_written.then(|| ids::Edit { at, text: listed });
                self.raise(Raised { write, ..Raised::new(cx.file(), at, ids::CALL_ARGUMENTS, message, fix) });
                return Bound { arguments: vec![out::Argument { span: at, to: To::Parameter(0), value: super::poisoned(at) }] };
            }
        }
        // The names given that `callee` does not declare.
        let mut strays: Vec<Stray<'a>> = Vec::new();
        let parameter_count = self.signature_of(callee).map_or(0, |signature| signature.parameters.len());
        // Which parameters are given, and how many of the required ones.
        // Only looked up and counted, never walked: the work is in the
        // arguments written.
        let mut given: HashSet<usize> = HashSet::new();
        let mut given_required = 0usize;
        // The parameters a name not among them was meant to be.
        let mut meant: Vec<usize> = Vec::new();
        let mut next = 0usize;
        let mut targets = Vec::new();
        for argument in self.meter.each(arguments) {
            let target = match &argument.name {
                None => {
                    let index = next;
                    next = next.saturating_add(1);
                    if index < parameter_count { Target::Parameter(index) } else { Target::Overflow }
                }
                Some(name) => {
                    let text = name.text.as_str();
                    match self.signature_of(callee).and_then(|signature| signature.by_name.get(text)).copied() {
                        Some(index) => Target::Parameter(index),
                        None => {
                            // The parameter it was meant to be is given:
                            // not refused as left out too.
                            let pick = self.pick(text, |visit| self.takes_of(callee, visit));
                            if let Pick::One(_, What::Parameter(_, index)) = pick {
                                meant.push(index);
                            }
                            Target::Unknown(text, pick)
                        }
                    }
                }
            };
            let target = match target {
                Target::Parameter(index) if given.insert(index) => {
                    if self.parameter(callee, index).is_some_and(|field| !matches!(field.ty, Ty::Optional(_))) {
                        given_required = given_required.saturating_add(1);
                    }
                    Target::Parameter(index)
                }
                Target::Parameter(_) => Target::Twice(argument.name.as_ref().map_or("", |name| name.text.as_str())),
                other => other,
            };
            targets.push(target);
        }
        // A parameter a name was meant to be counts as given, once every
        // argument has been placed, so it is not refused as left out.
        for index in self.meter.each(meant) {
            if given.insert(index) && self.parameter(callee, index).is_some_and(|field| !matches!(field.ty, Ty::Optional(_))) {
                given_required = given_required.saturating_add(1);
            }
        }
        // A parameter with no type that the call leaves out, and the
        // arguments named for no parameter: these are what it would take,
        // in a shape (`call.arguments`).
        let stated_left = self.stated_left_out(callee, &given);
        let unknown: Vec<usize> = match stated_left {
            Some(_) => self
                .meter
                .each(targets.iter().enumerate())
                .filter(|(_, target)| matches!(target, Target::Unknown(_, pick) if !matches!(pick, Pick::One(..))))
                .map(|(at, _)| at)
                .collect(),
            None => Vec::new(),
        };
        let mut folded = false;
        let mut out = Vec::new();
        for (argument, target) in self.meter.each(arguments.iter().zip(targets)) {
            match target {
                Target::Parameter(index) if self.parameter(callee, index).is_some_and(|field| matches!(bare(&field.ty), Ty::Stated)) => {
                    let value = self.stated(cx, span, callee, index, argument, arguments);
                    out.push(out::Argument { span: argument.span, to: To::Parameter(index), value });
                }
                Target::Parameter(index) => {
                    let want = self.parameter(callee, index).map(|field| field.ty.clone()).unwrap_or_else(poison);
                    let expected = match self.parameter_declared(callee, index) {
                        Some((file, name)) => Expected::declared(Set::Parameter(callee), file, name),
                        None => Expected::by(Plain::Refused),
                    };
                    let value = if let Some(got) = prechecked_first.take() {
                        if self.fit(cx, &want, &got, Some(&argument.value), &expected) {
                            turned(&want, got)
                        } else {
                            got
                        }
                    } else {
                        self.value(cx, &argument.value, &want, expected)
                    };
                    out.push(out::Argument { span: argument.span, to: To::Parameter(index), value });
                }
                Target::Overflow => {
                    let message = format!("`{callee_name}` takes {parameter_count} values, and this is one more");
                    let fix = Remedy::written(Written::OverflowFixed, format!("Remove this value: `{callee_name}` declares no parameter for it."));
                    self.refuse(cx.file(), argument.span, ids::CALL_ARGUMENTS, message, fix);
                }
                Target::Unknown(name, pick) if !matches!(pick, Pick::One(..)) && stated_left.is_some() => {
                    // The names a parameter with no type takes, as one
                    // shape: said once, at the first, for all of them.
                    if let (Some(stated), false) = (stated_left, folded) {
                        folded = true;
                        self.fold_into_shape(cx, span, callee, stated, name, argument, arguments, &unknown);
                    }
                }
                Target::Unknown(name, pick) => {
                    let at = argument.name.as_ref().map_or(argument.span, |name| name.span);
                    let kind = ids::CALL_ARGUMENTS;
                    let said = format!("`{callee_name}` has no parameter `{name}`");
                    let fix = Remedy::written(Written::UnknownParameter, format!("Give `{callee_name}` only the parameters it declares, by their names."));
                    let listing = self.takes_listed(callee);
                    strays.push(Stray { at, word: name, kind, said, pick, fix, listing });
                }
                Target::Twice(name) => {
                    let at = argument.name.as_ref().map_or(argument.span, |name| name.span);
                    let (message, fix) = if name.is_empty() {
                        ("this parameter is given twice".to_string(), Remedy::here(Written::GivenTwiceInOrder, "Give each parameter once: a value in order and the same parameter by name are one parameter given twice."))
                    } else {
                        (format!("`{name}` is given twice"), Remedy::written(Written::GivenTwice, format!("Give `{name}` once.")))
                    };
                    self.refuse(cx.file(), at, ids::CALL_ARGUMENTS, message, fix);
                }
            }
        }
        // What is left out, which a name given that `callee` does not
        // declare may say.
        let required = self.signature_of(callee).map_or(0, |signature| signature.required);
        let mut needs = Needs::nothing();
        let mut left_out: Vec<usize> = Vec::new();
        if given_required < required {
            for index in self.meter.each(0..parameter_count) {
                let Some(field) = self.parameter(callee, index) else { continue };
                if matches!(field.ty, Ty::Optional(_)) || given.contains(&index) {
                    continue;
                }
                left_out.push(index);
            }
        }
        // Said only for a call with a mistake in its names.
        if let (Some((file, name)), false) = (self.callee_declared(callee), strays.is_empty() && left_out.is_empty()) {
            needs.owner = format!("`{callee_name}`");
            needs.declared = Some(Seen { file, at: name.span, note: format!("`{callee_name}` is declared here") });
        }
        // Looked over only when something is left out, so a call given
        // all it takes spends nothing here.
        let mut also: Vec<Seen> = Vec::new();
        if !left_out.is_empty() {
            for &index in self.meter.each(&left_out) {
                let Some(field) = self.parameter(callee, index) else { continue };
                needs.names.push(field.name.text.clone());
                if let (Some(file), true) = (callee_file, also.len() < crate::limits::MAX_LISTED) {
                    also.push(Seen { file, at: field.name.span, note: format!("`{}` is declared here", field.name.text) });
                }
            }
        }
        if let Some(first) = needs.names.first() {
            let names = listed(needs.names.iter().map(String::as_str), needs.names.len()); // unmetered: at most MAX_LISTED taken
            let message = format!("`{callee_name}` needs {names}");
            // In order only where the values written in order end just
            // before what is left out, and what is left out is one run.
            let in_order = left_out.iter().enumerate().all(|(at, &index)| index == next.saturating_add(at)); // unmetered: what was left out, charged above
            let fix = if needs.names.len() == 1 {
                let mut ways = vec![format!("`{first}=…`")];
                if in_order {
                    ways.push("in its place in order".to_string());
                }
                Remedy::one_of(Written::NeedsOne, &format!("Give `{first}` to `{callee_name}`: "), &ways, ".")
            } else {
                let mut ways = vec![format!("`{}`", given_each(&needs.names))];
                if in_order {
                    ways.push("in their places in order".to_string());
                }
                Remedy::one_of(Written::NeedsMany, &format!("Give each to `{callee_name}`: "), &ways, ".")
            };
            needs.missing = Some(Missing { at: span, kind: ids::CALL_ARGUMENTS, message, fix, also });
        }
        self.given_by_name(cx.file(), strays, needs);
        Bound { arguments: out }
    }

    /// The first parameter of `callee` with no type that the call does not
    /// give, by its position: the one a shape of the names it does not
    /// declare would be handed to.
    fn stated_left_out(&self, callee: Callee, given: &HashSet<usize>) -> Option<usize> {
        let signature = self.signature_of(callee)?;
        if !signature.stated {
            return None;
        }
        self.meter
            .each(signature.parameters.iter().enumerate())
            .find(|(at, field)| matches!(bare(&field.ty), Ty::Stated) && !given.contains(at))
            .map(|(at, _)| at)
    }

    /// The value handed to a parameter with no type, the parameter of
    /// `callee` at `index`: a value whose type is a shape declared or
    /// brought in, typed by itself, which states the parameter's type for
    /// this call. Anything else is refused (`call.shape_needed`), with the
    /// shape to declare and the call that hands one; nothing else of a
    /// shape is judged here, where it is declared already is.
    fn stated(&mut self, cx: &mut Cx<'a>, call: Span, callee: Callee, index: usize, argument: &'a syn::Argument, arguments: &[&'a syn::Argument]) -> Expr {
        let value = self.expr(cx, &argument.value, None);
        if let Ty::Shape(shape) = value.ty {
            if self.shape_tagged_enums.get(shape.0).copied().unwrap_or(false) {
                let shape_name = self.shapes.get(shape.0).map_or("shape", |info| info.syntax.name.text.as_str());
                let message = format!(
                    "`{shape_name}` holds a named `{}`, which cannot cross a host boundary yet",
                    words::ENUM
                );
                self.refuse(cx.file(), argument.value.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                return super::poisoned(argument.value.span);
            }
            if let Some(handed) = self.handed_mut(callee) {
                handed.hand(index, shape);
            }
            return value;
        }
        if is_poison(&value.ty) {
            return value;
        }
        let file = cx.file();
        let parameter = self.parameter(callee, index).map_or_else(String::new, |field| field.name.text.clone());
        let callee_name = self.callee_name(callee);
        let is_picture = matches!(callee, Callee::Extern(ext) if self.is_media_maker(ext));
        let shape = if is_picture {
            let preferred: &[&str] = match parameter.as_str() {
                "references" => &["Start", "PictureReferences", "ModelReferences"],
                "settings" => &["Tall", "PictureSettings", "ModelSettings"],
                _ => &[],
            };
            self.free_shape_name(cx, preferred, &super::shape_named_for(&callee_name, arguments), &parameter)
        } else {
            super::shape_named_for(&callee_name, arguments)
        };
        let field = if is_picture && parameter == "references" {
            if matches!(value.ty, Ty::List(_)) { "image_urls".to_string() } else { "first_frame_url".to_string() }
        } else {
            match &argument.value.kind {
                syn::ExprKind::Name(name) => name.clone(),
                syn::ExprKind::Field { name, .. } => name.text.clone(),
                _ => "plan".to_string(),
            }
        };
        let shown = self.show(&value.ty);
        let written = self.written_at(file, argument.value.span).unwrap_or("…");
        let handed = format!("{shape}({field}={written})");
        let message = if is_picture && parameter == "references" {
            format!(
                "`{parameter}` takes a value of a shape you declare, with a field for each input the model takes. Write `{shape_kw} {shape}` with the line `{field}: {shown}`, and `{parameter}={handed}`.",
                shape_kw = words::SHAPE,
            )
        } else {
            let take = format!("`{parameter}` takes a value of a shape you declare. Write `{} {shape}` with the line `{field}: {shown}` beneath it, and", words::SHAPE);
            match (
                self.written_at(file, call),
                self.written_at(file, Span::new(call.start, argument.value.span.start)),
                self.written_at(file, Span::new(argument.value.span.end, call.end)),
            ) {
                (Some(whole), Some(before), Some(after)) => format!("`{whole}`: {take} `{before}{handed}{after}`."),
                _ => format!("{take} `{parameter}={handed}`."),
            }
        };
        self.refuse(file, argument.value.span, ids::CALL_SHAPE_NEEDED, message, ids::CALL_SHAPE_NEEDED.remedy());
        super::poisoned(argument.value.span)
    }

    /// What the calls of `callee` hand its parameters with no type
    /// ([`out::Handed`]): a `source` or a `send`'s; none for any other.
    pub(super) fn handed(&self, callee: Callee) -> Option<&out::Handed> {
        match callee {
            Callee::Extern(at) => self.externs.get(at).map(|info| &info.handed),
            Callee::Send(at) => self.sends.get(at).map(|info| &info.handed),
            Callee::Function(_) | Callee::Event(_) => None,
        }
    }

    fn handed_mut(&mut self, callee: Callee) -> Option<&mut out::Handed> {
        match callee {
            Callee::Extern(at) => self.externs.get_mut(at).map(|info| &mut info.handed),
            Callee::Send(at) => self.sends.get_mut(at).map(|info| &mut info.handed),
            Callee::Function(_) | Callee::Event(_) => None,
        }
    }

    /// `call.arguments` for the arguments of a call named for no parameter
    /// of `callee`, which has a parameter with no type, `stated`, that the
    /// call does not give: said once at `first`, the first of them, with
    /// the shape that holds them all and the call that hands it. `unknown`
    /// is each of them by its position among `arguments`.
    #[allow(clippy::too_many_arguments)]
    fn fold_into_shape(
        &mut self,
        cx: &mut Cx<'a>,
        call: Span,
        callee: Callee,
        stated: usize,
        first: &str,
        at: &'a syn::Argument,
        arguments: &[&'a syn::Argument],
        unknown: &[usize],
    ) {
        let file = cx.file();
        let callee_name = self.callee_name(callee);
        let parameter = self.parameter(callee, stated).map_or_else(String::new, |field| field.name.text.clone());
        let is_picture = matches!(callee, Callee::Extern(ext) if self.is_media_maker(ext));
        let shape = if is_picture {
            let preferred: &[&str] = match parameter.as_str() {
                "settings" => &["Tall", "PictureSettings", "ModelSettings"],
                "references" => &["Start", "PictureReferences", "ModelReferences"],
                _ => &[],
            };
            self.free_shape_name(cx, preferred, &super::shape_named_for(&callee_name, arguments), &parameter)
        } else {
            super::shape_named_for(&callee_name, arguments)
        };
        let mut fields: Vec<String> = Vec::new();
        let mut handed: Vec<String> = Vec::new();
        let mut kept: Vec<String> = Vec::new();
        let mut whole = true;
        for (position, argument) in self.meter.each(arguments.iter().enumerate()) {
            let written = self.written_at(file, argument.span);
            whole &= written.is_some();
            let written = written.unwrap_or("…").to_string();
            if !unknown.contains(&position) {
                kept.push(written);
                continue;
            }
            let name = argument.name.as_ref().map_or("", |name| name.text.as_str());
            let value = self.expr(cx, &argument.value, None);
            let shown = if is_poison(&value.ty) { "…".to_string() } else { self.show(&value.ty) };
            fields.push(format!("`{name}: {shown}`"));
            handed.push(written);
        }
        let param_handed = format!("{parameter}={shape}({})", handed.join(", ")); // unmetered: the call's arguments, charged above
        kept.push(param_handed.clone());
        let fields = match fields.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, before)) => format!("{} and {last}", before.join(", ")), // unmetered: as above
            None => String::new(),
        };
        let rewritten = format!("{callee_name}({})", kept.join(", ")); // unmetered: as above
        let message = if is_picture && parameter == "settings" {
            format!(
                "`{callee_name}` has no `{first}`. Put the model's settings in a shape and hand that: `{shape_kw} {shape}` with {fields}, then `{param_handed}`.",
                shape_kw = words::SHAPE,
            )
        } else {
            let shape_line = format!("Put it in a shape and hand that: `{} {shape}` with {fields}, then `{rewritten}`.", words::SHAPE);
            match self.written_at(file, call).filter(|_| whole) {
                Some(call) => format!("`{call}`: `{callee_name}` has no `{first}`. {shape_line}"),
                None => format!("`{callee_name}` has no `{first}`. {shape_line}"),
            }
        };
        let place = at.name.as_ref().map_or(at.span, |name| name.span);
        let fix = Remedy::written(Written::FoldIntoShape, format!("Put the values `{callee_name}` does not declare in a shape, and hand it to `{parameter}`."));
        self.refuse(file, place, ids::CALL_ARGUMENTS, message, fix);
    }

    /// Picks a proposed shape name that does not collide with any shape, enum,
    /// component, or name in reach (including shipped libraries).
    fn free_shape_name(&self, cx: &Cx<'a>, preferred: &[&str], base: &str, parameter: &str) -> String {
        for &candidate in self.meter.each(preferred) {
            if !self.shape_name_taken(cx, candidate) {
                return candidate.to_owned();
            }
        }
        if !base.is_empty() && !self.shape_name_taken(cx, base) {
            return base.to_owned();
        }
        let param_title = super::shape_named_for(parameter, &[]);
        if !param_title.is_empty() {
            let combined = format!("{base}{param_title}");
            if !self.shape_name_taken(cx, &combined) {
                return combined;
            }
        }
        let input = format!("{base}Input");
        if !self.shape_name_taken(cx, &input) {
            return input;
        }
        for n in self.meter.each(2..=99) {
            let candidate = format!("{base}{n}");
            if !self.shape_name_taken(cx, &candidate) {
                return candidate;
            }
        }
        format!("{base}Shape")
    }

    fn shape_name_taken(&self, cx: &Cx<'a>, candidate: &str) -> bool {
        if self.meter.each(&self.shapes).any(|info| info.syntax.name.text == candidate)
            || self.meter.each(&self.components).any(|info| info.syntax.name.text == candidate)
        {
            return true;
        }
        !matches!(self.find(cx, candidate, Space::Type), Found::Nothing)
            || !matches!(self.find(cx, candidate, Space::Value), Found::Nothing)
    }

    fn signature_of(&self, callee: Callee) -> Option<&super::Signature<'a>> {
        match callee {
            Callee::Function(function) => self.functions.get(function).map(|info| &info.signature),
            Callee::Extern(declared) => self.externs.get(declared).map(|info| &info.signature),
            Callee::Send(send) => self.sends.get(send).map(|info| &info.signature),
            Callee::Event(event) => self.events.get(event).map(|info| &info.signature),
        }
    }

    pub(super) fn parameter(&self, callee: Callee, index: usize) -> Option<&out::FieldDecl> {
        self.signature_of(callee).and_then(|signature| signature.parameters.get(index))
    }

    /// The declaration of a callee's `index`th parameter: its file, and
    /// the name it declares as written there.
    fn parameter_declared(&self, callee: Callee, index: usize) -> Option<(usize, &'a syn::Name)> {
        let (file, _) = self.callee_declared(callee)?;
        let name = self.signature_of(callee)?.written.get(index).copied()?;
        Some((file, name))
    }

    /// The file a callee is declared in, and its name there.
    fn callee_declared(&self, callee: Callee) -> Option<(usize, &'a syn::Name)> {
        match callee {
            Callee::Function(function) => self.functions.get(function).map(|info| (info.file, &info.syntax.name)),
            Callee::Extern(declared) => self.externs.get(declared).map(|info| (info.file, &info.syntax.name)),
            Callee::Send(send) => self.sends.get(send).map(|info| (info.file, &info.syntax.name)),
            Callee::Event(event) => self.events.get(event).map(|info| (info.file, &info.syntax.name)),
        }
    }

    pub(super) fn callee_name(&self, callee: Callee) -> String {
        let name = match callee {
            Callee::Function(function) => self.functions.get(function).map(|info| &info.syntax.name),
            Callee::Extern(declared) => self.externs.get(declared).map(|info| &info.syntax.name),
            Callee::Send(send) => self.sends.get(send).map(|info| &info.syntax.name),
            Callee::Event(event) => self.events.get(event).map(|info| &info.syntax.name),
        };
        name.map_or_else(String::new, |name| name.text.clone())
    }

    /// Whether an expression cannot give its own type, and takes it from
    /// its place: so whatever is set beside it, or agrees with it, gives
    /// it one ([`Self::pair`], [`Self::agree`]). The leaves are `none`, an
    /// empty list, quoted text (a member where its place wants an enum)
    /// and a bare enum value two enums in reach share. A form that only hands its place's type on to
    /// its parts (a list, `if`, `match`, `-`) takes its type from its
    /// place exactly when every part that could give it a type does too;
    /// every other form gives its own. Refuses nothing.
    ///
    /// The match has no arm for "anything else", so a new form must say
    /// which it is here as well as in [`Self::typed`]. It walks only the
    /// parts that hand the type on, charging a unit for each, and a part is
    /// walked once for each such form above it, which the reader holds to
    /// [`crate::limits::MAX_DEPTH`].
    ///
    /// `expr` is written inside the cases of `match`es whose `case some(v)`
    /// gives each of `hidden`. This reads ahead of the check, before those
    /// cases declare their locals, so it takes each of `hidden` as the
    /// local it will be: a name that gives its own type.
    fn placeless<'e>(&self, cx: &Cx<'a>, expr: &'e syn::Expr, hidden: &mut Vec<&'e str>) -> bool {
        if !self.meter.charge(1) {
            return false;
        }
        match &expr.kind {
            // Quoted text is text, or a member of the enum its place wants.
            syn::ExprKind::None | syn::ExprKind::Text(_) => true,
            syn::ExprKind::List(items) => self.meter.each(items).all(|item| self.placeless(cx, item, hidden)),
            // A bare word nothing in reach names takes its place's type, as
            // it would quoted: what is refused of it is said against the
            // type the other values give ([`Checker::read_name`]).
            syn::ExprKind::Name(name) => {
                !hidden.contains(&name.as_str()) // unmetered: the names of the `case some(v)`s around, one for each `match`
                    && matches!(self.find(cx, name, Space::Value), Found::Nothing)
                    && self.word(cx, name).is_none()
            }
            syn::ExprKind::If { then, otherwise, .. } => self.placeless(cx, then, hidden) && self.placeless(cx, otherwise, hidden),
            syn::ExprKind::Match { cases, .. } => self.meter.each(cases).all(|case| {
                let before = hidden.len();
                super::collect_pattern_binders(self.meter, &case.pattern, hidden);
                let placeless = self.placeless(cx, &case.value, hidden);
                hidden.truncate(before);
                placeless
            }),
            syn::ExprKind::Binary { operator, left, right } => match operator {
                Operator::Otherwise
                | Operator::Add
                | Operator::Subtract
                | Operator::Multiply
                | Operator::Divide
                | Operator::Remainder => self.placeless(cx, left, hidden) && self.placeless(cx, right, hidden),
                Operator::Or
                | Operator::And
                | Operator::Equal
                | Operator::NotEqual
                | Operator::Less
                | Operator::AtMost
                | Operator::Greater
                | Operator::AtLeast => false,
            },
            syn::ExprKind::Negative(inner) => self.placeless(cx, inner, hidden),
            // `some(v)` takes its place's type as `v` does.
            syn::ExprKind::Call { name, arguments } if name.text == words::SOME && self.option_word(cx, &name.text) => {
                matches!(arguments.as_slice(), [syn::Argument { name: None, value, .. }] if self.placeless(cx, value, hidden))
            }
            // An unresolved bare call may be a contextual tagged-enum variant
            // constructor (e.g. `creating("Notes")` beside `panel == ...`).
            syn::ExprKind::Call { name, .. } => {
                let text = name.text.as_str();
                matches!(self.find(cx, text, Space::Value), Found::Nothing)
                    && self.word(cx, text).is_none()
                    && !self.option_word(cx, text)
                    && self.collection_builtin_word(cx, text).is_none()
                    && !asked_word(text)
                    && !matches!(
                        text,
                        words::VALID
                            | words::PROBLEM
                            | words::PARSE_DIGITS
                            | words::PARSE_INT
                            | words::PARSE_NUMBER
                            | words::LIGHT_DARK
                            | words::ENV
                            | words::HAS_SLOT
                            | words::CALC
                            | words::app::BUILTIN_LENGTH
                            | words::app::BUILTIN_ABS
                            | words::app::BUILTIN_MAP
                            | words::app::BUILTIN_FILTER
                            | words::app::BUILTIN_ROUND
                            | words::app::BUILTIN_SUM
                            | words::app::BUILTIN_SORT_BY
                    )
            }
            // Each of these gives its own type: its literal's, its callee's,
            // what it reads, a boolean or text; or it is refused.
            syn::ExprKind::Number(_)
            | syn::ExprKind::Percent(_)
            | syn::ExprKind::Rem(_)
            | syn::ExprKind::Duration { .. }
            | syn::ExprKind::Time { .. }
            | syn::ExprKind::TimeOfDay { .. }
            | syn::ExprKind::Template(_)
            | syn::ExprKind::Color(_)
            | syn::ExprKind::Boolean(_)
            | syn::ExprKind::Field { .. }
            | syn::ExprKind::Index { .. }
            | syn::ExprKind::QualifiedCall { .. }
            | syn::ExprKind::Is { .. }
            | syn::ExprKind::Lambda { .. }
            | syn::ExprKind::Not(_) => false,
        }
    }

    /// When an expression is typed among others that must agree with it:
    /// 0, it gives its own type; 1, it takes its place's type, and is
    /// quoted text when its place gives none ([`Self::defaulted`]), or a
    /// bare word/call nothing in reach names, refused as a name when its
    /// place gives no type; 2, it takes its place's type and has none of
    /// its own, as `none`. Lower first, each later one handed what those
    /// before it give.
    pub(super) fn rank(&self, cx: &Cx<'a>, expr: &syn::Expr) -> u8 {
        self.rank_within(cx, expr, &mut Vec::new())
    }

    /// [`Self::rank`] of a part read where the names `hidden` give the
    /// value a `match` matched ([`Self::placeless`]).
    fn rank_within<'e>(&self, cx: &Cx<'a>, expr: &'e syn::Expr, hidden: &mut Vec<&'e str>) -> u8 {
        if !self.placeless(cx, expr, hidden) {
            0
        } else if matches!(expr.kind, syn::ExprKind::Name(_) | syn::ExprKind::Call { .. }) || self.defaulted(expr) {
            1
        } else {
            2
        }
    }

    /// Whether a placeless expression ([`Self::placeless`]) holds quoted
    /// text where its type comes from, so it is text when its place gives
    /// it no type. Walks the parts [`Self::placeless`] walks, a unit each.
    fn defaulted(&self, expr: &syn::Expr) -> bool {
        if !self.meter.charge(1) {
            return false;
        }
        match &expr.kind {
            syn::ExprKind::Text(_) => true,
            syn::ExprKind::List(items) => self.meter.each(items).any(|item| self.defaulted(item)),
            syn::ExprKind::If { then, otherwise, .. } => self.defaulted(then) || self.defaulted(otherwise),
            syn::ExprKind::Match { cases, .. } => self.meter.each(cases).any(|case| self.defaulted(&case.value)),
            syn::ExprKind::Binary {
                operator: Operator::Otherwise | Operator::Add | Operator::Subtract | Operator::Multiply | Operator::Divide | Operator::Remainder,
                left,
                right,
            } => self.defaulted(left) || self.defaulted(right),
            syn::ExprKind::Negative(inner) => self.defaulted(inner),
            syn::ExprKind::Call { name, arguments } if name.text == words::SOME => {
                matches!(arguments.as_slice(), [syn::Argument { name: None, value, .. }] if self.defaulted(value))
            }
            _ => false,
        }
    }

    /// Two values side by side, each used as `used` says: each is typed
    /// alone, but one that takes its type from its place, which is typed
    /// after the other and given its type ([`Self::rank`]). So neither
    /// side's type depends on which is written first.
    fn pair(&mut self, cx: &mut Cx<'a>, left: &'a syn::Expr, right: &'a syn::Expr, used: Use) -> (Expr, Expr) {
        let (left_rank, right_rank) = (self.rank(cx, left), self.rank(cx, right));
        if left_rank > right_rank {
            let right = self.used(cx, right, None, used);
            let left = self.used(cx, left, Some(Want::StrictHint(&right.ty)), used);
            (left, right)
        } else if right_rank > left_rank {
            let left = self.used(cx, left, None, used);
            let right = self.used(cx, right, Some(Want::StrictHint(&left.ty)), used);
            (left, right)
        } else {
            (self.used(cx, left, None, used), self.used(cx, right, None, used))
        }
    }

    /// Types values that must agree where no type is declared (a list's
    /// items, the branches of an `if`, the cases of a `match`): each that
    /// gives its own type first, handed none, then each that takes its type
    /// from its place ([`Self::placeless`]), handed what the others give, as
    /// it may be `none`. No value is typed by one written before it, so the
    /// order they are written in changes nothing. `typed` types the
    /// `index`th with what it is handed. `bound` holds, for each case of a
    /// `match`, the name its `case some(v)` gives in it, if any.
    fn agree(
        &mut self,
        cx: &mut Cx<'a>,
        written: &[&'a syn::Expr],
        bound: &[Vec<&'a str>],
        mut typed: impl FnMut(&mut Self, &mut Cx<'a>, usize, Option<Want<'_, 'a>>) -> Expr,
    ) -> Vec<Expr> {
        self.meter.charge(written.len());
        let mut out: Vec<Option<Expr>> = vec![None; written.len()]; // unmetered: charged above
        let ranks: Vec<u8> = self
            .meter
            .each(written.iter().enumerate())
            .map(|(index, value)| {
                let mut hidden = Vec::new();
                if let Some(names) = bound.get(index) {
                    for &name in self.meter.each(names) {
                        hidden.push(name);
                    }
                }
                self.rank_within(cx, value, &mut hidden)
            })
            .collect();
        // Each rank in turn ([`Self::rank`]), handed what those typed
        // before it give. Keeping the exact joined type (without pre-wrapping
        // it in `optional`) lets `none` still synthesize `option<T>` while
        // preserving exact strictness for genuine `option<…>` values and
        // `option<…>[]` elements.
        for rank in 0..3u8 { // unmetered: three ranks, each value typed once among them
            let given = if rank == 0 { None } else { self.agreed_so_far(&out) };
            for (index, _) in self.meter.each(ranks.iter().enumerate()).filter(|(_, at)| **at == rank) {
                let expr = typed(self, cx, index, given.as_ref().map(Want::StrictHint));
                if let Some(slot) = out.get_mut(index) {
                    *slot = Some(expr);
                }
            }
        }
        self.meter.each(out).flatten().collect()
    }

    /// What the values typed so far give together (before widening with
    /// `optional` for `none`).
    fn agreed_so_far(&mut self, out: &[Option<Expr>]) -> Option<Ty> {
        let mut given: Option<Ty> = None;
        for expr in self.meter.each(out.iter().flatten()) {
            given = Some(match given {
                None => expr.ty.clone(),
                Some(so_far) => self.join_value(&so_far, &expr.ty).unwrap_or(so_far),
            });
        }
        given
    }

    /// The one type values that must agree give: all of them joined, in
    /// the order written. One that agrees with none before it is refused
    /// where it is written, with `message(so_far, this)`.
    fn joined(&mut self, file: usize, typed: &[Expr], message: impl Fn(&Self, &Ty, &Ty) -> (String, Remedy)) -> Ty {
        let mut joined: Option<Ty> = None;
        for expr in self.meter.each(typed) {
            joined = Some(match joined {
                None => expr.ty.clone(),
                Some(so_far) => match self.join_value(&so_far, &expr.ty) {
                    Some(ty) => ty,
                    None => {
                        let (text, fix) = message(self, &so_far, &expr.ty);
                        self.refuse(file, expr.span, ids::TYPE_MISMATCH, text, fix);
                        so_far
                    }
                },
            });
        }
        joined.unwrap_or_else(poison)
    }

    /// Refuses each plain value among values that agree on an option,
    /// `joined`, where no place held them to it (`option.value_needed`):
    /// beside an `option`, a value is `some(…)` or `none`, as it is
    /// where a place wants one, so `c ? 1 : none` is written
    /// `c ? some(1) : none`.
    fn plain_beside_option(&mut self, file: usize, typed: &[Expr], joined: &Ty) {
        let Ty::Optional(inner) = joined else { return };
        for expr in self.meter.each(typed) {
            let plain = !matches!(expr.ty, Ty::Optional(_)) && !is_poison(&expr.ty);
            if plain && self.fits_value(inner, &expr.ty) == Fit::Yes {
                self.value_needed(file, expr.span, joined, false);
            }
        }
    }

    /// A branch or a case where the place requires the type: the value of
    /// the place, held to `need`, its path ending at the branch or the
    /// case, and whether it fits.
    fn branch_value(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, need: Need<'_, 'a>) -> (Expr, bool) {
        let typed = self.expr(cx, expr, Some(Want::Need(need)));
        let fits = self.fit(cx, need.ty, &typed, Some(expr), &need.expected);
        (typed, fits)
    }

    /// Type-checks `left ?? right`: requires `left: option<T>` (otherwise
    /// refuses `optional.coalesce_subject`), accepts `right: T` (yielding `T`)
    /// or `right: option<T>` (yielding `option<T>`), and lowers to a
    /// short-circuiting `match`.
    #[inline(never)]
    fn coalesce(&mut self, cx: &mut Cx<'a>, span: Span, left: &'a syn::Expr, right: &'a syn::Expr, want: Option<Want<'_, 'a>>) -> Expr {
        use words::{NONE, SOME};
        let file = cx.file();
        let left_rank = self.rank(cx, left);
        let right_rank = self.rank(cx, right);
        let (left_expr, right_expr) = if left_rank > right_rank && want.is_none() {
            let right_expr = self.expr(cx, right, None);
            let left_hint = (!is_poison(&right_expr.ty)).then(|| optional(right_expr.ty.clone()));
            let left_expr = self.expr(cx, left, left_hint.as_ref().map(Want::StrictHint));
            (left_expr, right_expr)
        } else {
            let left_hint = want.map(|w| optional(w.ty().clone()));
            let left_expr = self.expr(cx, left, left_hint.as_ref().map(Want::StrictHint));
            let want_ty = want.map(|w| w.ty().clone()).filter(|ty| !is_poison(ty));
            let right_hint_ty = match (&left_expr.ty, want_ty) {
                (Ty::Optional(inner), Some(w)) if !is_poison(inner) => {
                    if self.fits_value(bare(&w), inner) == Fit::Yes {
                        Some(w)
                    } else {
                        Some((**inner).clone())
                    }
                }
                (Ty::Optional(inner), None) if !is_poison(inner) => Some((**inner).clone()),
                (_, want_ty) => want_ty,
            };
            let right_strict = self.want_needs_some(want);
            let right_hint = right_hint_ty.as_ref().map(|ty| {
                if right_strict {
                    Want::StrictHint(ty)
                } else {
                    Want::Hint(ty)
                }
            });
            let right_expr = self.expr(cx, right, right_hint);
            (left_expr, right_expr)
        };
        if is_poison(&left_expr.ty) {
            return super::poisoned(span);
        }
        let Ty::Optional(inner) = &left_expr.ty else {
            let line = |checker: &Self, at: Span| checker.written_at(file, at).filter(|text| !text.contains('\n'));
            let written = line(self, span);
            let left_raw = line(self, left.span);
            let left_lifted = self.lifted_expr(file, left);
            let right_maybe = matches!(right_expr.ty, Ty::Optional(_));
            let edit = match (left_raw, left_lifted.as_deref()) {
                (Some(raw), Some(lifted)) if !is_poison(&right_expr.ty) => {
                    self.join_value(&left_expr.ty, &right_expr.ty)
                        .map(|_| if right_maybe { format!("{SOME}({raw})") } else { lifted.to_string() })
                }
                _ => None,
            };
            let (message, fix) = match (left_lifted.as_deref(), edit.as_deref(), written) {
                (Some(plain), Some(edit), Some(written)) if edit != plain => (
                    format!("`{plain}` is never `{NONE}`: write `{edit}` for the option"),
                    format!("Write `{edit}` in place of `{written}`: `{plain}` is never `{NONE}`."),
                ),
                (Some(plain), _, Some(written)) => (
                    format!("`{plain}` is never `{NONE}`: `??` only applies to an `option<T>`"),
                    format!("Write `{plain}` in place of `{written}`: `{plain}` is never `{NONE}`."),
                ),
                (Some(plain), _, None) => (
                    format!("`{plain}` is never `{NONE}`: `??` only applies to an `option<T>`"),
                    format!("Write `{plain}` without `??`: `{plain}` is never `{NONE}`."),
                ),
                _ => (
                    format!("the left side of `??` is never `{NONE}`: `??` only applies to an `option<T>`"),
                    format!("Use the value on the left without `??`: it is never `{NONE}`."),
                ),
            };
            let write = edit.filter(|_| written.is_some()).map(|text| ids::Edit { at: span, text });
            self.raise(Raised {
                write,
                ..Raised::new(file, span, ids::OPTIONAL_COALESCE_SUBJECT, message, Remedy::written(Written::FallbackNever, fix))
            });
            return super::poisoned(span);
        };
        if is_poison(&right_expr.ty) {
            return super::poisoned(span);
        }
        let inner = (**inner).clone();
        let right_is_opt = matches!(right_expr.ty, Ty::Optional(_));
        let right_bare = bare(&right_expr.ty).clone();
        let Some(joined_inner) = self.join_value(&inner, &right_bare) else {
            let (left_shown, right_shown) = (self.show(&inner), self.show(&right_expr.ty));
            let (a_left, a_right) = (super::article(&left_shown), super::article(&right_shown));
            let message = format!("`??` requires compatible types, and the left holds {a_left} `{left_shown}` while the right is {a_right} `{right_shown}`");
            self.refuse(file, right_expr.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
            return super::poisoned(span);
        };
        let result_ty = if right_is_opt { optional(joined_inner) } else { joined_inner };
        let id = self.matched.len();
        self.matched.push(None);
        let matched_read = Expr { span: left_expr.span, ty: inner, kind: ExprKind::Read(Read::Matched(id)) };
        let some_value = if matched_read.ty == result_ty {
            matched_read
        } else {
            Expr { span: left_expr.span, ty: result_ty.clone(), kind: ExprKind::As(Box::new(matched_read)) }
        };
        let none_value = if right_expr.ty == result_ty {
            right_expr
        } else {
            Expr { span: right_expr.span, ty: result_ty.clone(), kind: ExprKind::As(Box::new(right_expr)) }
        };
        let none_pattern = if !is_poison(&left_expr.ty) && self.asked_given(&left_expr.ty) {
            out::Pattern::NotGiven
        } else {
            out::Pattern::None
        };
        Expr {
            span,
            ty: result_ty,
            kind: ExprKind::Match {
                value: Box::new(left_expr),
                cases: vec![
                    out::Case { span: none_value.span, pattern: none_pattern, value: none_value, declares: None, bindings: Vec::new() },
                    out::Case { span: some_value.span, pattern: out::Pattern::Else, value: some_value, declares: Some(id), bindings: Vec::new() },
                ],
            },
        }
    }

    fn binary(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        operator: Operator,
        left: &'a syn::Expr,
        right: &'a syn::Expr,
        want: Option<Want<'_, 'a>>,
    ) -> Expr {
        match operator {
            Operator::And | Operator::Or => {
                let asker = if operator == Operator::And { Condition::And } else { Condition::Or };
                let left_expr = self.condition(cx, left, asker);
                let right_expr = self.condition(cx, right, asker);
                Expr {
                    span,
                    ty: Ty::Boolean,
                    kind: ExprKind::Binary { operator, left: Box::new(left_expr), right: Box::new(right_expr) },
                }
            }
            Operator::Equal | Operator::NotEqual => self.binary_equality(cx, span, operator, left, right),
            Operator::Otherwise => self.coalesce(cx, span, left, right, want),
            Operator::Less | Operator::AtMost | Operator::Greater | Operator::AtLeast => {
                self.binary_order(cx, span, operator, left, right)
            }
            Operator::Add | Operator::Subtract | Operator::Multiply | Operator::Divide | Operator::Remainder => {
                self.binary_arithmetic(cx, span, operator, left, right, want)
            }
        }
    }

    /// Returns the `Field` span when `expr` is a direct `entry.name` or
    /// `top(nav)?.name` optional-chain read (never coalescing, general `match`,
    /// `if`, or indirect reads), so route renames can prove exhaustively which
    /// `entry.name` reads are safely consumed by direct literal comparisons.
    fn direct_entry_name_span(&self, expr: &Expr) -> Option<Span> {
        let mut cur = expr;
        loop {
            if !self.meter.charge(1) {
                return None;
            }
            match &cur.kind {
                ExprKind::As(inner) | ExprKind::Unwrap(inner) => cur = inner,
                ExprKind::Match { cases, .. }
                    if matches!(
                        cases.as_slice(),
                        [
                            out::Case {
                                pattern: out::Pattern::None | out::Pattern::NotGiven,
                                value: Expr { kind: ExprKind::None, .. },
                                ..
                            },
                            out::Case { pattern: out::Pattern::Else, .. },
                        ]
                    ) =>
                {
                    cur = &cases.get(1)?.value;
                }
                ExprKind::Field { field: out::Field::Entry(out::EntryField::Name), .. } => {
                    return Some(cur.span);
                }
                _ => return None,
            }
        }
    }

    #[inline(never)]
    fn binary_equality(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        operator: Operator,
        left: &'a syn::Expr,
        right: &'a syn::Expr,
    ) -> Expr {
        let before = self.refusals.len();
        let (left_expr, right_expr) = self.pair(cx, left, right, Use::Compared);
        // An option is compared with `some(…)` or `none`, never with
        // a plain value it may hold. `none` beside a value that is
        // never `none` is refused below, and so is an entry or a
        // router compared at all, which `some(…)` would not mend.
        // A side already refused (a field read of an option outside
        // a `match`) is mended by its own fix, after which the two
        // may be plain, so it is not refused again here.
        let sides_refused = self.refusals.len() != before;
        for (option, plain, option_written, plain_written) in [(&left_expr, &right_expr, left, right), (&right_expr, &left_expr, right, left)] { // unmetered: the two sides
            let Ty::Optional(inner) = &option.ty else { continue };
            if sides_refused
                || matches!(plain.ty, Ty::Optional(_))
                || self.holds_entry(inner)
                || holds_router(inner)
                || is_poison(&plain.ty)
                || is_poison(inner)
                || self.written_none(plain_written)
                || self.written_none(option_written)
                // Quoted text that is not a member of the option's
                // enum is refused as `enum.not_member` below, with
                // `some("…")` as its edit.
                || matches!((&plain_written.kind, &plain.ty, inner.as_ref()), (syn::ExprKind::Text(_), Ty::Text, Ty::Enum(_)))
                // Two types no comparison joins are refused below for
                // their types; two enums join, as their union.
                || (self.fits_value(inner, &plain.ty) == Fit::No && self.fits_value(&plain.ty, inner) == Fit::No && super::types::enums_of(inner, &plain.ty).is_none())
            {
                continue;
            }
            let want = option.ty.clone();
            self.value_needed(cx.file(), plain.span, &want, true);
            return super::poisoned(span);
        }
        // `some(v)` compared with a value is `v` compared: an option
        // and a value it may hold are compared as they are today, and
        // quoted text `some("…")` holds is held to an enum as quoted
        // text is. Compared with `none`, it is the option it makes,
        // which is never `none`.
        let ((left_held, left_expr), (right_held, right_expr)) = if self.written_none(left) || self.written_none(right) {
            ((left, left_expr), (right, right_expr))
        } else {
            (unsome(left, left_expr), unsome(right, right_expr))
        };
        // Quoted text compared with a value of an enum is one of its
        // values: any other text is never equal to it.
        for (orig, written, typed, other_written, other) in [(left, left_held, &left_expr, right, &right_expr), (right, right_held, &right_expr, left, &left_expr)] { // unmetered: the two sides
            if let (syn::ExprKind::Text(text), Ty::Text, &Ty::Enum(of)) = (&written.kind, &typed.ty, bare(&other.ty)) {
                let place = match &other_written.kind {
                    syn::ExprKind::Name(name) => format!("`{name}`"),
                    _ => "the value it is compared with".to_string(),
                };
                // If the other side is an option and this side was not
                // already wrapped in `some(…)`, the edit writes `some("…")`.
                let wrap = matches!(other.ty, Ty::Optional(_)) && std::ptr::eq(orig, written);
                self.not_member(cx.file(), typed.span, NotMember::Compared(text), of, Some(place), wrap);
                return super::poisoned(span);
            }
        }
        // A side written `none` asks whether the other is given,
        // which a value that is never `none` always is.
        let never = |ty: &Ty| !matches!(ty, Ty::Optional(_)) && !is_poison(ty);
        let against = if self.written_none(left) && never(&right_expr.ty) {
            Some((left_expr.span, &right_expr.ty))
        } else if self.written_none(right) && never(&left_expr.ty) {
            Some((right_expr.span, &left_expr.ty))
        } else {
            None
        };
        // A router is compared with nothing: what it shows is.
        let routers = holds_router(&left_expr.ty) || holds_router(&right_expr.ty);
        if routers && !is_poison(&left_expr.ty) && !is_poison(&right_expr.ty) {
            self.handed_refused(cx.file(), span, true, Handed::Compared);
            return super::poisoned(span);
        }
        // An entry, or its `params`, is compared with nothing but a
        // `none` written as a side: what identifies it is compared.
        let entries = (self.holds_entry(&left_expr.ty) || self.holds_entry(&right_expr.ty)) && !self.written_none(left) && !self.written_none(right);
        if entries {
            self.ruled(cx.file(), span, ids::ENTRY_COMPARED, ids::ENTRY_COMPARED.remedy());
            return super::poisoned(span);
        }
        // Two values of one type are compared, an enum's value as
        // text beside text and as a value of the two enums' union
        // beside another enum's ([`Checker::join_value`]).
        let both = self.join_value(&left_expr.ty, &right_expr.ty);
        if let Some((at, ty)) = against {
            let shown = self.show(ty);
            let message = format!("`{}` stands only where a value may be none, and this is compared with {} `{shown}`, which never is", words::NONE, super::article(&shown));
            let fix = Remedy::written(Written::CompareNever, format!("Compare the `{shown}` with another `{shown}`: it is never `{}`.", words::NONE));
            self.refuse(cx.file(), at, ids::TYPE_MISMATCH, message, fix);
        } else if both.is_none() {
            let (left_shown, right_shown) = (self.show(&left_expr.ty), self.show(&right_expr.ty));
            let mark = if operator == Operator::Equal { "==" } else { "!=" };
            let (a_left, a_right) = (super::article(&left_shown), super::article(&right_shown));
            let message = format!("`{mark}` compares two values of one type, and these are {a_left} `{left_shown}` and {a_right} `{right_shown}`");
            // A side written bare that is a value of the other
            // side's enum is the name in reach it reads: quoted, it
            // is the value.
            let named = self.bare_member(right, &left_expr.ty).or_else(|| self.bare_member(left, &right_expr.ty));
            let fix = match named {
                Some(word) => Remedy::written(
                    Written::CompareNamesMember,
                    format!("Write `{}` in quotes for the value: bare, `{word}` is the name in reach, not the value.", words::quoted(word).unwrap_or_default()),
                ),
                None => Remedy::one_of(
                    Written::CompareTypes,
                    "Compare ",
                    &[format!("the `{left_shown}` with another `{left_shown}`"), format!("the `{right_shown}` with {a_right} `{right_shown}`")],
                    ".",
                ),
            };
            self.refuse(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
        }
        self.problem_compared(cx.file(), span, &left_expr, &right_expr);
        if self.collect_refs {
            for (written, other) in [(left_held, &right_expr), (right_held, &left_expr)] { // unmetered: the two sides
                if let syn::ExprKind::Text(route_name) = &written.kind
                    && let Some(field_span) = self.direct_entry_name_span(other)
                {
                    if let Some(refs) = self.symbol_refs.as_mut() {
                        refs.record_direct_route_compare(
                            cx.file(),
                            field_span,
                            written.span,
                            route_name.clone(),
                        );
                    }
                    if let Some(route_idx) = self.table.as_ref().and_then(|t| t.by_name.get(route_name.as_str()).copied()) {
                        self.record_quoted_ref(
                            cx.file(),
                            written.span,
                            crate::refs::SymbolId::Route { component: out::ComponentId(self.root), index: route_idx },
                            crate::refs::RefKind::RouteRef,
                        );
                    }
                }
            }
        }
        let (left_expr, right_expr) = match &both {
            Some(both) => (turned(both, left_expr), turned(both, right_expr)),
            None => (left_expr, right_expr),
        };
        // What the machine does not compare, against a side that is
        // `none` as written, asks whether it is given: decided here
        // once, the side that is `none` kept no further.
        let asked = |checker: &Self, side: &Expr| !is_poison(&side.ty) && checker.asked_given(&side.ty);
        let value = if self.written_none(right) && asked(self, &left_expr) {
            left_expr
        } else if self.written_none(left) && asked(self, &right_expr) {
            right_expr
        } else {
            return Expr {
                span,
                ty: Ty::Boolean,
                kind: ExprKind::Binary { operator, left: Box::new(left_expr), right: Box::new(right_expr) },
            };
        };
        Expr { span, ty: Ty::Boolean, kind: ExprKind::Given { value: Box::new(value), equal: operator == Operator::Equal } }
    }

    #[inline(never)]
    fn binary_order(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        operator: Operator,
        left: &'a syn::Expr,
        right: &'a syn::Expr,
    ) -> Expr {
        let (left_expr, right_expr) = self.pair(cx, left, right, Use::Value);
        let left_ty = self.operand(cx, &left_expr);
        let right_ty = self.operand(cx, &right_expr);
        // Two enums' values are ordered by their text, as values of
        // the two enums' union ([`Checker::join_value`]).
        let enums = match (&left_ty, &right_ty) {
            (Ty::Enum(_), Ty::Enum(_)) => self.join_value(&left_ty, &right_ty),
            _ => None,
        };
        let ordered = enums.is_some() || (matches!(left_ty, Ty::Number | Ty::Duration | Ty::Moment) && left_ty == right_ty);
        // A number written out where the other side is a length of
        // time is that length without its unit.
        let unitless = match (&left_ty, &right_ty) {
            (Ty::Duration, Ty::Number) if matches!(right_expr.kind, ExprKind::Number(_)) => Some(right_expr.span),
            (Ty::Number, Ty::Duration) if matches!(left_expr.kind, ExprKind::Number(_)) => Some(left_expr.span),
            _ => None,
        };
        if let Some(at) = unitless {
            let message = "a comparison orders a length of time with a length of time, and this number has no unit".to_string();
            let fix = Remedy::here(
                Written::NumberAsLength,
                "Write the number with its unit after it, as a length of time: `3d` is three days, `2h` two hours, `30m` thirty minutes.",
            );
            self.refuse(cx.file(), at, ids::TYPE_MISMATCH, message, fix);
        } else if !ordered && !is_poison(&left_ty) && !is_poison(&right_ty) {
            let (left_shown, right_shown) = (self.show(&left_ty), self.show(&right_ty));
            let message = format!(
                "a comparison orders two numbers, two durations, two moments or two values of an `enum<…>`, by their text, and these are {} `{left_shown}` and {} `{right_shown}`",
                super::article(&left_shown),
                super::article(&right_shown)
            );
            // The pairs it orders that keep one side as written,
            // and `==` where the two compare.
            let mark = words::spelled(operator);
            let mut ways: Vec<String> =
                kept(ORDERED, &left_ty, &right_ty).into_iter().map(|(left, right)| format!("write `{} {mark} {}`", left.word(), right.word())).collect(); // unmetered: at most three pairs
            if self.join_value(&left_ty, &right_ty).is_some() {
                ways.push("ask whether the two are the same with `==`".to_string());
            }
            let fix = Remedy::one_of(Written::OrderTypes, "", &ways, ".");
            self.refuse(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
        }
        let (left_expr, right_expr) = match &enums {
            Some(both) => (turned(both, left_expr), turned(both, right_expr)),
            None => (left_expr, right_expr),
        };
        Expr {
            span,
            ty: Ty::Boolean,
            kind: ExprKind::Binary { operator, left: Box::new(left_expr), right: Box::new(right_expr) },
        }
    }

    #[inline(never)]
    fn binary_arithmetic(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        operator: Operator,
        left: &'a syn::Expr,
        right: &'a syn::Expr,
        want: Option<Want<'_, 'a>>,
    ) -> Expr {
        // The result is another type than the parts' where the
        // table below says so, so the place's want reaches a part
        // only as a hint.
        let hint = want.map(Want::hint);
        let (left_expr, right_expr) = if self.rank(cx, left) > self.rank(cx, right) {
            let right_expr = self.expr(cx, right, hint);
            let left_expr = self.expr(cx, left, Some(Want::Hint(&right_expr.ty)));
            (left_expr, right_expr)
        } else {
            let left_expr = self.expr(cx, left, hint);
            let right_want = match (&left_expr.ty, operator) {
                (Ty::Duration, Operator::Multiply | Operator::Divide) | (Ty::Moment, _) => None,
                (ty, _) => Some(ty.clone()),
            };
            let right_expr = self.expr(cx, right, right_want.as_ref().map(Want::Hint));
            (left_expr, right_expr)
        };
        // Beside a refused side, the sum is rewritten whole (`now -
        // last_seen` is `since(last_seen)`), so the other side is
        // not refused for being `none`.
        let refused_side = is_poison(&left_expr.ty) || is_poison(&right_expr.ty);
        let left_ty = if refused_side { poison() } else { self.operand(cx, &left_expr) };
        let right_ty = if refused_side { poison() } else { self.operand(cx, &right_expr) };
        let ty = arithmetic(operator, &left_ty, &right_ty);
        let ty = match ty {
            Some(ty) => ty,
            None if is_poison(&left_ty) || is_poison(&right_ty) => poison(),
            None => {
                if operator == Operator::Add && left_ty == Ty::Text {
                    let message = "text is joined with a template, not `+`: `${a} ${b}`".to_string();
                    // A template shows text, numbers and enum values
                    // alone (`template.not_text`): any other value
                    // is shown by what it stands for.
                    let sentence = match right_ty {
                        Ty::Text | Ty::Number | Ty::Enum(_) => {
                            "Write the text and the value as one template, the value in `${ }`: `` `Hello ${name}` ``.".to_string()
                        }
                        Ty::Boolean => {
                            "Write the text and the value as one template, with the words for each value of the `boolean` in `${ }`: `` `Saved ${done ? \"yes\" : \"no\"}` ``.".to_string()
                        }
                        _ => format!(
                            "Write the text as one template, and show in `${{ }}` the text or the number this `{}` stands for, held in a `{}` of its own.",
                            self.show(&right_ty),
                            words::STATE
                        ),
                    };
                    let fix = Remedy::written(Written::TextPlus, sentence);
                    self.refuse(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
                } else {
                    // The pairs the operator works out with a plan,
                    // keeping one side as written where one does.
                    let mark = words::spelled(operator);
                    let taken: Vec<(Base, Base)> = ARITHMETIC.iter().filter(|row| row.operator == operator && row.planned).map(|row| (row.left, row.right)).collect(); // unmetered: a fixed table
                    let all: Vec<String> = taken.iter().map(|(left, right)| format!("`{} {mark} {}`", left.word(), right.word())).collect(); // unmetered: at most four pairs
                    let (left_shown, right_shown) = (self.show(&left_ty), self.show(&right_ty));
                    let (a_left, a_right) = (super::article(&left_shown), super::article(&right_shown));
                    let message = format!("`{mark}` works out {}, and these are {a_left} `{left_shown}` and {a_right} `{right_shown}`", crate::refusals::joined(&all));
                    let ways: Vec<String> = kept(&taken, &left_ty, &right_ty).into_iter().map(|(left, right)| format!("`{} {mark} {}`", left.word(), right.word())).collect(); // unmetered: at most four pairs
                    let fix = Remedy::one_of(Written::ArithmeticTypes, "Write ", &ways, " here.");
                    self.refuse(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
                }
                poison()
            }
        };
        Expr {
            span,
            ty,
            kind: ExprKind::Binary { operator, left: Box::new(left_expr), right: Box::new(right_expr) },
        }
    }

    /// Whether a value is `none` as written: `none`, or a form each of
    /// whose values is (`if`, `match`). It walks only parts of a
    /// value just typed, each of which charged the meter as it was, and
    /// stops at the first that is not `none`, so it charges nothing more.
    fn written_none(&self, expr: &syn::Expr) -> bool {
        match &expr.kind {
            syn::ExprKind::None => true,
            syn::ExprKind::If { then, otherwise, .. } => self.written_none(then) && self.written_none(otherwise),
            // unmetered: the cases were typed and charged just before
            syn::ExprKind::Match { cases, .. } => !cases.is_empty() && cases.iter().all(|case| self.written_none(&case.value)),
            syn::ExprKind::Binary { operator: Operator::Otherwise, left, right } => self.written_none(left) && self.written_none(right),
            _ => false,
        }
    }

    /// The type of one side of a comparison or a sum, `expr` as typed from
    /// `written`, refusing one that may be `none`.
    fn operand(&mut self, cx: &Cx<'a>, expr: &Expr) -> Ty {
        if let Ty::Optional(inner) = &expr.ty {
            if !is_poison(inner) {
                let way = format!(
                    "Take it apart with `{}`, and give the `{}` to use in `{} {}`.",
                    words::MATCH,
                    self.show(inner),
                    words::CASE,
                    words::NONE
                );
                let message = "this may be `none`: take it apart with `match` before the operator";
                let fix = Remedy::written(Written::OptionalOperand, way);
                self.refuse(cx.file(), expr.span, ids::OPTIONAL_UNGUARDED, message.to_string(), fix);
            }
            return poison();
        }
        expr.ty.clone()
    }

    #[inline(never)]
    fn matching(&mut self, cx: &mut Cx<'a>, span: Span, value: &'a syn::Expr, cases: &'a [syn::Case], chooser: &'a syn::Chooser, want: Option<Want<'_, 'a>>) -> Expr {
        // unmetered: one for each case, which `cases` charges as it decides it
        let heads: Vec<CaseAt<'a>> = cases.iter().enumerate().map(|(index, case)| CaseAt { at: chooser.cases.get(index).map_or(case.span, |written| written.at), pattern: &case.pattern, sets: None, asks: Some(&case.value) }).collect();
        let decided = self.cases(cx, value, &heads, chooser, Place::Value);
        // The local(s) each case declares (`case some(v)` or tagged-enum payload binders).
        let mut opt_binds: Vec<Option<(&'a str, Matched<'a>)>> = Vec::new();
        let mut tag_binds: Vec<Vec<(&'a str, Matched<'a>)>> = Vec::new();
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            if decided.tagged_enum.is_some() {
                opt_binds.push(None);
                tag_binds.push(self.tagged_matched_locals(&decided, index, value));
            } else {
                opt_binds.push(self.matched_local(&decided, index, &case.pattern, value));
                tag_binds.push(Vec::new());
            }
        }
        let before = self.refusals.len();
        let written: Vec<&'a syn::Expr> = self.meter.each(cases.iter()).map(|case| &case.value).collect();
        let mut fit = true;
        let values = match want {
            Some(Want::Need(need)) => {
                let mut values = Vec::new();
                for (index, expr) in self.meter.each(written.iter().enumerate()) {
                    let pushed = enter_arm_binds(cx, opt_binds.get(index).and_then(Option::as_ref), tag_binds.get(index).map(Vec::as_slice).unwrap_or(&[]));
                    let (typed, fits) = self.branch_value(cx, expr, need.within(Part::Case));
                    leave_arm_binds(cx, pushed);
                    fit &= fits;
                    values.push(typed);
                }
                values
            }
            Some(hint @ (Want::Hint(_) | Want::StrictHint(_))) => {
                let mut values = Vec::new();
                for (index, expr) in self.meter.each(written.iter().enumerate()) {
                    let pushed = enter_arm_binds(cx, opt_binds.get(index).and_then(Option::as_ref), tag_binds.get(index).map(Vec::as_slice).unwrap_or(&[]));
                    values.push(self.expr(cx, expr, Some(hint)));
                    leave_arm_binds(cx, pushed);
                }
                values
            }
            None => {
                let names: Vec<Vec<&'a str>> = self
                    .meter
                    .each(opt_binds.iter().zip(&tag_binds))
                    .map(|(opt, tags)| {
                        let mut v = Vec::new();
                        if let Some((name, _)) = opt {
                            v.push(*name);
                        }
                        for (name, _) in self.meter.each(tags) {
                            v.push(*name);
                        }
                        v
                    })
                    .collect();
                self.agree(cx, &written, &names, |checker, cx, index, want| match written.get(index) {
                    Some(expr) => {
                        let pushed = enter_arm_binds(cx, opt_binds.get(index).and_then(Option::as_ref), tag_binds.get(index).map(Vec::as_slice).unwrap_or(&[]));
                        let typed = checker.expr(cx, expr, want);
                        leave_arm_binds(cx, pushed);
                        typed
                    }
                    None => super::poisoned(span),
                })
            }
        };
        let mut result = if !fit {
            poison()
        } else {
            self.joined(cx.file(), &values, |checker, so_far, this| {
                let (so_far, this) = (checker.show(so_far), checker.show(this));
                let (a_this, a_so_far) = (super::article(&this), super::article(&so_far));
                let message = format!("every case of a `match` gives one type, and this gives {a_this} `{this}` where the others give {a_so_far} `{so_far}`");
                (message, Remedy::written(Written::CasesOneType, format!("Give {a_so_far} `{so_far}` from this case too, as the cases before it do.")))
            })
        };
        if !matches!(want, Some(Want::Need(_))) {
            self.plain_beside_option(cx.file(), &values, &result);
        }
        if decided.by_value {
            let fits = fit && self.refusals.len() == before;
            self.by_value(cx.file(), chooser, &decided, Place::Value, fits);
            result = poison();
        } else {
            self.exhaustive(cx, span, &decided);
        }
        let Decided { subject, patterns, some_first, .. } = decided;
        let mut out = Vec::new();
        for ((((case, pattern), value), opt_bind), tbinds) in self.meter.each(cases.iter().zip(patterns).zip(values).zip(&opt_binds).zip(&tag_binds)) {
            let value = turned(&result, value);
            let bindings: Vec<(usize, Ty)> = self.meter.each(tbinds).map(|(_, m)| (m.id, m.ty.clone())).collect();
            out.push(out::Case {
                span: case.span,
                pattern,
                value,
                declares: opt_bind.as_ref().map(|(_, matched)| matched.id),
                bindings,
            });
        }
        if some_first {
            out.reverse();
        }
        let kind = ExprKind::Match { value: Box::new(subject), cases: out };
        Expr { span, ty: result, kind }
    }

    /// The one check of what a `match` matches and of its cases, for a
    /// `match` that gives a value, one that chooses the lines that run and
    /// one that chooses the element a view shows (`place`): the value
    /// matched, typed; each case's pattern; and the paths each case reads
    /// as not `none`, which the caller narrows while it checks what the
    /// case gives, runs or shows. A `match` takes a value that may be
    /// `none`, its cases `none` and `else`: a case that names a value of
    /// it is refused where it is written (`type.mismatch`), and what the
    /// reader read past in it is refused ([`syn::Chooser::held`]). A
    /// `match` on any other value is refused by the caller once it has
    /// checked the cases ([`Self::by_value`]), from what is decided here
    /// of its cases: whether each names a value of the type, and whether
    /// they cover every value. Whether every case is covered is
    /// [`Self::exhaustive`].
    #[inline(never)]
    pub(super) fn cases(&mut self, cx: &mut Cx<'a>, value: &'a syn::Expr, cases: &[CaseAt<'a>], chooser: &syn::Chooser, place: Place) -> Decided<'a> {
        let subject = self.expr(cx, value, None);
        if let Ty::Enum(enumeration) = subject.ty {
            return self.enum_cases(cx, subject, enumeration, cases, chooser, place);
        }
        if let Ty::TaggedEnum(enum_id) = subject.ty {
            return self.tagged_enum_cases(cx, subject, enum_id, cases, chooser, place);
        }
        if matches!(subject.ty, Ty::Text | Ty::Number) {
            // unmetered: the cases, walked again below and charged there
            let all_option_patterns = !cases.is_empty()
                && self.meter.each(cases).any(|case| matches!(case.pattern, syn::Pattern::Some(_)))
                && self.meter.each(cases).all(|case| matches!(case.pattern, syn::Pattern::Some(_) | syn::Pattern::None));
            if all_option_patterns {
                let ty = subject.ty.clone();
                return self.option_cases(cx, subject, ty, cases, chooser, place);
            }
            return self.open_value_cases(cx, subject, cases, chooser, place);
        }
        let maybe = matches!(subject.ty, Ty::Optional(_));
        let ty = bare(&subject.ty).clone();
        let by_value = !maybe && !is_poison(&ty);
        // unmetered: the cases, walked again below and charged there
        if cases.iter().any(|case| matches!(case.pattern, syn::Pattern::Some(_))) {
            return self.option_cases(cx, subject, ty, cases, chooser, place);
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let (mut none_seen, mut true_seen, mut false_seen) = (false, false, false);
        let else_seen = cases.iter().any(|case| matches!(case.pattern, syn::Pattern::Else)); // unmetered: the cases, walked again below and charged there
        let mut valid = true;
        let mut refused = false;
        let count = cases.len();
        // Each case's pattern, before any case's value is typed. On an
        // option, every case here is written some way but `case some(v)`
        // (one of which sends the `match` to [`Self::option_cases`]), and
        // each case not written `case none` is refused for its form.
        let mut patterns = Vec::new();
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            if maybe {
                refused |= self.case_form(cx, chooser, index, case, &subject.ty, place);
            }
            let pattern = match case.pattern {
                syn::Pattern::Else => {
                    valid &= index.saturating_add(1) == count;
                    out::Pattern::Else
                }
                syn::Pattern::None => {
                    valid = false;
                    none_seen = true;
                    // `none` of what the machine does not compare asks
                    // whether it is given: decided here once.
                    if !is_poison(&subject.ty) && self.asked_given(&subject.ty) { out::Pattern::NotGiven } else { out::Pattern::None }
                }
                named => {
                    valid &= self.case_fits(&ty, named, &mut seen, &mut true_seen, &mut false_seen);
                    out::Pattern::Else
                }
            };
            patterns.push(pattern);
        }
        let last_else =matches!(cases.last().map(|case| case.pattern), Some(syn::Pattern::Else));
        let closed = last_else
            || match &ty {
                Ty::Enum(enumeration) => seen.len() == self.written_members(*enumeration).len(),
                Ty::Boolean => true_seen && false_seen,
                _ => false,
            };
        if maybe {
            let file = cx.file();
            for held in self.meter.each(chooser.held.iter()) {
                self.raise(super::from_reader(file, held.clone()));
            }
        }
        // An `else` on an option of a value read by its own name, refused
        // above for its form, reads that name in its case as the `case
        // some(v)` its edit writes would, so its lines are refused nothing
        // more; but not where its lines set that name, which they set as
        // it is, and its edit names the value inside otherwise.
        let declares = cases
            .iter() // unmetered: the cases, walked above and charged there
            .map(|case| maybe && matches!(case.pattern, syn::Pattern::Else) && matches!(&value.kind, syn::ExprKind::Name(name) if !case.sets_name(name)))
            .collect();
        Decided {
            subject,
            patterns,
            ty,
            maybe,
            by_value,
            valid,
            closed,
            refused,
            none_seen,
            else_seen,
            option: false,
            some_first: false,
            declares,
            enum_of: None,
            tagged_enum: None,
            arm_bindings: Vec::new(),
            open: false,
            covered: HashSet::new(),
        }
    }

    /// The cases of an open-value `match` on a `string` or `number` subject.
    /// Accepts literal values (and comma-separated OR lists) of the subject's
    /// type, canonicalizes `-0.0` to `0.0` before duplicate checking, requires
    /// a single trailing `case _` catch-all arm, and refuses `_` before the
    /// final arm, `_` inside an OR list, `else`, wrong-type patterns, and
    /// duplicate literals.
    #[inline(never)]
    fn open_value_cases(&mut self, cx: &mut Cx<'a>, subject: Expr, cases: &[CaseAt<'a>], chooser: &syn::Chooser, place: Place) -> Decided<'a> {
        use words::{CASE, LAMBDA, MATCH};
        let file = cx.file();
        let is_text = subject.ty == Ty::Text;
        let ty = subject.ty.clone();
        let expected_lit = if is_text { "a quoted string literal (e.g., `case \"a\"`)" } else { "a numeric literal (e.g., `case 1`)" };
        let mut seen_text: HashMap<String, Span> = HashMap::new();
        let mut seen_num: HashMap<u64, Span> = HashMap::new();
        let mut patterns = Vec::new();
        let mut refused = false;
        let mut wildcard_seen = false;
        let mut has_trailing_wildcard = false;
        for held in self.meter.each(chooser.held.iter()) {
            refused = true;
            self.raise(super::from_reader(file, held.clone()));
        }
        let count = cases.len();
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            let is_last = index.saturating_add(1) == count;
            let is_standalone_wildcard = matches!(case.pattern, syn::Pattern::Name(name) if name == "_");
            let mut head_refused = false;
            if let Some(written) = chooser.cases.get(index) {
                let one_line = written.value.is_some() || matches!(written.lines, Some(syn::CaseLines::One(_))) || place == Place::Value;
                let joined = match written.mark {
                    syn::CaseMark::Lambda => one_line,
                    syn::CaseMark::None => !one_line,
                    syn::CaseMark::Arrow | syn::CaseMark::Colon => false,
                };
                if !written.word || !joined {
                    let head = self.written_at(file, written.head).filter(|text| !text.contains('\n'));
                    let (at, was) = match head {
                        Some(was) => (written.head, was.to_string()),
                        None => (case.at, written.pattern.clone()),
                    };
                    let (pat_text, pat_valid) = match case.pattern {
                        syn::Pattern::Text(_) if is_text => (written.pattern.clone(), true),
                        syn::Pattern::Number(_) if !is_text => (written.pattern.clone(), true),
                        syn::Pattern::Name(name) if name == "_" && is_last => ("_".to_string(), true),
                        syn::Pattern::Else if is_last => ("_".to_string(), true),
                        syn::Pattern::Or(items) => {
                            let valid = self.meter.each(items).all(|(_, p)| {
                                (is_text && matches!(p, syn::Pattern::Text(_)))
                                    || (!is_text && matches!(p, syn::Pattern::Number(_)))
                            });
                            (written.pattern.clone(), valid)
                        }
                        _ => (written.pattern.clone(), false),
                    };
                    let now = if one_line {
                        format!("{CASE} {pat_text} {LAMBDA}")
                    } else {
                        format!("{CASE} {pat_text}")
                    };
                    let shown = self.show(&ty);
                    let message = format!("a case of a `{MATCH}` on `{shown}` is written `{CASE} …`, and this one is written `{was}`");
                    let fix = Remedy::of_form(format!("Write `{now}` in place of `{was}`."));
                    let write = (head.is_some() && pat_valid).then_some(ids::Edit { at, text: now });
                    self.raise(Raised { write, ..Raised::new(file, at, ids::MATCH_CASE_FORM, message, fix) });
                    refused = true;
                    head_refused = true;
                }
            }
            if is_standalone_wildcard {
                if wildcard_seen {
                    refused = true;
                    let message = format!("`_` is already handled by an earlier case in this `{MATCH}`");
                    self.refuse(file, case.at, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy());
                } else if !is_last {
                    refused = true;
                    let message = format!("`{CASE} _` must be the final case of a `{MATCH}`: cases after it are unreachable");
                    let fix = Remedy::of_form(format!("Move `{CASE} _` to the final case of this `{MATCH}`."));
                    self.refuse(file, case.at, ids::MATCH_CASE_FORM, message, fix);
                } else {
                    has_trailing_wildcard = true;
                }
                wildcard_seen = true;
                patterns.push(out::Pattern::Else);
                continue;
            }
            let single = [(case.at, case.pattern.clone())];
            let (is_or, items): (bool, &[(Span, syn::Pattern)]) = match case.pattern {
                syn::Pattern::Or(items) => (true, items.as_slice()),
                _ => (false, &single),
            };
            let mut arm_texts: Vec<String> = Vec::new();
            let mut arm_nums: Vec<f64> = Vec::new();
            for (item_span, item_pat) in self.meter.each(items) {
                match item_pat {
                    syn::Pattern::Text(text) if is_text => {
                        if let Some(&first_span) = seen_text.get(text.as_str()) {
                            refused = true;
                            let shown = words::quoted(text).unwrap_or_else(|| text.clone());
                            let message = format!("`{shown}` is already handled by an earlier case in this `{MATCH}`");
                            let also = vec![Seen { file, at: first_span, note: format!("`{shown}` is first handled here") }];
                            self.raise(Raised { also, ..Raised::new(file, *item_span, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy()) });
                        } else {
                            seen_text.insert(text.clone(), *item_span);
                            arm_texts.push(text.clone());
                        }
                    }
                    syn::Pattern::Number(n) if !is_text => {
                        let canon = if *n == 0.0 { 0.0 } else { *n };
                        let bits = canon.to_bits();
                        if let Some(&first_span) = seen_num.get(&bits) {
                            refused = true;
                            let message = format!("`{canon}` is already handled by an earlier case in this `{MATCH}`");
                            let also = vec![Seen { file, at: first_span, note: format!("`{canon}` is first handled here") }];
                            self.raise(Raised { also, ..Raised::new(file, *item_span, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy()) });
                        } else {
                            seen_num.insert(bits, *item_span);
                            arm_nums.push(canon);
                        }
                    }
                    syn::Pattern::Name(name) if name == "_" && is_or => {
                        refused = true;
                        let message = format!("`_` cannot be combined with other patterns in a `{CASE}` list");
                        let fix = Remedy::of_form(format!("Write `{CASE} _` alone as the final case of this `{MATCH}`."));
                        self.refuse(file, *item_span, ids::MATCH_CASE_FORM, message, fix);
                    }
                    syn::Pattern::Else => {
                        refused = true;
                        if !head_refused {
                            let message = format!("an open `{MATCH}` uses `{CASE} _` as its trailing catch-all, not `{}`", words::ELSE);
                            let fix = Remedy::of_form(format!("Write `{CASE} _` as the final case of this `{MATCH}`."));
                            self.refuse(file, *item_span, ids::MATCH_CASE_FORM, message, fix);
                        }
                    }
                    _ => {
                        refused = true;
                        if !head_refused {
                            let shown = self.show(&ty);
                            let message = format!("a case of a `{MATCH}` on `{shown}` takes {expected_lit} or trailing `{CASE} _`");
                            let fix = Remedy::of_form(format!("Write {expected_lit} or trailing `{CASE} _`."));
                            self.refuse(file, *item_span, ids::MATCH_CASE_FORM, message, fix);
                        }
                    }
                }
            }
            if is_text {
                patterns.push(out::Pattern::Text(arm_texts));
            } else {
                patterns.push(out::Pattern::Number(arm_nums));
            }
        }
        self.meter.charge(cases.len());
        let declares = vec![false; cases.len()]; // unmetered: charged above
        Decided {
            subject,
            patterns,
            ty,
            maybe: false,
            by_value: false,
            valid: !refused,
            closed: has_trailing_wildcard,
            refused,
            none_seen: false,
            else_seen: has_trailing_wildcard,
            option: false,
            some_first: false,
            declares,
            enum_of: None,
            tagged_enum: None,
            arm_bindings: Vec::new(),
            open: true,
            covered: HashSet::new(),
        }
    }

    /// The cases of an exhaustive `match` on a closed `enum<…>` (`enumeration`).
    /// Each arm lists one or more quoted enum members (`case "a"` or `case "a", "b"`).
    /// Duplicates (`match.duplicate_case`), unknown values (`match.unknown_case`),
    /// wildcards `_`/`else` (`match.enum_wildcard`), and malformed heads
    /// (`match.case_form`) are refused.
    #[inline(never)]
    fn enum_cases(&mut self, cx: &mut Cx<'a>, subject: Expr, enumeration: out::EnumId, cases: &[CaseAt<'a>], chooser: &syn::Chooser, place: Place) -> Decided<'a> {
        use words::{CASE, LAMBDA, MATCH};
        let file = cx.file();
        let mut covered: HashSet<usize> = HashSet::new();
        let mut patterns = Vec::new();
        let mut refused = false;
        let ty = Ty::Enum(enumeration);
        for held in self.meter.each(chooser.held.iter()) {
            refused = true;
            self.raise(super::from_reader(file, held.clone()));
        }
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            let mut head_refused = false;
            let is_wildcard = matches!(case.pattern, syn::Pattern::Else)
                || matches!(case.pattern, syn::Pattern::Name(name) if name == "_");
            if !is_wildcard
                && let Some(written) = chooser.cases.get(index)
            {
                let one_line = written.value.is_some() || matches!(written.lines, Some(syn::CaseLines::One(_))) || place == Place::Value;
                let joined = match written.mark {
                    syn::CaseMark::Lambda => one_line,
                    syn::CaseMark::None => !one_line,
                    syn::CaseMark::Arrow | syn::CaseMark::Colon => false,
                };
                if !written.word || !joined {
                    let head = self.written_at(file, written.head).filter(|text| !text.contains('\n'));
                    let (at, was) = match head {
                        Some(was) => (written.head, was.to_string()),
                        None => (case.at, written.pattern.clone()),
                    };
                    let (pat_text, pat_valid) = match case.pattern {
                        syn::Pattern::Text(text) => (written.pattern.clone(), self.member_of(enumeration, text).is_some()),
                        syn::Pattern::Name(name) if self.member_of(enumeration, name).is_some() => {
                            match words::quoted(name) {
                                Some(q) => (q, true),
                                None => (written.pattern.clone(), false),
                            }
                        }
                        syn::Pattern::Or(items) => {
                            let valid = self.meter.each(items).all(|(_, p)| matches!(p, syn::Pattern::Text(t) if self.member_of(enumeration, t).is_some()));
                            (written.pattern.clone(), valid)
                        }
                        _ => (written.pattern.clone(), false),
                    };
                    let now = if one_line {
                        format!("{CASE} {pat_text} {LAMBDA}")
                    } else {
                        format!("{CASE} {pat_text}")
                    };
                    let message = format!("a case of a `{MATCH}` on an enum is written `{CASE} \"…\"`, and this one is written `{was}`");
                    let fix = case_form_remedy(format!("Write `{now}` in place of `{was}`."));
                    let write = (head.is_some() && pat_valid).then_some(ids::Edit { at, text: now });
                    self.raise(Raised { write, ..Raised::new(file, at, ids::MATCH_CASE_FORM, message, fix) });
                    refused = true;
                    head_refused = true;
                }
            }
            let single = [(case.at, case.pattern.clone())];
            let items: &[(Span, syn::Pattern)] = match case.pattern {
                syn::Pattern::Or(items) => items.as_slice(),
                _ => &single,
            };
            let mut arm_values = Vec::new();
            for (item_span, item_pat) in self.meter.each(items) {
                match item_pat {
                    syn::Pattern::Text(text) => match self.member_of(enumeration, text) {
                        Some(pos) => {
                            if !covered.insert(pos) {
                                refused = true;
                                let shown = words::quoted(text).unwrap_or_else(|| text.clone());
                                let message = format!("`{shown}` is already handled by an earlier case in this `{MATCH}`");
                                self.refuse(file, *item_span, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy());
                            } else {
                                arm_values.push(pos);
                            }
                        }
                        None => {
                            refused = true;
                            let shown = words::quoted(text).unwrap_or_else(|| text.clone());
                            let members = self.written_members(enumeration);
                            let listed: Vec<String> = self.meter.each(members).filter_map(|m| words::quoted(m)).collect();
                            self.meter.charge(listed.len());
                            let joined = listed.join(", "); // unmetered: charged above
                            let message = format!("`{shown}` is not a value of `{}`; expected one of {joined}", self.show(&ty));
                            let near = self.near_member_for(enumeration, text);
                            let (fix, write) = match near {
                                Some(near) => {
                                    let q = words::quoted(near).unwrap_or_default();
                                    (Remedy::written(Written::MatchUnknownCase, format!("Write `{q}`.")), words::quoted(near).map(|t| ids::Edit { at: *item_span, text: t }))
                                }
                                None => (ids::MATCH_UNKNOWN_CASE.remedy(), None),
                            };
                            self.raise(Raised { write, ..Raised::new(file, *item_span, ids::MATCH_UNKNOWN_CASE, message, fix) });
                        }
                    },
                    syn::Pattern::Name(name) if name == "_" => {
                        refused = true;
                        let message = format!("a `{MATCH}` on a closed enum takes no wildcard `_`: list each enum value explicitly");
                        self.refuse(file, *item_span, ids::MATCH_ENUM_WILDCARD, message, ids::MATCH_ENUM_WILDCARD.remedy());
                    }
                    syn::Pattern::Else => {
                        refused = true;
                        let message = format!("a `{MATCH}` on a closed enum takes no `{}` wildcard: list each enum value explicitly", words::ELSE);
                        self.refuse(file, *item_span, ids::MATCH_ENUM_WILDCARD, message, ids::MATCH_ENUM_WILDCARD.remedy());
                    }
                    syn::Pattern::Name(name) if self.member_of(enumeration, name).is_some() => {
                        refused = true;
                        if !head_refused {
                            let q = words::quoted(name).unwrap_or_default();
                            let message = format!("an enum case is written in quotes, `{CASE} {q}`, and `{name}` is written bare");
                            let fix = case_form_remedy(format!("Write `{q}` in place of `{name}`."));
                            let write = words::quoted(name).map(|text| ids::Edit { at: *item_span, text });
                            self.raise(Raised { write, ..Raised::new(file, *item_span, ids::MATCH_CASE_FORM, message, fix) });
                        }
                    }
                    syn::Pattern::Name(name) => {
                        refused = true;
                        let members = self.written_members(enumeration);
                        let listed: Vec<String> = self.meter.each(members).filter_map(|m| words::quoted(m)).collect();
                        self.meter.charge(listed.len());
                        let joined = listed.join(", "); // unmetered: charged above
                        let message = format!("`{name}` is not a value of `{}`; expected one of {joined}", self.show(&ty));
                        self.refuse(file, *item_span, ids::MATCH_UNKNOWN_CASE, message, ids::MATCH_UNKNOWN_CASE.remedy());
                    }
                    _ => {
                        refused = true;
                        if !head_refused {
                            let message = format!("a case of a `{MATCH}` on `{}` must be a quoted enum value", self.show(&ty));
                            self.refuse(file, *item_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                        }
                    }
                }
            }
            patterns.push(out::Pattern::Enum { of: enumeration, values: arm_values });
        }
        let closed = covered.len() == self.written_members(enumeration).len();
        self.meter.charge(cases.len());
        let declares = vec![false; cases.len()]; // unmetered: charged above
        Decided {
            subject,
            patterns,
            ty,
            maybe: false,
            by_value: false,
            valid: !refused,
            closed,
            refused,
            none_seen: false,
            else_seen: false,
            option: false,
            some_first: false,
            declares,
            enum_of: Some(enumeration),
            tagged_enum: None,
            arm_bindings: Vec::new(),
            open: false,
            covered,
        }
    }

    /// Nearest member of `enumeration` to `text` when unique.
    fn near_member_for(&self, enumeration: out::EnumId, text: &str) -> Option<&str> {
        let members = self.written_members(enumeration);
        let mut close = self.meter.each(members).filter(|known| super::near::near(text, known));
        match (close.next(), close.next()) {
            (Some(one), None) => Some(one.as_str()),
            _ => None,
        }
    }

    /// Resolves `name` in value position to a declared `enum Name` (or a `type`
    /// alias targeting one) without letting a type shadow a visible local/member.
    pub(super) fn resolve_tagged_enum_name(&self, cx: &Cx<'a>, name: &str) -> Option<out::TaggedEnumId> {
        match self.find(cx, name, Space::Value) {
            Found::Item(Item::TaggedEnum(id)) => Some(out::TaggedEnumId(id)),
            Found::Item(Item::TypeAlias(alias)) => match self.type_aliases.get(alias).map(|info| &info.state) {
                Some(super::AliasState::Resolved(Some(Ty::TaggedEnum(id)))) => Some(*id),
                _ => None,
            },
            _ => None,
        }
    }

    /// Resolves `name` in type position (after `is` or `case`) to a declared
    /// `enum Name` or alias targeting one.
    pub(super) fn resolve_tagged_enum_type_name(&self, cx: &Cx<'a>, name: &str) -> Option<out::TaggedEnumId> {
        match self.find(cx, name, Space::Type) {
            Found::Item(Item::TaggedEnum(id)) => Some(out::TaggedEnumId(id)),
            Found::Item(Item::TypeAlias(alias)) => match self.type_aliases.get(alias).map(|info| &info.state) {
                Some(super::AliasState::Resolved(Some(Ty::TaggedEnum(id)))) => Some(*id),
                _ => None,
            },
            _ => None,
        }
    }

    fn resolve_tagged_enum_target(&self, cx: &Cx<'a>, expr: &'a syn::Expr) -> Option<out::TaggedEnumId> {
        let syn::ExprKind::Name(name) = &expr.kind else { return None };
        self.resolve_tagged_enum_name(cx, name)
    }

    fn near_tagged_variant(&self, enum_id: out::TaggedEnumId, text: &str) -> Option<String> {
        let info = self.tagged_enums.get(enum_id.0)?;
        let mut close = self
            .meter
            .each(&info.variants)
            .filter(|v| super::near::near(text, &v.syntax.name.text));
        match (close.next(), close.next()) {
            (Some(one), None) => Some(one.syntax.name.text.clone()),
            _ => None,
        }
    }

    fn tagged_variant_list(&self, enum_id: out::TaggedEnumId) -> String {
        let Some(info) = self.tagged_enums.get(enum_id.0) else { return String::new() };
        let names: Vec<String> = self
            .meter
            .each(&info.variants)
            .map(|v| format!("`{}`", v.syntax.name.text))
            .collect();
        self.meter.charge(names.len());
        names.join(", ") // unmetered: charged above
    }

    fn tagged_variant_signature(&self, enum_id: out::TaggedEnumId, variant: usize) -> String {
        let Some(v) = self.tagged_enums.get(enum_id.0).and_then(|info| info.variants.get(variant)) else {
            return String::new();
        };
        let parts: Vec<String> = self
            .meter
            .each(&v.fields)
            .map(|f| format!("{}: {}", f.name.text, self.show(&f.ty)))
            .collect();
        self.meter.charge(parts.len());
        parts.join(", ") // unmetered: charged above
    }

    fn bare_tagged_variant_unit(&mut self, cx: &mut Cx<'a>, span: Span, name: &str, enum_id: out::TaggedEnumId) -> Option<Expr> {
        let info = self.tagged_enums.get(enum_id.0)?;
        let &variant = info.by_name.get(name)?;
        let enum_name = info.syntax.name.text.clone();
        let arity = info.variants.get(variant).map_or(0, |v| v.fields.len());
        if arity > 0 {
            let sig = self.tagged_variant_signature(enum_id, variant);
            let message = format!(
                "`{enum_name}.{name}` requires {arity} {} ({sig}): write `{name}(…)`",
                if arity == 1 { "value" } else { "values" },
            );
            self.refuse(cx.file(), span, ids::CALL_ARGUMENTS, message, ids::CALL_ARGUMENTS.remedy());
            return Some(super::poisoned(span));
        }
        self.record_ref_in_scope(
            cx.file(),
            cx.names(),
            span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: variant },
            crate::refs::RefKind::Construct,
            None,
        );
        Some(Expr {
            span,
            ty: Ty::TaggedEnum(enum_id),
            kind: ExprKind::Call(Call::TaggedVariant { of: enum_id, variant, arguments: Vec::new() }),
        })
    }

    fn qualified_tagged_variant_unit(&mut self, cx: &mut Cx<'a>, span: Span, enum_id: out::TaggedEnumId, name: &'a syn::Name) -> Expr {
        let Some(info) = self.tagged_enums.get(enum_id.0) else { return super::poisoned(span) };
        let enum_name = info.syntax.name.text.clone();
        let Some(&variant) = info.by_name.get(name.text.as_str()) else {
            let listed = self.tagged_variant_list(enum_id);
            let message = format!("`{}` is not a case of `{enum_name}`; expected one of {listed}", name.text);
            let write = self.near_tagged_variant(enum_id, &name.text).map(|near| ids::Edit { at: name.span, text: near });
            self.raise(Raised { write, ..Raised::new(cx.file(), name.span, ids::ENUM_NOT_MEMBER, message, ids::ENUM_NOT_MEMBER.remedy()) });
            return super::poisoned(span);
        };
        let arity = info.variants.get(variant).map_or(0, |v| v.fields.len());
        if arity > 0 {
            let sig = self.tagged_variant_signature(enum_id, variant);
            let message = format!(
                "`{enum_name}.{}` requires {arity} {} ({sig}): write `{enum_name}.{}(…)`",
                name.text,
                if arity == 1 { "value" } else { "values" },
                name.text,
            );
            return self.refused_with(cx, span, ids::CALL_ARGUMENTS, message, ids::CALL_ARGUMENTS.remedy());
        }
        self.record_ref_in_scope(
            cx.file(),
            cx.names(),
            name.span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: variant },
            crate::refs::RefKind::Construct,
            None,
        );
        Expr {
            span,
            ty: Ty::TaggedEnum(enum_id),
            kind: ExprKind::Call(Call::TaggedVariant { of: enum_id, variant, arguments: Vec::new() }),
        }
    }

    fn qualified_call(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        target: &'a syn::Expr,
        name: &'a syn::Name,
        arguments: &'a [syn::Argument],
    ) -> Expr {
        if let Some(enum_id) = self.resolve_tagged_enum_target(cx, target) {
            if let syn::ExprKind::Name(qname) = &target.kind {
                self.record_tagged_enum_qualifier(cx, target.span, qname);
            }
            return self.tagged_variant_call(cx, span, enum_id, name, arguments);
        }
        let target_text = super::expected::spelled(target).unwrap_or_else(|| "value".to_string());
        let message = format!(
            "`{target_text}.{}(…)` is not a callable method: only declared `{}` cases are called as `Enum.case(…)`",
            name.text,
            words::ENUM,
        );
        self.refused_with(cx, span, ids::NAME_WRONG_ROLE, message, ids::NAME_WRONG_ROLE.remedy())
    }

    fn tagged_variant_call(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        enum_id: out::TaggedEnumId,
        name: &'a syn::Name,
        arguments: &'a [syn::Argument],
    ) -> Expr {
        let (enum_file, enum_name, variant_opt) = {
            let Some(info) = self.tagged_enums.get(enum_id.0) else { return super::poisoned(span) };
            (
                info.file,
                info.syntax.name.text.clone(),
                info.by_name.get(name.text.as_str()).copied(),
            )
        };
        let qualified = format!("`{enum_name}.{}`", name.text);
        if self.refuse_spread_arguments(cx.file(), arguments, &qualified) {
            return super::poisoned(span);
        }
        let Some(variant) = variant_opt else {
            let listed = self.tagged_variant_list(enum_id);
            let message = format!("`{}` is not a case of `{enum_name}`; expected one of {listed}", name.text);
            let write = self.near_tagged_variant(enum_id, &name.text).map(|near| ids::Edit { at: name.span, text: near });
            self.raise(Raised { write, ..Raised::new(cx.file(), name.span, ids::ENUM_NOT_MEMBER, message, ids::ENUM_NOT_MEMBER.remedy()) });
            return super::poisoned(span);
        };
        let Some(info) = self.tagged_enums.get(enum_id.0) else { return super::poisoned(span) };
        let field_len = info.variants.get(variant).map_or(0, |v| v.fields.len());
        self.meter.charge(field_len);
        let fields: Vec<out::FieldDecl> = info.variants.get(variant).map(|v| v.fields.clone()).unwrap_or_default();
        let field_syntaxes: Vec<&'a syn::VariantField> = info
            .variants
            .get(variant)
            .map(|v| self.meter.each(&v.syntax.fields).collect())
            .unwrap_or_default();
        if fields.is_empty() {
            let message = format!(
                "`{enum_name}.{}` takes no payload: write `{}` or `{enum_name}.{}` without `( )`",
                name.text, name.text, name.text
            );
            return self.refused_with(cx, span, ids::CALL_ARGUMENTS, message, ids::CALL_ARGUMENTS.remedy());
        }
        let mut refused = false;
        for arg in self.meter.each(arguments) {
            if let Some(arg_name) = &arg.name {
                refused = true;
                let message = format!(
                    "`{enum_name}.{}` takes positional payload arguments, not `{} = …`",
                    name.text, arg_name.text
                );
                self.refuse(cx.file(), arg_name.span, ids::CALL_ARGUMENTS, message, ids::CALL_ARGUMENTS.remedy());
            }
        }
        if arguments.len() != fields.len() {
            refused = true;
            let sig = self.tagged_variant_signature(enum_id, variant);
            let message = format!(
                "`{enum_name}.{}` takes {} {} ({sig}), and {} {} given",
                name.text,
                fields.len(),
                if fields.len() == 1 { "value" } else { "values" },
                arguments.len(),
                if arguments.len() == 1 { "was" } else { "were" },
            );
            self.refuse(cx.file(), span, ids::CALL_ARGUMENTS, message, ids::CALL_ARGUMENTS.remedy());
        }
        let mut checked_args = Vec::new();
        for (idx, (arg, field)) in self.meter.each(arguments.iter().zip(fields.iter()).enumerate()) {
            let expected = match field_syntaxes.get(idx) {
                Some(fsyn) => Expected::declared(Set::Field { shape: name.text.as_str() }, enum_file, &fsyn.name),
                None => Expected::by(Plain::Given),
            };
            checked_args.push(self.value(cx, &arg.value, &field.ty, expected));
        }
        if refused {
            return super::poisoned(span);
        }
        self.record_ref_in_scope(
            cx.file(),
            cx.names(),
            name.span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: variant },
            crate::refs::RefKind::Construct,
            None,
        );
        Expr {
            span,
            ty: Ty::TaggedEnum(enum_id),
            kind: ExprKind::Call(Call::TaggedVariant { of: enum_id, variant, arguments: checked_args }),
        }
    }

    fn is_variant_expr(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        value: &'a syn::Expr,
        qualifier: Option<&'a syn::Name>,
        variant: &'a syn::Name,
    ) -> Expr {
        let subject = self.expr(cx, value, None);
        if is_poison(&subject.ty) {
            return super::poisoned(span);
        }
        let Ty::TaggedEnum(enum_id) = subject.ty else {
            let shown = self.show(&subject.ty);
            let a = super::article(&shown);
            let message = format!("`{}` tests a case of a declared `{}`, and this is {a} `{shown}`", words::IS, words::ENUM);
            return self.refused_with(cx, span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
        };
        let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str()).to_string();
        if let Some(qual) = qualifier {
            match self.resolve_tagged_enum_type_name(cx, &qual.text) {
                Some(qid) if qid == enum_id => {
                    self.record_tagged_enum_qualifier(cx, qual.span, &qual.text);
                }
                Some(other) => {
                    let other_name = self.tagged_enums.get(other.0).map_or(qual.text.as_str(), |info| info.syntax.name.text.as_str());
                    let message = format!("`{}` is of type `{enum_name}`, not `{other_name}`", qual.text);
                    return self.refused_with(cx, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
                None => {
                    let message = format!("`{}` does not name `{enum_name}`", qual.text);
                    return self.refused_with(cx, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                }
            }
        }
        let Some(&vid) = self.tagged_enums.get(enum_id.0).and_then(|info| info.by_name.get(variant.text.as_str())) else {
            let listed = self.tagged_variant_list(enum_id);
            let message = format!("`{}` is not a case of `{enum_name}`; expected one of {listed}", variant.text);
            let write = self.near_tagged_variant(enum_id, &variant.text).map(|near| ids::Edit { at: variant.span, text: near });
            self.raise(Raised { write, ..Raised::new(cx.file(), variant.span, ids::MATCH_UNKNOWN_CASE, message, ids::MATCH_UNKNOWN_CASE.remedy()) });
            return super::poisoned(span);
        };
        self.record_ref_in_scope(
            cx.file(),
            cx.names(),
            variant.span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: vid },
            crate::refs::RefKind::IsTest,
            None,
        );
        Expr {
            span,
            ty: Ty::Boolean,
            kind: ExprKind::IsVariant { value: Box::new(subject), of: enum_id, variant: vid },
        }
    }

    /// Checks a single variant pattern `(qualifier, name, binders)` against `enum_id`.
    /// Returns `Some((variant_idx, non_discard_binders))` where each binder is `(syn::Name, field_index, Ty)`.
    pub(super) fn check_tagged_variant_pattern(
        &mut self,
        cx: &Cx<'a>,
        enum_id: out::TaggedEnumId,
        pat_span: Span,
        qualifier: Option<&'a syn::Name>,
        variant_name: &str,
        variant_span: Span,
        binders: Option<&'a [syn::Name]>,
        in_if_case: bool,
    ) -> Option<(usize, Vec<(&'a syn::Name, usize, Ty)>)> {
        let file = cx.file();
        let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str()).to_string();
        if let Some(qual) = qualifier {
            match self.resolve_tagged_enum_type_name(cx, &qual.text) {
                Some(qid) if qid == enum_id => {
                    self.record_tagged_enum_qualifier(cx, qual.span, &qual.text);
                }
                Some(other) => {
                    let other_name = self.tagged_enums.get(other.0).map_or(qual.text.as_str(), |info| info.syntax.name.text.as_str());
                    let message = format!("`{}` names `{other_name}`, not `{enum_name}`", qual.text);
                    self.refuse(file, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                    return None;
                }
                None => {
                    let message = format!("`{}` does not name `{enum_name}`", qual.text);
                    self.refuse(file, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                    return None;
                }
            }
        }
        let Some(&vid) = self.tagged_enums.get(enum_id.0).and_then(|info| info.by_name.get(variant_name)) else {
            let listed = self.tagged_variant_list(enum_id);
            let message = format!("`{variant_name}` is not a case of `{enum_name}`; expected one of {listed}");
            let write = self.near_tagged_variant(enum_id, variant_name).map(|near| ids::Edit { at: variant_span, text: near });
            self.raise(Raised { write, ..Raised::new(file, variant_span, ids::MATCH_UNKNOWN_CASE, message, ids::MATCH_UNKNOWN_CASE.remedy()) });
            return None;
        };
        self.record_ref_in_scope(
            file,
            cx.names(),
            variant_span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: vid },
            crate::refs::RefKind::Pattern,
            None,
        );
        let field_len = self
            .tagged_enums
            .get(enum_id.0)
            .and_then(|info| info.variants.get(vid))
            .map_or(0, |v| v.fields.len());
        self.meter.charge(field_len);
        let fields: Vec<out::FieldDecl> = self
            .tagged_enums
            .get(enum_id.0)
            .and_then(|info| info.variants.get(vid))
            .map(|v| v.fields.clone())
            .unwrap_or_default();
        if fields.is_empty() && binders.is_some() {
            let message = format!(
                "`{enum_name}.{variant_name}` carries no payload: write `{variant_name}` without `( )`"
            );
            self.refuse(file, pat_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
            return None;
        }
        let binders = binders.unwrap_or(&[]);
        if !fields.is_empty() && binders.is_empty() {
            let names_list: Vec<&str> = self.meter.each(&fields).map(|f| f.name.text.as_str()).collect();
            let underscores: Vec<&str> = self.meter.each(&fields).map(|_| "_").collect();
            self.meter.charge(names_list.len().saturating_mul(2));
            let bound = format!("{variant_name}({})", names_list.join(", ")); // unmetered: charged above
            let ignored = format!("{variant_name}({})", underscores.join(", ")); // unmetered: charged above
            let kw = if in_if_case { format!("{} {}", words::IF, words::CASE) } else { words::CASE.to_string() };
            let message = format!(
                "`{enum_name}.{variant_name}` carries payload values: write `{kw} {bound}` to bind them or `{kw} {ignored}` to ignore them"
            );
            self.refuse(file, pat_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
            return None;
        }
        if binders.len() != fields.len() {
            let sig = self.tagged_variant_signature(enum_id, vid);
            let message = format!(
                "`{enum_name}.{variant_name}` carries {} {} ({sig}), and {} {} given",
                fields.len(),
                if fields.len() == 1 { "value" } else { "values" },
                binders.len(),
                if binders.len() == 1 { "pattern was" } else { "patterns were" },
            );
            self.refuse(file, pat_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
            return None;
        }
        let mut seen_names: HashSet<&str> = HashSet::new();
        let mut bound_out = Vec::new();
        let mut bad = false;
        for (field_idx, (binder, field)) in self.meter.each(binders.iter().zip(fields.iter()).enumerate()) {
            if binder.text == "_" {
                continue;
            }
            if !seen_names.insert(binder.text.as_str()) {
                bad = true;
                let message = format!("`{}` is bound twice in the same `{}` pattern", binder.text, words::CASE);
                self.refuse(file, binder.span, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy());
                continue;
            }
            self.not_reserved(file, binder, super::names::Declares::Value);
            if !self.case_name_free(cx, binder) {
                bad = true;
                continue;
            }
            bound_out.push((binder, field_idx, field.ty.clone()));
        }
        if bad {
            return None;
        }
        Some((vid, bound_out))
    }

    /// Exhaustive `match` cases on a declared `enum Name` (`Ty::TaggedEnum`).
    #[inline(never)]
    fn tagged_enum_cases(
        &mut self,
        cx: &mut Cx<'a>,
        subject: Expr,
        enum_id: out::TaggedEnumId,
        cases: &[CaseAt<'a>],
        chooser: &syn::Chooser,
        place: Place,
    ) -> Decided<'a> {
        use words::{CASE, LAMBDA, MATCH};
        let file = cx.file();
        let ty = Ty::TaggedEnum(enum_id);
        let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str()).to_string();
        let variant_count = self.tagged_enums.get(enum_id.0).map_or(0, |info| info.variants.len());
        let mut covered: HashSet<usize> = HashSet::new();
        let mut first_seen: HashMap<usize, Span> = HashMap::new();
        let mut patterns = Vec::new();
        let mut arm_bindings: Vec<Vec<(&'a syn::Name, Ty)>> = Vec::new();
        let mut refused = false;
        let mut wildcard_spans: Vec<(Span, bool)> = Vec::new();

        for held in self.meter.each(chooser.held.iter()) {
            refused = true;
            self.raise(super::from_reader(file, held.clone()));
        }
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            let is_wildcard = matches!(case.pattern, syn::Pattern::Else)
                || matches!(case.pattern, syn::Pattern::Name(name) if name == "_");
            if !is_wildcard
                && let Some(written) = chooser.cases.get(index)
            {
                let one_line = written.value.is_some() || matches!(written.lines, Some(syn::CaseLines::One(_))) || place == Place::Value;
                let joined = match written.mark {
                    syn::CaseMark::Lambda => one_line,
                    syn::CaseMark::None => !one_line,
                    syn::CaseMark::Arrow | syn::CaseMark::Colon => false,
                };
                if !written.word || !joined {
                    let head = self.written_at(file, written.head).filter(|text| !text.contains('\n'));
                    let (at, was) = match head {
                        Some(was) => (written.head, was.to_string()),
                        None => (case.at, written.pattern.clone()),
                    };
                    let now = if one_line {
                        format!("{CASE} {} {LAMBDA}", written.pattern)
                    } else {
                        format!("{CASE} {}", written.pattern)
                    };
                    let message = format!("a case of a `{MATCH}` on `{enum_name}` is written `{CASE} …`, and this one is written `{was}`");
                    let fix = case_form_remedy(format!("Write `{now}` in place of `{was}`."));
                    self.refuse(file, at, ids::MATCH_CASE_FORM, message, fix);
                    refused = true;
                }
            }
            let items: Vec<(Span, &'a syn::Pattern)> = match case.pattern {
                syn::Pattern::Or(items) => self.meter.each(items.iter()).map(|(s, p)| (*s, p)).collect(),
                _ => vec![(case.at, case.pattern)],
            };
            let mut alts: Vec<out::TaggedVariantAlt> = Vec::new();
            let mut canonical: Option<Vec<(&'a syn::Name, Ty)>> = None;
            for (item_span, item_pat) in self.meter.each(items) {
                match item_pat {
                    syn::Pattern::Name(name) if name == "_" => {
                        refused = true;
                        wildcard_spans.push((item_span, false));
                    }
                    syn::Pattern::Else => {
                        refused = true;
                        wildcard_spans.push((item_span, true));
                    }
                    syn::Pattern::Name(name) => {
                        match self.check_tagged_variant_pattern(cx, enum_id, item_span, None, name.as_str(), item_span, None, false) {
                            Some((vid, bound)) => {
                                if !covered.insert(vid) {
                                    refused = true;
                                    let also = first_seen
                                        .get(&vid)
                                        .map(|&at| vec![Seen { file, at, note: format!("`{name}` is first handled here") }])
                                        .unwrap_or_default();
                                    let message = format!("`{name}` is already handled by an earlier case in this `{MATCH}`");
                                    self.raise(Raised { also, ..Raised::new(file, item_span, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy()) });
                                } else {
                                    first_seen.insert(vid, item_span);
                                }
                                if let Some(canon) = &canonical {
                                    if !canon.is_empty() {
                                        refused = true;
                                        let expected_names: Vec<&str> = self.meter.each(canon).map(|(n, _)| n.text.as_str()).collect();
                                        self.meter.charge(expected_names.len());
                                        let message = format!(
                                            "every case in a shared `{CASE}` arm must bind the same names ({}) with matching types, and `{name}` binds none",
                                            expected_names.join(", "), // unmetered: charged above
                                        );
                                        self.refuse(file, item_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                                    } else {
                                        alts.push(out::TaggedVariantAlt { variant: vid, field_indices: Vec::new() });
                                    }
                                } else {
                                    canonical = Some(bound.into_iter().map(|(n, _, t)| (n, t)).collect()); // unmetered: empty for unit case
                                    alts.push(out::TaggedVariantAlt { variant: vid, field_indices: Vec::new() });
                                }
                            }
                            None => refused = true,
                        }
                    }
                    syn::Pattern::Variant { qualifier, name, binders } => {
                        match self.check_tagged_variant_pattern(
                            cx,
                            enum_id,
                            item_span,
                            qualifier.as_deref(),
                            name.text.as_str(),
                            name.span,
                            binders.as_deref(),
                            false,
                        ) {
                            Some((vid, bound)) => {
                                if !covered.insert(vid) {
                                    refused = true;
                                    let also = first_seen
                                        .get(&vid)
                                        .map(|&at| vec![Seen { file, at, note: format!("`{}` is first handled here", name.text) }])
                                        .unwrap_or_default();
                                    let message = format!("`{}` is already handled by an earlier case in this `{MATCH}`", name.text);
                                    self.raise(Raised { also, ..Raised::new(file, item_span, ids::MATCH_DUPLICATE_CASE, message, ids::MATCH_DUPLICATE_CASE.remedy()) });
                                } else {
                                    first_seen.insert(vid, item_span);
                                }
                                if let Some(canon) = &canonical {
                                    let mut by_name: HashMap<&str, (usize, Ty)> = HashMap::new();
                                    for (bname, fidx, fty) in self.meter.each(&bound) {
                                        by_name.insert(bname.text.as_str(), (*fidx, fty.clone()));
                                    }
                                    let mut field_indices = Vec::new();
                                    let mut ok = by_name.len() == canon.len();
                                    let mut type_mismatched = false;
                                    if ok {
                                        for (cname, cty) in self.meter.each(canon) {
                                            match by_name.get(cname.text.as_str()) {
                                                Some((fidx, fty)) if fty == cty => field_indices.push(*fidx),
                                                Some((_, fty)) => {
                                                    ok = false;
                                                    type_mismatched = true;
                                                    let message = format!(
                                                        "shared `{CASE}` binding `{}` has type `{}` here but `{}` in an earlier case of this arm",
                                                        cname.text,
                                                        self.show(fty),
                                                        self.show(cty),
                                                    );
                                                    self.refuse(file, item_span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                                                    break;
                                                }
                                                None => {
                                                    ok = false;
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    if !ok {
                                        refused = true;
                                        if !type_mismatched {
                                            let message = if canon.is_empty() {
                                                format!(
                                                    "earlier cases in this shared `{CASE}` arm bind nothing, so `{}` cannot introduce bindings",
                                                    name.text,
                                                )
                                            } else {
                                                let expected_names: Vec<&str> = self.meter.each(canon).map(|(n, _)| n.text.as_str()).collect();
                                                self.meter.charge(expected_names.len());
                                                format!(
                                                    "every case in a shared `{CASE}` arm must bind the exact same names ({}) with matching types",
                                                    expected_names.join(", "), // unmetered: charged above
                                                )
                                            };
                                            self.refuse(file, item_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                                        }
                                    } else {
                                        alts.push(out::TaggedVariantAlt { variant: vid, field_indices });
                                    }
                                } else {
                                    let mut canon_vec = Vec::new();
                                    let mut field_indices = Vec::new();
                                    for (bname, fidx, fty) in self.meter.each(bound) {
                                        canon_vec.push((bname, fty));
                                        field_indices.push(fidx);
                                    }
                                    canonical = Some(canon_vec);
                                    alts.push(out::TaggedVariantAlt { variant: vid, field_indices });
                                }
                            }
                            None => refused = true,
                        }
                    }
                    _ => {
                        refused = true;
                        let listed = self.tagged_variant_list(enum_id);
                        let message = format!("a case of a `{MATCH}` on `{enum_name}` must name one of {listed}");
                        self.refuse(file, item_span, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                    }
                }
            }
            patterns.push(out::Pattern::TaggedVariant { of: enum_id, alts });
            arm_bindings.push(canonical.unwrap_or_default());
        }
        for (wspan, is_else) in self.meter.each(wildcard_spans) {
            let missing: Vec<String> = self
                .tagged_enums
                .get(enum_id.0)
                .map(|info| {
                    self.meter
                        .each(info.variants.iter().enumerate())
                        .filter_map(|(vid, v)| (!covered.contains(&vid)).then(|| format!("`{}`", v.syntax.name.text)))
                        .collect()
                })
                .unwrap_or_default();
            self.meter.charge(missing.len());
            let word = if is_else { words::ELSE } else { "_" };
            let message = if missing.is_empty() {
                format!("a `{MATCH}` on `{enum_name}` takes no wildcard `{word}`: every case is already listed explicitly")
            } else {
                format!(
                    "a `{MATCH}` on `{enum_name}` takes no wildcard `{word}`: list missing cases explicitly ({})",
                    missing.join(", "), // unmetered: charged above
                )
            };
            self.refuse(file, wspan, ids::MATCH_ENUM_WILDCARD, message, ids::MATCH_ENUM_WILDCARD.remedy());
        }
        let closed = covered.len() == variant_count;
        self.meter.charge(cases.len());
        let declares = vec![false; cases.len()]; // unmetered: charged above
        Decided {
            subject,
            patterns,
            ty,
            maybe: false,
            by_value: false,
            valid: !refused,
            closed,
            refused,
            none_seen: false,
            else_seen: false,
            option: false,
            some_first: false,
            declares,
            enum_of: None,
            tagged_enum: Some(enum_id),
            arm_bindings,
            open: false,
            covered,
        }
    }

    /// Allocates `Read::Matched` locals for one arm of an expression `match`
    /// on a declared `enum Name`.
    pub(super) fn tagged_matched_locals(
        &mut self,
        decided: &Decided<'a>,
        index: usize,
        value: &'a syn::Expr,
    ) -> Vec<(&'a str, Matched<'a>)> {
        let Some(bindings) = decided.arm_bindings.get(index) else { return Vec::new() };
        let mut out = Vec::new();
        for (name, ty) in self.meter.each(bindings) {
            let id = self.alloc_matched(None, None);
            out.push((
                name.text.as_str(),
                Matched {
                    subject: value,
                    ty: ty.clone(),
                    id,
                    refused: is_poison(&decided.subject.ty),
                    fact: None,
                },
            ));
        }
        out
    }

    /// Type-checks `if case <pattern> = <expr>` across actions, views, and operations.
    pub(super) fn check_if_case_head(&mut self, cx: &mut Cx<'a>, head: &'a syn::IfCaseHead) -> CheckedIfCase<'a> {
        let file = cx.file();
        let subject = self.expr(cx, &head.value, None);
        let fallback_binders = |pat: &'a syn::Pattern| -> Vec<(&'a syn::Name, usize, Ty)> {
            match pat {
                syn::Pattern::Variant { binders, .. } => binders
                    .as_deref()
                    .unwrap_or(&[])
                    .iter() // unmetered: single pattern's binders on error path
                    .enumerate()
                    .filter(|(_, b)| b.text != "_")
                    .map(|(i, b)| (b, i, poison()))
                    .collect(),
                _ => Vec::new(),
            }
        };
        if is_poison(&subject.ty) {
            return CheckedIfCase {
                subject,
                of: out::TaggedEnumId(0),
                variant: 0,
                binders: fallback_binders(&head.pattern),
                refused: true,
            };
        }
        let Ty::TaggedEnum(enum_id) = subject.ty else {
            let shown = self.show(&subject.ty);
            let a = super::article(&shown);
            let message = if matches!(subject.ty, Ty::Optional(_)) {
                format!(
                    "`{} {}` matches a case of a declared `{}`, and this is {a} `{shown}` (use `{}` with `{} {}(v)` and `{} {}` for options)",
                    words::IF,
                    words::CASE,
                    words::ENUM,
                    words::MATCH,
                    words::CASE,
                    words::SOME,
                    words::CASE,
                    words::NONE,
                )
            } else {
                format!(
                    "`{} {}` matches a case of a declared `{}`, and this is {a} `{shown}`",
                    words::IF,
                    words::CASE,
                    words::ENUM,
                )
            };
            self.refuse(file, head.value.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
            return CheckedIfCase {
                subject,
                of: out::TaggedEnumId(0),
                variant: 0,
                binders: fallback_binders(&head.pattern),
                refused: true,
            };
        };
        match &head.pattern {
            syn::Pattern::Variant { qualifier, name, binders } => {
                match self.check_tagged_variant_pattern(
                    cx,
                    enum_id,
                    head.pattern_at,
                    qualifier.as_deref(),
                    name.text.as_str(),
                    name.span,
                    binders.as_deref(),
                    true,
                ) {
                    Some((variant, bound)) => CheckedIfCase {
                        subject,
                        of: enum_id,
                        variant,
                        binders: bound,
                        refused: false,
                    },
                    None => CheckedIfCase {
                        subject,
                        of: enum_id,
                        variant: 0,
                        binders: fallback_binders(&head.pattern),
                        refused: true,
                    },
                }
            }
            syn::Pattern::Name(name) => {
                match self.check_tagged_variant_pattern(cx, enum_id, head.pattern_at, None, name.as_str(), head.pattern_at, None, true) {
                    Some((variant, bound)) => CheckedIfCase {
                        subject,
                        of: enum_id,
                        variant,
                        binders: bound,
                        refused: false,
                    },
                    None => CheckedIfCase {
                        subject,
                        of: enum_id,
                        variant: 0,
                        binders: Vec::new(),
                        refused: true,
                    },
                }
            }
            syn::Pattern::Or(_) => {
                let message = format!(
                    "`{} {}` matches a single case: use `{}` to match multiple cases at once",
                    words::IF,
                    words::CASE,
                    words::MATCH,
                );
                self.refuse(file, head.pattern_at, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                CheckedIfCase {
                    subject,
                    of: enum_id,
                    variant: 0,
                    binders: Vec::new(),
                    refused: true,
                }
            }
            _ => {
                let listed = self.tagged_variant_list(enum_id);
                let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str());
                let message = format!(
                    "`{} {}` on `{enum_name}` expects one of {listed}",
                    words::IF,
                    words::CASE,
                );
                self.refuse(file, head.pattern_at, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
                CheckedIfCase {
                    subject,
                    of: enum_id,
                    variant: 0,
                    binders: Vec::new(),
                    refused: true,
                }
            }
        }
    }

    /// The cases of a `match` that takes an option apart, `case some(v)`
    /// and `case none`, each once and in either order, decided for the
    /// value matched, `subject`, of type `ty` with its option left out.
    /// `case none` is the `none` case of any `match`, and `case some(v)`
    /// its `else`; `v` reads the value there ([`Self::matched_local`]),
    /// and the value matched is read as it is, an option. A case written
    /// any other way on an option is refused for its form
    /// (`match.case_form`), and one written twice (`syntax.twice`).
    #[inline(never)]
    fn option_cases(&mut self, cx: &mut Cx<'a>, subject: Expr, ty: Ty, cases: &[CaseAt<'a>], chooser: &syn::Chooser, place: Place) -> Decided<'a> {
        let maybe = matches!(subject.ty, Ty::Optional(_));
        let file = cx.file();
        let (mut some_seen, mut none_seen, mut refused) = (false, false, false);
        let mut patterns = Vec::new();
        let mut declares = Vec::new();
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            // The name `case some(v)` gives is declared as any local is:
            // no word; and it may hide, for its case, what else has it.
            let declared = match case.pattern {
                syn::Pattern::Some(name) => {
                    self.not_reserved(file, name, super::names::Declares::Value);
                    self.case_name_free(cx, name)
                }
                _ => false,
            };
            declares.push(declared);
            if maybe && self.case_form(cx, chooser, index, case, &subject.ty, place) {
                refused = true;
            }
            let (pattern, seen, written) = match case.pattern {
                syn::Pattern::Some(_) => (out::Pattern::Else, &mut some_seen, format!("{} {}(…)", words::CASE, words::SOME)),
                syn::Pattern::None => {
                    // `none` of what the machine does not compare asks
                    // whether it is given, as for any `match`.
                    let none = if !is_poison(&subject.ty) && self.asked_given(&subject.ty) { out::Pattern::NotGiven } else { out::Pattern::None };
                    (none, &mut none_seen, format!("{} {}", words::CASE, words::NONE))
                }
                _ => {
                    // On an option, refused above for its form.
                    refused = true;
                    patterns.push(out::Pattern::Else);
                    continue;
                }
            };
            if *seen {
                refused = true;
                let message = format!("this `{}` has `{written}` twice", words::MATCH);
                self.refuse(file, case.at, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy());
            }
            *seen = true;
            patterns.push(pattern);
        }
        let some_first = patterns.len() == 2 && matches!(patterns.first(), Some(out::Pattern::Else));
        let by_value = !maybe && !is_poison(&ty);
        Decided {
            subject,
            patterns,
            ty,
            maybe,
            by_value,
            valid: false,
            closed: false,
            refused,
            none_seen,
            else_seen: some_seen,
            option: true,
            some_first,
            declares,
            enum_of: None,
            tagged_enum: None,
            arm_bindings: Vec::new(),
            open: false,
            covered: HashSet::new(),
        }
    }

    /// The local the `index`th case, `pattern`, of a `match` on `value`
    /// declares, as `decided` decided it: its name and what it reads
    /// ([`Matched`]). None for a case that is no `case some(v)`, or whose
    /// name was refused where it is written. An `else` on an option,
    /// refused for its form, declares the name of the value matched.
    pub(super) fn matched_local(&mut self, decided: &Decided<'a>, index: usize, pattern: &'a syn::Pattern, value: &'a syn::Expr) -> Option<(&'a str, Matched<'a>)> {
        let name = match (pattern, &value.kind) {
            (syn::Pattern::Some(name), _) => name.text.as_str(),
            // An `else` on an option, refused for its form ([`Self::cases`]).
            (syn::Pattern::Else, syn::ExprKind::Name(name)) => name.as_str(),
            _ => return None,
        };
        if !decided.declares.get(index).copied().unwrap_or(false) {
            return None;
        }
        let id = self.matched.len();
        self.matched.push(None);
        let fact = match &decided.subject.kind {
            ExprKind::As(inner) if self.is_fact(inner) => match &inner.kind {
                ExprKind::Read(read) => Some(read.clone()),
                _ => None,
            },
            _ => None,
        };
        let matched = Matched { subject: value, ty: decided.ty.clone(), id, refused: is_poison(&decided.subject.ty), fact };
        Some((name, matched))
    }

    /// The cases of a `match` on `ty` as a comparison writes them: on an
    /// enum, a case written as a bare word that is one of its members is
    /// written quoted, `"annual"`, as a value of an enum is anywhere
    /// else. `None` when a bare case word on an enum is none of its
    /// members: no comparison is written from it. Any other `match` is
    /// taken as written. The copy is charged for the bytes it holds.
    fn quoted_cases<'c>(&self, chooser: &'c syn::Chooser, ty: &Ty) -> Option<Cow<'c, syn::Chooser>> {
        let Ty::Enum(enumeration) = ty else {
            return Some(Cow::Borrowed(chooser));
        };
        let bare = |pattern: &str| pattern != words::ELSE && pattern != words::NONE && !pattern.is_empty() && crate::tokens::leading_name(pattern) == pattern;
        if !self.meter.each(chooser.cases.iter()).any(|case| bare(&case.pattern)) {
            return Some(Cow::Borrowed(chooser));
        }
        if !self.meter.charge(chooser.written_bytes()) {
            return None;
        }
        let mut quoted = chooser.clone();
        for case in self.meter.each(quoted.cases.iter_mut()) {
            if bare(&case.pattern) {
                self.member_of(*enumeration, &case.pattern)?;
                case.pattern = words::quoted(&case.pattern)?;
            }
        }
        Some(Cow::Owned(quoted))
    }

    /// Whether a case written `pattern`, not `none` or `else`, names a
    /// value of `ty`, the type matched with its `?` left out: a value of
    /// its enum, `true` or `false` for a boolean, quoted text for text, a
    /// number for a number. The values of an enum and of a boolean named
    /// are kept, for whether the cases cover every value.
    fn case_fits(&mut self, ty: &Ty, pattern: &syn::Pattern, seen: &mut HashSet<usize>, true_seen: &mut bool, false_seen: &mut bool) -> bool {
        match (pattern, ty) {
            // A member, written quoted as it is anywhere else, or bare, which
            // the fix built from the cases quotes.
            (syn::Pattern::Name(text) | syn::Pattern::Text(text), Ty::Enum(enumeration)) => match self.member_of(*enumeration, text) {
                Some(index) => {
                    seen.insert(index);
                    true
                }
                None => false,
            },
            (syn::Pattern::Name(name), Ty::Boolean) if name == words::TRUE || name == words::FALSE => {
                if name == words::TRUE { *true_seen = true } else { *false_seen = true }
                true
            }
            (syn::Pattern::Text(_), Ty::Text) | (syn::Pattern::Number(_), Ty::Number) => true,
            _ => false,
        }
    }

    /// Refuses the `index`th case of a `match` on an option, of type `ty`,
    /// when it is written any way but `case some(v)` or `case none`, with
    /// `=>` and what it gives on its line, or nothing after it and its
    /// lines beneath it, or nothing at all (`match.case_form`); whether it
    /// did. So `=>` with nothing after it on its line is refused too. The
    /// edit writes the case's start again, `case none =>` or `case
    /// some(v)`, keeping what follows: `else` becomes `case some(v)`, `v`
    /// [`Self::case_name_in`]'s for the value matched, kept apart from the
    /// name the case's lines set; with no such name, no edit. A case that
    /// names a value of the type gets no edit: its fix says to compare the
    /// value inside `case some(v)`. `place` says whether the cases give
    /// values.
    fn case_form(&mut self, cx: &Cx<'a>, chooser: &syn::Chooser, index: usize, case: &CaseAt<'a>, ty: &Ty, place: Place) -> bool {
        use words::{CASE, LAMBDA, MATCH, NONE, SOME};
        let file = cx.file();
        let Some(written) = chooser.cases.get(index) else { return false };
        let one_line = written.value.is_some() || matches!(written.lines, Some(syn::CaseLines::One(_))) || place == Place::Value;
        let joined = match written.mark {
            syn::CaseMark::Lambda => one_line,
            syn::CaseMark::None => !one_line,
            syn::CaseMark::Arrow | syn::CaseMark::Colon => false,
        };
        // The name an `else`'s edit gives the value inside: none where no
        // name is free, and then no edit.
        let mut named = true;
        let pattern = match case.pattern {
            syn::Pattern::None => Some(NONE.to_string()),
            syn::Pattern::Some(_) => Some(written.pattern.clone()),
            syn::Pattern::Else => {
                let avoid = case.sets_name(&chooser.subject).then_some(chooser.subject.as_str());
                let name = self.case_name_in(cx, &chooser.subject, avoid);
                named = name.is_some();
                Some(format!("{SOME}({})", name.unwrap_or_else(|| "v".to_string())))
            }
            _ => None,
        };
        if written.word && joined && matches!(case.pattern, syn::Pattern::None | syn::Pattern::Some(_)) {
            return false;
        }
        let shown = self.show(ty);
        let a = super::article(&shown);
        // A case that names a value has no edit: the value is compared
        // inside `case some(v)`.
        let (at, message, fix, write) = match pattern {
            None => {
                let named = if written.pattern.is_empty() { "a value".to_string() } else { format!("`{}`", written.pattern) };
                let message = format!("a `{MATCH}` on {a} `{shown}` has two cases, `{CASE} {SOME}(v)` and `{CASE} {NONE}`, and this one names {named}");
                let fix = format!("Write `{CASE} {SOME}(v)` in place of this case, and compare `v` with {named} inside it.");
                (case.at, message, fix, None)
            }
            Some(pattern) => {
                let now = if one_line { format!("{CASE} {pattern} {LAMBDA}") } else { format!("{CASE} {pattern}") };
                let head = self.written_at(file, written.head).filter(|text| !text.contains('\n'));
                let (at, was) = match head {
                    Some(was) => (written.head, was.to_string()),
                    None => (case.at, written.pattern.clone()),
                };
                let message = format!("a case of a `{MATCH}` on {a} `{shown}` is written `{CASE} {SOME}(v)` or `{CASE} {NONE}`, and this one is written `{was}`");
                let fix = format!("Write `{now}` in place of `{was}`.");
                let write = (head.is_some() && named).then(|| ids::Edit { at, text: now });
                (at, message, fix, write)
            }
        };
        let fix = case_form_remedy(fix);
        self.raise(Raised { write, ..Raised::new(file, at, ids::MATCH_CASE_FORM, message, fix) });
        true
    }

    /// Refuses a `match` on a value that is never `none` (`match.subject`),
    /// once its cases are checked: a `match` chooses by whether a value is
    /// there. Its fix writes the choice by comparison in its place, built
    /// from its own cases ([`Self::subject_fix`]). The edit that writes the
    /// whole `match` so is given only when it is written simply
    /// ([`offers_whole_edit`]), every case names a value of the type
    /// matched, an `else` only last (`valid`), the cases cover every value
    /// (`closed`), and what they give, run or show was refused nothing
    /// (`fits`), so the choice it writes compiles. On an enum, a case
    /// written as a bare member is compared quoted, `plan == "annual"`
    /// ([`Self::quoted_cases`]); no choice is written, as the edit or in
    /// the fix, from a bare case word that is none of its members, nor one
    /// whose size ([`syn::Chooser::chain_bytes`]) passes what a source file
    /// holds or the work left; that size is charged, once for writing it
    /// and once for reading it, before one is built. A choice by `?` and
    /// `:` is written only when the reader reads it as a value
    /// ([`syn::Chooser::value_chain`]), and the `if` lines of a view only
    /// when they are no more sides than a view's `if` shows
    /// ([`MAX_ARMS`]). Every edit listed is then read in place in its file
    /// by the reader before it is offered ([`crate::read::Judge`]), so
    /// `else if` lines past [`crate::limits::MAX_ELSE_IFS`] are not.
    pub(super) fn by_value(&mut self, file: usize, chooser: &syn::Chooser, decided: &Decided<'a>, place: Place, fits: bool) {
        use words::MATCH;
        let shown = self.show(&decided.ty);
        let subject = if chooser.subject.is_empty() { "the value matched".to_string() } else { format!("`{}`", chooser.subject) };
        let message = if decided.option {
            format!("a `{MATCH}` with `{} {}(v)` takes an `option<T>`, and {subject} is {} `{shown}`", words::CASE, words::SOME, super::article(&shown))
        } else {
            format!("a `{MATCH}` takes an `option<T>`, closed `enum<…>`, `string` or `number`, and {subject} is {} `{shown}`", super::article(&shown))
        };
        // Cases that take an option apart give no comparison to write.
        if decided.option {
            self.refuse(file, decided.subject.span, ids::MATCH_SUBJECT, message, ids::MATCH_SUBJECT.remedy());
            return;
        }
        // The cases as a comparison writes them; none is written from a
        // bare case word that names no member.
        let quoted = self.quoted_cases(chooser, &decided.ty);
        let unnamed = quoted.is_none();
        let chooser = quoted.as_deref().unwrap_or(chooser);
        let bytes = chooser.chain_bytes();
        let work = bytes.saturating_mul(2);
        // Whether anything is built from every case: the choice the fix of
        // a value writes, or the edit. Only then is its size charged, as a
        // case's lines hold every `match` beneath it, and each of those
        // charging for them again would charge the same text once for
        // each `match` it is beneath.
        let edits = decided.valid && decided.closed && fits && offers_whole_edit(chooser, &decided.ty);
        let builds = matches!(place, Place::Value | Place::Shown) || edits;
        let room = !unnamed && builds && bytes <= crate::limits::MAX_SOURCE_BYTES && self.meter.room(work) && self.meter.charge(work);
        let fix = if unnamed { ids::MATCH_SUBJECT.remedy() } else { self.subject_fix(chooser, &decided.ty, place, decided.closed, room) };
        let sides = usize::try_from(MAX_ARMS).unwrap_or(usize::MAX);
        // The text of the file, which the cases' lines are written from.
        let source = self.files.get(file).map_or("", |info| info.text);
        let write = match place {
            _ if !(edits && room) => None,
            Place::Value => chooser.value_edit(),
            Place::View if chooser.cases.len() > sides => None,
            Place::Lines if chooser.cases.len() > crate::limits::MAX_ELSE_IFS.saturating_add(2) => None,
            Place::Lines | Place::View => chooser.chain_edit(source, true),
            Place::Shown => None,
        };
        self.raise(Raised { write, ..Raised::new(file, decided.subject.span, ids::MATCH_SUBJECT, message, fix) });
    }

    /// The fix of a `match` on a value that is never `none`, of type `ty`,
    /// written at `place`, built from its own cases: the choice by `?` and
    /// `:` that gives each case's value, or the `if` and `else if` lines
    /// that take each case's place, and for a boolean `if` the value and
    /// `else`. The whole choice by `?` and `:` is written only when the
    /// work of writing it was charged (`room`) and it is on one line;
    /// otherwise the fix names the first comparison alone. The general
    /// remedy for a type whose values no case names, or cases this cannot
    /// be built from.
    fn subject_fix(&self, chooser: &syn::Chooser, ty: &Ty, place: Place, closed: bool, room: bool) -> Remedy {
        use words::{ELSE, IF, MATCH, NONE, NOT};
        let by = Written::MatchSubject;
        let general = ids::MATCH_SUBJECT.remedy();
        let boolean = matches!(ty, Ty::Boolean);
        if !(boolean || matches!(ty, Ty::Enum(_) | Ty::Text | Ty::Number)) || chooser.subject.is_empty() {
            return general;
        }
        let subject = &chooser.subject;
        let plain = |case: &&syn::CaseWritten| case.pattern != ELSE && case.pattern != NONE;
        match place {
            Place::Value | Place::Shown => {
                let choice = match room {
                    false => None,
                    true if boolean => chooser.boolean_choice(),
                    true => chooser.value_chain(),
                };
                // The value shown is written in brackets, read so too.
                let choice = choice.filter(|choice| !choice.contains('\n') && (place != Place::Shown || crate::read::reads_as_value(&format!("({choice})"))));
                match (choice, place) {
                    (Some(choice), Place::Shown) => Remedy::written(by, format!("Choose with `?` and `:`: `({choice})`.")),
                    (Some(choice), _) => Remedy::written(by, format!("Choose with `?` and `:`: `{choice}`.")),
                    (None, _) if boolean => Remedy::written(
                        by,
                        format!("Choose with `?` and `:`: what follows `?` is given when `{subject}` is true, and what follows `:` when it is false."),
                    ),
                    (None, _) => match chooser.cases.iter().find(plain) { // unmetered: the cases of one `match`, charged as they were decided
                        Some(case) => Remedy::written(
                            by,
                            format!("Choose with `?` and `:`: `{}` gives the value after `?` when it holds, and what follows `:` otherwise.", chooser.compare(&case.pattern)),
                        ),
                        None => general,
                    },
                }
            }
            Place::Lines | Place::View if boolean => match chooser.sides() {
                (Some(yes), Some(no)) => Remedy::written(
                    by,
                    format!("Write `{IF} {subject}` in place of `{MATCH} {subject}` with the `{}` case's lines beneath it, and `{ELSE}` with the `{}` case's.", yes.pattern, no.pattern),
                ),
                (Some(yes), None) => Remedy::written(by, format!("Write `{IF} {subject}` in place of `{MATCH} {subject}`, with the `{}` case's lines beneath it.", yes.pattern)),
                (None, Some(no)) => Remedy::written(
                    by,
                    format!("Write `{IF} {NOT} {}` in place of `{MATCH} {subject}`, with the `{}` case's lines beneath it.", chooser.negated(), no.pattern),
                ),
                (None, None) => general,
            },
            Place::Lines | Place::View => {
                let cases = &chooser.cases;
                let Some(first) = cases.first().filter(plain) else { return general };
                let lead = format!("Write `{IF} {}` in place of `{MATCH} {subject}`", chooser.compare(&first.pattern));
                let Some(second) = cases.get(1) else {
                    return Remedy::written(by, format!("{lead} and its case, with the case's lines beneath it."));
                };
                let next = if second.pattern == ELSE || (closed && cases.len() == 2) {
                    format!("`{ELSE}`")
                } else if second.pattern == NONE {
                    return general;
                } else {
                    format!("`{ELSE} {IF} {}`", chooser.compare(&second.pattern))
                };
                let text = match cases.len() {
                    2 => format!("{lead}, and {next} in place of the next case, each with its lines beneath it."),
                    _ if second.pattern == ELSE => return general,
                    3 if closed => format!("{lead}, {next} in place of the next case, and `{ELSE}` in place of the last, each with its lines beneath it."),
                    _ if closed => format!(
                        "{lead}, {next} in place of the next case, an `{ELSE} {IF}` for each case after it but the last, and `{ELSE}` in place of the last, each with its lines beneath it."
                    ),
                    _ => format!("{lead}, {next} in place of the next case, and an `{ELSE} {IF}` for each case after it, each with its lines beneath it."),
                };
                Remedy::written(by, text)
            }
        }
    }

    /// Refuses a `match` on an `option<T>` or closed `enum<…>` whose cases
    /// do not cover every value (`match.not_exhaustive`).
    pub(super) fn exhaustive(&mut self, cx: &Cx<'a>, span: Span, decided: &Decided<'a>) {
        if decided.refused {
            return;
        }
        if let Some(enum_id) = decided.tagged_enum {
            let missing: Vec<String> = self
                .tagged_enums
                .get(enum_id.0)
                .map(|info| {
                    self.meter
                        .each(info.variants.iter().enumerate())
                        .filter_map(|(vid, v)| (!decided.covered.contains(&vid)).then(|| format!("`{}`", v.syntax.name.text)))
                        .collect()
                })
                .unwrap_or_default();
            if missing.is_empty() {
                return;
            }
            self.meter.charge(missing.len());
            let missing_list = missing.join(", "); // unmetered: charged above
            let message = format!("this `{}` does not cover {missing_list}", words::MATCH);
            self.refuse(cx.file(), span, ids::MATCH_NOT_EXHAUSTIVE, message, ids::MATCH_NOT_EXHAUSTIVE.remedy());
            return;
        }
        if let Some(enumeration) = decided.enum_of {
            let missing: Vec<String> = self
                .meter
                .each(self.written_members(enumeration))
                .filter_map(|member| {
                    let pos = self.member_of(enumeration, member)?;
                    (!decided.covered.contains(&pos)).then(|| words::quoted(member).unwrap_or_else(|| member.clone()))
                })
                .collect();
            if missing.is_empty() {
                return;
            }
            self.meter.charge(missing.len());
            let missing_list = missing.join(", "); // unmetered: charged above
            let message = format!("this `{}` does not cover {missing_list}", words::MATCH);
            self.refuse(cx.file(), span, ids::MATCH_NOT_EXHAUSTIVE, message, ids::MATCH_NOT_EXHAUSTIVE.remedy());
            return;
        }
        if decided.open {
            if !decided.closed {
                let shown = self.show(&decided.ty);
                let message = format!("this `{}` on `{shown}` needs a trailing `{} _` case to cover all other values", words::MATCH, words::CASE);
                let fix = Remedy::of_form(format!("Add a trailing `{} _` case as the final arm of this `{}`.", words::CASE, words::MATCH));
                self.refuse(cx.file(), span, ids::MATCH_NOT_EXHAUSTIVE, message, fix);
            }
            return;
        }
        if !decided.maybe || (decided.else_seen && decided.none_seen) {
            return;
        }
        let missing = if decided.else_seen { format!("{} {}", words::CASE, words::NONE) } else { format!("{} {}(…)", words::CASE, words::SOME) };
        let message = format!("this `{}` has no `{missing}`", words::MATCH);
        self.refuse(cx.file(), span, ids::MATCH_NOT_EXHAUSTIVE, message, ids::MATCH_NOT_EXHAUSTIVE.remedy());
    }
}

/// Single construction site for the `CaseForm` place tag so every tag stays
/// unique per place.
fn case_form_remedy(text: String) -> Remedy {
    Remedy::written(Written::CaseForm, text)
}

/// Whether `expr` needs no parentheses when lifted into any expression
/// context (postfix receiver, `??` replacement, `match` subject): a
/// literal, name, template, list, field read, index read, or call.
fn is_atomic(expr: &syn::Expr) -> bool {
    !matches!(
        expr.kind,
        syn::ExprKind::Binary { .. }
            | syn::ExprKind::If { .. }
            | syn::ExprKind::Not(_)
            | syn::ExprKind::Negative(_)
            | syn::ExprKind::Lambda { .. }
            | syn::ExprKind::Match { .. }
    )
}

/// One case of a `match` as [`Checker::cases`] takes it: where a refusal
/// of its pattern is written, the pattern, and its lines or value, so an
/// `else` whose body writes, sends into, refreshes, or queries the status
/// of the matched member by name does not shadow it ([`CaseAt::sets_name`]).
pub(super) struct CaseAt<'a> {
    pub at: Span,
    pub pattern: &'a syn::Pattern,
    pub sets: Option<&'a [syn::Step]>,
    pub asks: Option<&'a syn::Expr>,
}

impl CaseAt<'_> {
    /// Whether the case's lines or value resolve `name` as a member (state
    /// assignment, `send` target, `refresh` target, or `pending`/`failed`/
    /// `failure`/`current` argument).
    pub(super) fn sets_name(&self, name: &str) -> bool {
        self.sets.is_some_and(|steps| steps_set(steps, name)) || self.asks.is_some_and(|expr| expr_asks(expr, name))
    }
}

/// Whether `steps`, or the lines beneath any of them, assign, send into,
/// refresh, or query the status of `name`.
pub(super) fn steps_set(steps: &[syn::Step], name: &str) -> bool {
    steps.iter().any(|step| match step { // unmetered: the lines of one case, each charged as it is checked
        syn::Step::Assign { name: set, value, .. } => set.text == name || expr_asks(value, name),
        syn::Step::Send { mutation, call, .. } => mutation.text == name || expr_asks(call, name),
        syn::Step::Refresh { read, .. } => read.text == name,
        syn::Step::Fire { .. } => false,
        syn::Step::Haptic { preset, intensity, .. } => {
            expr_asks(preset, name) || intensity.as_ref().is_some_and(|expr| expr_asks(expr, name))
        }
        syn::Step::Let { value, .. } => expr_asks(value, name),
        syn::Step::Call { call, .. } => expr_asks(call, name),
        syn::Step::If { condition, then, otherwise, .. } => {
            expr_asks(condition, name) || steps_set(then, name) || otherwise.as_ref().is_some_and(|otherwise| steps_set(&otherwise.steps, name))
        }
        syn::Step::IfCase { head, then, otherwise, .. } => {
            expr_asks(&head.value, name) || steps_set(then, name) || otherwise.as_ref().is_some_and(|otherwise| steps_set(&otherwise.steps, name))
        }
        syn::Step::Match { value, cases, .. } => expr_asks(value, name) || cases.iter().any(|case| steps_set(&case.steps, name)), // unmetered: as above
    })
}

/// Whether `expr` calls `pending`, `failed`, `failure` or `current` with
/// `name`, which resolves `name` as a root mutation or resource rather
/// than a value local.
fn expr_asks(expr: &syn::Expr, name: &str) -> bool {
    match &expr.kind {
        syn::ExprKind::Call { name: callee, arguments } => {
            if asked_word(&callee.text)
                && matches!(arguments.as_slice(), [syn::Argument { name: None, value, .. }] if matches!(&value.kind, syn::ExprKind::Name(arg) if arg == name))
            {
                return true;
            }
            arguments.iter().any(|arg| expr_asks(&arg.value, name)) // unmetered: the case's expressions, charged as checked
        }
        syn::ExprKind::Field { of, .. } | syn::ExprKind::Is { value: of, .. } | syn::ExprKind::Not(of) | syn::ExprKind::Negative(of) => expr_asks(of, name),
        syn::ExprKind::QualifiedCall { target, arguments, .. } => {
            expr_asks(target, name) || arguments.iter().any(|arg| expr_asks(&arg.value, name)) // unmetered: the case's expressions, charged as checked
        }
        syn::ExprKind::Index { of, index, .. } => expr_asks(of, name) || expr_asks(index, name),
        syn::ExprKind::Binary { left, right, .. } => expr_asks(left, name) || expr_asks(right, name),
        syn::ExprKind::If { condition, then, otherwise } => expr_asks(condition, name) || expr_asks(then, name) || expr_asks(otherwise, name),
        syn::ExprKind::List(items) => items.iter().any(|item| expr_asks(item, name)), // unmetered: as above
        syn::ExprKind::Template(parts) => parts.iter().any(|part| matches!(part, syn::TemplatePart::Value(v) if expr_asks(v, name))), // unmetered: as above
        syn::ExprKind::Match { value, cases, .. } => expr_asks(value, name) || cases.iter().any(|case| expr_asks(&case.value, name)), // unmetered: as above
        syn::ExprKind::Lambda { value, .. } => expr_asks(value, name),
        _ => false,
    }
}

/// Where a `match` is written, which says how the fix of one on a value
/// that is never `none` is written ([`Checker::by_value`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// Inside a value: its cases give values.
    Value,
    /// A line of an action or a test: its cases hold lines.
    Lines,
    /// A line of a view: its cases each show an element.
    View,
    /// A line of a view whose cases give values, where the view takes an
    /// element.
    Shown,
}

/// A `match`'s value and cases as [`Checker::cases`] decides them: the
/// value matched, typed; and each case's pattern, in order. And what
/// [`Checker::exhaustive`] and [`Checker::by_value`] ask of them.
pub(super) struct Decided<'a> {
    pub subject: Expr,
    pub patterns: Vec<out::Pattern>,
    /// The type matched, its `?` left out.
    ty: Ty,
    /// Whether the value matched may be `none`.
    maybe: bool,
    /// Whether the value matched is never `none`, and not refused: the
    /// `match` is refused as a whole ([`Checker::by_value`]).
    pub by_value: bool,
    /// Whether every case names a value of the type matched, and an
    /// `else` is only last.
    valid: bool,
    /// Whether the cases cover every value: the last is `else`, or they
    /// name every value of an enum, or `true` and `false`.
    closed: bool,
    /// Whether a case was refused for naming a value of an `option<T>`, or, in a
    /// `match` that takes an option apart, for its pattern or for being
    /// written twice.
    refused: bool,
    none_seen: bool,
    /// Whether an `else` is written, or a `case some(v)`.
    else_seen: bool,
    /// Whether the cases take an option apart: one is `case some(v)`
    /// ([`Checker::option_cases`]).
    pub option: bool,
    /// Whether those two cases are written `case some(v)` first: each
    /// caller puts the `none` case first, where the `match` written with
    /// `none` and `else` has it.
    pub some_first: bool,
    /// For each case, whether it declares a local (`case some(v)` or `else`
    /// on an option).
    declares: Vec<bool>,
    /// When matching a closed `enum<…>`, its id.
    enum_of: Option<out::EnumId>,
    /// When matching a declared `enum Name`, its id.
    pub tagged_enum: Option<out::TaggedEnumId>,
    /// For each arm of a declared `enum Name` match, the canonical non-discard
    /// binders `(name, ty)` in arm order matching `TaggedVariantAlt::field_indices`.
    pub arm_bindings: Vec<Vec<(&'a syn::Name, Ty)>>,
    /// Whether matching an open `string` or `number` subject.
    open: bool,
    /// Covered enum member or variant indices.
    covered: HashSet<usize>,
}

/// Checked head of an `if case <pattern> = <expr>` branch.
pub(super) struct CheckedIfCase<'a> {
    pub subject: Expr,
    pub of: out::TaggedEnumId,
    pub variant: usize,
    /// Non-discard binders `(name, field_index, field_ty)` in pattern order.
    pub binders: Vec<(&'a syn::Name, usize, Ty)>,
    pub refused: bool,
}

/// What a source is for, after "`product` is a `source`": the one saying
/// of it, where it is read, called, or spelled near a word nothing is
/// named.
fn source_asked() -> String {
    format!(". A `{}` of the root asks a source and holds its answer", words::RESOURCE)
}

/// The one rule for every edit that writes a whole `match` on a value
/// that is never `none`, of type `ty`, again as a choice by comparison: a
/// choice by value, of lines, of a view or of the stack's pages. It is
/// offered only when the `match` is written simply
/// ([`syn::Chooser::simple`]): its line is one line, the value matched is
/// a name or fields of one read with `.`, every case is one line (`plan
/// -> 10`, or `plan` with one line or element beneath it holding no `if`,
/// `match` or `for`), and no comment stands among its cases; and the value
/// matched is not a boolean. Each comparison it writes then narrows
/// nothing, so what a case gives, runs or shows is checked beneath it as
/// it was. Any other `match` keeps its refusal and its fix, with no edit:
/// an edit is a convenience, the fix is what teaches, and a wrong edit is
/// worse than none.
pub(super) fn offers_whole_edit(chooser: &syn::Chooser, ty: &Ty) -> bool {
    chooser.simple() && !matches!(ty, Ty::Boolean)
}

/// Whether a function's body reads a declaration at the top of a file of
/// `class`: a shape or a function.
pub(super) fn function_reads(class: Class) -> bool {
    matches!(class, Class::Shape | Class::TaggedEnum | Class::TypeAlias | Class::Function)
}

/// What a sum or a product of two values gives.
fn arithmetic(operator: Operator, left: &Ty, right: &Ty) -> Option<Ty> {
    let (left, right) = (Base::of(left)?, Base::of(right)?);
    ARITHMETIC.iter().find(|row| row.operator == operator && row.left == left && row.right == right).map(|row| row.result.ty()) // unmetered: a fixed table
}

/// A type arithmetic and ordering take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Number,
    Duration,
    Moment,
}

impl Base {
    fn of(ty: &Ty) -> Option<Self> {
        match ty {
            Ty::Number => Some(Self::Number),
            Ty::Duration => Some(Self::Duration),
            Ty::Moment => Some(Self::Moment),
            _ => None,
        }
    }

    const fn ty(self) -> Ty {
        match self {
            Self::Number => Ty::Number,
            Self::Duration => Ty::Duration,
            Self::Moment => Ty::Moment,
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Self::Number => words::NUMBER,
            Self::Duration => words::DURATION,
            Self::Moment => words::MOMENT,
        }
    }
}

/// One pair an operator of arithmetic takes, and what it gives.
struct Worked {
    operator: Operator,
    left: Base,
    right: Base,
    result: Base,
    /// Whether the plan has an instruction for it: a duration multiplied
    /// or divided by a number is typed, and refused when the plan is
    /// written (`plan.no_instruction`), so a remedy never offers it.
    planned: bool,
}

/// What each operator of arithmetic takes: the one table the checker
/// accepts by and a refusal's remedy offers from.
const ARITHMETIC: &[Worked] = &[
    Worked { operator: Operator::Add, left: Base::Number, right: Base::Number, result: Base::Number, planned: true },
    Worked { operator: Operator::Add, left: Base::Duration, right: Base::Duration, result: Base::Duration, planned: true },
    Worked { operator: Operator::Add, left: Base::Moment, right: Base::Duration, result: Base::Moment, planned: true },
    Worked { operator: Operator::Subtract, left: Base::Number, right: Base::Number, result: Base::Number, planned: true },
    Worked { operator: Operator::Subtract, left: Base::Duration, right: Base::Duration, result: Base::Duration, planned: true },
    Worked { operator: Operator::Subtract, left: Base::Moment, right: Base::Duration, result: Base::Moment, planned: true },
    Worked { operator: Operator::Subtract, left: Base::Moment, right: Base::Moment, result: Base::Duration, planned: true },
    Worked { operator: Operator::Multiply, left: Base::Number, right: Base::Number, result: Base::Number, planned: true },
    Worked { operator: Operator::Multiply, left: Base::Duration, right: Base::Number, result: Base::Duration, planned: false },
    Worked { operator: Operator::Divide, left: Base::Number, right: Base::Number, result: Base::Number, planned: true },
    Worked { operator: Operator::Divide, left: Base::Duration, right: Base::Number, result: Base::Duration, planned: false },
    Worked { operator: Operator::Remainder, left: Base::Number, right: Base::Number, result: Base::Number, planned: true },
];

/// What an ordering takes: two values of one of these types.
const ORDERED: &[(Base, Base)] = &[(Base::Number, Base::Number), (Base::Duration, Base::Duration), (Base::Moment, Base::Moment)];

/// The pairs of `taken` a refusal of `left` and `right` offers: those that
/// keep the left as written, then those that keep the right; when none
/// keeps either, every pair taken. At most [`crate::limits::MAX_LISTED`].
fn kept(taken: &[(Base, Base)], left: &Ty, right: &Ty) -> Vec<(Base, Base)> {
    let (left, right) = (Base::of(left), Base::of(right));
    let mut out: Vec<(Base, Base)> = taken.iter().copied().filter(|(l, _)| Some(*l) == left).collect(); // unmetered: at most four pairs
    out.extend(taken.iter().copied().filter(|(l, r)| Some(*r) == right && Some(*l) != left)); // unmetered: at most four pairs
    if out.is_empty() {
        out = taken.to_vec(); // unmetered: at most four pairs
    }
    out.truncate(crate::limits::MAX_LISTED);
    out
}

/// The first of a call's arguments, when it is a name written alone: what
/// a fix from the table of forms from other languages may name.
pub(super) fn first_name(arguments: &[syn::Argument]) -> Option<&str> {
    match arguments.first().map(|argument| &argument.value.kind) {
        Some(syn::ExprKind::Name(name)) => Some(name.as_str()),
        _ => None,
    }
}

/// The name an edit gives the value inside `case some(…)` for a value
/// matched written `subject`: its last name when it is a name or a field
/// of one, `plan` for `who.plan`; else `value`.
pub(super) fn case_name(subject: &str) -> String {
    let last = subject.rsplit(words::DOT).next().unwrap_or_default();
    let path = !subject.is_empty() && subject.split(words::DOT).all(|part| !part.is_empty() && crate::tokens::leading_name(part) == part); // unmetered: one value's text, written once
    if path { last.to_string() } else { "value".to_string() }
}

/// The path a read is written as, `plan` or `product.offer_price`, when it
/// is one that a condition can say is not `none`.
pub(super) fn path_key(expr: &syn::Expr) -> Option<String> {
    match &expr.kind {
        syn::ExprKind::Name(name) => Some(name.clone()),
        syn::ExprKind::Field { of, name, .. } => {
            let mut key = path_key(of)?;
            key.push_str(words::DOT);
            key.push_str(&name.text);
            Some(key)
        }
        _ => None,
    }
}

/// Whether `name` is one of the calls that ask about a mutation:
/// `pending`, `failed`, `failure`. Each is the language's only where it is
/// called and nothing called so is in reach.
/// A word that waits for an ask, written of `name` at `at`, a read of
/// `nuxie/person`'s `count` (`count.not_asked`): a count always has a
/// number. The one place this is said, for a value and for a test's
/// `expect`.
pub(super) fn count_waiting_said(at: Span, name: &str) -> Said {
    let message = format!("`{name}` is a count, and a count always has a number, 0 before her device hears one");
    Said { at, kind: ids::COUNT_NOT_ASKED, message, fix: Remedy::written(Written::CountWaiting, format!("Read `{name}` itself.")) }
}

/// The one refusal of a source handed more than it takes, with the read to
/// write as its fix ([`Checker::source_handed_more`]).
fn handed_more_said(at: Span, message: String, fix: String) -> Said {
    Said { at, kind: ids::CALL_ARGUMENTS, message, fix: Remedy::written(Written::SourceHandedMore, fix) }
}

pub(super) fn asked_word(name: &str) -> bool {
    name == words::PENDING || name == words::FAILED || name == words::FAILURE || name == words::CURRENT
}

/// The paths a condition holds checked by their rules when it is true:
/// `valid(E)` itself, or one side of an `and`, for `E` a name or a path
/// ([`path_key`]). An `or`, a `not` and anything else check nothing, so
/// the `else` of `if not valid(E)` holds nothing checked. `checked` is the
/// same condition as the checker read it: only a `valid` that is the
/// rules' own ([`Call::Valid`]) checks a path, so a function an author
/// named `valid` checks none. A part of the condition that was refused
/// checks what it is written to check: the refusal says what is wrong with
/// it, and a `submit` beneath it follows from that one mistake.
pub(super) fn checks(condition: &syn::Expr, checked: &Expr, out: &mut Vec<String>) {
    if is_poison(&checked.ty) {
        return checks_written(condition, out);
    }
    match (&condition.kind, &checked.kind) {
        (syn::ExprKind::Binary { operator: Operator::And, left, right }, ExprKind::Binary { operator: Operator::And, left: checked_left, right: checked_right }) => {
            checks(left, checked_left, out);
            checks(right, checked_right, out);
        }
        (syn::ExprKind::Call { name, arguments }, ExprKind::Call(Call::Valid { .. })) if name.text == words::VALID => {
            if let [only] = arguments.as_slice() {
                if only.name.is_none() {
                    out.extend(path_key(&only.value)); // unmetered: one path
                }
            }
        }
        _ => {}
    }
}

/// [`checks`] of a condition that was refused, by how it is written alone.
fn checks_written(condition: &syn::Expr, out: &mut Vec<String>) {
    match &condition.kind {
        syn::ExprKind::Binary { operator: Operator::And, left, right } => {
            checks_written(left, out);
            checks_written(right, out);
        }
        syn::ExprKind::Call { name, arguments } if name.text == words::VALID => {
            if let [only] = arguments.as_slice() {
                if only.name.is_none() {
                    out.extend(path_key(&only.value)); // unmetered: one path
                }
            }
        }
        _ => {}
    }
}

/// Whether a value of an expression's kind may be an entry of the stack or
/// a router, or hold one: what [`Checker::used`] lets through when the
/// type says it holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// It may give one: the program's own values, and what is made of them.
    May,
    /// It never gives one: a host's value, a literal, what is worked out.
    Never,
}

/// The value matched, read in a `case some(v)`, as its value: a read that
/// may be `none` is taken as known not to be, as a read of a path the case
/// narrows is.
pub(super) fn known_some(read: Expr) -> Expr {
    match &read.ty {
        Ty::Optional(value) => Expr { span: read.span, ty: value.as_ref().clone(), kind: ExprKind::Unwrap(Box::new(read)) },
        _ => read,
    }
}

/// Enters a case of a `match` that gives a value: pushes option or tagged-enum
/// binders and returns how many were pushed so [`leave_arm_binds`] pops them.
fn enter_arm_binds<'a>(
    cx: &mut Cx<'a>,
    opt: Option<&(&'a str, Matched<'a>)>,
    tags: &[(&'a str, Matched<'a>)],
) -> usize {
    let mut pushed = 0usize;
    if let Some(&(name, ref matched)) = opt {
        cx.declare_matched(name, matched.clone());
        pushed = pushed.saturating_add(1);
    }
    for (name, matched) in tags { // unmetered: binders of one case, charged as decided
        cx.declare_matched(name, matched.clone());
        pushed = pushed.saturating_add(1);
    }
    pushed
}

/// Leaves the case [`enter_arm_binds`] entered.
fn leave_arm_binds(cx: &mut Cx<'_>, count: usize) {
    for _ in 0..count { // unmetered: binders of one case, charged as decided
        cx.leave_matched();
    }
}

/// `typed`, written `written`, with the option `some(v)` makes of its value
/// left out: the value alone, and `v` as written, when `written` is a call
/// of `some` that gave one ([`Checker::option_call`]).
fn unsome<'e>(written: &'e syn::Expr, typed: Expr) -> (&'e syn::Expr, Expr) {
    let syn::ExprKind::Call { name, arguments } = &written.kind else { return (written, typed) };
    match (typed.kind, arguments.as_slice()) {
        (ExprKind::As(inner), [syn::Argument { name: None, value, .. }]) if name.text == words::SOME => (value, *inner),
        (kind, _) => (written, Expr { kind, ..typed }),
    }
}

/// `got`, which fits `want`, turned to `want` where it fits only as a
/// value handed on does ([`Checker::fits_value`]): an enum's value where
/// text is wanted, or where a wider enum is. The emitter writes the
/// conversion ([`ExprKind::As`]).
pub(super) fn turned(want: &Ty, got: Expr) -> Expr {
    if is_poison(&got.ty) || is_poison(want) {
        return got;
    }
    if matches!(want, Ty::Optional(_)) && !matches!(got.ty, Ty::Optional(_)) {
        return Expr { span: got.span, ty: want.clone(), kind: ExprKind::As(Box::new(got)) };
    }
    if matches!(fits(want, &got.ty), Fit::Yes) || !turns(want, &got.ty) {
        return got;
    }
    Expr { span: got.span, ty: want.clone(), kind: ExprKind::As(Box::new(got)) }
}

/// Whether a value of `got` is turned to `want` by the turns the emitter
/// writes: an enum's value to text or to another enum, inside an
/// optional, a list or a map's values too. A value refused where it was
/// handed is never one, so it is left as it was.
fn turns(want: &Ty, got: &Ty) -> bool {
    match (want, got) {
        (Ty::Text, Ty::Enum(_)) => true,
        (Ty::Enum(want), Ty::Enum(got)) => want != got,
        (Ty::Optional(want), Ty::Optional(got)) | (Ty::List(want), Ty::List(got)) => turns(want, got),
        (Ty::Optional(want), got) => turns(want, got),
        (Ty::Map { key, value: want }, Ty::Map { key: other, value: got }) => key == other && turns(want, got),
        _ => false,
    }
}

/// Where an entry or a router may come from: the closed list, one arm for
/// each kind of checked expression and no arm for the rest, so a new kind
/// does not build until it is placed here. Each part of an expression
/// passed the same gate when it was typed, so a form made of parts asks
/// nothing of them.
pub(super) fn origin(kind: &ExprKind) -> Origin {
    match kind {
        // Holds nothing: `none` and a list of what may.
        ExprKind::None => Origin::May,
        ExprKind::List(_) => Origin::May,
        // Written out, or worked out: never an entry.
        ExprKind::Number(_) => Origin::Never,
        ExprKind::Boolean(_) => Origin::Never,
        ExprKind::Text(_) => Origin::Never,
        ExprKind::Duration(_) => Origin::Never,
        ExprKind::Template(_) => Origin::Never,
        ExprKind::Not(_) => Origin::Never,
        ExprKind::Negative(_) => Origin::Never,
        ExprKind::IsVariant { value: _, of: _, variant: _ } => Origin::Never,
        // An enum's value as text or as a value of a wider enum.
        // A value turned, or held as an option (`some(v)`): where the
        // value comes from.
        ExprKind::As(inner) => origin(&inner.kind),
        ExprKind::Given { value: _, equal: _ } => Origin::Never,
        ExprKind::Read(read) => match read {
            // The program's own values.
            Read::Prop(_) => Origin::May,
            Read::State(_) => Origin::May,
            Read::Derive(_) => Origin::May,
            Read::Parameter(_) => Origin::May,
            Read::Let(_) => Origin::May,
            Read::Matched(_) => Origin::May,
            Read::Fact(_) => Origin::May,
            // What a host hands in, and what names an enum or a place.
            Read::Resource(_) => Origin::Never,
            Read::Mutation(_) => Origin::Never,
            Read::Asked(_) => Origin::Never,
            Read::AppOpen => Origin::Never,
            Read::Value { of: _, value: _ } => Origin::Never,
        },
        ExprKind::Field { of: _, field } => match field {
            // A field of what may: a shape's, an entry's `params`.
            out::Field::Shape { shape: _, index: _ } => Origin::May,
            out::Field::Entry(EntryField::Params) => Origin::May,
            // What identifies an entry.
            out::Field::Entry(EntryField::Id) => Origin::Never,
            out::Field::Entry(EntryField::Name) => Origin::Never,
            out::Field::Entry(EntryField::Presented) => Origin::Never,
            out::Field::Entry(EntryField::Param { name: _, at: _ }) => Origin::Never,
        },
        ExprKind::Index { of: _, index: _ } => Origin::May,
        ExprKind::Unwrap(_) => Origin::May,
        ExprKind::If { condition: _, then: _, otherwise: _ } => Origin::May,
        ExprKind::Match { value: _, cases: _ } => Origin::May,
        ExprKind::Binary { operator, left: _, right: _ } => match operator {
            Operator::Otherwise => Origin::May,
            Operator::Or => Origin::Never,
            Operator::And => Origin::Never,
            Operator::Equal => Origin::Never,
            Operator::NotEqual => Origin::Never,
            Operator::Less => Origin::Never,
            Operator::AtMost => Origin::Never,
            Operator::Greater => Origin::Never,
            Operator::AtLeast => Origin::Never,
            Operator::Add => Origin::Never,
            Operator::Subtract => Origin::Never,
            Operator::Multiply => Origin::Never,
            Operator::Divide => Origin::Never,
            Operator::Remainder => Origin::Never,
        },
        ExprKind::Call(call) => match call {
            // The program's own function, its result type declared.
            Call::Function { function: _, arguments: _ } => Origin::May,
            Call::Shape { shape: _, spread: _, fields: _ } => Origin::May,
            Call::TaggedVariant { of: _, variant: _, arguments: _ } => Origin::May,
            Call::Router(RouterCall::New) => Origin::May,
            Call::Router(RouterCall::Change { change: _, router: _, place: _ }) => Origin::May,
            Call::Router(RouterCall::Top { router: _ }) => Origin::May,
            Call::Router(RouterCall::Path { route: _, values: _ }) => Origin::Never,
            Call::Router(RouterCall::Depth { router: _ }) => Origin::Never,
            Call::Router(RouterCall::Query { entry: _, name: _ }) => Origin::Never,
            Call::Pending(_) => Origin::Never,
            Call::Failed(_) => Origin::Never,
            Call::Failure(_) => Origin::Never,
            Call::ReadPending(_) => Origin::Never,
            Call::ReadFailed(_) => Origin::Never,
            Call::ReadFailure(_) => Origin::Never,
            Call::Current(_) => Origin::Never,
            Call::Since(_) => Origin::Never,
            Call::Env(_) => Origin::Never,
            Call::HasSlot(_) => Origin::Never,
            // Worked out from the value's rules: a true or false, or a problem's name.
            Call::Valid { shape: _, of: _ } => Origin::Never,
            Call::Problem { shape: _, field: _, of: _ } => Origin::Never,
            Call::BuiltinLength(_) => Origin::Never,
            Call::BuiltinAbs(_) => Origin::Never,
            Call::BuiltinParseDigits { text: _, width: _ } => Origin::Never,
            Call::BuiltinParseInt(_) => Origin::Never,
            Call::BuiltinParseNumber(_) => Origin::Never,
            Call::BuiltinMap { list: _, item_id: _, body: _ } => Origin::May,
            Call::BuiltinFilter { list: _, item_id: _, body: _ } => Origin::May,
            Call::BuiltinFind { list: _, item_id: _, body: _ } => Origin::May,
            Call::BuiltinAny { list: _, item_id: _, body: _ } => Origin::Never,
            Call::BuiltinAll { list: _, item_id: _, body: _ } => Origin::Never,
            Call::BuiltinCount { list: _, item_id: _, body: _ } => Origin::Never,
            Call::BuiltinContains { list: _, value: _ } => Origin::Never,
            Call::BuiltinRemove { list: _, value: _ }
            | Call::BuiltinAppend { list: _, value: _ }
            | Call::BuiltinToggle { list: _, value: _ } => Origin::May,
            Call::BuiltinRound { value: _, digits: _ } => Origin::Never,
            Call::BuiltinSum { list: _, field: _ } => Origin::Never,
            Call::BuiltinSortBy { list: _, field: _, desc: _ } => Origin::May,
        },
        // Refused already: it stands for nothing, and is not refused twice.
        ExprKind::Refused => Origin::May,
    }
}

/// Whether `ty` is or holds a `Ty::Action` (non-comparable).
fn holds_action(ty: &Ty) -> bool {
    match ty {
        Ty::Action(_) => true,
        Ty::Optional(inner) | Ty::List(inner) => holds_action(inner),
        Ty::Map { value, .. } => holds_action(value),
        _ => false,
    }
}


#[cfg(test)]
mod tests {
    /// [`super::origin`]'s body, as written.
    fn origin_body() -> &'static str {
        let source = include_str!("expr.rs");
        let start = source.find("pub(super) fn origin(kind: &ExprKind) -> Origin {").expect("`origin` is written in expr.rs");
        let body = &source[start..];
        let end = body.find("\n}\n").expect("`origin` ends at the left edge");
        &body[..end]
    }

    /// The list of where an entry or a router comes from is closed: every
    /// kind is named, so the compiler refuses a new kind of checked
    /// expression, or of a read, a field, an operator or a call, until it
    /// is placed on the list. No arm catches the rest.
    #[test]
    fn where_an_entry_comes_from_names_every_kind() {
        let body = origin_body();
        let mut caught = Vec::new();
        for line in body.lines() {
            let code = line.split("//").next().unwrap_or_default();
            let Some((pattern, _)) = code.split_once("=>") else { continue };
            let pattern = pattern.trim();
            let bare_name = !pattern.is_empty() && pattern.chars().all(|c| c.is_ascii_lowercase() || c == '_');
            if pattern == "_" || pattern.contains("..") || pattern.ends_with("| _") || bare_name {
                caught.push(line.trim().to_string());
            }
        }
        assert!(caught.is_empty(), "arms that catch kinds they do not name:\n{}", caught.join("\n"));
        assert!(body.contains("ExprKind::Given"), "the body read is `origin`'s");
    }
}
