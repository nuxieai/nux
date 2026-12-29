//! Whether a value of one type may stand where another is needed, and the
//! other small questions every rule asks of a type.
//!
//! Each walks a type, which is never more levels deep than
//! [`MAX_VALUE_DEPTH`](primer_plan::limits::MAX_VALUE_DEPTH) ([`depth`]), and
//! each level of which holds at most one other type: an action takes at
//! most one value, and a shape is named by its id. So every walk here is
//! bounded work, and the meter counts it as one unit at the caller
//! ([`super::meter`]).

use crate::checked::{EnumId, Ty};
use primer_plan::Measure;

/// Whether a value may stand where a type is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fit {
    Yes,
    /// It would, were it not that it may be `none`.
    Unguarded,
    No,
}

fn exactly(fit: Fit) -> Fit {
    if fit == Fit::Yes { Fit::Yes } else { Fit::No }
}

/// The type without its `?`.
pub(crate) fn bare(ty: &Ty) -> &Ty {
    match ty {
        Ty::Optional(inner) => inner,
        other => other,
    }
}

/// `T?`, never `T??`.
pub(crate) fn optional(ty: Ty) -> Ty {
    match ty {
        Ty::Optional(_) => ty,
        other => Ty::Optional(Box::new(other)),
    }
}

/// How a read of a source stands in an expression, from the type of its
/// answer: the one rule the checker types a read by and the emitter writes
/// one by.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadValue {
    /// The type the read has in an expression: its answer's own type, `T`
    /// for an answer of `T` and `T?` for one of `T?`, never a second layer.
    /// Until an answer arrives, and when one does not fit, it is that
    /// type's empty value, which for `T?` is `none`.
    pub(crate) ty: Ty,
    /// What the machine gives for the read: the answer inside a `some`,
    /// and `none` before any. An answer of `T?` comes as `T??`, so an
    /// answer of `none` is told from no answer, and both read as `none`.
    pub(crate) held: Ty,
}

/// How a read whose answer is of type `answer` stands in an expression.
pub(crate) fn read_value(answer: &Ty) -> ReadValue {
    ReadValue { ty: answer.clone(), held: held(answer) }
}

/// What the machine holds an answer of type `answer` as until it comes: a
/// read's, a mutation's, and the answer a send's steps give their caller,
/// each inside a `some` of its own, `none` before any. One level deeper
/// than `answer`, however optional `answer` already is.
pub(crate) fn held(answer: &Ty) -> Ty {
    Ty::Optional(Box::new(answer.clone()))
}

/// The type the checker gives what it has already refused, so that one
/// mistake is refused once and not again at every place it reaches. It is
/// [`Ty::Refused`], a type no program can write, so no value of a type a
/// program writes is ever taken for one that was refused.
pub(crate) fn poison() -> Ty {
    Ty::Refused
}

/// Whether a type is, or holds at its top, what was already refused.
pub(crate) fn is_poison(ty: &Ty) -> bool {
    matches!(bare(ty), Ty::Refused)
}

/// Whether a value of type `have` may stand where `want` is needed, as the
/// machine holds it: the same type, or a `T` for a `T?`; a `T?` stands for
/// a `T` only once it is known not to be `none`, which the caller has
/// already seen to. What was already refused fits anywhere. This is the
/// rule where a value is handed on as it is, with nothing to turn it: a
/// send's answer into its mutation, the values an action prop hands.
pub(crate) fn fits(want: &Ty, have: &Ty) -> Fit {
    fits_by(want, have, None)
}

/// Whether one enum holds every member of another: the first, the wider,
/// may take a value of the second.
pub(crate) type Holds<'h> = &'h dyn Fn(EnumId, EnumId) -> bool;

/// [`fits`], and where a value is turned to its place's type as it is
/// handed (`widen`), also: an enum's value where text is wanted, as its
/// member's text, and a value of an enum where another enum that holds
/// each of its members is wanted, as the same member of that one. Two
/// enums with the same members in any order are one type, so neither is
/// turned. A value is turned at the top, inside an optional, each item of
/// a list and each value of a map, as the emitter writes it; a map's key
/// and an action's values are never turned, so there an enum fits only
/// the same set.
pub(crate) fn fits_by(want: &Ty, have: &Ty, widen: Option<Holds<'_>>) -> Fit {
    if is_poison(want) || is_poison(have) {
        return Fit::Yes;
    }
    match (want, have) {
        (Ty::Optional(want), Ty::Optional(have)) => fits_by(want, have, widen),
        (Ty::Optional(want), have) => fits_by(want, have, widen),
        (want, Ty::Optional(have)) => match fits_by(want, have, widen) {
            Fit::No => Fit::No,
            _ => Fit::Unguarded,
        },
        (Ty::List(want), Ty::List(have)) => exactly(fits_by(want, have, widen)),
        // The keys are the one enum: a map is held as a value for each of
        // its key's values, by position.
        (Ty::Map { key: want_key, value: want }, Ty::Map { key: have_key, value: have }) => {
            if want_key == have_key { exactly(fits_by(want, have, widen)) } else { Fit::No }
        }
        // An action is run with its values as they are: each the type it
        // takes.
        (Ty::Action(want), Ty::Action(have)) => {
            if want == have {
                Fit::Yes
            } else {
                Fit::No
            }
        }
        (Ty::Text, Ty::Enum(_)) if widen.is_some() => Fit::Yes,
        (Ty::Enum(wide), Ty::Enum(narrow)) if wide != narrow => match widen {
            Some(holds) if holds(*wide, *narrow) => Fit::Yes,
            _ => Fit::No,
        },
        (want, have) => {
            if want == have {
                Fit::Yes
            } else {
                Fit::No
            }
        }
    }
}

/// The one type two values that must agree give: the same type, or a `T`
/// and a `T?`, which give `T?`. It does not depend on which is first, and
/// with what was already refused it is what was refused.
pub(crate) fn join(one: &Ty, other: &Ty) -> Option<Ty> {
    join_by(one, other, None)
}

/// [`join`], where each value is turned to the type they give
/// ([`fits_by`]): an enum and text give text, and an enum and one that
/// holds its members give that one; of two orders of one set, the first
/// as written.
pub(crate) fn join_by(one: &Ty, other: &Ty, widen: Option<Holds<'_>>) -> Option<Ty> {
    if is_poison(one) || is_poison(other) {
        return Some(poison());
    }
    match (fits_by(one, other, widen), fits_by(other, one, widen)) {
        (Fit::Yes, _) => Some(one.clone()),
        (_, Fit::Yes) => Some(other.clone()),
        (Fit::Unguarded, _) => Some(optional(one.clone())),
        (_, Fit::Unguarded) => Some(optional(other.clone())),
        _ => None,
    }
}

/// The two enums of two values side by side, each as it is or `none`, and
/// whether either may be `none`: where neither holds the other's members,
/// what they agree on is their union.
pub(crate) fn enums_of(one: &Ty, other: &Ty) -> Option<(EnumId, EnumId, bool)> {
    match (bare(one), bare(other)) {
        (Ty::Enum(first), Ty::Enum(second)) => Some((*first, *second, matches!(one, Ty::Optional(_)) || matches!(other, Ty::Optional(_)))),
        _ => None,
    }
}

/// How deep the deepest value of a type is, counted as the machine counts
/// a value ([`primer_plan::Value::measure`]), whose bound is
/// [`MAX_VALUE_DEPTH`](primer_plan::limits::MAX_VALUE_DEPTH): a value with
/// nothing inside is 1, and a `some`, a list and a record are 1 more than
/// the deepest value they hold ([`Measure::holding`]).
///
/// - A number, a boolean, a text, a duration, a moment and an enum's
///   value are 1.
/// - `T?` is a `some` of a `T`, and `T[]` a list of one: each 1 more
///   than `T`.
/// - A shape is a record of its fields, 1 more than its deepest field:
///   its depth is `shapes`' row for it, which a shape not yet worked out
///   ([`super::Checker::shape_depths`]) has not, and counts as 1.
/// - A map is a record of a value for each key, 1 more than its value.
/// - An action is called with a record of the values it takes
///   (`Record` then `CallProp`): 1, and 1 more than what it takes.
/// - An entry (and its `params`, which is the entry), a router and a
///   place are the records the machine makes for each ([`entry_measure`],
///   [`router_measure`], [`place_measure`]).
/// - What has no value of its own (a shape a call states, what was
///   refused) is 1.
///
/// It recurses once for each level of the type, and a type is never more
/// levels than the bound (`limit.type_nesting`) and one: each level is
/// asked as it is built.
pub(crate) fn depth(ty: &Ty, shapes: &[u32], tagged_enums: &[u32]) -> u32 {
    depth_by(
        ty,
        &|shape| shapes.get(shape).copied(),
        &|decl| tagged_enums.get(decl).copied(),
    )
}

/// [`depth`], each shape's and tagged enum's row read through closures: the
/// one count, for a caller that holds the rows another way (the checked program's).
pub(crate) fn depth_by(
    ty: &Ty,
    shape: &dyn Fn(usize) -> Option<u32>,
    tagged_enum: &dyn Fn(usize) -> Option<u32>,
) -> u32 {
    let level = |depth: u32| Measure { size: 1, depth };
    let holding = |inner: &Ty| Measure::holding([level(depth_by(inner, shape, tagged_enum))]).depth;
    match ty {
        Ty::Optional(inner) | Ty::List(inner) => holding(inner),
        Ty::Map { value, .. } => holding(value),
        Ty::Action(takes) => Measure::holding(takes.iter().map(|take| level(depth_by(take, shape, tagged_enum)))).depth, // unmetered: at most one value
        Ty::Shape(of) => shape(of.0).unwrap_or(Measure::LEAF.depth),
        Ty::TaggedEnum(of) => tagged_enum(of.0).unwrap_or(Measure::holding([Measure::LEAF]).depth),
        Ty::Entry | Ty::Params => entry_measure().depth,
        Ty::Router => router_measure().depth,
        Ty::Place => place_measure().depth,
        Ty::Number
        | Ty::Boolean
        | Ty::Text
        | Ty::Duration
        | Ty::Moment
        | Ty::Enum(_)
        | Ty::Stated
        | Ty::Refused => Measure::LEAF.depth,
    }
}

/// An entry of the stack at its deepest, as the machine makes one
/// (`nux_machine::router`): the record `{id, route, params, query}`, its
/// id and route numbers, its parameter values a list of texts and its
/// query a text.
pub(crate) fn entry_measure() -> Measure {
    Measure::holding([Measure::LEAF, Measure::LEAF, Measure::holding([Measure::LEAF]), Measure::LEAF])
}

/// The router at its deepest, as the machine makes one: the record
/// `{entries, next}`, a list of entries and the next entry's id.
pub(crate) fn router_measure() -> Measure {
    Measure::holding([Measure::holding([entry_measure()]), Measure::LEAF])
}

/// A place at its deepest, as `path` makes one: the record
/// `{route, params, query}`.
pub(crate) fn place_measure() -> Measure {
    Measure::holding([Measure::LEAF, Measure::holding([Measure::LEAF]), Measure::LEAF])
}

/// Whether a value of this type holds an action anywhere in it.
pub(crate) fn holds_action(ty: &Ty) -> bool {
    match ty {
        Ty::Action(_) => true,
        Ty::List(inner) | Ty::Optional(inner) => holds_action(inner),
        Ty::Map { value, .. } => holds_action(value),
        _ => false,
    }
}

/// Whether a type may be declared where it is: a prop's own type may be an
/// action (`action` or `action(T)`) that takes values holding none, and no
/// other declared type holds an action, however deep. The checker resolves
/// every declared type in one place, and asks this there.
pub(crate) fn may_hold_action(prop: bool, ty: &Ty) -> bool {
    if !holds_action(ty) {
        return true;
    }
    match ty {
        Ty::Action(takes) => prop && !takes.iter().any(holds_action), // unmetered: at most one value
        _ => false,
    }
}

/// Whether a prop's type is an action held in an option, written
/// `option<action>`: an action prop is always given an
/// action (`prop.optional_action`). The one test of it, asked by the
/// checker of each declared prop and by the plan's writer of each prop.
pub(crate) fn optional_action(ty: &Ty) -> bool {
    matches!(ty, Ty::Optional(inner) if matches!(**inner, Ty::Action(_)))
}

/// What is done with a value, which decides whether it may be an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// Kept in a `let`, a `derive` or a state.
    Kept,
    /// A side of `==` or `!=` whose other side is not written `none`.
    Compared,
    /// Anything else: listed, read a part of, worked out with, shown.
    Value,
}

/// What may be done with a value of this type, used as `_used` says. One
/// that holds no action is used any way its type allows. An action is run
/// on a line by its name, and handed on as a prop is filled; nothing else
/// is done with one, so no action is kept, listed, compared or worked out
/// with. Running one is a line, not a value, so it is not asked here;
/// every value the checker types is.
pub(crate) fn may_use(ty: &Ty, _used: Use) -> bool {
    !holds_action(ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_stands_for_its_optional_and_not_the_other_way() {
        let text = Ty::Text;
        let maybe = optional(Ty::Text);
        assert_eq!(fits(&maybe, &text), Fit::Yes);
        assert_eq!(fits(&text, &maybe), Fit::Unguarded);
        assert_eq!(fits(&Ty::Number, &maybe), Fit::No);
        // A list of values stands for a list of optionals, never the other way.
        assert_eq!(fits(&Ty::List(Box::new(maybe.clone())), &Ty::List(Box::new(text.clone()))), Fit::Yes);
        assert_eq!(fits(&Ty::List(Box::new(text.clone())), &Ty::List(Box::new(maybe.clone()))), Fit::No);
        assert_eq!(join(&text, &maybe), Some(maybe.clone()));
        assert_eq!(optional(maybe.clone()), maybe);
    }
}
