//! Built-in registered Primer codemods.
//!
//! New language migrations (such as `capabilities-v1`) register here as small,
//! isolated modules implementing [`Codemod`] without coupling legacy parsing
//! into `primer-compile`.

use std::collections::{BTreeMap, BTreeSet};

use primer_compile::syntax::Use;

use crate::ast_edit::{delete_line, format_use_line, format_use_name};
use crate::codemod::{Codemod, FileContext, FileTransform};
use crate::patch::FileEdit;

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
         non-overlapping machine-applicable syntax edits (`--` comments, `#a dark #b` tokens, \
         tab indentation, `if ... then`, etc.) without needing full folder compilation."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let mut edits = Vec::new();
        for refusal in &ctx.parsed.refusals {
            if let Some(write) = &refusal.write {
                edits.push(FileEdit::from(write).with_label(refusal.id));
            }
        }
        FileTransform { edits, reviews: Vec::new() }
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
                if let Some(del) = delete_line(ctx.source, extra.span.start.line) {
                    edits.push(del.with_label("dedupe-uses.remove-duplicate-line"));
                    changed_first = true;
                }
            }

            if changed_first {
                edits.push(
                    FileEdit::new(first.span, format_use_line(exported, &merged_names, module))
                        .with_label("dedupe-uses.merge"),
                );
            }
        }

        FileTransform { edits, reviews: Vec::new() }
    }
}

static SYNTAX_FIXES: SyntaxFixes = SyntaxFixes;
static DEDUPE_USES: DedupeUses = DedupeUses;

/// Every registered built-in codemod.
pub const ALL: &[&dyn Codemod] = &[&SYNTAX_FIXES, &DEDUPE_USES];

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
}
