#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 76;

/// `transient` on a `resource` a host hands in. Only a `resource` that
/// asks a source has an answer to keep off the person's device.
pub const TRANSIENT_HANDED_IN: Kind = Kind {
    id: "transient.handed_in",
    unit: Unit::Place,
    rule: "`transient` is written on a `resource` that asks a source, where it keeps the answer off the person's device between launches. A `resource` a host hands in is not asked, so there is no answer of it to keep.",
    fix: "Remove `transient`, or ask a source: `resource balance = account_balance()  transient`.",
    wrong: wrong(main!("\
shape Balance
  amount: number

resource balance: Balance  transient  needs server

component App
"), "transient", 0, Stage::Checking),
    right: main!("\
shape Balance
  amount: number

resource balance: Balance  needs server

component App
"),
};
