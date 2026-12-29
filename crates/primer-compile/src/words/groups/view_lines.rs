#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 12;

/// `children` in a component's view: places the elements passed beneath a use of the component.
pub(crate) const CHILDREN: &str = "children";

/// `keep if <cond>` in a component's view: hides its elements when false while preserving component state.
pub(crate) const KEEP: &str = "keep";

/// `override "<path>"` beneath a component use: overrides look, visibility, press, or static content on a targeted element inside that copy.
pub(crate) const OVERRIDE: &str = "override";

/// `"root"`: target path naming a single-root component's root element inside `override "root"`.
pub(crate) const ROOT: &str = "root";

pub(crate) const WORDS: &[Word] = &[
    word(IF, Place::View, "Shows the elements indented beneath it only while its condition is true.", PURCHASE),
    word(KEEP, Place::View, "Before a view's `if`: hides its elements when false while keeping component state (`keep if cond`).", CONTROLS),
    word(ELSE, Place::View, "After a view's `if`, shows its elements while that condition is false.", PURCHASE),
    word(
        MATCH,
        Place::View,
        "Branches on an `option<T>`, closed `enum<…>`, `string`, or `number` (`case …`, trailing `case _` on open types), each with one element.",
        STREAK,
    ),
    word(CASE, Place::View, "Starts one case of a view `match` with one element: `case some(v)`, `case none`, `case \"a\"`, or trailing `case _`.", STREAK),
    word(
        FOR,
        Place::View,
        "Shows the component beneath it once for each item of a list: `for plan in plans key=plan.id`; add `, index` after `plan` to read its place.",
        ROWS,
    ),
    word(IN, Place::View, "In a `for`, stands between the item's name and the list.", ROWS),
    word(CHILDREN, Place::View, "Places the elements passed beneath a use of this component (which must declare `slot`).", SLOT_EXAMPLE),
    word(OVERRIDE, Place::View, "Overrides look, visibility, press, or static content on a targeted element inside one component use (`override \"id\"`).", OVERRIDE_EXAMPLE),
];
