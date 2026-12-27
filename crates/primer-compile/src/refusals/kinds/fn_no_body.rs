#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 161;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["FnNoBody"];

/// PROPOSED: a `fn` with no body: nothing after its signature, or
/// anything there but `=`. The reader refuses it at `fn`.
pub const FN_NO_BODY: Kind = Kind {
    id: "fn.no_body",
    unit: Unit::Place,
    rule: "A `fn` is worked out from its body. What a host answers is a `source`.",
    fix: "Give it a body, or write what a host answers as a `source` and read it in the root.",
    wrong: wrong(main!("\
fn price(code: string): number

component App
  derive shown = 1
"), "fn", 0, Stage::Checking),
    right: main!("\
source price(code: string): number  needs server

component App
  resource price_now = price(code=\"SPRING\")
"),
};
