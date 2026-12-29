//! `unwrap-some-v1` — compiler-checked codemod removing provably redundant
//! `some(x)` wrappers at typed `option<T>` boundaries where Primer lifts plain
//! `T` values cleanly.
//!
//! Because many `some(...)` calls target imported shapes, externs, and host
//! widgets (whose optional parameter/prop types live in other files or external
//! packages), this codemod relies strictly on `primer-compile`'s type-checker
//! (`CheckOptions::collect_redundant_some = true`) rather than an unsound
//! AST-only heuristic:
//! - Never unwraps `case some(v)` patterns, `==`/`!=` operands, untyped
//!   `derive`/`let`/`state`, or `a ?? some(b)`.
//! - Preserves surrounding parentheses whenever `x` is a lower-precedence
//!   expression (`? :`, `??`, binary ops, unary `not`/`-`, `match`, lambda) or
//!   whenever a `//` comment sits inside the `some(...)` wrapper.
//! - Uses surgical wrapper-only edits so nested `some(Shape(a=some(1)))` calls
//!   unwrap in a single pass with zero overlap.
//! - Verifies post-edit compilation, strict idempotence (0 remaining redundant
//!   `some(...)` calls), and empty semantic diff (`primer_compile::diff`) when
//!   run via [`unwrap_some_folder`] with verification enabled.

use core::fmt;
use std::collections::BTreeMap;

use primer_compile::diff::{SemanticDiff, diff_programs};
use primer_compile::refusals::Refused;
use primer_compile::syntax::{Pos, Span};
use primer_compile::{CheckOptions, RedundantSome, byte_range, check_with_options};

use crate::codemod::{Codemod, FileChange, FileContext, FileTransform, ManualReview, MigrateReport};
use crate::patch::{FileEdit, PatchError, apply_edits};

/// Compiler-checked codemod unwrapping provably redundant `some(x)` wrappers.
pub struct UnwrapSomeV1;

impl Codemod for UnwrapSomeV1 {
    fn id(&self) -> &'static str {
        "unwrap-some-v1"
    }

    fn summary(&self) -> &'static str {
        "Unwrap provably redundant `some(x)` wrappers at compiler-checked typed `option<T>` boundaries."
    }

    fn description(&self) -> &'static str {
        "Type-checks the Primer folder with `collect_redundant_some` enabled and removes `some(...)` \
         only at typed `option<T>` boundaries that lift plain values cleanly (component props, host \
         widget props, shapes, function/action/extern arguments, assignments, typed `let`, server \
         answers, and `map` bodies), preserving `case some(v)`, `==`/`!=`, untyped `derive`/`let`, \
         `a ?? some(b)`, operator precedence, and comments."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let fallback_single = [(ctx.path.to_owned(), ctx.source.to_owned())];
        let all_files: &[(String, String)] = if ctx.all_files.is_empty() {
            &fallback_single
        } else {
            ctx.all_files
        };
        let pr_files: Vec<(&str, &str)> = all_files
            .iter()
            .filter(|(p, _)| p.ends_with(".pr"))
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        if pr_files.is_empty() {
            return FileTransform::default();
        }
        let root = if pr_files.iter().any(|(p, _)| *p == "main.pr" || p.ends_with("/main.pr")) {
            pr_files
                .iter()
                .find(|(p, _)| *p == "main.pr")
                .or_else(|| pr_files.iter().find(|(p, _)| p.ends_with("/main.pr")))
                .map_or("main", |(p, _)| p.strip_suffix(".pr").unwrap_or(p))
        } else {
            ctx.path.strip_suffix(".pr").unwrap_or(ctx.path)
        };
        let opts = CheckOptions {
            verify_edits: false,
            collect_redundant_some: true,
            ..CheckOptions::default()
        };
        let owned_pr_files: Vec<(String, String)> = pr_files
            .iter()
            .map(|(p, s)| ((*p).to_owned(), (*s).to_owned()))
            .collect();
        let Ok(report) = unwrap_some_folder(&owned_pr_files, root, opts, false, false) else {
            return FileTransform {
                edits: Vec::new(),
                reviews: vec![ManualReview {
                    file: ctx.path.to_owned(),
                    at: Span::default(),
                    code: "unwrap_some_v1.check_failed",
                    message: "folder did not check cleanly under default options; run `nux migrate unwrap-some-v1 <folder>` (with `nux.toml` / `--lib` dependencies) for compiler-checked unwrapping".to_owned(),
                    suggestion: Some("Run `nux migrate unwrap-some-v1 <folder> --diff --verify`.".to_owned()),
                }],
            };
        };
        let Some(change) = report.files.into_iter().find(|c| c.path == ctx.path) else {
            return FileTransform::default();
        };
        if change.after == ctx.source {
            return FileTransform::default();
        }
        let full_span = Span::new(
            Pos::new(1, 1),
            advance_pos(ctx.source, 0, Pos::new(1, 1), ctx.source.len()),
        );
        let edits = vec![FileEdit::new(full_span, change.after).with_label("unwrap-some-v1")];
        FileTransform { edits, reviews: Vec::new() }
    }
}

/// Failure executing [`unwrap_some_folder`].
#[derive(Debug, Clone)]
pub enum UnwrapSomeError {
    /// The input folder failed to type-check before migration.
    BeforeCompileRefused(Box<Refused>),
    /// Applying generated edits to a source file failed.
    Patch { file: String, error: PatchError },
    /// The migrated folder failed post-migration verification compilation.
    PostCompileRefused(Box<Refused>),
    /// A second compiler-checked pass still reported redundant `some(...)` wrappers.
    NotIdempotent { remaining: usize },
    /// Post-migration semantic diff was non-empty (unexpected behavioral change).
    SemanticDrift(Box<SemanticDiff>),
}

impl fmt::Display for UnwrapSomeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeCompileRefused(_) => {
                write!(f, "folder failed to compile before running `unwrap-some-v1`")
            }
            Self::Patch { file, error } => write!(f, "{file}: {error}"),
            Self::PostCompileRefused(_) => {
                write!(f, "`unwrap-some-v1` verification failed: migrated folder refused to compile")
            }
            Self::NotIdempotent { remaining } => write!(
                f,
                "`unwrap-some-v1` is not idempotent ({remaining} redundant `some(...)` call(s) remain on second pass)"
            ),
            Self::SemanticDrift(diff) => write!(
                f,
                "`unwrap-some-v1` verification failed: semantic diff is non-empty:\n{}",
                diff.text()
            ),
        }
    }
}

impl std::error::Error for UnwrapSomeError {}

/// Runs compiler-checked `unwrap-some-v1` across a full Primer folder in memory.
///
/// Supports external libraries (`check_options.external`), `nux.toml` catalog /
/// budget / host features / capabilities, optional `primer-fmt` normalization,
/// and full verification (post-compile + strict idempotence + empty
/// `SemanticDiff`).
pub fn unwrap_some_folder(
    files: &[(String, String)],
    root: &str,
    check_options: CheckOptions<'_>,
    verify: bool,
    format: bool,
) -> Result<MigrateReport, UnwrapSomeError> {
    let before_handed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect();
    let opts = CheckOptions {
        verify_edits: false,
        collect_redundant_some: true,
        ..check_options
    };
    let before_checked = check_with_options(&before_handed, opts, root)
        .map_err(|r| UnwrapSomeError::BeforeCompileRefused(Box::new(r)))?;

    // Converge compiler-checked edits while wrapper removals make strict
    // byte-length progress (capped past the compiler's max nesting depth of
    // 128) so arbitrarily deep valid nested optional collections (such as
    // `some([some([…])])` or `some(map(xs, x => some(x)))`) converge in a
    // single migration run.
    const MAX_CONVERGENCE_PASSES: usize = 256;
    let mut current_files: Vec<(String, String)> = files.to_vec();
    let mut edits_per_file: BTreeMap<usize, usize> = BTreeMap::new();
    let files_scanned = files.iter().filter(|(p, _)| p.ends_with(".pr")).count();
    let mut prev_total_bytes: usize = current_files.iter().map(|(_, s)| s.len()).sum();

    for pass in 0..MAX_CONVERGENCE_PASSES {
        let pass_checked;
        let checked_ref = if pass == 0 {
            &before_checked
        } else {
            let cur_handed: Vec<(&str, &str)> = current_files
                .iter()
                .map(|(path, source)| (path.as_str(), source.as_str()))
                .collect();
            pass_checked = check_with_options(&cur_handed, opts, root)
                .map_err(|r| UnwrapSomeError::PostCompileRefused(Box::new(r)))?;
            &pass_checked
        };

        let mut by_handed: BTreeMap<usize, Vec<&RedundantSome>> = BTreeMap::new();
        for item in &checked_ref.redundant_somes {
            let Some(src_file) = checked_ref.files.get(item.file.0) else {
                continue;
            };
            if src_file.is_library() {
                continue;
            }
            by_handed.entry(src_file.handed).or_default().push(item);
        }
        if by_handed.is_empty() {
            break;
        }

        let mut any_changed = false;
        for (handed_idx, items) in by_handed {
            let Some((path, cur_source)) = current_files.get(handed_idx) else {
                continue;
            };
            let (edits, applied_wrappers) = build_file_edits(cur_source, &items);
            if edits.is_empty() {
                continue;
            }
            let outcome = apply_edits(cur_source, &edits).map_err(|error| UnwrapSomeError::Patch {
                file: path.clone(),
                error,
            })?;
            if outcome.changed {
                any_changed = true;
                if let Some(slot) = current_files.get_mut(handed_idx) {
                    slot.1 = outcome.text;
                }
                let entry = edits_per_file.entry(handed_idx).or_insert(0);
                *entry = entry.saturating_add(applied_wrappers);
            }
        }
        let next_total_bytes: usize = current_files.iter().map(|(_, s)| s.len()).sum();
        if !any_changed || next_total_bytes >= prev_total_bytes {
            break;
        }
        prev_total_bytes = next_total_bytes;
    }

    let mut after_files = current_files;
    let mut changed_files: Vec<FileChange> = Vec::new();
    for (handed_idx, edit_count) in edits_per_file {
        let Some((path, before_source)) = files.get(handed_idx) else {
            continue;
        };
        let Some((_, after_raw)) = after_files.get(handed_idx) else {
            continue;
        };
        let final_text = if format {
            primer_fmt::format_source(after_raw)
        } else {
            after_raw.clone()
        };
        if final_text == *before_source {
            continue;
        }
        if let Some(slot) = after_files.get_mut(handed_idx) {
            slot.1 = final_text.clone();
        }
        changed_files.push(FileChange {
            index: handed_idx,
            path: path.clone(),
            before: before_source.clone(),
            after: final_text,
            edits_applied: edit_count,
            labels: vec!["unwrap-some-v1".to_owned(); edit_count],
        });
    }

    if verify && !changed_files.is_empty() {
        let after_handed: Vec<(&str, &str)> = after_files
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        let after_checked = check_with_options(&after_handed, opts, root)
            .map_err(|r| UnwrapSomeError::PostCompileRefused(Box::new(r)))?;
        if !after_checked.redundant_somes.is_empty() {
            return Err(UnwrapSomeError::NotIdempotent {
                remaining: after_checked.redundant_somes.len(),
            });
        }
        let semantic_diff = diff_programs(&before_checked, &after_checked);
        if !semantic_diff.is_empty() {
            return Err(UnwrapSomeError::SemanticDrift(Box::new(semantic_diff)));
        }
    }

    changed_files.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.index.cmp(&b.index)));

    Ok(MigrateReport {
        codemod_id: "unwrap-some-v1",
        files_scanned,
        files: changed_files,
        reviews: Vec::new(),
        markdown_blocks_scanned: 0,
        markdown_blocks_changed: 0,
    })
}

/// Converts compiler-verified [`RedundantSome`] spans for one file into
/// surgical, non-overlapping wrapper edits and the exact count of wrappers
/// scheduled in this pass (handling nested `some(...)`, multiline indented
/// arguments like `some(\n  [...]\n)`, parenthesized inner expressions like
/// `some((x).field)`, comments, and operator-precedence safety).
pub(crate) fn build_file_edits(source: &str, items: &[&RedundantSome]) -> (Vec<FileEdit>, usize) {
    // Track byte ranges of multiline `some(...)` calls replaced in a single
    // dedented edit during this pass; any nested `some(...)` inside such a range
    // is deferred to the next convergence pass so edits never overlap and
    // wrapper counts stay exact.
    let mut deferred_ranges: Vec<(usize, usize)> = Vec::new();
    let mut resolved: Vec<(&RedundantSome, usize, usize)> = items
        .iter()
        .filter_map(|item| {
            let (s, e) = byte_range(source, item.call_span)?;
            Some((*item, s, e))
        })
        .collect();
    // Process outermost spans first so a multiline outer wrapper claims its
    // interior before any nested inner wrapper inside it.
    resolved.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.cmp(&a.2)));

    let mut edits = Vec::new();
    let mut scheduled = 0usize;
    for (item, call_start, call_end) in resolved {
        if deferred_ranges
            .iter()
            .any(|&(outer_start, outer_end)| call_start >= outer_start && call_end <= outer_end)
        {
            continue;
        }
        let Some(call_slice) = source.get(call_start..call_end) else {
            continue;
        };
        if !call_slice.starts_with("some") || !call_slice.ends_with(')') {
            continue;
        }
        // Locate the opening `(` of `some(...)`, skipping any whitespace after `some`.
        let Some(after_some) = call_slice.get(4..) else {
            continue;
        };
        let ws_after_some = after_some.len().saturating_sub(after_some.trim_start().len());
        let open_paren_rel = 4usize.saturating_add(ws_after_some);
        if call_slice.as_bytes().get(open_paren_rel) != Some(&b'(') {
            continue;
        }
        let after_open = open_paren_rel.saturating_add(1);
        let before_close = call_slice.len().saturating_sub(1);
        if after_open > before_close {
            continue;
        }
        let Some(arg_raw) = call_slice.get(after_open..before_close) else {
            continue;
        };

        // Preserve parentheses if the inner expression has lower precedence OR
        // if any `//` comment resides inside the wrapper around the inner span.
        let wrapper_has_comment = arg_raw.trim_start().starts_with("//")
            || byte_range(source, item.inner_span).is_some_and(|(inner_start, inner_end)| {
                let open_abs = call_start.saturating_add(after_open);
                let close_abs = call_start.saturating_add(before_close);
                let before_has = inner_start >= open_abs
                    && source
                        .get(open_abs..inner_start)
                        .is_some_and(|s| s.contains("//"));
                let after_has = inner_end <= close_abs
                    && source
                        .get(inner_end..close_abs)
                        .is_some_and(|s| s.contains("//"));
                before_has || after_has
            });

        let lead_ws = arg_raw.len().saturating_sub(arg_raw.trim_start().len());
        let trail_ws = arg_raw.len().saturating_sub(arg_raw.trim_end().len());
        let prefix_end_rel = after_open.saturating_add(lead_ws);
        let suffix_start_rel = before_close.saturating_sub(trail_ws);
        if prefix_end_rel > suffix_start_rel {
            continue;
        }
        let leading_slice = arg_raw.get(..lead_ws).unwrap_or("");
        let inner_trimmed = call_slice.get(prefix_end_rel..suffix_start_rel).unwrap_or("");
        let multiline_wrapper = leading_slice.contains('\n') && inner_trimmed.contains('\n');

        if !item.needs_parens && !wrapper_has_comment && multiline_wrapper {
            if let Some(dedented) = build_multiline_dedented_replacement(
                source,
                call_start,
                call_end,
                prefix_end_rel,
                suffix_start_rel,
            ) {
                deferred_ranges.push((call_start, call_end));
                edits.push(FileEdit::new(item.call_span, dedented).with_label("unwrap-some-v1"));
                scheduled = scheduled.saturating_add(1);
                continue;
            }
            // Unsafe to dedent cleanly: delete only `some` and retain `(...)`.
            let open_pos = advance_pos(source, call_start, item.call_span.start, open_paren_rel);
            edits.push(
                FileEdit::new(Span::new(item.call_span.start, open_pos), "")
                    .with_label("unwrap-some-v1"),
            );
            scheduled = scheduled.saturating_add(1);
            continue;
        }

        if item.needs_parens || wrapper_has_comment {
            // Delete only `some` (and any spaces before `(`), keeping `(...)` intact.
            let open_pos = advance_pos(source, call_start, item.call_span.start, open_paren_rel);
            edits.push(
                FileEdit::new(Span::new(item.call_span.start, open_pos), "")
                    .with_label("unwrap-some-v1"),
            );
            scheduled = scheduled.saturating_add(1);
        } else {
            // Surgical prefix + suffix deletion leaves the inner argument bytes untouched,
            // so nested `some(...)` calls inside `arg_raw` never overlap!
            let prefix_end_pos =
                advance_pos(source, call_start, item.call_span.start, prefix_end_rel);
            let suffix_start_pos =
                advance_pos(source, call_start, item.call_span.start, suffix_start_rel);
            edits.push(
                FileEdit::new(Span::new(item.call_span.start, prefix_end_pos), "")
                    .with_label("unwrap-some-v1"),
            );
            edits.push(
                FileEdit::new(Span::new(suffix_start_pos, item.call_span.end), "")
                    .with_label("unwrap-some-v1"),
            );
            scheduled = scheduled.saturating_add(1);
        }
    }
    (edits, scheduled)
}

/// Builds a single linear-time dedented replacement string for a multiline
/// `some(\n  <expr>\n)` argument so removing the outer wrapper preserves
/// Primer's strict 2-space indentation. Returns `None` (falling back to keeping
/// parentheses) whenever dedenting cannot be proven indentation-safe:
/// - inner expression contains backticks (template literals may span lines),
/// - `delta == 0` or inner first line does not start with spaces,
/// - any non-closing continuation line would dedent to or above `outer_indent`,
/// - any closing line would dedent above `outer_indent`,
/// - the line after the closing `)` continues with a non-trivial token or the
///   next non-blank line outside the wrapper would jump more than 2 spaces past
///   the dedented final line.
fn build_multiline_dedented_replacement(
    source: &str,
    call_start: usize,
    call_end: usize,
    inner_start_rel: usize,
    inner_end_rel: usize,
) -> Option<String> {
    let inner_abs_start = call_start.checked_add(inner_start_rel)?;
    let inner_abs_end = call_start.checked_add(inner_end_rel)?;
    let inner = source.get(inner_abs_start..inner_abs_end)?;
    if inner.contains('`') {
        return None;
    }

    let outer_line_start = source
        .get(..call_start)?
        .rfind('\n')
        .map_or(0, |i| i.saturating_add(1));
    let outer_line = source.get(outer_line_start..call_start)?;
    let outer_indent = outer_line.bytes().take_while(|&b| b == b' ').count();

    let inner_first_line_start = source
        .get(..inner_abs_start)?
        .rfind('\n')
        .map_or(0, |i| i.saturating_add(1));
    let inner_prefix = source.get(inner_first_line_start..inner_abs_start)?;
    if !inner_prefix.bytes().all(|b| b == b' ') {
        return None;
    }
    let inner_indent = inner_prefix.len();
    let delta = inner_indent.checked_sub(outer_indent)?;
    if delta == 0 {
        return None;
    }

    let mut out = String::with_capacity(inner.len());
    let mut lines = inner.split('\n');
    let first_line = lines.next()?;
    out.push_str(first_line);
    let mut last_line_indent = outer_indent;

    for line in lines {
        out.push('\n');
        let line_no_cr = line.strip_suffix('\r').unwrap_or(line);
        let has_cr = line.ends_with('\r');
        if line_no_cr.trim().is_empty() {
            out.push_str(line);
            continue;
        }
        let spaces = line_no_cr.bytes().take_while(|&b| b == b' ').count();
        let new_indent = spaces.checked_sub(delta)?;
        let rest = line_no_cr.get(spaces..)?;
        let starts_with_closer = rest.starts_with(']') || rest.starts_with(')') || rest.starts_with('}');
        if starts_with_closer {
            if new_indent < outer_indent {
                return None;
            }
        } else if new_indent <= outer_indent {
            return None;
        }
        last_line_indent = new_indent;
        out.push_str(line_no_cr.get(delta..)?);
        if has_cr {
            out.push('\r');
        }
    }

    // Verify the boundary immediately following `call_end` so dedenting the
    // final line cannot create a >2-space indentation jump into the next line.
    let after_call = source.get(call_end..)?;
    let rest_of_line_end = after_call.find('\n').unwrap_or(after_call.len());
    let rest_of_line = after_call.get(..rest_of_line_end)?.trim_end_matches('\r');
    let rest_after_next_nl = if rest_of_line_end < after_call.len() {
        after_call.get(rest_of_line_end.saturating_add(1)..)?
    } else {
        ""
    };
    let next_non_blank_indent = rest_after_next_nl.split('\n').find_map(|l| {
        let trimmed = l.trim_end_matches('\r');
        let rest = trimmed.trim_start();
        if rest.is_empty() || rest.starts_with("//") {
            None
        } else {
            Some(trimmed.bytes().take_while(|&b| b == b' ').count())
        }
    });
    if let Some(next_indent) = next_non_blank_indent {
        if next_indent > last_line_indent.saturating_add(2) {
            return None;
        }
    }
    // If anything beyond closing punctuation / comma / comment trails on the
    // same line after `)`, keep parentheses unless the next line fits safely.
    let rest_trimmed = rest_of_line.trim();
    let simple_trailer = rest_trimmed.is_empty()
        || rest_trimmed.starts_with("//")
        || rest_trimmed
            .chars()
            .all(|c| matches!(c, ',' | ')' | ']' | '}' | ' ' | '\t'));
    if !simple_trailer {
        return None;
    }

    Some(out)
}

/// Advances a 1-based Primer [`Pos`] starting at `base_byte` by `rel_bytes`
/// bytes inside `source`, matching `primer_compile::byte_range` (`\r\n` counts
/// as a single line break; columns count Unicode scalar values).
fn advance_pos(source: &str, base_byte: usize, start: Pos, rel_bytes: usize) -> Pos {
    let end_byte = base_byte.saturating_add(rel_bytes);
    let Some(slice) = source.get(base_byte..end_byte) else {
        return start;
    };
    let mut line = start.line;
    let mut column = start.column;
    let mut chars = slice.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            column = 1;
        } else {
            column = column.saturating_add(1);
        }
    }
    Pos::new(line, column)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;
    use primer_compile::{CatalogSpec, ExternalPackages};

    #[test]
    fn unwrap_some_folder_unwraps_typed_boundaries_and_preserves_necessary_some() {
        let ui_lib = "\
export tag ui-card host=\"app-ui\"
  title: string
  subtitle: option<string>
  drawer_open: option<boolean>
  count: option<number>
";
        let main_pr = "\
use ui-card from \"app/ui\"

shape Inner
  note: option<string>

shape Outer
  inner: option<Inner>
  label: option<string>

fn helper(v: option<string>): option<string> = some(v ?? \"fallback\")
fn map_opt(): option<string>[] = map([\"x\", \"y\"], x => some(x))

export operation check_op(): Inner
  let typed_l: option<string> = some(\"typed-let\")
  Inner(note=typed_l)

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Panel

component Badge
  props
    caption: option<string>
  derive shown = caption ?? \"\"
  view
    text shown

component Panel
  state opt: option<string> = some(\"init\")
  state cond = true
  state text_val = \"hi\"
  state kept = some(\"untyped-state\")
  derive untyped_d = some(\"untyped-derive\")
  derive eq_check = opt == some(\"init\")
  derive neq_check = some(\"init\") != opt
  derive coalesce_keep = opt ?? some(\"fallback\")
  derive matched_val = match opt { case some(v) => v, case none => \"none\" }
  derive nested = Outer(inner=some(Inner(note=some(\"deep\"))), label=some(cond ? \"a\" : \"b\"))
  derive mapped = map_opt()

  action act
    opt = some(\"updated\")
    let untyped_l = some(\"untyped-let\")
    let _called = helper(some(\"arg\"))
    let _use_untyped = untyped_l == some(\"untyped-let\")

  view
    column
      Badge(caption=some(\"cap\"))
      ui-card title=\"MRR\" subtitle=some(\"sub\") drawer_open=some(text_val != \"\") count=some(-1)
      text matched_val
";
        let external = ExternalPackages {
            prefixes: &["app"],
            modules: &[("app/ui", ui_lib)],
            ..ExternalPackages::default()
        };
        let opts = CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        };
        let files = vec![("main.pr".to_owned(), main_pr.to_owned())];
        let report = unwrap_some_folder(&files, "main", opts, true, false).unwrap_or_else(|e| {
            if let UnwrapSomeError::BeforeCompileRefused(r) | UnwrapSomeError::PostCompileRefused(r) = &e {
                panic!("unwrap_some_folder failed: {e}\n{}", r.text(&[("main.pr", main_pr)]));
            }
            panic!("unwrap_some_folder failed: {e}");
        });

        assert_eq!(report.files.len(), 1);
        let after = &report.files[0].after;

        // Provably redundant `some(...)` at typed boundaries are unwrapped:
        assert!(after.contains("state opt: option<string> = \"init\""), "{after}");
        assert!(after.contains("Outer(inner=Inner(note=\"deep\"), label=(cond ? \"a\" : \"b\"))"), "{after}");
        assert!(after.contains("map([\"x\", \"y\"], x => x)"), "{after}");
        assert!(after.contains("opt = \"updated\""), "{after}");
        assert!(after.contains("let typed_l: option<string> = \"typed-let\""), "{after}");
        assert!(after.contains("helper(\"arg\")"), "{after}");
        assert!(after.contains("Badge(caption=\"cap\")"), "{after}");
        assert!(
            after.contains("ui-card title=\"MRR\" subtitle=\"sub\" drawer_open=(text_val != \"\") count=(-1)"),
            "{after}"
        );
        assert!(
            after.contains("fn helper(v: option<string>): option<string> = (v ?? \"fallback\")"),
            "{after}"
        );

        // Necessary `some(...)` calls are strictly preserved:
        assert!(after.contains("state kept = some(\"untyped-state\")"), "{after}");
        assert!(after.contains("derive untyped_d = some(\"untyped-derive\")"), "{after}");
        assert!(after.contains("derive eq_check = opt == some(\"init\")"), "{after}");
        assert!(after.contains("derive neq_check = some(\"init\") != opt"), "{after}");
        assert!(after.contains("derive coalesce_keep = opt ?? some(\"fallback\")"), "{after}");
        assert!(after.contains("case some(v) => v"), "{after}");
        assert!(after.contains("let untyped_l = some(\"untyped-let\")"), "{after}");

        // Second pass is strictly idempotent (zero changes):
        let files2 = vec![("main.pr".to_owned(), after.clone())];
        let report2 = unwrap_some_folder(&files2, "main", opts, true, false)
            .expect("second pass must succeed");
        assert!(report2.files.is_empty(), "second pass must emit 0 changes: {report2:?}");
    }

    #[test]
    fn unwrap_some_preserves_balanced_parens_and_comments() {
        let src = "\
shape Boxed
  val: string

shape Holder
  a: option<string>
  b: option<string>
  c: option<number>

component App
  state b = Boxed(val=\"ok\")
  state n = 2
  derive h = Holder(
    a=some((b).val),
    b=some(
      // keep this comment
      \"noted\"
    ),
    c=some((n + 1) * 2)
  )
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = unwrap_some_folder(&files, "main", CheckOptions::default(), true, false)
            .unwrap_or_else(|e| panic!("failed: {e}"));
        let after = &report.files[0].after;
        assert!(after.contains("a=(b).val"), "{after}");
        assert!(after.contains("// keep this comment"), "{after}");
        assert!(after.contains("c=((n + 1) * 2)"), "{after}");
    }

    #[test]
    fn unwrap_some_converges_on_nested_optional_collections_and_maps() {
        let src = "\
fn opt_mapped(xs: string[]): option<option<string>[]> = some(map(xs, x => some(x)))

component App
  state xs: option<option<string>[]> = some([some(\"a\"), none])
  state src_list: string[] = [\"x\", \"y\"]
  derive mapped = opt_mapped(src_list)
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = unwrap_some_folder(&files, "main", CheckOptions::default(), true, false)
            .unwrap_or_else(|e| panic!("nested optional collection migration failed: {e}"));
        assert_eq!(report.files.len(), 1);
        let after = &report.files[0].after;
        assert!(after.contains("state xs: option<option<string>[]> = [\"a\", none]"), "{after}");
        assert!(after.contains("fn opt_mapped(xs: string[]): option<option<string>[]> = map(xs, x => x)"), "{after}");

        // Second pass is strictly idempotent (0 changes):
        let report2 = unwrap_some_folder(
            &[("main.pr".to_owned(), after.clone())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .expect("idempotent second pass");
        assert!(report2.files.is_empty(), "{report2:?}");

        // Deep nesting (10 levels of `option<…[]>`) also converges cleanly in a single run.
        let mut ty = "option<string>".to_owned();
        let mut val = "some(\"a\")".to_owned();
        let mut expected_val = "\"a\"".to_owned();
        for _ in 0..9 {
            ty = format!("option<{ty}[]>");
            val = format!("some([{val}])");
            expected_val = format!("[{expected_val}]");
        }
        let deep_src = format!("component App\n  state deep: {ty} = {val}\n");
        let deep_report = unwrap_some_folder(
            &[("main.pr".to_owned(), deep_src)],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .unwrap_or_else(|e| panic!("deep nested optional convergence failed: {e}"));
        assert_eq!(deep_report.files.len(), 1);
        assert!(
            deep_report.files[0].after.contains(&format!("state deep: {ty} = {expected_val}")),
            "{}",
            deep_report.files[0].after
        );
    }

    #[test]
    fn unwrap_some_dedents_multiline_list_and_nested_multiline_wrappers() {
        let src = "\
shape Choice
  id: string
  label: option<string>

shape TableColumn
  id: string
  choices: option<Choice[]>

component App
  derive col = TableColumn(
    id=\"status\",
    choices=some(
      [
        Choice(id=\"active\", label=some(\"In it now\")),
        Choice(id=\"done\", label=some(\"Done\"))
      ]
    )
  )
  state nested: option<option<string[]>[]> = some(
    [
      some(
        [
          \"a\",
          \"b\"
        ]
      )
    ]
  )
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = unwrap_some_folder(&files, "main", CheckOptions::default(), true, false)
            .unwrap_or_else(|e| panic!("multiline unwrap failed: {e}"));
        assert_eq!(report.files.len(), 1);
        let after = &report.files[0].after;
        assert!(
            after.contains(
                "    choices=[\n      Choice(id=\"active\", label=\"In it now\"),\n      Choice(id=\"done\", label=\"Done\")\n    ]"
            ),
            "{after}"
        );
        assert!(
            after.contains("  state nested: option<option<string[]>[]> = [\n    [\n      \"a\",\n      \"b\"\n    ]\n  ]"),
            "{after}"
        );

        let report2 = unwrap_some_folder(
            &[("main.pr".to_owned(), after.clone())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .expect("idempotent second pass");
        assert!(report2.files.is_empty(), "{report2:?}");
        // Verify exact wrapper count (5 wrappers total: choices, 2 labels, nested, inner list).
        assert_eq!(report.files[0].edits_applied, 5, "deferred wrappers must not be double-counted");
    }

    #[test]
    fn unwrap_some_multiline_falls_back_safely_on_shallow_continuation_and_trailing_siblings() {
        // Case 1: continuation line at inner_indent would dedent to declaration indent (must retain parens).
        let shallow = "\
component App
  state xs: option<string[]> = some(
    [\"a\",
    \"b\"]
  )
";
        let r1 = unwrap_some_folder(
            &[("main.pr".to_owned(), shallow.to_owned())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .unwrap_or_else(|e| panic!("shallow continuation must fall back safely: {e}"));
        assert_eq!(r1.files[0].edits_applied, 1);
        assert!(r1.files[0].after.contains("= (\n    [\"a\",\n    \"b\"]\n  )"), "{}", r1.files[0].after);

        // Case 2: trailing sibling expression on the same line after `)` followed by deeper indent.
        let trailing = "\
component App
  state xss: option<string[]>[] = [
    some(
      [\"a\",
      \"b\"]), [
        \"c\"
      ]
  ]
";
        let r2 = unwrap_some_folder(
            &[("main.pr".to_owned(), trailing.to_owned())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .unwrap_or_else(|e| panic!("trailing sibling must fall back safely: {e}"));
        assert_eq!(r2.files[0].edits_applied, 1);

        // Case 3: nested multiline wrapper reports exact wrapper count (2, not 3).
        let counted = "\
shape Boxed
  val: option<string>

component App
  state b: option<Boxed> = some(
    Boxed(
      val=some(\"hi\")
    )
  )
";
        let r3 = unwrap_some_folder(
            &[("main.pr".to_owned(), counted.to_owned())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .unwrap_or_else(|e| panic!("nested multiline Boxed must succeed: {e}"));
        assert_eq!(r3.files[0].edits_applied, 2, "must count exactly 2 wrappers");

        // Case 4: comment-only line before a deeper sibling does not mask the indent jump.
        let commented_sibling = "\
component App
  state xss: option<string[]>[] = [
    some(
      [\"a\",
      \"b\"]),
    // intervening comment
        [\"c\"]
  ]
";
        let r4 = unwrap_some_folder(
            &[("main.pr".to_owned(), commented_sibling.to_owned())],
            "main",
            CheckOptions::default(),
            true,
            false,
        )
        .unwrap_or_else(|e| panic!("commented deeper sibling must fall back safely: {e}"));
        assert_eq!(r4.files[0].edits_applied, 1);
    }
}
