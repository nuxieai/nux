//! Lightweight shared data model for compiled Primer editor maps, source
//! spans, keyable property metadata, and single-element lowering interfaces.
//!
//! This crate intentionally carries zero compiler, parser, type-checker,
//! refusal prose, SVG, Luau, or WGSL dependencies so browser runtimes such as
//! `editor_product_host` can consume precompiled builds without linking
//! `primer-compile`.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod json;
pub mod keyable;
pub mod lowering;
pub mod map;
pub mod span;

pub use json::json_string;
pub use map::RouteSurface;
pub use span::{Pos, Span, in_name, is_attribute_name, is_name, name_length, starts_name};

/// Minimal span and surface types matching `primer_compile::syntax::{Pos, RouteSurface, Span}`.
pub mod syntax {
    pub use crate::map::RouteSurface;
    pub use crate::span::{Pos, Span};
}

/// Keyable property metadata matching `primer_compile::words::{KeyableValueKind, KeyableProperty, KEYABLE_PROPERTIES, keyable_applies, keyable_properties}`.
pub mod words {
    pub use crate::keyable::{
        KEYABLE_PROPERTIES, KeyableProperty, KeyableValueKind, keyable_applies,
        keyable_properties,
    };
}
