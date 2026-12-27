#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 499;

/// A read of `nuxie/records`'s singular (`publicRecord` / `customerRecord`)
/// or plural (`publicRecords` / `customerRecords`) sources whose written type
/// is not `option<Shape>` (for singular) or `Shape[]` (for plural).
pub const RECORDS_SHAPE: Kind = Kind {
    id: "records.shape",
    unit: Unit::Place,
    rule: "A read of `publicRecord` or `customerRecord` states `option<Shape>`, and a read of `publicRecords` or `customerRecords` states `Shape[]`.",
    fix: "Write `option<MyShape>` for `publicRecord`/`customerRecord` or `MyShape[]` for `publicRecords`/`customerRecords`.",
    wrong: wrong(main!("\
use customerRecord from \"nuxie/records\"

shape Wrapped2026
  total_workouts: number

component App
  resource wrapped: Wrapped2026 = customerRecord(\"wrapped_2026\", \"2026\")
"), "Wrapped2026", 1, Stage::Checking),
    right: main!("\
use customerRecord from \"nuxie/records\"

shape Wrapped2026
  total_workouts: number

component App
  resource wrapped: option<Wrapped2026> = customerRecord(\"wrapped_2026\", \"2026\")
"),
};
