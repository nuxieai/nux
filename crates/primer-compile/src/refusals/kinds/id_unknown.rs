#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 356;
pub(crate) const WRITTEN: &[&str] = &["HeadingUnknown"];

/// An `id` no element of the component's view has, named where Nux names
/// an element by its `id`.
pub const ID_UNKNOWN: Kind = Kind {
    id: "id.unknown",
    unit: Unit::Place,
    rule: "Where Nux names an element by its `id`, as a heading of a `keyframes` block does, an element of the same component's view has that `id`.",
    fix: "Name an `id` an element of the view has, or give the element meant that `id`.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  \"titel\"\n    0ms opacity=0\n    300ms opacity=1\n",
            "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
        )),
        "\"arrive\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n",
        "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
    )),
};
