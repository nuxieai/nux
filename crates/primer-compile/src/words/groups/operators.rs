#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 20;

/// Contextual tag-test operator (`panel is creating` / `panel is Panel.creating`).
/// Not in `NOT_VALUES`, so `is` remains legal as a local/field/state/param name.
pub(crate) const IS: &str = "is";

/// What two values joined by a mark or a word mean. `and` and `or` are
/// words; the rest are marks.
pub(crate) const OPERATORS: &[(&str, Operator)] = &[
    ("??", Operator::Otherwise),
    (OR, Operator::Or),
    (AND, Operator::And),
    ("==", Operator::Equal),
    ("!=", Operator::NotEqual),
    ("<=", Operator::AtMost),
    (">=", Operator::AtLeast),
    ("<", Operator::Less),
    (">", Operator::Greater),
    (PLUS, Operator::Add),
    (MINUS, Operator::Subtract),
    ("*", Operator::Multiply),
    ("/", Operator::Divide),
    ("%", Operator::Remainder),
];

/// How `operator` is written.
pub(crate) fn spelled(operator: Operator) -> &'static str {
    OPERATORS.iter().find(|(_, known)| *known == operator).map_or(REST, |(text, _)| text) // unmetered: the operators, a fixed table
}

/// The operators by how tightly they bind, loosest first. Comparisons do
/// not chain.
pub(crate) const LEVELS: &[&[Operator]] = &[
    &[Operator::Otherwise],
    &[Operator::Or],
    &[Operator::And],
    &[
        Operator::Equal,
        Operator::NotEqual,
        Operator::AtMost,
        Operator::AtLeast,
        Operator::Less,
        Operator::Greater,
    ],
    &[Operator::Add, Operator::Subtract],
    &[Operator::Multiply, Operator::Divide, Operator::Remainder],
];

/// The level of [`LEVELS`] that `not` binds at: looser than a comparison.
pub(crate) const NOT_LEVEL: usize = 3;

pub(crate) const WORDS: &[Word] = &[
    word("??", Place::Operator, "Gives the left `option<T>` value when present, or evaluates the right fallback when `none`.", TYPE_ALIASES_AND_COALESCE),
    word(IS, Place::Operator, "Tests whether an enum value holds a named case: `panel is creating` or `panel is Panel.creating`.", TAGGED_ENUMS),
    word("==", Place::Operator, "Is true when both sides are the same value.", STREAK),
    word("!=", Place::Operator, "Is true when the two sides differ.", STREAK),
    word("<=", Place::Operator, "Is true when the left number is at most the right one.", STREAK),
    word(">=", Place::Operator, "Is true when the left number is at least the right one.", STREAK),
    word("<", Place::Operator, "Is true when the left number is less than the right one.", STREAK),
    word(">", Place::Operator, "Is true when the left number is greater than the right one.", STREAK),
    word(PLUS, Place::Operator, "Adds two numbers.", STREAK),
    word(MINUS, Place::Operator, "Takes the right number from the left one; before a number alone, makes it negative.", STREAK),
    word("*", Place::Operator, "Multiplies two numbers.", STREAK),
    word("/", Place::Operator, "Divides the left number by the right one.", STREAK),
    word("%", Place::Operator, "Gives what is left over when the left number is divided by the right one.", STREAK),
];
