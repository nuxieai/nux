#![deny(unsafe_code)]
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
    clippy::approx_constant,
    dead_code,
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
    unused_variables
)]

extern crate alloc;

pub mod enums;
#[allow(unsafe_code)]
pub mod ffi;
pub mod functions;
pub mod macros;
pub mod methods;
pub mod records;
#[cfg(test)]
mod rung7_tests;
#[cfg(test)]
mod rung8_tests;
#[cfg(test)]
mod rung9_tests;
pub mod type_aliases;

pub use functions::compile::{
    compile_source, compile_source_bytes, compile_source_bytes_checked, CompileSourceError,
    SafeCompileOptions,
};
pub use nux_luau_ast::records::parse_options::ParseOptions;
pub use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
