#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 503;

pub const MATCH_ENUM_WILDCARD: Kind = Kind {
    id: "match.enum_wildcard",
    unit: Unit::Place,
    rule: "A `match` on a closed `enum<…>` is exhaustive and takes no wildcard `_` or `else` case: list every enum value explicitly (combining shared arms with `case \"a\", \"b\"`).",
    fix: "Replace the wildcard case with the remaining quoted enum values explicitly.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case _ => \"other\" }
"), "_", 0, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"monthly\" => \"other\" }
"),
};
