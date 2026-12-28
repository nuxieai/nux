//! Versioned AST/token codemod trait, registry, runner, and reporting.
//!
//! Every named codemod implements [`Codemod`] as a pure in-memory function over
//! a file's parsed Primer AST (`primer_compile::syntax::Parsed`) and source
//! text, returning non-overlapping [`FileEdit`]s plus optional
//! [`ManualReview`] items whenever an upgrade requires human/agent judgment.

use core::fmt;
use std::fmt::Write as _;

use primer_compile::json_string;
use primer_compile::read;
use primer_compile::syntax::{Parsed, Span};

use crate::markdown::{MarkdownOptions, extract_primer_blocks, rewrite_markdown_blocks};
use crate::mods;
use crate::patch::{FileEdit, PatchError, apply_edits, unified_diff};

/// Read-only context handed to a [`Codemod`] for one `.pr` file (or extracted
/// Markdown ```` ```primer ```` block).
pub struct FileContext<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub parsed: &'a Parsed,
    pub all_files: &'a [(String, String)],
}

/// Output of running a [`Codemod`] on one `.pr` file or code fence.
#[derive(Debug, Clone, Default)]
pub struct FileTransform {
    pub edits: Vec<FileEdit>,
    pub reviews: Vec<ManualReview>,
}

/// Structured report for an ambiguous construct that a codemod intentionally
/// refuses to guess silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualReview {
    pub file: String,
    pub at: Span,
    pub code: &'static str,
    pub message: String,
    pub suggestion: Option<String>,
}

/// One modified file produced by [`crate::fix_folder`] or [`run_codemod`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Exact 0-based index into the caller's input `files` slice so write
    /// targets never depend on lossy display paths.
    pub index: usize,
    pub path: String,
    pub before: String,
    pub after: String,
    pub edits_applied: usize,
    pub labels: Vec<String>,
}

impl FileChange {
    /// Formats a unified diff for this file.
    pub fn diff(&self) -> String {
        unified_diff(&self.path, &self.before, &self.after)
    }
}

/// A named, deterministic, pure in-memory Primer codemod.
pub trait Codemod: Sync {
    /// Stable kebab-case identifier used on the CLI (e.g. `"syntax-fixes"`).
    fn id(&self) -> &'static str;
    /// Short one-line summary shown in `nux migrate --list`.
    fn summary(&self) -> &'static str;
    /// Detailed explanation of what the codemod rewrites and what it flags.
    fn description(&self) -> &'static str;
    /// Produces lossless edits and any manual-review diagnostics for `ctx`.
    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform;
}

/// Options for [`run_codemod`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MigrateOptions {
    /// Run a second pass against the complete migrated file set and fail with
    /// [`MigrateError::NotIdempotent`] if the second pass produces any edits.
    pub verify_idempotent: bool,
    /// Also extract and transform fenced ```` ```primer ```` blocks in `.md`
    /// files present in `files`.
    pub markdown: bool,
    /// Markdown block selection options (default skips `refused=` fences).
    pub markdown_options: MarkdownOptions,
    /// When `true`, normalize modified `.pr` files and Markdown Primer blocks
    /// through `primer-fmt` after applying codemod edits.
    pub format: bool,
}

/// Failure executing a [`Codemod`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrateError {
    /// A codemod emitted invalid or overlapping spans.
    Patch { file: String, error: PatchError },
    /// Running the codemod a second time on its own output produced more edits.
    NotIdempotent { file: String, second_pass_edits: usize },
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Patch { file, error } => write!(f, "{file}: {error}"),
            Self::NotIdempotent { file, second_pass_edits } => write!(
                f,
                "{file}: codemod is not idempotent (second pass emitted {second_pass_edits} edits)"
            ),
        }
    }
}

impl std::error::Error for MigrateError {}

/// Aggregated result of running [`run_codemod`] across a set of files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateReport {
    pub codemod_id: &'static str,
    pub files_scanned: usize,
    pub files: Vec<FileChange>,
    pub reviews: Vec<ManualReview>,
    pub markdown_blocks_scanned: usize,
    pub markdown_blocks_changed: usize,
}

impl MigrateReport {
    /// Total edits applied across all changed files.
    pub fn total_edits(&self) -> usize {
        self.files
            .iter()
            .fold(0usize, |acc, f| acc.saturating_add(f.edits_applied))
    }

    /// Formats the report as one JSON object string (no external serde dependency).
    pub fn to_json(&self, wrote: bool) -> String {
        let mut out = String::new();
        out.push('{');
        let _ = write!(
            out,
            "\"codemod\":{},\"wrote\":{},\"files_scanned\":{},\"files_changed\":{},\"total_edits\":{},\"markdown_blocks_scanned\":{},\"markdown_blocks_changed\":{},\"files\":[",
            json_string(self.codemod_id),
            wrote,
            self.files_scanned,
            self.files.len(),
            self.total_edits(),
            self.markdown_blocks_scanned,
            self.markdown_blocks_changed
        );
        for (i, file) in self.files.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"path\":{},\"edits_applied\":{}}}",
                json_string(&file.path),
                file.edits_applied
            );
        }
        out.push_str("],\"reviews\":[");
        for (i, review) in self.reviews.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let suggestion = match &review.suggestion {
                Some(s) => json_string(s),
                None => "null".to_owned(),
            };
            let _ = write!(
                out,
                "{{\"file\":{},\"code\":{},\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}},\"message\":{},\"suggestion\":{}}}",
                json_string(&review.file),
                json_string(review.code),
                review.at.start.line,
                review.at.start.column,
                review.at.end.line,
                review.at.end.column,
                json_string(&review.message),
                suggestion
            );
        }
        out.push_str("]}");
        out
    }
}

/// Lists every built-in registered codemod in deterministic order.
pub fn list_codemods() -> &'static [&'static dyn Codemod] {
    mods::ALL
}

/// Looks up a built-in codemod by its stable `id`.
pub fn find_codemod(id: &str) -> Option<&'static dyn Codemod> {
    mods::ALL.iter().copied().find(|m| m.id() == id)
}

/// Executes `codemod` over `files` (`(path, source)` pairs) in memory.
pub fn run_codemod(
    codemod: &dyn Codemod,
    files: &[(String, String)],
    options: MigrateOptions,
) -> Result<MigrateReport, MigrateError> {
    let mut files_scanned = 0usize;
    let mut changed_files = Vec::new();
    let mut reviews = Vec::new();
    let mut markdown_blocks_scanned = 0usize;
    let mut markdown_blocks_changed = 0usize;

    // Build the post-pass-1 snapshot across ALL files first so cross-file
    // idempotency verification sees the complete migrated project.
    let mut migrated_files: Vec<(String, String)> = files.to_vec();

    for (index, (path, source)) in files.iter().enumerate() {
        if path.ends_with(".pr") {
            files_scanned = files_scanned.saturating_add(1);
            let parsed = read(source);
            let ctx = FileContext { path, source, parsed: &parsed, all_files: files };
            let transform = codemod.transform_file(&ctx);
            reviews.extend(transform.reviews);

            let outcome = apply_edits(source, &transform.edits).map_err(|error| {
                MigrateError::Patch { file: path.clone(), error }
            })?;

            if outcome.changed {
                let final_text = if options.format {
                    primer_fmt::format_source(&outcome.text)
                } else {
                    outcome.text
                };
                if let Some(slot) = migrated_files.get_mut(index) {
                    slot.1 = final_text.clone();
                }
                let labels = transform
                    .edits
                    .iter()
                    .filter_map(|e| e.label.clone())
                    .collect();
                changed_files.push(FileChange {
                    index,
                    path: path.clone(),
                    before: source.clone(),
                    after: final_text,
                    edits_applied: outcome.applied,
                    labels,
                });
            }
        } else if options.markdown && path.ends_with(".md") {
            files_scanned = files_scanned.saturating_add(1);
            let blocks = extract_primer_blocks(source, options.markdown_options);
            markdown_blocks_scanned = markdown_blocks_scanned.saturating_add(blocks.len());
            let mut replacements = Vec::new();
            let mut total_block_edits = 0usize;
            let mut block_labels = Vec::new();

            for (idx, block) in blocks.iter().enumerate() {
                let virtual_path = format!("{path}#primer-block-{}", idx.saturating_add(1));
                let parsed = read(&block.source);
                let ctx = FileContext {
                    path: &virtual_path,
                    source: &block.source,
                    parsed: &parsed,
                    all_files: &[],
                };
                let transform = codemod.transform_file(&ctx);
                for mut review in transform.reviews {
                    review.file = path.clone();
                    review.at.start.line = review
                        .at
                        .start
                        .line
                        .saturating_add(block.start_line.saturating_sub(1));
                    review.at.end.line = review
                        .at
                        .end
                        .line
                        .saturating_add(block.start_line.saturating_sub(1));
                    reviews.push(review);
                }

                let outcome = apply_edits(&block.source, &transform.edits).map_err(|error| {
                    MigrateError::Patch { file: virtual_path.clone(), error }
                })?;

                if outcome.changed {
                    let final_block = if options.format {
                        primer_fmt::format_source(&outcome.text)
                    } else {
                        outcome.text
                    };
                    markdown_blocks_changed = markdown_blocks_changed.saturating_add(1);
                    total_block_edits = total_block_edits.saturating_add(outcome.applied);
                    block_labels.extend(transform.edits.iter().filter_map(|e| e.label.clone()));
                    replacements.push((idx, final_block));
                }
            }

            if !replacements.is_empty() {
                let after = rewrite_markdown_blocks(source, &blocks, &replacements);
                if after != *source {
                    if let Some(slot) = migrated_files.get_mut(index) {
                        slot.1 = after.clone();
                    }
                    changed_files.push(FileChange {
                        index,
                        path: path.clone(),
                        before: source.clone(),
                        after,
                        edits_applied: total_block_edits,
                        labels: block_labels,
                    });
                }
            }
        }
    }

    // Second pass over the complete migrated snapshot to verify idempotency.
    if options.verify_idempotent {
        for (path, source) in &migrated_files {
            if path.ends_with(".pr") {
                let parsed2 = read(source);
                let ctx2 = FileContext {
                    path,
                    source,
                    parsed: &parsed2,
                    all_files: &migrated_files,
                };
                let second = codemod.transform_file(&ctx2);
                let second_out = apply_edits(source, &second.edits).map_err(|error| {
                    MigrateError::Patch { file: path.clone(), error }
                })?;
                if second_out.changed {
                    return Err(MigrateError::NotIdempotent {
                        file: path.clone(),
                        second_pass_edits: second_out.applied,
                    });
                }
            } else if options.markdown && path.ends_with(".md") {
                let blocks = extract_primer_blocks(source, options.markdown_options);
                for (idx, block) in blocks.iter().enumerate() {
                    let virtual_path = format!("{path}#primer-block-{}", idx.saturating_add(1));
                    let parsed2 = read(&block.source);
                    let ctx2 = FileContext {
                        path: &virtual_path,
                        source: &block.source,
                        parsed: &parsed2,
                        all_files: &[],
                    };
                    let second = codemod.transform_file(&ctx2);
                    let second_out =
                        apply_edits(&block.source, &second.edits).map_err(|error| {
                            MigrateError::Patch { file: virtual_path.clone(), error }
                        })?;
                    if second_out.changed {
                        return Err(MigrateError::NotIdempotent {
                            file: virtual_path,
                            second_pass_edits: second_out.applied,
                        });
                    }
                }
            }
        }
    }

    changed_files.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.index.cmp(&b.index)));
    reviews.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.at.start.cmp(&b.at.start))
            .then_with(|| a.code.cmp(b.code))
    });

    Ok(MigrateReport {
        codemod_id: codemod.id(),
        files_scanned,
        files: changed_files,
        reviews,
        markdown_blocks_scanned,
        markdown_blocks_changed,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;
    use crate::ast_edit::append_to_line;

    /// A cross-file codemod that only changes `a.pr` once `b.pr` contains `// done`,
    /// proving that `--verify` checks idempotency against the full migrated file set.
    struct CrossFileNonIdempotent;

    impl Codemod for CrossFileNonIdempotent {
        fn id(&self) -> &'static str {
            "test-cross-file"
        }
        fn summary(&self) -> &'static str {
            ""
        }
        fn description(&self) -> &'static str {
            ""
        }
        fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
            if ctx.path == "b.pr" && !ctx.source.contains("// done") {
                return FileTransform {
                    edits: append_to_line(ctx.source, 1, "\n// done").into_iter().collect(),
                    reviews: Vec::new(),
                };
            }
            if ctx.path == "a.pr"
                && !ctx.source.contains("// saw-b")
                && ctx
                    .all_files
                    .iter()
                    .any(|(p, s)| p == "b.pr" && s.contains("// done"))
            {
                return FileTransform {
                    edits: append_to_line(ctx.source, 1, "\n// saw-b").into_iter().collect(),
                    reviews: Vec::new(),
                };
            }
            FileTransform::default()
        }
    }

    #[test]
    fn verify_idempotent_checks_against_complete_migrated_file_set() {
        let files = vec![
            ("a.pr".to_owned(), "// a\n".to_owned()),
            ("b.pr".to_owned(), "// b\n".to_owned()),
        ];
        let err = run_codemod(
            &CrossFileNonIdempotent,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect_err("must detect second-pass cross-file edit");
        assert!(matches!(err, MigrateError::NotIdempotent { file, .. } if file == "a.pr"));
    }
}
