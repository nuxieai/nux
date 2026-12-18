#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 317;

pub const DETENT_PLACE: Kind = Kind {
    id: "detent.place",
    unit: Unit::Place,
    rule: "`detent=` is read on a sheet's row: only a sheet rests at a height.",
    fix: "Remove it; or, for a sheet, write `presentation=\"sheet\"` on this row.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  detent=\"medium\"")), "detent", 0, Stage::Checking),
    right: main!(router_base!()),
};
