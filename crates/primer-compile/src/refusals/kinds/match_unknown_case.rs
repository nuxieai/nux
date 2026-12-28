#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 502;
pub(crate) const WRITTEN: &[&str] = &["MatchUnknownCase"];

pub const MATCH_UNKNOWN_CASE: Kind = Kind {
    id: "match.unknown_case",
    unit: Unit::Place,
    rule: "Every case of a `match` on a closed `enum<…>` must name one of the enum's declared values.",
    fix: "Replace or remove the case that is not a value of this enum.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"weekly\" => \"weekly\", case \"monthly\" => \"monthly\" }
"), "\"weekly\"", 0, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"monthly\" => \"monthly\" }
"),
};
