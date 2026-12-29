//! Pure in-memory static codemod and auto-fix engine for Primer (`.pr`)
//! sources and Markdown ```` ```primer ```` code fences.
//!
//! Nothing in this crate reads the filesystem, clock, or environment, so the
//! exact same rewrite engine runs in `nux fix` / `nux migrate`, in
//! `nux-cloud-cli`, and inside WASM or database migration scripts with zero
//! drift.
//!
//! Architecture:
//! - [`patch`]: lossless span-to-byte patching (reusing
//!   [`primer_compile::byte_range`] and [`primer_compile::refusals::Edit`]),
//!   strict overlap rejection, best-effort multi-pass patching, and unified diff
//!   rendering.
//! - [`ast_edit`]: reusable Primer AST/line edit builders (`add_use_import`,
//!   `remove_use_import`, `delete_line`, `append_to_line`, `insert_lines_after`).
//! - [`markdown`]: fenced ```` ```primer ```` block extractor and rewriter
//!   (skipping `refused=` negative examples by default).
//! - [`fix`]: compiler-driven multi-pass auto-fixer collecting `write: Option<Edit>`
//!   from `primer-compile` refusals and warnings.
//! - [`codemod`] & [`mods`]: named versioned AST/token codemods with
//!   idempotency verification and structured [`ManualReview`] reporting.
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

pub mod ast_edit;
pub mod codemod;
pub mod fix;
pub mod markdown;
pub mod mods;
pub mod patch;
pub mod rename;

pub use codemod::{
    Codemod, FileChange, FileContext, FileTransform, ManualReview, MigrateError, MigrateOptions,
    MigrateReport, find_codemod, list_codemods, run_codemod,
};
pub use fix::{FixOptions, FixReport, fix_folder};
pub use markdown::{MarkdownBlock, MarkdownOptions, extract_primer_blocks};
pub use mods::{UnwrapSomeError, UnwrapSomeV1, unwrap_some_folder};
pub use patch::{
    BestEffortOutcome, FileEdit, PatchError, PatchOutcome, apply_edits, apply_edits_best_effort,
    unified_diff,
};
pub use rename::{
    AmbiguousCandidate, RenameOptions, RenameRefusal, RenameReport, SpreadConflict,
    check_spread_field_rename, rename_folder,
};
