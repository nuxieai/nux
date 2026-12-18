#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 10;

pub(crate) const MAP: &str = "map";

pub(crate) const NUMBER: &str = "number";

pub(crate) const BOOLEAN: &str = "boolean";

pub(crate) const STRING: &str = "string";

pub(crate) const DURATION: &str = "duration";

pub(crate) const MOMENT: &str = "moment";

/// The built-in types a name in a type may be.
pub(crate) const BUILT_IN_TYPES: &[&str] = &[NUMBER, BOOLEAN, STRING, DURATION, MOMENT];

pub(crate) const WORDS: &[Word] = &[
    word(OPTION, Place::Type, "A value that may be missing: an `option<string>` is `some(\"…\")` or `none`.", STREAK),
    word(MAP, Place::Type, "The type of values looked up by a key, written with the key and the value's type: `map(enum<\"basic\", \"plus\">, string)`.", HOST),
    word(ENUM, Place::Type, "The type of a set of text values, written where it is used, each value quoted: `enum<\"low\", \"high\">`.", HOST),
    word(NUMBER, Place::Type, "The type of a number: `3`, `0.5`.", STREAK),
    word(BOOLEAN, Place::Type, "The type of `true` and `false`.", PURCHASE),
    word(STRING, Place::Type, "The type of text: quoted, or a template in backticks.", STREAK),
    word(DURATION, Place::Type, "The type of a length of time: a whole number and its unit, `500ms` or `7d`.", STREAK),
    word(MOMENT, Place::Type, "The type of a point in time.", STREAK),
    word(ID_TYPE, Place::Type, "Only in a `tag`: names an element of the same view by its `id`, `target=\"hello\"`.", TEXT_MOTION),
    word(ELEMENT_ID_TYPE, Place::Type, "Only in a `tag`: names an element of the Experience by its quoted `id`, or `none`.", RECORDING),
    word(FILE_TYPE, Place::Type, "Only in a `tag`: names a file in the Experience's folder in quotes, `file=\"assets/theme.m4a\"`.", RECORDING),
    word(TIME_TYPE, Place::Type, "Only in a `tag`: a time written as a frame time, `poster=3.2s` or `time=600ms`.", RECORDING),
    word(TAKE_TYPE, Place::Type, "Only in a `tag`: names a `take` in the Experience, written bare, `take=departure`.", RECORDING),
    word(ACTION, Place::Type, "The type of a prop that is handed an action, which the component runs with `press=`.", HELLO),
    word(
        ROUTER_TYPE,
        Place::Type,
        "The type of a router handed to a component or a function, `nav: Router`; it calls `push` and the others on it and hands the result back.",
        HANDED,
    ),
    word(ENTRY_TYPE, Place::Type, "The type of one entry of the stack handed to a component or a function, `entry: Entry`, with its `id`, `name` and `params`.", HANDED),
    word(LOCATION, Place::Type, "The type of a location `path` makes, as an action receives one: `action follow(to: Location)`, then `nav = go(nav, to)`.", NAVIGATED),
];
