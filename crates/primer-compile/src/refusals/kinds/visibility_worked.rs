#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 362;

/// `visibility` worked out as the view runs: read from a state, or chosen
/// by `class=` or `disabled=`.
pub const VISIBILITY_WORKED: Kind = Kind {
    id: "visibility.worked",
    unit: Unit::Place,
    rule: "`visibility` is written out, `\"visible\"` or `\"hidden\"`, or keyed in a `keyframes` block: every element beneath takes it, so it is written into each where the view is written.",
    fix: "Write `visibility` out on the element, or show it as the view runs with `opacity`, or with an `if`, which takes it out of the layout.",
    wrong: wrong(
        main!(svg_home!("  state saved = false\n", "      text \"Save 40%\" visibility=(saved ? \"hidden\" : \"visible\")\n")),
        "visibility=(saved ? \"hidden\" : \"visible\")",
        0,
        Stage::Writing
    ),
    right: main!(svg_home!("  state saved = false\n", "      text \"Save 40%\" opacity=(saved ? 0 : 1)\n")),
};
