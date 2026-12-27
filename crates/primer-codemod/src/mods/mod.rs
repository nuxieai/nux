//! Built-in registered Primer codemods.
//!
//! New language migrations (such as `capabilities-v1`) register here as small,
//! isolated modules implementing [`Codemod`] without coupling legacy parsing
//! into `primer-compile`.

mod capabilities_v1;

pub use capabilities_v1::CapabilitiesV1;

use std::collections::{BTreeMap, BTreeSet};

use primer_compile::read;
use primer_compile::syntax::{Pos, Span, Use};

use crate::ast_edit::{delete_lines, format_use_line, format_use_name, line_char_len, line_count};
use crate::codemod::{Codemod, FileContext, FileTransform, ManualReview};
use crate::patch::{FileEdit, apply_edits_best_effort};

/// Safety ceiling on iterative passes for [`SyntaxFixes`] (combined with a
/// cycle guard so sequential single-fix-per-line passes converge cleanly).
const MAX_SYNTAX_FIX_PASSES: usize = 64;

/// Applies every machine-applicable parser-level fix offered by
/// `primer_compile::read` on a single `.pr` file or Markdown fence (e.g.
/// `--` comments -> `//`, `#light dark #dark` -> `"light-dark(...)"`,
/// tab indentation -> 2 spaces, `if ... then ...`).
pub struct SyntaxFixes;

impl Codemod for SyntaxFixes {
    fn id(&self) -> &'static str {
        "syntax-fixes"
    }

    fn summary(&self) -> &'static str {
        "Apply parser-level Primer syntax auto-fixes to standalone .pr files and Markdown fences."
    }

    fn description(&self) -> &'static str {
        "Runs primer_compile::read on each file (or ```primer Markdown block) and applies all \
         machine-applicable syntax edits (`--` comments, `#a dark #b` tokens, tab indentation, \
         `if ... then`, etc.) iteratively until stable without needing full folder compilation."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let initial_edits: Vec<FileEdit> = ctx
            .parsed
            .refusals
            .iter()
            .filter_map(|refusal| {
                refusal
                    .write
                    .as_ref()
                    .map(|write| FileEdit::from(write).with_label(refusal.id))
            })
            .collect();

        if initial_edits.is_empty() {
            return FileTransform::default();
        }

        let first_pass = apply_edits_best_effort(ctx.source, &initial_edits);
        if !first_pass.changed {
            return FileTransform::default();
        }

        // Fast path: if pass 1 had no skipped/overlapping edits AND a follow-up
        // parse produces no additional fixes, return the exact fine-grained edits.
        if first_pass.skipped == 0 {
            let next_parsed = read(&first_pass.text);
            let has_more = next_parsed.refusals.iter().any(|r| r.write.is_some());
            if !has_more {
                return FileTransform { edits: initial_edits, reviews: Vec::new() };
            }
        }

        // Multi-pass resolution for overlapping or sequential parser edits
        // (such as tab indentation spanning a `--` comment, or multiple
        // single-quoted attributes on one line): iterate until stable with a
        // cycle guard, emitting a ManualReview if convergence fails.
        let mut seen = BTreeSet::new();
        seen.insert(ctx.source.to_owned());
        let mut current = first_pass.text;
        seen.insert(current.clone());
        let mut converged = false;

        for _ in 1..MAX_SYNTAX_FIX_PASSES {
            let parsed = read(&current);
            let pass_edits: Vec<FileEdit> = parsed
                .refusals
                .iter()
                .filter_map(|refusal| {
                    refusal
                        .write
                        .as_ref()
                        .map(|write| FileEdit::from(write).with_label(refusal.id))
                })
                .collect();
            if pass_edits.is_empty() {
                converged = true;
                break;
            }
            let outcome = apply_edits_best_effort(&current, &pass_edits);
            if !outcome.changed {
                converged = true;
                break;
            }
            if !seen.insert(outcome.text.clone()) {
                break;
            }
            current = outcome.text;
        }
        if !converged {
            let remaining = read(&current)
                .refusals
                .into_iter()
                .any(|r| r.write.is_some());
            if !remaining {
                converged = true;
            }
        }

        if !converged {
            return FileTransform {
                edits: Vec::new(),
                reviews: vec![ManualReview {
                    file: ctx.path.to_owned(),
                    at: Span::new(Pos::new(1, 1), Pos::new(1, 1)),
                    code: "syntax-fixes.non_convergent",
                    message: format!(
                        "`syntax-fixes` did not converge within {MAX_SYNTAX_FIX_PASSES} passes (or hit an edit cycle)"
                    ),
                    suggestion: Some(
                        "Inspect remaining syntax refusals manually with `nux check`.".to_owned(),
                    ),
                }],
            };
        }

        if current == ctx.source {
            return FileTransform::default();
        }

        let Some(whole) = whole_file_span(ctx.source) else {
            return FileTransform::default();
        };
        FileTransform {
            edits: vec![FileEdit::new(whole, current).with_label("syntax-fixes.multi-pass")],
            reviews: Vec::new(),
        }
    }
}

fn whole_file_span(source: &str) -> Option<Span> {
    if source.is_empty() {
        return Some(Span::new(Pos::new(1, 1), Pos::new(1, 1)));
    }
    let last_line = line_count(source);
    if source.ends_with('\n') {
        Some(Span::new(Pos::new(1, 1), Pos::new(last_line.saturating_add(1), 1)))
    } else {
        let end_col = line_char_len(source, last_line)?.saturating_add(1);
        Some(Span::new(Pos::new(1, 1), Pos::new(last_line, end_col)))
    }
}

/// Merges duplicate `use ... from "<module>"` declarations sharing the same
/// module path and export visibility, and deduplicates repeated imported names
/// while preserving `as` aliases and any comments attached to statements.
pub struct DedupeUses;

impl Codemod for DedupeUses {
    fn id(&self) -> &'static str {
        "dedupe-uses"
    }

    fn summary(&self) -> &'static str {
        "Merge duplicate `use` lines for the same module and remove duplicate imported names."
    }

    fn description(&self) -> &'static str {
        "Normalizes top-level `use` (and `export use`) statements by merging multiple imports \
         from the same module path (with matching export visibility and no blocking comments) \
         and deduplicating repeated imported symbols."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let mut edits = Vec::new();
        let mut lines_to_delete: Vec<u32> = Vec::new();
        // Group indices by `(exported, module_path)`.
        let mut groups: BTreeMap<(bool, &str), Vec<&Use>> = BTreeMap::new();
        for used in &ctx.parsed.file.uses {
            groups
                .entry((used.exported, used.from.text.as_str()))
                .or_default()
                .push(used);
        }

        for ((exported, module), uses) in groups {
            let Some((&first, rest)) = uses.split_first() else {
                continue;
            };

            // Only fold subsequent `use` lines that have no comments of their own
            // so attached documentation comments are never lost.
            let foldable: Vec<&Use> = rest
                .iter()
                .copied()
                .filter(|u| u.comments.is_empty())
                .collect();

            let mut seen = BTreeSet::new();
            let mut merged_names = Vec::new();
            let mut changed_first = false;

            for entry in &first.names {
                let formatted = format_use_name(entry);
                if seen.insert(formatted.clone()) {
                    merged_names.push(formatted);
                } else {
                    changed_first = true;
                }
            }

            for extra in &foldable {
                for entry in &extra.names {
                    let formatted = format_use_name(entry);
                    if seen.insert(formatted.clone()) {
                        merged_names.push(formatted);
                    }
                }
                lines_to_delete.push(extra.span.start.line);
                changed_first = true;
            }

            if changed_first
                && let Some(formatted) = format_use_line(exported, &merged_names, module)
            {
                edits.push(
                    FileEdit::new(first.span, formatted).with_label("dedupe-uses.merge"),
                );
            }
        }

        edits.extend(delete_lines(
            ctx.source,
            &lines_to_delete,
            Some("dedupe-uses.remove-duplicate-line"),
        ));

        FileTransform { edits, reviews: Vec::new() }
    }
}

static SYNTAX_FIXES: SyntaxFixes = SyntaxFixes;
static DEDUPE_USES: DedupeUses = DedupeUses;
static CAPABILITIES_V1: CapabilitiesV1 = CapabilitiesV1;

/// Every registered built-in codemod.
pub const ALL: &[&dyn Codemod] = &[&SYNTAX_FIXES, &DEDUPE_USES, &CAPABILITIES_V1];

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use crate::codemod::{MigrateOptions, find_codemod, run_codemod};

    #[test]
    fn syntax_fixes_codemod_upgrades_pr_and_markdown_idempotently() {
        let codemod = find_codemod("syntax-fixes").expect("registered");
        let files = vec![
            (
                "main.pr".to_owned(),
                "-- note\ntheme\n  ink = #111111 dark #FFFFFF\n\ncomponent Main\n  view\n    text \"hi\" color=\"ink\"\n"
                    .to_owned(),
            ),
            (
                "guide.md".to_owned(),
                "# Guide\n\n```primer\n-- fence comment\ncomponent Demo\n  view\n    text \"ok\"\n```\n\n```primer refused=comment.dashes\n-- kept as negative example\n```\n"
                    .to_owned(),
            ),
        ];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions {
                verify_idempotent: true,
                markdown: true,
                ..MigrateOptions::default()
            },
        )
        .expect("idempotent");

        assert_eq!(report.files.len(), 2);
        assert_eq!(report.markdown_blocks_scanned, 1);
        assert_eq!(report.markdown_blocks_changed, 1);

        let guide = report.files.iter().find(|f| f.path == "guide.md").expect("guide");
        assert!(guide.after.contains("// fence comment\n"));
        assert!(guide.after.contains("-- kept as negative example\n"));
    }

    #[test]
    fn syntax_fixes_handles_overlapping_tab_indent_and_dash_comment() {
        let codemod = find_codemod("syntax-fixes").expect("registered");
        let src = "component Main\n\tview\n\t\t-- inside tabbed block\n\t\ttext \"ok\"\n";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("must resolve overlapping parser fixes cleanly");
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "component Main\n  view\n    // inside tabbed block\n    text \"ok\"\n"
        );
    }

    #[test]
    fn syntax_fixes_converges_across_more_than_four_sequential_fixes() {
        let codemod = find_codemod("syntax-fixes").expect("registered");
        let src = "component Main\n\tview\n\t\ttext \"ok\" color='ink' size='14' weight='bold' align='left'\n";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("must converge past 4 passes cleanly");
        assert!(report.reviews.is_empty());
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "component Main\n  view\n    text \"ok\" color=\"ink\" size=\"14\" weight=\"bold\" align=\"left\"\n"
        );
    }

    #[test]
    fn dedupe_uses_merges_duplicate_module_imports_preserving_comments() {
        let codemod = find_codemod("dedupe-uses").expect("registered");
        let src = "\
use device from \"nux/app\"
use device, navigate as go from \"nux/app\"
// keep this separate
use cameraStatus from \"nux/app\"

component Main
  view
    text \"hi\"
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
use device, navigate as go from \"nux/app\"
// keep this separate
use cameraStatus from \"nux/app\"

component Main
  view
    text \"hi\"
"
        );
    }

    #[test]
    fn dedupe_uses_merges_three_consecutive_imports_at_eof_and_escapes_paths() {
        let codemod = find_codemod("dedupe-uses").expect("registered");

        for trailing_nl in ["\n", ""] {
            let src = format!(
                "use a from \"x\\\"y\"\nuse b from \"x\\\"y\"\nuse c from \"x\\\"y\"{trailing_nl}"
            );
            let files = vec![("main.pr".to_owned(), src)];
            let report = run_codemod(
                codemod,
                &files,
                MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
            )
            .expect("coalesced eof deletions + escaped path");
            assert_eq!(report.files.len(), 1);
            assert_eq!(
                report.files[0].after,
                format!("use a, b, c from \"x\\\"y\"{trailing_nl}")
            );
        }
    }
}
