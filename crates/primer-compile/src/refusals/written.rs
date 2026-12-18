//! `Written` remedy variants shared by more than one refusal kind.
//!
//! A variant used by only one refusal kind lives in that kind's file under
//! `src/refusals/kinds/` as `pub(crate) const WRITTEN: &[&str]`.

pub(crate) const SHARED: &[&str] = &[
    "CallableRead",
    "SourceRead",
    "SourceCalled",
];
