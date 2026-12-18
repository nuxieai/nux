#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 283;
pub(crate) const WRITTEN: &[&str] = &["TagAttribute"];

/// An attribute a tag a library brings in does not take, refused at its
/// name, with the one it takes spelled near it when there is one.
pub const TAG_ATTRIBUTE: Kind = Kind {
    id: "tag.attribute",
    unit: Unit::Place,
    rule: "A tag a library brings in takes `id` and the attributes its library declares for it, which `nux explain` and the tag's name lists.",
    fix: "Use an attribute the tag takes; `nux explain` and the tag's name lists them.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=12 opacity=0\n        text-range units=\"word\" offset=0.5\n")), "units", 0, Stage::Checking),
    right: TAG_RIGHT,
};
