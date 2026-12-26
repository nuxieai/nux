//! Lossless span-based source patching and unified diff formatting.
//!
//! Every [`FileEdit`] uses Primer's 1-based line / 1-based Unicode character
//! column [`Span`], converted to exact UTF-8 byte offsets via
//! [`primer_compile::byte_range`] (preserving `\r\n` and `\n` line endings and
//! all untouched comments and indentation).

use core::fmt;
use std::fmt::Write as _;

use primer_compile::byte_range;
use primer_compile::refusals::Edit;
use primer_compile::syntax::Span;

/// One replacement edit over a `.pr` file's source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdit {
    pub at: Span,
    pub text: String,
    /// Optional diagnostic or codemod rule identifier for reporting.
    pub label: Option<String>,
}

impl FileEdit {
    /// Creates an edit replacing `at` with `text`.
    pub fn new(at: Span, text: impl Into<String>) -> Self {
        Self { at, text: text.into(), label: None }
    }

    /// Attaches a rule or diagnostic label to this edit.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl From<Edit> for FileEdit {
    fn from(edit: Edit) -> Self {
        Self { at: edit.at, text: edit.text, label: None }
    }
}

impl From<&Edit> for FileEdit {
    fn from(edit: &Edit) -> Self {
        Self { at: edit.at, text: edit.text.clone(), label: None }
    }
}

/// Failure when validating or applying a strict batch of [`FileEdit`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// A span lies outside the file's lines or columns.
    OutOfBounds { at: Span },
    /// Two edits cover overlapping byte ranges (or insert conflicting text at
    /// the exact same point).
    Overlap { first: Span, second: Span },
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfBounds { at } => write!(
                f,
                "edit span {}:{}-{}:{} is out of bounds",
                at.start.line, at.start.column, at.end.line, at.end.column
            ),
            Self::Overlap { first, second } => write!(
                f,
                "overlapping edits at {}:{}-{}:{} and {}:{}-{}:{}",
                first.start.line,
                first.start.column,
                first.end.line,
                first.end.column,
                second.start.line,
                second.start.column,
                second.end.line,
                second.end.column
            ),
        }
    }
}

impl std::error::Error for PatchError {}

/// Outcome of applying a strict [`apply_edits`] pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchOutcome {
    pub text: String,
    pub applied: usize,
    pub changed: bool,
}

/// Outcome of applying a greedy [`apply_edits_best_effort`] pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BestEffortOutcome {
    pub text: String,
    pub applied: usize,
    pub skipped: usize,
    pub applied_labels: Vec<String>,
    pub changed: bool,
}

#[derive(Debug, Clone)]
struct ResolvedEdit {
    start: usize,
    end: usize,
    span: Span,
    text: String,
    label: Option<String>,
}

/// Validates and applies every edit in `edits` to `source`.
///
/// Identical edits (`(start, end, text)`) are deduplicated; any out-of-bounds
/// span or overlapping/conflicting edit fails closed with [`PatchError`].
pub fn apply_edits(source: &str, edits: &[FileEdit]) -> Result<PatchOutcome, PatchError> {
    if edits.is_empty() {
        return Ok(PatchOutcome { text: source.to_owned(), applied: 0, changed: false });
    }
    let mut resolved = Vec::with_capacity(edits.len());
    for edit in edits {
        let Some((start, end)) = byte_range(source, edit.at) else {
            return Err(PatchError::OutOfBounds { at: edit.at });
        };
        if start > end || end > source.len() {
            return Err(PatchError::OutOfBounds { at: edit.at });
        }
        resolved.push(ResolvedEdit {
            start,
            end,
            span: edit.at,
            text: edit.text.clone(),
            label: edit.label.clone(),
        });
    }
    resolved.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));

    let mut deduped: Vec<ResolvedEdit> = Vec::with_capacity(resolved.len());
    for edit in resolved {
        if let Some(prev) = deduped.last() {
            if prev.start == edit.start && prev.end == edit.end && prev.text == edit.text {
                continue;
            }
            let overlaps = if prev.start == prev.end && edit.start == edit.end {
                prev.start == edit.start
            } else {
                edit.start < prev.end
            };
            if overlaps {
                return Err(PatchError::Overlap { first: prev.span, second: edit.span });
            }
        }
        deduped.push(edit);
    }

    let text = splice_resolved(source, &deduped);
    let changed = text != source;
    Ok(PatchOutcome { text, applied: deduped.len(), changed })
}

/// Greedily applies the first maximal non-overlapping subset of valid edits,
/// skipping any out-of-bounds or conflicting edit so a subsequent compiler
/// pass can re-check and emit fresh edits.
pub fn apply_edits_best_effort(source: &str, edits: &[FileEdit]) -> BestEffortOutcome {
    if edits.is_empty() {
        return BestEffortOutcome {
            text: source.to_owned(),
            applied: 0,
            skipped: 0,
            applied_labels: Vec::new(),
            changed: false,
        };
    }

    let mut valid = Vec::with_capacity(edits.len());
    let mut skipped = 0usize;
    for edit in edits {
        match byte_range(source, edit.at) {
            Some((start, end)) if start <= end && end <= source.len() => {
                valid.push(ResolvedEdit {
                    start,
                    end,
                    span: edit.at,
                    text: edit.text.clone(),
                    label: edit.label.clone(),
                });
            }
            _ => {
                skipped = skipped.saturating_add(1);
            }
        }
    }
    valid.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));

    let mut chosen: Vec<ResolvedEdit> = Vec::with_capacity(valid.len());
    let mut applied_labels: Vec<String> = Vec::new();
    for edit in valid {
        if let Some(prev) = chosen.last() {
            if prev.start == edit.start && prev.end == edit.end && prev.text == edit.text {
                continue;
            }
            let overlaps = if prev.start == prev.end && edit.start == edit.end {
                prev.start == edit.start
            } else {
                edit.start < prev.end
            };
            if overlaps {
                skipped = skipped.saturating_add(1);
                continue;
            }
        }
        // Skip true no-op replacements so `applied` reflects actual mutations.
        if source.get(edit.start..edit.end) == Some(edit.text.as_str()) {
            continue;
        }
        if let Some(label) = &edit.label {
            applied_labels.push(label.clone());
        }
        chosen.push(edit);
    }

    let text = splice_resolved(source, &chosen);
    let changed = text != source;
    BestEffortOutcome {
        text,
        applied: chosen.len(),
        skipped,
        applied_labels,
        changed,
    }
}

fn splice_resolved(source: &str, edits: &[ResolvedEdit]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for edit in edits {
        if let Some(prefix) = source.get(cursor..edit.start) {
            out.push_str(prefix);
        }
        out.push_str(&edit.text);
        cursor = edit.end;
    }
    if let Some(tail) = source.get(cursor..) {
        out.push_str(tail);
    }
    out
}

/// Formats a compact unified diff between `before` and `after` for `path`.
/// Returns an empty string when `before == after`.
pub fn unified_diff(path: &str, before: &str, after: &str) -> String {
    if before == after {
        return String::new();
    }
    let old_lines: Vec<&str> = split_lines_preserve(before);
    let new_lines: Vec<&str> = split_lines_preserve(after);

    let mut prefix = 0usize;
    let min_len = old_lines.len().min(new_lines.len());
    while prefix < min_len && old_lines.get(prefix) == new_lines.get(prefix) {
        prefix = prefix.saturating_add(1);
    }

    let mut suffix = 0usize;
    while suffix.saturating_add(prefix) < min_len {
        let oi = old_lines.len().saturating_sub(suffix.saturating_add(1));
        let ni = new_lines.len().saturating_sub(suffix.saturating_add(1));
        if old_lines.get(oi) != new_lines.get(ni) {
            break;
        }
        suffix = suffix.saturating_add(1);
    }

    let context = 3usize;
    let old_start = prefix.saturating_sub(context);
    let old_end = old_lines
        .len()
        .saturating_sub(suffix)
        .saturating_add(context)
        .min(old_lines.len());
    let new_start = prefix.saturating_sub(context);
    let new_end = new_lines
        .len()
        .saturating_sub(suffix)
        .saturating_add(context)
        .min(new_lines.len());

    let old_count = old_end.saturating_sub(old_start);
    let new_count = new_end.saturating_sub(new_start);

    let mut out = String::new();
    let _ = writeln!(out, "--- a/{path}");
    let _ = writeln!(out, "+++ b/{path}");
    let _ = writeln!(
        out,
        "@@ -{},{} +{},{} @@",
        old_start.saturating_add(1),
        old_count,
        new_start.saturating_add(1),
        new_count
    );

    for line in old_lines.get(old_start..prefix).unwrap_or_default() {
        write_diff_line(&mut out, ' ', line);
    }
    let old_change_end = old_lines.len().saturating_sub(suffix);
    for line in old_lines.get(prefix..old_change_end).unwrap_or_default() {
        write_diff_line(&mut out, '-', line);
    }
    let new_change_end = new_lines.len().saturating_sub(suffix);
    for line in new_lines.get(prefix..new_change_end).unwrap_or_default() {
        write_diff_line(&mut out, '+', line);
    }
    for line in old_lines.get(old_change_end..old_end).unwrap_or_default() {
        write_diff_line(&mut out, ' ', line);
    }
    out
}

fn split_lines_preserve(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split_inclusive('\n').collect()
}

fn write_diff_line(out: &mut String, sigil: char, line: &str) {
    out.push(sigil);
    if let Some(stripped) = line.strip_suffix('\n') {
        out.push_str(stripped);
        out.push('\n');
    } else {
        out.push_str(line);
        out.push_str("\n\\ No newline at end of file\n");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use primer_compile::syntax::Pos;

    use super::*;

    fn sp(l1: u32, c1: u32, l2: u32, c2: u32) -> Span {
        Span::new(Pos::new(l1, c1), Pos::new(l2, c2))
    }

    #[test]
    fn applies_non_overlapping_unicode_edits_losslessly() {
        let src = "// café\nstate x = \"hi\"\nstate y = 1\n";
        let edits = [
            FileEdit::new(sp(2, 15, 2, 15), "  persist"),
            FileEdit::new(sp(3, 11, 3, 12), "42"),
        ];
        let out = apply_edits(src, &edits).expect("edits apply");
        assert!(out.changed);
        assert_eq!(out.applied, 2);
        assert_eq!(out.text, "// café\nstate x = \"hi\"  persist\nstate y = 42\n");
    }

    #[test]
    fn rejects_overlapping_edits_fail_closed() {
        let src = "state alpha = 1\n";
        let edits = [
            FileEdit::new(sp(1, 7, 1, 12), "beta"),
            FileEdit::new(sp(1, 10, 1, 13), "gamma"),
        ];
        assert!(matches!(apply_edits(src, &edits), Err(PatchError::Overlap { .. })));
    }

    #[test]
    fn deduplicates_identical_edits() {
        let src = "state x = 1\n";
        let e = FileEdit::new(sp(1, 11, 1, 12), "2");
        let out = apply_edits(src, &[e.clone(), e]).expect("deduped");
        assert_eq!(out.applied, 1);
        assert_eq!(out.text, "state x = 2\n");
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let src = "state a = 1\r\nstate b = 2\r\n";
        let edits = [FileEdit::new(sp(1, 11, 1, 12), "10")];
        let out = apply_edits(src, &edits).expect("crlf");
        assert_eq!(out.text, "state a = 10\r\nstate b = 2\r\n");
    }

    #[test]
    fn best_effort_skips_overlapping_and_out_of_bounds() {
        let src = "state alpha = 1\n";
        let edits = [
            FileEdit::new(sp(1, 7, 1, 12), "beta").with_label("first"),
            FileEdit::new(sp(1, 10, 1, 13), "gamma").with_label("overlap"),
            FileEdit::new(sp(99, 1, 99, 2), "oob").with_label("oob"),
        ];
        let out = apply_edits_best_effort(src, &edits);
        assert_eq!(out.applied, 1);
        assert_eq!(out.skipped, 2);
        assert_eq!(out.applied_labels, vec!["first".to_owned()]);
        assert_eq!(out.text, "state beta = 1\n");
    }

    #[test]
    fn unified_diff_renders_clean_hunk() {
        let diff = unified_diff("main.pr", "a\nb\nc\n", "a\nB\nc\n");
        assert!(diff.contains("--- a/main.pr\n"));
        assert!(diff.contains("+++ b/main.pr\n"));
        assert!(diff.contains("-b\n"));
        assert!(diff.contains("+B\n"));
    }

    #[test]
    fn unified_diff_preserves_crlf_and_missing_eof_newline() {
        let crlf_diff = unified_diff("main.pr", "-- test\r\n", "// test\r\n");
        assert!(crlf_diff.contains("--- a/main.pr\n"));
        assert!(crlf_diff.contains("--- test\r\n"));
        assert!(crlf_diff.contains("+// test\r\n"));

        let no_nl_diff = unified_diff("main.pr", "-- test", "// test");
        assert!(no_nl_diff.contains("--- test\n\\ No newline at end of file\n"));
        assert!(no_nl_diff.contains("+// test\n\\ No newline at end of file\n"));
    }
}
