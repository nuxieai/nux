#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 236;
pub(crate) const WRITTEN: &[&str] = &["FallbackNever"];

/// `x ?? d` where `x` is not an `option<T>`.
pub const OPTIONAL_COALESCE_SUBJECT: Kind = Kind {
    id: "optional.coalesce_subject",
    unit: Unit::Place,
    rule: "`??` provides a fallback for an `option<T>` when it is `none`; its left side must have type `option<T>`.",
    fix: "Use the value on the left directly without `??`: it is never `none`.",
    wrong: wrong(main!("\
component App
  state count = 1
  derive shown = count ?? 0
"), "count ?? 0", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
  derive shown = count
"),
};
