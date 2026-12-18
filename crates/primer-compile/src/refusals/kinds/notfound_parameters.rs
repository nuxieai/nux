#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 331;

pub const NOTFOUND_PARAMETERS: Kind = Kind {
    id: "notfound.parameters",
    unit: Unit::Place,
    rule: "The `notfound` row is shown for an address that matches no route, so its path has no parameters.",
    fix: "Write it without one: `notfound \"/notfound\"`.",
    wrong: wrong(main!(navigate_root!(navigate_use!(), "  notfound \"/notfound/:path\"\n", notfound_case!(), "")), "\"/notfound/:path\"", 0, Stage::Checking),
    right: main!(navigate_root!(navigate_use!(), "  notfound \"/notfound\"\n", notfound_case!(), "")),
};
