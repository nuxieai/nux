#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 286;

/// A `text-motion`'s `target=` that names no `text` of the same view by
/// its `id`: an `id` no element has, an element that is no `text`, a
/// `text` with no words, a selector, or a value not in quotes. Refused at
/// the value.
pub const TEXT_MOTION_TARGET: Kind = Kind {
    id: "text-motion.target",
    unit: Unit::Place,
    rule: "A `text-motion`'s `target=` names a `text` with words, of the same component's view, by its `id`: the `text` whose words it moves.",
    fix: "Name a `text` of the view by its `id`, or give the `text` meant that `id`.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"#hello\" y=12 opacity=0\n        text-range unit=\"word\" offset=0.5\n")), "\"#hello\"", 0, Stage::Checking),
    right: TAG_RIGHT,
};
