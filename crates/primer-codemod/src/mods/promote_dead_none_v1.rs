//! `promote-dead-none-v1` — explicit opt-in codemod promoting non-empty
//! `case none` arms inside exclusive mutation `then` handlers into
//! `else <action>_failed` handlers.
//!
//! Enforces the exact same exclusive-ownership and full lifted-binder
//! scope-safety checks as [`super::ErgonomicsV1`], and additionally guards
//! against existing `else` clauses, generated action name collisions, and
//! `case none` references to `let`s bound before the `match`.

use crate::codemod::{Codemod, FileContext, FileTransform};

/// Explicit opt-in codemod promoting dead `case none` arms into `else` handlers.
pub struct PromoteDeadNoneV1;

impl Codemod for PromoteDeadNoneV1 {
    fn id(&self) -> &'static str {
        "promote-dead-none-v1"
    }

    fn summary(&self) -> &'static str {
        "Promote exclusive mutation `then` non-empty `case none` arms into `else <action>_failed`."
    }

    fn description(&self) -> &'static str {
        "Opt-in behavior-changing migration for audited codebases: moves non-empty `case none` \
         arms inside exclusive mutation `then` handlers into `else <action>_failed` and rewrites \
         the `then` handler to accept the unwrapped answer shape, enforcing exclusive-ownership \
         and full lifted-binder scope-safety guards."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        super::ergonomics_v1::run_mutation_unwrap(ctx, true)
    }
}
