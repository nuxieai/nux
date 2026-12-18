#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 236;
pub(crate) const WRITTEN: &[&str] = &["Fallback", "FallbackNever"];

/// `x ?? d`: an option is taken apart with `match`.
pub const OPTION_FALLBACK: Kind = Kind {
    id: "option.fallback",
    unit: Unit::Place,
    rule: "An `option<T>` is taken apart with `match`, which says what to use when it is `none`: `match picked { case some(picked) => picked, case none => \"annual\" }`. `??` is not read.",
    fix: "Write `match x { case some(x) => x, case none => d }` in place of `x ?? d`, the value to use when it is `none` after `case none =>`.",
    wrong: wrong(main!("\
component App
  state picked: option<string> = none
  derive plan = picked ?? \"annual\"
"), "picked ?? \"annual\"", 0, Stage::Checking),
    right: main!("\
component App
  state picked: option<string> = none
  derive plan = match picked { case some(picked) => picked, case none => \"annual\" }
"),
};
