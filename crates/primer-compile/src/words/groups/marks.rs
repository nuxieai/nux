#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 19;

pub(crate) const OPEN: &str = "(";

pub(crate) const CLOSE: &str = ")";

pub(crate) const OPEN_LIST: &str = "[";

pub(crate) const CLOSE_LIST: &str = "]";

/// The marks that close a bracket.
pub(crate) const CLOSING: &[&str] = &[CLOSE, CLOSE_LIST];

pub(crate) const COMMA: &str = ",";

pub(crate) const DOT: &str = ".";

/// `..base`: copies matching fields from a shape value into a shape literal.
pub(crate) const SPREAD: &str = "..";

pub(crate) const OPTIONAL_DOT: &str = "?.";

pub(crate) const COLON: &str = ":";

/// What starts an element's part, or a style's `::placeholder`, as it is
/// written in a message: two `:` marks.
pub(crate) const PART_MARK: &str = "::";

pub(crate) const EQUALS: &str = "=";

pub(crate) const ARROW: &str = "->";

pub(crate) const LAMBDA: &str = "=>";

pub(crate) const OPTIONAL: &str = "?";

/// `??`, read as one mark: after a type, a `?` after a `?`.
pub(crate) const OPTIONAL_TWICE: &str = "??";

pub(crate) const MINUS: &str = "-";

pub(crate) const PLUS: &str = "+";

/// What holds an `enum<…>`'s members, after the word `enum`.
pub(crate) const ENUM_OPEN: &str = "<";

pub(crate) const ENUM_CLOSE: &str = ">";

/// `>=`, read at the close of an `enum<…>` as its `>` and then `=`.
pub(crate) const AT_LEAST: &str = ">=";

/// What holds the cases of a `match` written as a value on its line,
/// `match picked { case some(p) => p, case none => 0 }`: the one place a
/// brace is a mark ([`crate::tokens`]).
pub(crate) const BRACE_OPEN: &str = "{";

pub(crate) const BRACE_CLOSE: &str = "}";

/// The ellipsis: what a message writes in place of text it leaves out.
/// Written before a parameter's name it is refused (`parameter.rest`).
pub(crate) const REST: &str = "…";

/// Every mark, longest first, so `??` is read before `?`.
pub(crate) const MARKS: &[&str] = &[
    OPTIONAL_DOT,
    SPREAD,
    "??",
    "==",
    "!=",
    "<=",
    ">=",
    LAMBDA,
    ARROW,
    OPEN,
    CLOSE,
    OPEN_LIST,
    CLOSE_LIST,
    COMMA,
    DOT,
    COLON,
    EQUALS,
    "<",
    ">",
    PLUS,
    MINUS,
    "*",
    "/",
    "%",
    OPTIONAL,
    REST,
];

/// What a comment starts with: a line whose text, past its indentation,
/// starts with this is a comment, and the rest of the line is its text.
pub(crate) const COMMENT: &str = "//";

/// Never legal: a comment is not written with it, and a minus of a negative
/// has a space between its dashes. Written together in code, at the start
/// of a line or after code, it is refused (`comment.dashes`), with a message
/// that names [`COMMENT`]. In quoted text, a template's fixed text or a
/// comment it is text.
pub(crate) const DASHES: &str = "--";

pub(crate) const QUOTE: char = '"';

pub(crate) const TEMPLATE: char = '`';

pub(crate) const TEMPLATE_VALUE: char = '$';

pub(crate) const TEMPLATE_VALUE_OPEN: char = '{';

pub(crate) const TEMPLATE_VALUE_CLOSE: char = '}';

pub(crate) const ESCAPE: char = '\\';

pub(crate) const COLOR: char = '#';

pub(crate) const DECIMAL_POINT: char = '.';

/// Between the hour and the minute of a time of day: `18:00`.
pub(crate) const CLOCK_MARK: char = ':';

/// Inside a name, between two letters or digits: `space-between`.
pub(crate) const NAME_JOIN: char = '-';

/// The brackets that carry a line on over the lines beneath it.
pub(crate) const OPENERS: [char; 2] = ['(', '['];

pub(crate) const CLOSERS: [char; 2] = [')', ']'];

/// What comes after `\` in quoted text, and what it stands for.
pub(crate) const ESCAPES: &[(char, char)] = &[('n', '\n'), ('"', '"'), ('\\', '\\'), ('`', '`'), ('$', '$')];

pub(crate) const WORDS: &[Word] = &[
    word(OPEN, Place::Mark, "Opens what a call is handed, a route's props, a type's parts, or a value to be read first.", HELLO),
    word(CLOSE, Place::Mark, "Closes what `(` opened.", HELLO),
    word(OPEN_LIST, Place::Mark, "Opens a list, or the key a value is read by: `level_names[level]`.", HOST),
    word(CLOSE_LIST, Place::Mark, "Closes what `[` opened.", HOST),
    word(COMMA, Place::Mark, "Separates the values a call is handed, the items of a list, the names a `use` brings in, or the resources a mutation refreshes.", PURCHASE),
    word(DOT, Place::Mark, "Reads a field of a value: `product.price`.", PURCHASE),
    word(SPREAD, Place::Mark, "Copies matching fields from a shape value into a shape literal: `Profile(..profile, name=\"Ada\")`.", COLLECTIONS_AND_SPREAD),
    word(OPTIONAL_DOT, Place::Mark, "Reads a field of an `option<Shape>`, giving `none` when the option is `none`: `detail?.note`.", TYPE_ALIASES_AND_COALESCE),
    word(COLON, Place::Mark, "Gives a name its type, `close: action`, starts a part of a style, `:disabled`, or in `c ? a : b` comes before the value when the condition is false.", HELLO),
    word(EQUALS, Place::Mark, "Gives a name its value: a state's first, a derive's, a token's, a write in an action, an attribute's, or one handed over by name.", HELLO),
    word(LAMBDA, Place::Mark, "In a `match`, joins a case to what it gives, or to its one line: `case none => \"No reason given\"`.", STREAK),
    word(OPTIONAL, Place::Mark, "After an untyped parameter, `props?`, a call may omit it. `c ? a : b` is `a` if `c` is true, else `b`.", STREAK),
    word(COMMENT, Place::Mark, "Starts a comment, a line of its own whose text the compiler does not read.", STREAK),
];
