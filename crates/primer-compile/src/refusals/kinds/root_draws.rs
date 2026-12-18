#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 338;

pub const ROOT_DRAWS: Kind = Kind {
    id: "root.draws",
    unit: Unit::Place,
    rule: "The root's view lists the stack. What a person sees is drawn by the components its rows show.",
    fix: "Move this into the component a row shows.",
    wrong: wrong(
        main!(concat!(
            router_top!(),
            router_open!(),
            router_close!(),
            "  view\n    text \"Hi\"\n    for e in stack(nav) key=e.id\n      Paywall(close=close)\n",
            router_paywall!()
        )),
        "text \"Hi\"",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
