#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 9;

pub(crate) const FOR: &str = "for";

pub(crate) const IF: &str = "if";

pub(crate) const THEN: &str = "then";

pub(crate) const ELSE: &str = "else";

pub(crate) const MATCH: &str = "match";

/// `case summary`, beneath a `match` of the stack's rows in the root's
/// view.
pub(crate) const CASE: &str = "case";

/// `let total = price * count`: a value named for the lines after it.
pub(crate) const LET: &str = "let";

/// `refresh taken`: a line of an action that asks a resource again.
pub(crate) const REFRESH: &str = "refresh";

pub(crate) const AND: &str = "and";

pub(crate) const OR: &str = "or";

pub(crate) const NOT: &str = "not";

pub(crate) const NONE: &str = "none";

/// `some(v)`: an option that holds `v`; and `case some(v)`, the case of a
/// `match` that names what the option holds.
pub(crate) const SOME: &str = "some";

/// `first(xs)`: a list's first item, an option.
pub(crate) const FIRST: &str = "first";

/// `xs.at(i)`: the item of a list at a place, an option. A list's alone:
/// a map holds a value for every key and is read `m[k]`.
pub(crate) const AT: &str = "at";

pub(crate) const TRUE: &str = "true";

pub(crate) const FALSE: &str = "false";

/// `for plan in plans key=plan.id`, in a view: between the item's name
/// and the list.
pub(crate) const IN: &str = "in";

/// `key=plan.id`, on a `for`: what keeps a row its own as the list
/// changes; and `type "name" key "Enter"`, a key pressed in an `input`.
pub(crate) const KEY: &str = "key";

/// Names an expression cannot use as a value.
pub(crate) const NOT_VALUES: &[&str] = &[IF, THEN, ELSE, AND, OR, NOT];

pub(crate) const WORDS: &[Word] = &[
    word(IF, Place::Action, "Runs the lines indented beneath it only when its condition is true.", STREAK),
    word(
        ELSE,
        Place::Action,
        "After an `if` block, runs its lines when that condition was false; `else if` asks again.",
        STREAK,
    ),
    word(
        MATCH,
        Place::Action,
        "Takes apart an `option<T>` (`case some(v)` and `case none`) or exhaustively matches a closed `enum<…>` (`case \"a\"` or `case \"a\", \"b\"`), each with its lines beneath.",
        STREAK,
    ),
    word(CASE, Place::Action, "Starts one case of a `match`, alone on its line: `case some(v)`, `case none`, or `case \"a\"` / `case \"a\", \"b\"`.", STREAK),
    word(SEND, Place::Action, "`send bought = purchase(product)` makes the call, and its answer lands in the mutation `bought`; the action goes on.", PURCHASE),
    word(LET, Place::Action, "Names a value for the lines after it in its block: `let status = bought.status`.", PURCHASE),
    word(REFRESH, Place::Action, "`refresh taken` asks that resource of the root again, with the arguments it has.", HOST),
    word(HAPTIC, Place::Action, "Triggers a device haptic preset on the client: `haptic \"success\"` or `haptic \"medium\" intensity=0.8`.", HAPTICS),
    word(INTENSITY, Place::Action, "Optional `0..=1` strength on an action `haptic` line: `haptic \"success\" intensity=0.8`.", HAPTICS),
    word(MATCH, Place::Value, "Gives a value from an `option<T>` (`case some(v)`, `case none`) or closed `enum<…>` (`case \"a\"`, `case \"a\", \"b\"`), inline `{ ... }` or indented beneath `=`.", STREAK),
    word(CASE, Place::Value, "Starts one case of a `match`: `case some(v) => …`, `case none => …`, or `case \"a\" => …` / `case \"a\", \"b\" => …`.", STREAK),
    word(SOME, Place::Value, "Puts a value in an `option<T>`: `picked = some(plan)`; in a `match`, `case some(v)` is the case where there is one, and `v` reads it.", STREAK),
    word(FIRST, Place::Value, "A list's first item, as an option: `first(plans)`.", STREAK),
    word(AT, Place::Value, "An item of a list by its place, as an option: `plans.at(1)`.", STREAK),
    word(AND, Place::Operator, "Is true when the values on both sides are true.", STREAK),
    word(OR, Place::Operator, "Is true when the value on either side is true.", STREAK),
    word(NOT, Place::Operator, "Is true when the value after it is false; it binds looser than a comparison.", STREAK),
    word(NONE, Place::Value, "The value that is no value, written only where the type is an `option<T>`; `case none` is the case of a `match` where there is none.", STREAK),
    word(TRUE, Place::Value, "The boolean value of a condition that holds.", STREAK),
    word(FALSE, Place::Value, "The boolean value of a condition that does not hold.", STREAK),
];
