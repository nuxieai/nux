#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 27;

/// A `symbol` that names no icon: a bare name that is not one, a set that
/// is not one of the six, a name a set has no drawing of, a name worked
/// out as the view runs, no name, or something held beneath it. Refused at
/// the name, or at the tag when it has none (UNIV-7118).
pub const SYMBOL_UNKNOWN: Kind = Kind {
    id: "symbol.unknown",
    unit: Unit::Place,
    rule: "A `symbol` names an icon: a bare name such as `close`, or a set and a name it has, such as `lucide:x`. The sets are `heroicons`, `lucide`, `material-symbols`, `ph`, `solar` and `tabler`.",
    fix: "Write the name of an icon the set has.",
    wrong: wrong_drawn(MAIN_XMARK, &[crate::words::LUCIDE_X], "\"xmark\"", 0, Stage::Checking),
    right: MAIN_CLOSE,
};
