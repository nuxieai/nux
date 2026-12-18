#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 339;
pub(crate) const WRITTEN: &[&str] = &["RowFixedPresentation", "RowFixedDetent", "RowFixedSwipe"];

pub const ROW_FIXED: Kind = Kind {
    id: "row.fixed",
    unit: Unit::Place,
    rule: "How a route arrives is written, not worked out: `presentation=`, `detent=` and `swipe=` take quoted words written out, and one route arrives one way.",
    fix: "Give each arrival its own route that shows the same component: `paywall_sheet \"/paywall/sheet\"` and `paywall_cover \"/paywall/cover\"` in `routes`, each with its row, `Paywall(…) presentation=\"sheet\"` and `Paywall(…) presentation=\"cover\"`. The action pushes the one it wants.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=close")), "close", 3, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"close\"")),
};
