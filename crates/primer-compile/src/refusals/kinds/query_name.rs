#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 335;

pub const QUERY_NAME: Kind = Kind {
    id: "query.name",
    unit: Unit::Place,
    rule: "`query` reads a value by a name written in quotes, as the address writes it.",
    fix: "Write the name: `query(e, \"code\")`.",
    wrong: wrong(main!(router_titled!("query(e, code)")), "code", 0, Stage::Checking),
    right: main!(router_titled!("query(e, \"code\")")),
};
