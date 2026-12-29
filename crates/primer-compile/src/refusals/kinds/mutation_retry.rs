#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 518;

/// `retry=` written on a `mutation`, which is never automatically retried.
pub const MUTATION_RETRY: Kind = Kind {
    id: "mutation.retry",
    unit: Unit::Place,
    rule: "A `mutation` may cause side effects and is never retried automatically; only a `resource` that asks a source takes `retry=backoff(...)`.",
    fix: "Remove `retry=` from the `mutation` and let the person retry explicitly from an action.",
    wrong: wrong(main!("\
shape Receipt
  ok: boolean

component App
  mutation bought: Receipt  retry=backoff(3, base=500ms, max=5s)
"), "retry=backoff(3, base=500ms, max=5s)", 0, Stage::Checking),
    right: main!("\
shape Receipt
  ok: boolean

component App
  mutation bought: Receipt
"),
};
