//! Pure, deterministic, zero-config canonical formatter for Primer (`.pr`)
//! source files.
//!
//! Nothing in this crate reads the filesystem, clock, or environment, so the
//! exact same formatter runs in `nux fmt`, `primer-codemod`, `primer-writeback`,
//! and WASM (`/format-primer`) with zero drift.
//!
//! Canonical style rules:
//! - 2-space indentation, LF newlines, single trailing newline (empty if input
//!   contains only whitespace), no trailing whitespace on any line.
//! - Preserves all `//` comments (above lines, inside bracket continuations,
//!   and trailing file comments) and blank-line grouping (collapsing >1
//!   consecutive blank lines to 1).
//! - Preserves standalone `\r` inside literals/comments (only normalizing CRLF
//!   line endings to LF, matching `primer-compile/src/lines.rs::str::lines`).
//! - Keeps `use` / `export use` declarations on a single line (obeying
//!   `primer-compile`'s flat `use` grammar) with canonically sorted imports.
//! - Normalizes declaration/clause and operator spacing (`mutation`, `task`,
//!   `state`, `resource`, `on`, `fn`, `export`, `needs` capability patterns,
//!   attributes vs assignments, generics, ternaries, and pseudo-selectors).
//! - Deterministically wraps parenthesized/bracketed constructs (`(...)`,
//!   `[...]`) exceeding [`MAX_LINE_WIDTH`] (100 columns) while strictly obeying
//!   `primer-compile`'s bracket-continuation indentation rules (`inner <= above + 2`,
//!   zero blank lines inside continuations).
//! - Normalizes `match` layout: multi-line block form for >2 arms or long arms
//!   in whole-value positions; compact inline `{ ... }` for short 2-arm option
//!   matches.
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

mod format;
mod lex;
mod tree;

/// Default canonical soft line-width limit (columns) for wrapping bracketed
/// constructs (`(...)` and `[...]`) and expanding long inline `match` forms.
pub const MAX_LINE_WIDTH: usize = 100;

/// Options controlling [`format_source_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub max_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self { max_width: MAX_LINE_WIDTH }
    }
}

/// Output of formatting a single `.pr` source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatResult {
    pub formatted: String,
    pub changed: bool,
}

/// Formats `source` using the canonical zero-config Primer style.
pub fn format_source(source: &str) -> String {
    format_source_with_options(source, FormatOptions::default()).formatted
}

/// Formats `source` with explicit [`FormatOptions`], returning both the
/// formatted text and whether it differed from `source`.
pub fn format_source_with_options(source: &str, options: FormatOptions) -> FormatResult {
    let parsed_in = primer_compile::read(source);
    let formatted = if parsed_in.refusals.is_empty() {
        let candidate = format::format_document(source, options);
        if primer_compile::read(&candidate).refusals.is_empty() {
            candidate
        } else {
            normalize_line_endings_only(source)
        }
    } else if parsed_in
        .refusals
        .iter()
        .all(|refusal| refusal.id == "syntax.bad_indent")
    {
        // Recover cleanly when the only refusal is tab indentation: expand
        // leading tabs to 2 spaces and format canonically if that parses clean.
        let detabbed = expand_leading_tabs(source);
        if primer_compile::read(&detabbed).refusals.is_empty() {
            let candidate = format::format_document(&detabbed, options);
            if primer_compile::read(&candidate).refusals.is_empty() {
                candidate
            } else {
                normalize_line_endings_only(source)
            }
        } else {
            normalize_line_endings_only(source)
        }
    } else {
        // Avoid destructive token rewrites on refused source (such as
        // `comment.after_code` or foreign `{ ... }` blocks).
        normalize_line_endings_only(source)
    };

    let changed = formatted != source;
    FormatResult { formatted, changed }
}

/// Returns `true` when `source` already matches canonical formatting.
pub fn check_formatted(source: &str) -> bool {
    !format_source_with_options(source, FormatOptions::default()).changed
}

/// Formats a single logical Primer declaration/statement line (such as a span
/// rewritten by `primer-codemod`) at `indent_spaces` leading spaces, returning
/// the formatted text without a trailing newline.
pub fn format_line_snippet(line: &str, indent_spaces: usize) -> String {
    format::format_single_snippet(line, indent_spaces, FormatOptions::default())
}

fn expand_leading_tabs(source: &str) -> String {
    let lf = source.replace("\r\n", "\n");
    let mut out = String::with_capacity(lf.len());
    for (idx, line) in lf.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut rest_start = 0usize;
        for (byte_idx, ch) in line.char_indices() {
            match ch {
                ' ' => {
                    out.push(' ');
                    rest_start = byte_idx.saturating_add(1);
                }
                '\t' => {
                    out.push_str("  ");
                    rest_start = byte_idx.saturating_add(1);
                }
                _ => break,
            }
        }
        out.push_str(line.get(rest_start..).unwrap_or_default());
    }
    out
}

/// Normalizes CRLF line endings to LF, strips trailing horizontal spaces/tabs,
/// strips leading/trailing blank lines, and collapses >1 consecutive blank
/// lines without splitting standalone `\r` characters inside source content.
fn normalize_line_endings_only(source: &str) -> String {
    let lf = source.replace("\r\n", "\n");
    let lf = lf.strip_suffix('\r').unwrap_or(&lf);
    let lines: Vec<&str> = lf
        .split('\n')
        .map(|l| l.trim_end_matches([' ', '\t']))
        .collect();
    let mut start = 0usize;
    while lines
        .get(start)
        .is_some_and(|l| l.trim_matches([' ', '\t']).is_empty())
    {
        start = start.saturating_add(1);
    }
    let mut end = lines.len();
    while end > start
        && lines
            .get(end.saturating_sub(1))
            .is_some_and(|l| l.trim_matches([' ', '\t']).is_empty())
    {
        end = end.saturating_sub(1);
    }
    let Some(slice) = lines.get(start..end) else {
        return String::new();
    };
    if slice.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(source.len());
    let mut prev_blank = false;
    for line in slice {
        if line.trim_matches([' ', '\t']).is_empty() {
            if !prev_blank {
                out.push('\n');
                prev_blank = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
            prev_blank = false;
        }
    }
    out
}
