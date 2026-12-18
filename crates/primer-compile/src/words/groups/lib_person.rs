#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 4;

pub(crate) const WORDS: &[Word] = &[
    word("track", Place::Action, "Records an event for her: `track(\"bought\")`, its properties one shape, `props=Bought(plan=plan)`. Kept with no connection and delivered once.", HOW_OFTEN),
];
