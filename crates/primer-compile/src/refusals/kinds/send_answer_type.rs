#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 84;
pub(crate) const WRITTEN: &[&str] = &["SendAnswerShape"];

/// PROPOSED: a send's answer type that is not a shape: an answer is a
/// record of fields, even when it is one value.
pub const SEND_ANSWER_TYPE: Kind = Kind {
    id: "send.answer_type",
    unit: Unit::Place,
    rule: "A send's answer is a shape, even for one value: the fields the other side answers with, `send server create_contact(email: string): Contact`.",
    fix: "Declare a shape with the fields the answer carries, one field for a single value, and name it after `:`.",
    wrong: wrong(main!("\
send server count(): number

component App
"), "number", 0, Stage::Checking),
    right: main!("\
shape Counted
  total: number

send server count(): Counted

component App
"),
};
