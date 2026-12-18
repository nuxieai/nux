#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 466;

/// A nested route row whose `surface=` differs from the row it is nested under.
pub const ROUTE_SURFACE_NESTED: Kind = Kind {
    id: "route.surface.nested",
    unit: Unit::Place,
    rule: "A nested route row must share the surface of the row it is nested under.",
    fix: "Give the nested route row the same `surface=` as its parent, or move the row out from under it.",
    wrong: wrong(
        main!(router_nesting!(
            "  shop \"/shop/:id\"\n    plan \"/shop/:id/plan\"  surface=\"web\"\n",
            "nav = open(nav, path(\"plan\", \"a1\"))"
        )),
        "surface=\"web\"",
        0,
        Stage::Checking,
    ),
    right: main!(router_nesting!(
        "  shop \"/shop/:id\"  surface=\"web\"\n    plan \"/shop/:id/plan\"  surface=\"web\"\n",
        "nav = open(nav, path(\"plan\", \"a1\"))"
    )),
};
