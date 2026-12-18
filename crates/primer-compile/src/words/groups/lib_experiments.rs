#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const WORDS: &[Word] = &[
    word(crate::library::ASSIGNED.1, Place::Component, "Reads an experiment version: `assigned(\"headline\", split=\"72 18\", holdout=10)`. Held-out people read `none`.", EXPERIMENT_SPLIT),
];
