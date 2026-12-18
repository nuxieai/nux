#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 7;

pub(crate) const WORDS: &[Word] = &[
    word(crate::library::UPDATE_CUSTOMER.1, Place::Action, "Writes the person's properties, one shape's fields, which a later `customer()` reads: `update_customer(Profile(goal=some(goal)))`.", CUSTOMER_WRITE),
    word(crate::library::UNSET_CUSTOMER.1, Place::Action, "Removes one or more properties of the person's by name, so a later `customer()` no longer reads them: `unset_customer([\"goal\"])`.", CUSTOMER_WRITE),
];
