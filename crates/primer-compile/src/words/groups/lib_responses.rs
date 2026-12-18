#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 6;

pub(crate) const WORDS: &[Word] = &[
    word("submit", Place::Action, "Hands the server the person's answers, one value of a declared shape: `submit(answers)`. With rules, beneath `if valid(answers)`.", INTAKE),
    word("response", Place::Component, "Reads back the person's latest answers to a form this Experience submits, `none` until one is: `resource earlier: option<Intake> = response()`.", INTAKE),
];
