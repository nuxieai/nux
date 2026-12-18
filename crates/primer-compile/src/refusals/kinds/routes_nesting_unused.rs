#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 329;
pub(crate) const WRITTEN: &[&str] = &["RoutesNestingUnused"];

/// A row nested in a program that never calls `open`, the one change
/// that reads nesting.
pub const ROUTES_NESTING_UNUSED: Kind = Kind {
    id: "routes.nesting_unused",
    unit: Unit::Place,
    rule: "A row is nested, and nothing calls `open`. Nesting only says what `open` puts beneath a page.",
    fix: "Call `open(nav, path(\"<route>\"))` where the page should arrive with the ones beneath it, or write the row at the depth of the others.",
    wrong: wrong(
        main!(router_nesting!("  shop \"/shop\"\n    plan \"/shop/plan\"\n", "nav = push(nav, path(\"plan\"))")),
        "plan \"/shop/plan\"",
        0,
        Stage::Checking,
    ),
    right: main!(router_nesting!("  shop \"/shop\"\n    plan \"/shop/plan\"\n", "nav = open(nav, path(\"plan\"))")),
};
