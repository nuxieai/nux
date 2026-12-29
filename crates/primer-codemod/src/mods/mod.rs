//! Built-in registered Primer codemods.
//!
//! New language migrations (such as `capabilities-v1`) register here as small,
//! isolated modules implementing [`Codemod`] without coupling legacy parsing
//! into `primer-compile`.

mod capabilities_v1;
mod ergonomics_v1;
mod promote_dead_none_v1;
pub mod unwrap_some_v1;

pub use capabilities_v1::CapabilitiesV1;
pub use ergonomics_v1::ErgonomicsV1;
pub use promote_dead_none_v1::PromoteDeadNoneV1;
pub use unwrap_some_v1::{UnwrapSomeError, UnwrapSomeV1, unwrap_some_folder};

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
static ERGONOMICS_V1: ErgonomicsV1 = ErgonomicsV1;
static PROMOTE_DEAD_NONE_V1: PromoteDeadNoneV1 = PromoteDeadNoneV1;
static UNWRAP_SOME_V1: UnwrapSomeV1 = UnwrapSomeV1;

/// Every registered built-in codemod.
pub const ALL: &[&dyn Codemod] = &[
    &SYNTAX_FIXES,
    &DEDUPE_USES,
    &CAPABILITIES_V1,
    &ERGONOMICS_V1,
    &PROMOTE_DEAD_NONE_V1,
    &UNWRAP_SOME_V1,
];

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

    #[test]
    fn ergonomics_v1_unwraps_exclusive_empty_none_idempotently() {
        let codemod = find_codemod("ergonomics-v1").expect("registered");
        let src = "\
shape Purchase
  status: string

send purchase(): Purchase  needs client

component App
  state ok = false
  mutation bought: Purchase  then receipt
  action receipt
    match bought
      case some(res)
        // preserve comment
        if res.status == \"completed\"
          ok = true
      case none
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty(), "unexpected reviews: {:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
shape Purchase
  status: string

send purchase(): Purchase  needs client

component App
  state ok = false
  mutation bought: Purchase  then receipt
  action receipt(res: Purchase)
    // preserve comment
    if res.status == \"completed\"
      ok = true
"
        );
    }

    #[test]
    fn ergonomics_v1_skips_shared_then_handler_and_reports_manual_review() {
        let codemod = find_codemod("ergonomics-v1").expect("registered");
        // Mirrors `not-boring-camera/main.pr:61-69` where an action is both a
        // mutation's `then` AND wired to a button/on/task caller.
        let src = "\
shape Purchase
  status: string

send purchase(): Purchase  needs client

component App
  state ok = false
  mutation bought: Purchase  then receipt
  action receipt
    match bought
      case some(res)
        ok = res.status == \"completed\"
      case none
  view
    button id=\"retry\" press=receipt
      text \"Retry\"
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.files.is_empty(), "shared handler must not be modified");
        assert_eq!(report.reviews.len(), 1);
        assert_eq!(report.reviews[0].code, "ergonomics_v1.shared_then_handler");
    }

    #[test]
    fn ergonomics_v1_rejects_trailing_let_shadow_and_arm_local_let_conflicts() {
        let codemod = find_codemod("ergonomics-v1").expect("registered");
        // 1. Trailing `let r` redeclaration conflicts with lifted binder `r`.
        let trailing_let_r = "\
shape Res
  label: string
send go(): Res  needs client
component App
  state out = \"\"
  mutation m: Res  then on_m
  action on_m
    match m
      case some(r)
        out = r.label
      case none
    let r = \"after\"
    out = r
";
        // 2. Trailing read of shadowed component `state r` conflicts with lifted binder `r`.
        let trailing_state_r = "\
shape Res
  label: string
send go(): Res  needs client
component App
  state r = \"outer\"
  state out = \"\"
  mutation m: Res  then on_m
  action on_m
    match m
      case some(r)
        out = r.label
      case none
    out = r
";
        // 3. Trailing duplicate arm-local `let label` conflicts with lifted arm-local `let label`.
        let trailing_arm_let = "\
shape Res
  label: string
send go(): Res  needs client
component App
  state out = \"\"
  mutation m: Res  then on_m
  action on_m
    match m
      case some(r)
        let label = r.label
        out = label
      case none
    let label = \"done\"
    out = label
";
        for (idx, src) in [trailing_let_r, trailing_state_r, trailing_arm_let].iter().enumerate() {
            let files = vec![(format!("case{idx}.pr"), (*src).to_owned())];
            let report = run_codemod(
                codemod,
                &files,
                MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
            )
            .expect("idempotent");
            assert!(report.files.is_empty(), "case {idx} must not be rewritten");
            assert_eq!(report.reviews.len(), 1, "case {idx} must emit manual review");
            assert_eq!(report.reviews[0].code, "ergonomics_v1.scope_conflict", "case {idx}");
        }
    }

    #[test]
    fn ergonomics_v1_flags_non_empty_none_while_promote_dead_none_v1_extracts_else() {
        let src = "\
shape Purchase
  status: string

send purchase(): Purchase  needs client

component App
  state notice = \"\"
  mutation bought: Purchase  then receipt
  action receipt
    match bought
      case some(res)
        if res.status == \"completed\"
          notice = \"ok\"
      case none
        notice = \"offline\"
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];

        // Default `ergonomics-v1` leaves non-empty `case none` untouched and flags review.
        let erg = find_codemod("ergonomics-v1").expect("registered");
        let erg_report = run_codemod(
            erg,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(erg_report.files.is_empty());
        assert_eq!(erg_report.reviews.len(), 1);
        assert_eq!(erg_report.reviews[0].code, "ergonomics_v1.dead_none_branch");

        // Opt-in `promote-dead-none-v1` extracts `else receipt_failed` cleanly & idempotently.
        let promote = find_codemod("promote-dead-none-v1").expect("registered");
        let promo_report = run_codemod(
            promote,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(promo_report.reviews.is_empty(), "unexpected reviews: {:?}", promo_report.reviews);
        assert_eq!(promo_report.files.len(), 1);
        assert_eq!(
            promo_report.files[0].after,
            "\
shape Purchase
  status: string

send purchase(): Purchase  needs client

component App
  state notice = \"\"
  mutation bought: Purchase then receipt else receipt_failed
  action receipt(res: Purchase)
    if res.status == \"completed\"
      notice = \"ok\"

  action receipt_failed
    notice = \"offline\"
"
        );
    }

    #[test]
    fn ergonomics_v1_supports_markdown_fences_and_skips_refused_blocks() {
        let codemod = find_codemod("ergonomics-v1").expect("registered");
        let md = "\
# Purchase Guide

```primer
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state ok = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(r)
        ok = r.ok
      case none
```

```primer refused=mutation.then_params
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state ok = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(r)
        ok = r.ok
      case none
```
";
        let files = vec![("guide.md".to_owned(), md.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions {
                verify_idempotent: true,
                markdown: true,
                ..MigrateOptions::default()
            },
        )
        .expect("idempotent markdown");
        assert_eq!(report.markdown_blocks_scanned, 1);
        assert_eq!(report.markdown_blocks_changed, 1);
        assert!(report.files[0].after.contains("action done(r: Pong)\n    ok = r.ok\n```"));
        assert!(report.files[0].after.contains("```primer refused=mutation.then_params\n"));
    }

    #[test]
    fn ergonomics_v1_preserves_inline_arms_empty_parens_and_comments_and_guards_edges() {
        let erg = find_codemod("ergonomics-v1").expect("registered");
        let promote = find_codemod("promote-dead-none-v1").expect("registered");

        // 1. Inline `case some(res) => ...` + trailing step + explicit `action done()`
        //    rewrites cleanly without dropping the inline arm or leaving `done(res: Pong)()`.
        let inline_and_parens = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  state done_flag = false
  mutation pong: Pong  then done
  action done()
    match pong
      // keep header comment
      case some(res) => good = res.ok
      case none
    done_flag = true
";
        let report = run_codemod(
            erg,
            &[("main.pr".to_owned(), inline_and_parens.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent inline rewrite");
        assert!(report.reviews.is_empty(), "unexpected reviews: {:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  state done_flag = false
  mutation pong: Pong  then done
  action done(res: Pong)
    // keep header comment
    good = res.ok
    done_flag = true
"
        );

        // 2. Inline `case none => ...` promoted cleanly by `promote-dead-none-v1`.
        let inline_none = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  state err = false
  mutation pong: Pong  then done
  action done()
    match pong
      case some(res) => good = res.ok
      case none => err = true
";
        let promo_inline = run_codemod(
            promote,
            &[("main.pr".to_owned(), inline_none.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent inline promote");
        assert!(promo_inline.reviews.is_empty(), "unexpected reviews: {:?}", promo_inline.reviews);
        assert_eq!(promo_inline.files.len(), 1);
        assert_eq!(
            promo_inline.files[0].after,
            "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  state err = false
  mutation pong: Pong then done else done_failed
  action done(res: Pong)
    good = res.ok

  action done_failed
    err = true
"
        );

        // 3. `promote-dead-none-v1` detects top-level `send done_failed()` and imported-name collisions.
        let top_level_collision = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
send done_failed()  needs client
component App
  state good = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(res)
        good = res.ok
      case none
        done_failed()
";
        let coll_report = run_codemod(
            promote,
            &[("main.pr".to_owned(), top_level_collision.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent collision");
        assert!(coll_report.files.is_empty());
        assert_eq!(coll_report.reviews.len(), 1);
        assert_eq!(coll_report.reviews[0].code, "promote_dead_none_v1.name_collision");

        let import_collision = "\
use done_failed from \"nuxie/other\"
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  state err = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(res)
        good = res.ok
      case none
        err = true
";
        let import_coll = run_codemod(
            promote,
            &[("main.pr".to_owned(), import_collision.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent import collision");
        assert!(import_coll.files.is_empty());
        assert_eq!(import_coll.reviews.len(), 1);
        assert_eq!(import_coll.reviews[0].code, "promote_dead_none_v1.name_collision");

        // 4. Incomplete/broken file with parse error beneath `case none` is skipped safely.
        let broken_none = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(res)
        good = res.ok
      case none
        good =
";
        let broken_report = run_codemod(
            erg,
            &[("main.pr".to_owned(), broken_none.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent broken guard");
        assert!(broken_report.files.is_empty(), "broken file must not be rewritten");
        assert_eq!(broken_report.reviews.len(), 1);
        assert_eq!(broken_report.reviews[0].code, "ergonomics_v1.parse_errors");

        // 5. Comment attached to removed `case none` emits `unpreserved_comments`.
        let none_comment = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  mutation pong: Pong  then done
  action done
    match pong
      case some(res)
        good = res.ok
      // TODO: handle offline errors
      case none
";
        let comment_report = run_codemod(
            erg,
            &[("main.pr".to_owned(), none_comment.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent comment guard");
        assert!(comment_report.files.is_empty(), "unpreserved comment must not be dropped");
        assert_eq!(comment_report.reviews.len(), 1);
        assert_eq!(comment_report.reviews[0].code, "ergonomics_v1.unpreserved_comments");

        // 6. Mismatched `then` handler matching a different mutation emits `mismatched_mutation_match`.
        let mismatched = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  mutation first: Pong  then done
  mutation second: Pong
  action done
    match second
      case some(res)
        good = res.ok
      case none
";
        let mismatch_report = run_codemod(
            erg,
            &[("main.pr".to_owned(), mismatched.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent mismatch guard");
        assert!(mismatch_report.files.is_empty());
        assert_eq!(mismatch_report.reviews.len(), 1);
        assert_eq!(mismatch_report.reviews[0].code, "ergonomics_v1.mismatched_mutation_match");

        // 7. Shallow comment inside `case some(res)` after an `if` must NOT
        //    over-indent the executable step into the preceding `if` block.
        let shallow_comment_after_if = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state flag = false
  state good = false
  mutation pong: Pong  then done
  action done
    if flag
      flag = false
    match pong
      case some(res)
      // aligned with case header
      \t// tab-indented comment
        good = res.ok
      case none
";
        let comment_indent_report = run_codemod(
            erg,
            &[("main.pr".to_owned(), shallow_comment_after_if.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent shallow comment");
        assert!(comment_indent_report.reviews.is_empty(), "{:?}", comment_indent_report.reviews);
        assert_eq!(
            comment_indent_report.files[0].after,
            "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state flag = false
  state good = false
  mutation pong: Pong  then done
  action done(res: Pong)
    if flag
      flag = false
    // aligned with case header
    // tab-indented comment
    good = res.ok
"
        );

        // 8. Spaced `action done ()` and multiline `action done(\n)` rewrite cleanly;
        //    comment inside `action done(\n  // keep\n)` emits manual review instead of data loss.
        let spaced_and_multiline_parens = [
            "action done ()",
            "action done(\n  )",
        ];
        for header in spaced_and_multiline_parens {
            let src = format!(
                "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  mutation pong: Pong  then done
  {header}
    match pong
      case some(res)
        good = res.ok
      case none
"
            );
            let rep = run_codemod(
                erg,
                &[("main.pr".to_owned(), src)],
                MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
            )
            .expect("idempotent empty parens");
            assert!(rep.reviews.is_empty(), "header={header:?} reviews={:?}", rep.reviews);
            assert!(
                rep.files[0].after.contains("  action done(res: Pong)\n    good = res.ok\n"),
                "header={header:?} after:\n{}",
                rep.files[0].after
            );
        }

        let commented_empty_parens = "\
shape Pong
  ok: boolean
send ping(): Pong  needs client
component App
  state good = false
  mutation pong: Pong  then done
  action done(
    // keep this note
  )
    match pong
      case some(res)
        good = res.ok
      case none
";
        let commented_parens_rep = run_codemod(
            erg,
            &[("main.pr".to_owned(), commented_empty_parens.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent commented parens");
        assert!(commented_parens_rep.files.is_empty());
        assert_eq!(commented_parens_rep.reviews.len(), 1);
        assert_eq!(commented_parens_rep.reviews[0].code, "ergonomics_v1.extract_failed");
    }

    #[test]
    fn migrate_options_format_normalizes_modified_files_via_primer_fmt() {
        let erg = find_codemod("ergonomics-v1").expect("registered");
        let src = "\
shape Pong
  ok: boolean
send ping(): Pong   needs   client

component App
  state  good  =  false
  mutation  pong:  Pong   then  done
  action done
    match pong
      case some(res)
        good  =  res.ok
      case none
";
        let rep = run_codemod(
            erg,
            &[("main.pr".to_owned(), src.to_owned())],
            MigrateOptions {
                verify_idempotent: true,
                format: true,
                ..MigrateOptions::default()
            },
        )
        .expect("idempotent formatted migration");
        assert!(rep.reviews.is_empty());
        assert_eq!(rep.files.len(), 1);
        assert!(rep.files[0].after.contains("send ping(): Pong needs client\n"));
        assert!(rep.files[0].after.contains("  state good = false\n"));
        assert!(rep.files[0].after.contains("  mutation pong: Pong then done\n"));
        assert!(rep.files[0].after.contains("  action done(res: Pong)\n    good = res.ok\n"));
    }
}
