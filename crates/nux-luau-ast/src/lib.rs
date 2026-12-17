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
    dead_code,
    improper_ctypes_definitions,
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

pub mod arena;
#[cfg(test)]
mod ast_visitor_tests;
pub mod cst;
pub mod enums;
pub mod functions;
#[cfg(test)]
mod lexer_oracle_test;
#[cfg(test)]
mod lexer_tests;
pub mod macros;
pub mod methods;
#[cfg(test)]
mod parser_tests;
pub mod records;
pub mod rtti;
#[cfg(test)]
mod rung9_tests;
pub(crate) mod scratch;
pub mod testdata;
pub mod type_aliases;
pub mod visit;

pub static LUAU_TELEMETRY_PARSED_RETURN_TYPE_VARIADIC_WITH_TYPE_SUFFIX:
    core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
