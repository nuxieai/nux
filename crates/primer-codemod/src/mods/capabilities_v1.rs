//! `capabilities-v1` codemod: upgrades legacy `// @capability ...` comment
//! pragmas and redundant `client` extern keywords on library `resource`,
//! `source`, `send`, and `tag` declarations to first-class brace-free `needs`
//! clauses.

use primer_compile::syntax::{Comment, Declaration, Pos, Side, Span};

use crate::ast_edit::delete_lines;
use crate::codemod::{Codemod, FileContext, FileTransform, ManualReview};
use crate::patch::FileEdit;

/// Migrates `// @capability <pat> [effect=...] [draft_required=...]` comments
/// and `resource|source|send client` declarations to `needs <caps>`.
pub struct CapabilitiesV1;

impl Codemod for CapabilitiesV1 {
    fn id(&self) -> &'static str {
        "capabilities-v1"
    }

    fn summary(&self) -> &'static str {
        "Upgrade `// @capability` comments and host `client` externs to first-class `needs` clauses."
    }

    fn description(&self) -> &'static str {
        "Rewrites legacy `// @capability <id> effect=<read|stage_draft|host_ui> draft_required=<true|false>` \
         comments on `resource`, `source`, `send`, and `tag` declarations into brace-free `needs` clauses, \
         removing redundant `client` placement keywords on host-provided externs. Run `nux fix --write` \
         afterward on app/tool folders to populate `needs` clauses on `export operation` headers."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let mut edits = Vec::new();
        let mut reviews = Vec::new();
        let mut lines_to_delete: Vec<u32> = Vec::new();

        for decl in &ctx.parsed.file.declarations {
            match decl {
                Declaration::Resource(res) => {
                    if !res.needs.is_empty() {
                        continue;
                    }
                    if let Some(parsed_cap) = parse_legacy_capability_comment(
                        &res.comments,
                        false,
                        ctx.path,
                        &mut reviews,
                    ) {
                        lines_to_delete.push(parsed_cap.line);
                        if let Some(place) = &res.place
                            && place.side == Side::Client
                        {
                            edits.push(
                                FileEdit::new(
                                    Span::new(place.span.start, res.name.span.start),
                                    "",
                                )
                                .with_label("capabilities-v1.drop-client-side"),
                            );
                        }
                        let suffix = format!("  needs {}", parsed_cap.needs.join(", "));
                        if let Some(edit) =
                            insert_before_line_comment(ctx.source, res.is.span.end.line, suffix)
                        {
                            edits.push(edit.with_label("capabilities-v1.add-needs"));
                        }
                    }
                }
                Declaration::Send(send) => {
                    if !send.needs.is_empty() {
                        continue;
                    }
                    if let Some(parsed_cap) = parse_legacy_capability_comment(
                        &send.comments,
                        !send.source,
                        ctx.path,
                        &mut reviews,
                    ) {
                        lines_to_delete.push(parsed_cap.line);
                        if send.body.is_none()
                            && let Some(place) = &send.place
                            && place.side == Side::Client
                        {
                            edits.push(
                                FileEdit::new(
                                    Span::new(place.span.start, send.name.span.start),
                                    "",
                                )
                                .with_label("capabilities-v1.drop-client-side"),
                            );
                        }
                        let header_end_line = send
                            .answer
                            .as_ref()
                            .map(|ty| ty.span.end.line)
                            .unwrap_or_else(|| {
                                if send.body.is_none() {
                                    send.span.end.line
                                } else {
                                    send.name.span.end.line
                                }
                            });
                        let suffix = format!("  needs {}", parsed_cap.needs.join(", "));
                        if let Some(edit) =
                            insert_before_line_comment(ctx.source, header_end_line, suffix)
                        {
                            edits.push(edit.with_label("capabilities-v1.add-needs"));
                        }
                    }
                }
                Declaration::Tag(tag) => {
                    if !tag.needs.is_empty() {
                        continue;
                    }
                    if let Some(parsed_cap) = parse_legacy_capability_comment(
                        &tag.comments,
                        false,
                        ctx.path,
                        &mut reviews,
                    ) {
                        lines_to_delete.push(parsed_cap.line);
                        let suffix = format!("  needs {}", parsed_cap.needs.join(", "));
                        if let Some(edit) =
                            insert_before_line_comment(ctx.source, tag.word.start.line, suffix)
                        {
                            edits.push(edit.with_label("capabilities-v1.add-needs"));
                        }
                    }
                }
                _ => {}
            }
        }

        edits.extend(delete_lines(
            ctx.source,
            &lines_to_delete,
            Some("capabilities-v1.remove-comment"),
        ));

        FileTransform { edits, reviews }
    }
}

struct LegacyCapComment {
    line: u32,
    needs: Vec<String>,
}

fn parse_legacy_capability_comment(
    comments: &[Comment],
    default_send_draft: bool,
    file: &str,
    reviews: &mut Vec<ManualReview>,
) -> Option<LegacyCapComment> {
    let mut found: Option<LegacyCapComment> = None;
    for comment in comments {
        let trimmed = comment.text.trim();
        let Some(after_tag) = trimmed.strip_prefix("@capability") else {
            continue;
        };
        if !after_tag.is_empty() && !after_tag.starts_with(char::is_whitespace) {
            continue;
        }
        if found.is_some() {
            reviews.push(ManualReview {
                file: file.to_owned(),
                at: comment.span,
                code: "capabilities-v1.duplicate_comment",
                message: "declaration has multiple `@capability` comments".to_owned(),
                suggestion: Some("Merge them into a single `needs a, b` clause.".to_owned()),
            });
            return None;
        }
        let mut tokens = after_tag.split_whitespace();
        let Some(pattern) = tokens.next() else {
            reviews.push(ManualReview {
                file: file.to_owned(),
                at: comment.span,
                code: "capabilities-v1.empty_comment",
                message: "empty `@capability` comment cannot be migrated automatically".to_owned(),
                suggestion: None,
            });
            return None;
        };
        let mut needs = vec![pattern.to_owned()];
        let mut saw_effect = false;
        let mut add_host_ui = false;
        let mut add_draft = false;

        for token in tokens {
            let Some((key, val)) = token.split_once('=') else {
                reviews.push(ManualReview {
                    file: file.to_owned(),
                    at: comment.span,
                    code: "capabilities-v1.unknown_token",
                    message: format!("unrecognized token `{token}` in `@capability` comment"),
                    suggestion: None,
                });
                return None;
            };
            match (key, val) {
                ("effect", "read") => saw_effect = true,
                ("effect", "stage_draft") => {
                    saw_effect = true;
                    add_draft = true;
                }
                ("effect", "host_ui") => {
                    saw_effect = true;
                    add_host_ui = true;
                }
                ("draft_required", "true") => add_draft = true,
                ("draft_required", "false") => {}
                _ => {
                    reviews.push(ManualReview {
                        file: file.to_owned(),
                        at: comment.span,
                        code: "capabilities-v1.unknown_metadata",
                        message: format!("unrecognized `@capability` metadata `{key}={val}`"),
                        suggestion: None,
                    });
                    return None;
                }
            }
        }
        // Previously, a non-source `send` with omitted `effect=` defaulted to `StageDraft`.
        if default_send_draft && !saw_effect {
            add_draft = true;
        }
        if add_host_ui {
            needs.push("host_ui".to_owned());
        }
        if add_draft {
            needs.push("draft".to_owned());
        }
        found = Some(LegacyCapComment {
            line: comment.span.start.line,
            needs,
        });
    }
    found
}

/// Inserts `text` right after the last non-whitespace code character on 1-based
/// `line_num`, staying strictly before any unquoted trailing `//` comment.
fn insert_before_line_comment(source: &str, line_num: u32, text: String) -> Option<FileEdit> {
    let target_idx = usize::try_from(line_num.checked_sub(1)?).ok()?;
    let line = source.lines().nth(target_idx)?;
    let trimmed_cr = line.strip_suffix('\r').unwrap_or(line);
    let mut in_quotes = false;
    let mut escaped = false;
    let mut prev_slash = false;
    let mut code_end = trimmed_cr.len();
    for (byte_idx, ch) in trimmed_cr.char_indices() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
            prev_slash = false;
            continue;
        }
        if ch == '"' {
            in_quotes = true;
            prev_slash = false;
        } else if ch == '/' && prev_slash {
            code_end = byte_idx.saturating_sub(1);
            break;
        } else {
            prev_slash = ch == '/';
        }
    }
    let prefix = trimmed_cr.get(..code_end)?.trim_end_matches([' ', '\t']);
    let col = u32::try_from(prefix.chars().count()).ok()?.checked_add(1)?;
    let pos = Pos { line: line_num, column: col };
    Some(FileEdit::new(Span::new(pos, pos), text))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use crate::codemod::{MigrateOptions, find_codemod, run_codemod};

    #[test]
    fn migrates_legacy_capability_comments_and_client_externs_idempotently() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
// @capability drafts.read effect=read draft_required=false
resource client scope: WorkspaceScope

// @capability drafts.read effect=read draft_required=false
source client diff(head: number): DraftChangeSummary

// @capability drafts.review_ui effect=host_ui draft_required=true
send client openReview(): HostUiAck

// @capability experiments.stage effect=stage_draft draft_required=true
send client stagePlan(
  id: string,
  expected_head: number
): StageOutcome

// @capability sibling.<alias>.<operation> effect=stage_draft draft_required=true
send client runOp(alias: string, operation: string): ToolOpResult

// @capability foo.sync
send client syncDefault(): HostUiAck

// @capability foo.read_send effect=read
send client readSend(): HostUiAck

// @capability sibling.123.list
source client listNumeric(): HostUiAck
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty());
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
resource scope: WorkspaceScope  needs drafts.read

source diff(head: number): DraftChangeSummary  needs drafts.read

send openReview(): HostUiAck  needs drafts.review_ui, host_ui, draft

send stagePlan(
  id: string,
  expected_head: number
): StageOutcome  needs experiments.stage, draft

send runOp(alias: string, operation: string): ToolOpResult  needs sibling.<alias>.<operation>, draft

send syncDefault(): HostUiAck  needs foo.sync, draft

send readSend(): HostUiAck  needs foo.read_send

source listNumeric(): HostUiAck  needs sibling.123.list
"
        );
    }
}
