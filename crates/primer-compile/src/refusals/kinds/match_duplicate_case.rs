#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 501;

pub const MATCH_DUPLICATE_CASE: Kind = Kind {
    id: "match.duplicate_case",
    unit: Unit::Place,
    rule: "Each value of a closed `enum<…>` appears in at most one case of a `match`.",
    fix: "Remove the repeated case.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"annual\" => \"again\", case \"monthly\" => \"monthly\" }
"), "\"annual\"", 3, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"monthly\" => \"monthly\" }
"),
};
