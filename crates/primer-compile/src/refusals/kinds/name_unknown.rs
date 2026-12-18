#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 2;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["ThemeColorRead", "UseNothing", "UnknownInFunction", "UnknownLater", "UnknownRead", "UnknownCall", "UnknownAction", "UnknownState", "UnknownComponent", "UnknownExtern", "UnknownMutation", "UnknownHeld", "UnknownSent", "UnknownSource", "UnknownAsked", "NearNotBrought"];

pub const NAME_UNKNOWN: Kind = Kind {
    id: "name.unknown",
    unit: Unit::Place,
    rule: "A name is read only where something of that name is in reach: a value the action receives, a member of the component, or a declaration at the top of the file or brought in from another with `use`; a `use` brings in only what its file declares.",
    fix: "Declare it as a prop, a state or a derive, bring it in with `use`, or correct the spelling.",
    wrong: wrong(main!("\
component App
  state count = 1
  derive next = cuont + 1
"), "cuont", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
  derive next = count + 1
"),
};
