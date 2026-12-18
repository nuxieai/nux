//! What a rule means: the one place in any crate that decides whether a
//! value breaks a rule of the `rules` table. The machine's `Valid` and
//! `Problem` call [`passes`] and [`broken`]; the loader reads a field's
//! type through [`Reading::of`], as these do, to keep out a rule that does
//! not fit its field. The Lean model states the same meanings in
//! `nux-machine/lean/NuxMachine/Rules.lean`.
//!
//! A rule reads its field's type with one `?` taken off, and the value
//! with one `some` taken off.
//!
//! - A value is answered when it is not `none`, a text is not blank, and
//!   a list is not empty. A text is blank when every character in it is
//!   whitespace, so the empty text is blank too. Whitespace is the list the
//!   web's `trim` strips (`whitespace` below). Nothing is taken off a
//!   value: a text with a letter in it keeps its spaces, and they count
//!   in its length.
//! - `Required` is broken by a value that is not answered. Every other
//!   rule passes a value that is not answered.
//! - `Least(n)` and `Most(n)` are broken by a number below or above `n`, a
//!   text whose length is below or above `n`, or a list whose count is.
//!   A text's length is counted in UTF-16 code units, as the web's
//!   `maxlength` counts it, so most emoji count 2; an `input`'s `maxlength`
//!   keeps the same unit (`primer-compile/src/field.rs`, `kept`).
//! - `Format` is broken by a text that is not of its form ([`Format`]'s
//!   cases below, in [`format_holds`]).
//!
//! Both functions are total. A rule on a value of another kind than it
//! reads (a `Format` on a number, a `Least` on a boolean) is not broken.
//! The loader keeps out every plan with a rule that does not fit its
//! field's type, so for a loaded plan that case is never reached.

use crate::ids::{FieldId, TypeId};
use crate::tables::{Format, RuleKind, Tables, TypeKind};
use crate::value::Value;

/// The rule a value breaks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broken {
    Required,
    Format,
    Least,
    Most,
}

impl Broken {
    /// The word `Problem` gives for it. These four are fixed: an author
    /// compares against them.
    pub fn word(self) -> &'static str {
        match self {
            Broken::Required => "required",
            Broken::Format => "format",
            Broken::Least => "min",
            Broken::Most => "max",
        }
    }
}

/// What a rule reads of a field's type, with one `?` taken off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) of: Read,
    /// Whether the field's type was an optional.
    pub(crate) optional: bool,
}

/// The kind of value a rule reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    Number,
    Text,
    List,
    /// Any other kind: a boolean, a shape, an optional inside an optional.
    Other,
}

impl Reading {
    /// The field type `ty` read as a rule reads it, or `None` when the type
    /// does not exist.
    pub(crate) fn of(t: &Tables, ty: TypeId) -> Option<Reading> {
        let (inner, optional) = match t.type_kind(ty)? {
            TypeKind::Optional(inner) => (t.type_kind(*inner)?, true),
            kind => (kind, false),
        };
        let of = match inner {
            TypeKind::Number => Read::Number,
            TypeKind::Text => Read::Text,
            TypeKind::List(_) => Read::List,
            _ => Read::Other,
        };
        Some(Reading { of, optional })
    }

    /// Whether a rule of `kind` fits a field read so: `Required` on a text,
    /// a list or an optional; `Format` on a text or an optional text;
    /// `Least` and `Most` on a number, a text or a list, or the optional of
    /// one.
    pub(crate) fn fits(self, kind: RuleKind) -> bool {
        match kind {
            RuleKind::Required => self.optional || matches!(self.of, Read::Text | Read::List),
            RuleKind::Format(_) => self.of == Read::Text,
            RuleKind::Least(_) | RuleKind::Most(_) => matches!(self.of, Read::Number | Read::Text | Read::List),
        }
    }
}

/// How a field's value holds shapes that [`passes`] reads inward: the
/// field's type is a shape, an optional shape, or a list of shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holds {
    One(TypeId),
    Optional(TypeId),
    List(TypeId),
}

impl Holds {
    /// What a field of type `ty` holds that is read inward, if anything.
    pub(crate) fn of(t: &Tables, ty: TypeId) -> Option<Holds> {
        let shape = |id: TypeId| matches!(t.type_kind(id), Some(TypeKind::Shape { .. }));
        match t.type_kind(ty)? {
            TypeKind::Shape { .. } => Some(Holds::One(ty)),
            TypeKind::Optional(inner) if shape(*inner) => Some(Holds::Optional(*inner)),
            TypeKind::List(item) if shape(*item) => Some(Holds::List(*item)),
            _ => None,
        }
    }

    pub(crate) fn shape(self) -> TypeId {
        match self {
            Holds::One(shape) | Holds::Optional(shape) | Holds::List(shape) => shape,
        }
    }
}

/// The first rule of `field` that `value` breaks, looked for in the fixed
/// order `Required`, `Format`, `Least`, `Most` whatever order the rows are
/// in, or `None` when it breaks none.
pub fn broken(t: &Tables, field: FieldId, value: &Value) -> Option<Broken> {
    let mut required = false;
    let mut format = None;
    let mut least = None;
    let mut most = None;
    for rule in t.rules.iter().filter(|rule| rule.field == field) {
        match rule.kind {
            RuleKind::Required => required = true,
            RuleKind::Format(form) => format = Some(form),
            RuleKind::Least(n) => least = Some(n),
            RuleKind::Most(n) => most = Some(n),
        }
    }
    let value = match value {
        Value::Some(inner) => inner,
        value => value,
    };
    if !answered(value) {
        return required.then_some(Broken::Required);
    }
    if let (Some(form), Value::Text(text)) = (format, value) {
        if !format_holds(form, text) {
            return Some(Broken::Format);
        }
    }
    let measure = measure(value)?;
    if least.is_some_and(|n| measure < n) {
        return Some(Broken::Least);
    }
    if most.is_some_and(|n| measure > n) {
        return Some(Broken::Most);
    }
    None
}

/// Whether a value of the shape `shape` breaks no rule of its fields, and
/// each shape value inside a field whose type is a shape, an optional shape
/// or a list of shapes passes in turn. A value that is not a record passes.
/// The walk goes no deeper than the value, which is finite however the
/// types refer to each other.
pub fn passes(t: &Tables, shape: TypeId, value: &Value) -> bool {
    let (Value::Record(items), Some(TypeKind::Shape { fields: rows, .. }), Some(fields)) =
        (value, t.type_kind(shape), t.fields_of(shape))
    else {
        return true;
    };
    rows.iter().zip(fields).zip(items).all(|((id, row), item)| {
        if broken(t, id, item).is_some() {
            return false;
        }
        match Holds::of(t, row.ty) {
            None => true,
            Some(Holds::One(inner)) => passes(t, inner, item),
            Some(Holds::Optional(inner)) => match item {
                Value::Some(held) => passes(t, inner, held),
                _ => true,
            },
            Some(Holds::List(inner)) => match item {
                Value::List(values) => values.iter().all(|one| passes(t, inner, one)),
                _ => true,
            },
        }
    })
}

/// Whether `value`, with its one `some` already taken off, is answered.
fn answered(value: &Value) -> bool {
    match value {
        Value::None => false,
        Value::Text(text) => !blank(text),
        Value::List(items) => !items.is_empty(),
        _ => true,
    }
}

/// Whether every character of `text` is whitespace. The empty text is
/// blank.
fn blank(text: &str) -> bool {
    text.chars().all(whitespace)
}

/// What `Least` and `Most` compare: a number, a text's length in UTF-16
/// code units, a list's count. `None` for any other kind.
fn measure(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(number.get()),
        // A count of a value inside a plan's size limit fits an f64 exactly.
        Value::Text(text) => Some(text.encode_utf16().count() as f64),
        Value::List(items) => Some(items.len() as f64),
        _ => None,
    }
}

/// Whether `text` is of the form `format` asks.
///
/// [`broken`] asks a format only of a text that is answered, so a blank
/// text passes every format. Whitespace is the one list `whitespace`
/// below gives, the same list that makes a text blank.
///
/// - `Email`: no whitespace and no control character; exactly one `@`;
///   something before it; after it at least one `.`, with every part
///   between dots not empty.
/// - `Url`: no whitespace and no control character; it starts with
///   `http://` or `https://` in any letter case; what follows, up to the
///   first `/`, `?` or `#` or the end, is not empty.
/// - `Tel`: an optional leading `+`, then only digits, spaces, `.`, `-`,
///   `(` and `)`, with 7 to 15 digits in all.
///
/// A digit is `0` to `9`, a space is U+0020, and letter case is that of
/// the ASCII letters.
pub fn format_holds(format: Format, text: &str) -> bool {
    match format {
        Format::Email => {
            if !plain(text) {
                return false;
            }
            let mut parts = text.split('@');
            let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
                return false;
            };
            !local.is_empty() && domain.contains('.') && domain.split('.').all(|part| !part.is_empty())
        }
        Format::Url => {
            if !plain(text) {
                return false;
            }
            let starts = |scheme: &str| text.get(..scheme.len()).is_some_and(|head| head.eq_ignore_ascii_case(scheme));
            let rest = if starts("http://") {
                text.get("http://".len()..)
            } else if starts("https://") {
                text.get("https://".len()..)
            } else {
                None
            };
            rest.and_then(|rest| rest.split(['/', '?', '#']).next()).is_some_and(|host| !host.is_empty())
        }
        Format::Tel => {
            let rest = text.strip_prefix('+').unwrap_or(text);
            let mut digits: u32 = 0;
            for c in rest.chars() {
                match c {
                    '0'..='9' => digits = digits.saturating_add(1),
                    ' ' | '.' | '-' | '(' | ')' => {}
                    _ => return false,
                }
            }
            (7..=15).contains(&digits)
        }
    }
}

/// Whether `text` has no whitespace and no control character.
fn plain(text: &str) -> bool {
    !text.chars().any(|c| whitespace(c) || control(c))
}

/// Whitespace: what makes a text blank and what a format refuses. It is
/// the list the web's `trim` strips, written out so a host on another
/// platform reads the same list.
fn whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// The control characters a format refuses: U+0000 to U+001F and U+007F
/// to U+009F.
fn control(c: char) -> bool {
    matches!(c, '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}')
}
