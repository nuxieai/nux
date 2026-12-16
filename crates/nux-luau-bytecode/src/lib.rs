#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]
#![allow(
    clippy::not_unsafe_ptr_arg_deref,
    clippy::useless_attribute,
    dead_code,
    dropping_references,
    irrefutable_let_patterns,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    unreachable_code,
    unreachable_patterns,
    unused_assignments,
    unused_imports,
    unused_mut,
    unused_parens,
    unused_unsafe,
    unused_variables
)]

extern crate alloc;

pub mod enums;
pub mod functions;
pub mod macros;
pub mod methods;
pub mod records;
#[cfg(test)]
mod rung7_tests;
#[cfg(test)]
mod rung8_tests;
#[cfg(test)]
mod sccp_tests;
pub mod type_aliases;
#[cfg(test)]
mod upstream_734_tests;
