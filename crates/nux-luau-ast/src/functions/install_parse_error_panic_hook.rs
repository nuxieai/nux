//! Historical compatibility shim for the old panic-based `ParseError` hook.
//!
//! `Parser` now propagates fatal parse errors via `Result<_, ParseError>`
//! without unwinding, so no process-wide panic hook is required.

/// No-op compatibility entry point; `Parser` no longer unwinds on `ParseError`.
pub fn install_parse_error_panic_hook() {}
