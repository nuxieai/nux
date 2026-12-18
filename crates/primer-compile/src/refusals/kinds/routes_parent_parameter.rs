#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 328;
pub(crate) const WRITTEN: &[&str] = &["RoutesParentParameter"];

/// A nested row whose path lacks a parameter of the row it is nested
/// under: `open` could not fill the page beneath.
pub const ROUTES_PARENT_PARAMETER: Kind = Kind {
    id: "routes.parent_parameter",
    unit: Unit::Place,
    rule: "A nested row's path holds every parameter of the row it is under; this one lacks `:<name>`.",
    fix: "Add `:<name>` to the nested row's path, or move the row out from under it.",
    wrong: wrong(
        main!(router_nesting!("  shop \"/shop/:id\"\n    plan \"/plan\"\n", "nav = open(nav, path(\"plan\"))")),
        "\"/plan\"",
        0,
        Stage::Checking,
    ),
    right: main!(router_nesting!("  shop \"/shop/:id\"\n    plan \"/shop/:id/plan\"\n", "nav = open(nav, path(\"plan\", \"a1\"))")),
};
