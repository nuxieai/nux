#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 496;

/// An invalid step, missing return path, unreachable step, unsupported
/// expression, or exceeded static bound inside an `export operation` body.
pub const OPERATION_BODY: Kind = Kind {
    id: "operation.body",
    unit: Unit::Place,
    rule: "Every path through an `export operation` must end with an expression of its declared return `shape`, use only bounded operation steps and expressions, and stay within step and host-call limits.",
    fix: "Return a value of the declared output shape on every branch and remove unsupported or unreachable steps.",
    wrong: wrong(
        main!("\
shape Out
  ok: boolean

export operation missing_return(flag: boolean): Out
  if flag
    Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
"),
        "missing_return",
        0,
        Stage::Checking,
    ),
    right: main!("\
shape Out
  ok: boolean

export operation with_return(flag: boolean): Out
  if flag
    Out(ok=true)
  else
    Out(ok=false)

event client started()

component App
  on started
    done
  action done
    exit
"),
};
