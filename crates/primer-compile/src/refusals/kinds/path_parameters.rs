#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 308;
pub(crate) const WRITTEN: &[&str] = &["PathParamMissing", "PathParamExtra", "PathParamNumber"];

pub const PATH_PARAMETERS: Kind = Kind {
    id: "path.parameters",
    unit: Unit::Place,
    rule: "`path` gives a route each parameter its path names, in order, as text: `detail \"/detail/:id\"` takes `path(\"detail\", id)`.",
    fix: "Give `id`.",
    wrong: wrong(main!(router_detail!("path(\"detail\")")), "path(\"detail\")", 0, Stage::Checking),
    right: main!(router_detail!("path(\"detail\", \"a1\")")),
};
