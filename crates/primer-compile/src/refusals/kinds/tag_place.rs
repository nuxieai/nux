#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 281;

/// A `tag` line in an Experience's own file: a tag of the view that is an
/// engine object, which only a library Nuxie ships declares. Refused at
/// the tag's name; its uses are refused nothing more.
pub const TAG_PLACE: Kind = Kind {
    id: "tag.place",
    unit: Unit::Place,
    rule: "A `tag` line declares a tag of the view that is an engine object, and only a library Nuxie ships writes one. An Experience's own files build a view from the language's tags, the tags a library brings in, and their own components.",
    fix: "Declare a component in its place, its name starting with a capital, and use it where the tag would go.",
    wrong: wrong(main!(tag_home!("", "      sparkle-dot size=8\n", "\ntag sparkle-dot  engine=\"Ellipse\"\n  size: number\n")), "sparkle-dot", 1, Stage::Checking),
    right: main!(tag_home!("", "      SparkleDot\n", "\ncomponent SparkleDot\n  view\n    box width=8 height=8 border-radius=4 background-color=#f5c542\n")),
};
