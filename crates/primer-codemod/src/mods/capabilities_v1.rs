//! `capabilities-v1` codemod:
//! 1. Upgrades legacy `// @capability ...` comment pragmas, side-first
//!    `client`/`server` keywords on `resource`, `source`, and `send`
//!    declarations (including server step blocks), and legacy `device`/`cloud`
//!    core capability names in `needs` / `provide` clauses to canonical
//!    brace-free `needs` clauses (`client`, `server`, `ui`, `host_ui`, `draft`).
//! 2. Migrates legacy `here` / `not here` presence checks to `needs ui` on
//!    tasks (`when here`, `when <cond> and here`, `when here and <cond>`) when
//!    the schedule does not already declare `within`, and `app.open` (using any
//!    existing alias or importing `app` from `"nux/app"`) for remaining
//!    expressions such as `not here`, `since(here)`, or parenthesized groups.
//! 3. Emits `ManualReview` items for unmarked timed tasks targeting a local UI
//!    action and for `here` sites where the target `app` identifier is shadowed.

use std::collections::BTreeSet;

use primer_compile::syntax::{
    Attribute, Comment, Component, Declaration, Does, Expr, ExprKind, Member, NeedsClause, Node,
    OperationStep, Operator, Pattern, Pos, Runs, Send, Side, Span, Step, Task, TemplatePart,
};

use crate::ast_edit::{add_use_import, delete_lines, is_locally_bound, line_text};
use crate::codemod::{Codemod, FileContext, FileTransform, ManualReview};
use crate::patch::FileEdit;

/// Migrates `// @capability` comments, side-first `client`/`server` externs,
/// legacy `device`/`cloud` capability names, and legacy `here` / `not here`
/// presence checks to canonical `needs` clauses (`client` / `server` / `ui`)
/// and `app.open`.
pub struct CapabilitiesV1;

impl Codemod for CapabilitiesV1 {
    fn id(&self) -> &'static str {
        "capabilities-v1"
    }

    fn summary(&self) -> &'static str {
        "Upgrade `@capability` comments, side-first externs, `device`/`cloud` caps, and `here` checks to canonical `needs` / `app.open`."
    }

    fn description(&self) -> &'static str {
        "Rewrites legacy `// @capability <id> effect=<read|stage_draft|host_ui> draft_required=<true|false>` \
         comments and side-first `client`/`server` placement on `resource`, `source`, and `send` declarations \
         (including server step blocks) into brace-free `needs` clauses, renames legacy `device`/`cloud` \
         capabilities to `client`/`server` across `needs` and `provide`, and migrates `here` / `not here` \
         presence conditions to `needs ui` on tasks and `app.open` (imported from `nux/app`). Run `nux fix --write` \
         afterward on app/tool folders to populate `needs` clauses on `export operation` headers."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        let mut edits = Vec::new();
        let mut reviews = Vec::new();
        let mut lines_to_delete: Vec<u32> = Vec::new();
        let mut handled_here_spans: BTreeSet<(u32, u32, u32, u32)> = BTreeSet::new();

        let router_names: BTreeSet<&str> = ctx
            .parsed
            .file
            .tables
            .iter()
            .map(|table| table.name.text.as_str())
            .collect();
        let top_level_here_bound = is_value_bound_top_level(ctx.parsed, "here");

        for decl in &ctx.parsed.file.declarations {
            match decl {
                Declaration::Resource(res) => {
                    rewrite_legacy_core_caps(&res.needs, &mut edits);
                    if res.needs.is_empty()
                        && let Some(mut parsed_cap) = parse_legacy_capability_comment(
                            &res.comments,
                            false,
                            ctx.path,
                            &mut reviews,
                        )
                    {
                        lines_to_delete.push(parsed_cap.line);
                        if let Some(place) = &res.place {
                            edits.push(
                                FileEdit::new(
                                    Span::new(place.span.start, res.name.span.start),
                                    "",
                                )
                                .with_label("capabilities-v1.drop-side"),
                            );
                            if place.side == Side::Server
                                && !parsed_cap.needs.iter().any(|c| c == "server")
                            {
                                parsed_cap.needs.insert(0, "server".to_owned());
                            }
                        }
                        let suffix = format!("  needs {}", parsed_cap.needs.join(", "));
                        if let Some(edit) =
                            insert_before_line_comment(ctx.source, res.is.span.end.line, suffix)
                        {
                            edits.push(edit.with_label("capabilities-v1.add-needs"));
                        }
                    } else if let Some(place) = &res.place {
                        edits.push(
                            FileEdit::new(Span::new(place.span.start, res.name.span.start), "")
                                .with_label("capabilities-v1.drop-side"),
                        );
                        if res.needs.is_empty() {
                            let cap = match place.side {
                                Side::Server => "server",
                                Side::Client | Side::Web => "client",
                            };
                            let suffix = format!("  needs {cap}");
                            if let Some(edit) =
                                insert_before_line_comment(ctx.source, res.is.span.end.line, suffix)
                            {
                                edits.push(edit.with_label("capabilities-v1.side-to-needs"));
                            }
                        } else if place.side == Side::Server
                            && !clause_has_server_or_cloud(&res.needs)
                            && let Some(last) = res.needs.items.last()
                        {
                            edits.push(
                                FileEdit::new(Span::new(last.span.end, last.span.end), ", server")
                                    .with_label("capabilities-v1.side-to-needs"),
                            );
                        }
                    }
                }
                Declaration::Send(send) => {
                    rewrite_legacy_core_caps(&send.needs, &mut edits);
                    if send.needs.is_empty()
                        && let Some(mut parsed_cap) = parse_legacy_capability_comment(
                            &send.comments,
                            !send.source,
                            ctx.path,
                            &mut reviews,
                        )
                    {
                        lines_to_delete.push(parsed_cap.line);
                        if let Some(place) = &send.place {
                            edits.push(
                                FileEdit::new(
                                    Span::new(place.span.start, send.name.span.start),
                                    "",
                                )
                                .with_label("capabilities-v1.drop-side"),
                            );
                            if place.side == Side::Server
                                && !parsed_cap.needs.iter().any(|c| c == "server")
                            {
                                parsed_cap.needs.insert(0, "server".to_owned());
                            }
                        }
                        let header_end_line = send_header_end_line(ctx.source, send);
                        let suffix = format!("  needs {}", parsed_cap.needs.join(", "));
                        if let Some(edit) =
                            insert_before_line_comment(ctx.source, header_end_line, suffix)
                        {
                            edits.push(edit.with_label("capabilities-v1.add-needs"));
                        }
                    } else if let Some(place) = &send.place {
                        edits.push(
                            FileEdit::new(Span::new(place.span.start, send.name.span.start), "")
                                .with_label("capabilities-v1.drop-side"),
                        );
                        if send.needs.is_empty() {
                            let cap = match place.side {
                                Side::Server => "server",
                                Side::Client | Side::Web => "client",
                            };
                            let header_end_line = send_header_end_line(ctx.source, send);
                            let suffix = format!("  needs {cap}");
                            if let Some(edit) =
                                insert_before_line_comment(ctx.source, header_end_line, suffix)
                            {
                                edits.push(edit.with_label("capabilities-v1.side-to-needs"));
                            }
                        } else if place.side == Side::Server
                            && !clause_has_server_or_cloud(&send.needs)
                            && let Some(last) = send.needs.items.last()
                        {
                            edits.push(
                                FileEdit::new(Span::new(last.span.end, last.span.end), ", server")
                                    .with_label("capabilities-v1.side-to-needs"),
                            );
                        }
                    }
                }
                Declaration::Tag(tag) => {
                    rewrite_legacy_core_caps(&tag.needs, &mut edits);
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
                Declaration::Operation(op) => {
                    rewrite_legacy_core_caps(&op.needs, &mut edits);
                }
                Declaration::Component(comp) => {
                    for member in &comp.members {
                        match member {
                            Member::Action(action) => {
                                rewrite_legacy_core_caps(&action.needs, &mut edits);
                            }
                            Member::Hearing(hearing) => {
                                rewrite_legacy_core_caps(&hearing.needs, &mut edits);
                            }
                            Member::Task(task) => {
                                rewrite_legacy_core_caps(&task.needs, &mut edits);
                            }
                            _ => {}
                        }
                    }
                    let here_bound = top_level_here_bound || component_declares_name(comp, "here");
                    migrate_component_tasks(
                        ctx,
                        comp,
                        &router_names,
                        here_bound,
                        &mut edits,
                        &mut reviews,
                        &mut handled_here_spans,
                    );
                }
                _ => {}
            }
        }

        for test in &ctx.parsed.file.tests {
            for step in &test.steps {
                if let Does::Provide(needs) = &step.does {
                    rewrite_legacy_core_caps(needs, &mut edits);
                }
            }
        }
        for take in &ctx.parsed.file.takes {
            for step in &take.steps {
                if let Does::Provide(needs) = &step.does {
                    rewrite_legacy_core_caps(needs, &mut edits);
                }
            }
        }

        // Resolve the local identifier for `nux/app`'s `app` resource: reuse
        // any existing import (including `use app as presence from "nux/app"`),
        // otherwise default to `app` unless already bound at top level.
        let existing_app_alias: Option<&str> = ctx.parsed.file.uses.iter().find_map(|u| {
            if u.from.text != "nux/app" {
                return None;
            }
            u.names
                .iter()
                .find(|n| n.name.text == "app")
                .map(|n| n.local().text.as_str())
        });
        let target_ident = existing_app_alias.unwrap_or("app");
        let top_level_collision =
            existing_app_alias.is_none() && is_locally_bound(ctx.parsed, target_ident);

        // Rewrite all remaining `here` references (e.g. `not here`, `since(here)`,
        // parenthesized groups, or `within` tasks) to `<target_ident>.open`,
        // tracking lexical shadowing for both `<target_ident>` and user-declared
        // `here` bindings per component/action/function/block.
        let mut remaining_here: Vec<(Span, bool)> = Vec::new();
        for decl in &ctx.parsed.file.declarations {
            let mut scope =
                ShadowScope::new(target_ident, top_level_collision, top_level_here_bound);
            collect_here_in_declaration(decl, &handled_here_spans, &mut scope, &mut remaining_here);
        }
        if !remaining_here.is_empty() {
            let mut rewrote_any = false;
            let replacement = format!("{target_ident}.open");
            for (span, shadowed) in remaining_here {
                if shadowed {
                    reviews.push(ManualReview {
                        file: ctx.path.to_owned(),
                        at: span,
                        code: "capabilities-v1.app_name_collision",
                        message: format!(
                            "cannot rewrite `here` to `{replacement}` because `{target_ident}` is shadowed in this scope"
                        ),
                        suggestion: Some(
                            "Import `app as app_state from \"nux/app\"` (or rename the shadowing binding) and replace `here` with `app_state.open`."
                                .to_owned(),
                        ),
                    });
                } else {
                    edits.push(
                        FileEdit::new(span, replacement.clone())
                            .with_label("capabilities-v1.here-to-app-open"),
                    );
                    rewrote_any = true;
                }
            }
            if rewrote_any
                && existing_app_alias.is_none()
                && let Some(use_edit) = add_use_import(ctx.parsed, ctx.source, "nux/app", "app")
            {
                edits.push(use_edit.with_label("capabilities-v1.import-app"));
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

fn rewrite_legacy_core_caps(clause: &NeedsClause, edits: &mut Vec<FileEdit>) {
    for item in &clause.items {
        match item.pattern.as_str() {
            "device" => edits.push(
                FileEdit::new(item.span, "client").with_label("capabilities-v1.device-to-client"),
            ),
            "cloud" => edits.push(
                FileEdit::new(item.span, "server").with_label("capabilities-v1.cloud-to-server"),
            ),
            _ => {}
        }
    }
}

fn clause_has_server_or_cloud(clause: &NeedsClause) -> bool {
    clause
        .items
        .iter()
        .any(|item| matches!(item.pattern.as_str(), "server" | "cloud"))
}

fn send_header_end_line(source: &str, send: &Send) -> u32 {
    if let Some(ty) = &send.answer {
        return ty.span.end.line;
    }
    if send.body.is_none() {
        return send.span.end.line;
    }
    let start_line = send
        .parameters
        .last()
        .map_or(send.name.span.end.line, |p| p.span.end.line);
    let body_start = send
        .body
        .as_ref()
        .map_or(start_line.saturating_add(1), |b| b.span.start.line);
    let mut line_num = start_line;
    while line_num < body_start {
        if let Some(text) = line_text(source, line_num)
            && text.contains(')')
        {
            return line_num;
        }
        line_num = line_num.saturating_add(1);
    }
    start_line
}

struct ShadowScope<'a> {
    target: &'a str,
    target_depth: usize,
    here_depth: usize,
}

#[derive(Clone, Copy)]
struct ScopeEntry {
    target: bool,
    here: bool,
}

impl<'a> ShadowScope<'a> {
    fn new(target: &'a str, target_initially_shadowed: bool, here_initially_bound: bool) -> Self {
        Self {
            target,
            target_depth: usize::from(target_initially_shadowed),
            here_depth: usize::from(here_initially_bound),
        }
    }

    fn is_shadowed(&self) -> bool {
        self.target_depth > 0
    }

    fn is_here_bound(&self) -> bool {
        self.here_depth > 0
    }

    fn enter_name(&mut self, name: &str) -> ScopeEntry {
        let target = name == self.target;
        let here = name == "here";
        if target {
            self.target_depth = self.target_depth.saturating_add(1);
        }
        if here {
            self.here_depth = self.here_depth.saturating_add(1);
        }
        ScopeEntry { target, here }
    }

    fn enter_component(&mut self, comp: &Component) -> ScopeEntry {
        let target = component_declares_name(comp, self.target);
        let here = component_declares_name(comp, "here");
        if target {
            self.target_depth = self.target_depth.saturating_add(1);
        }
        if here {
            self.here_depth = self.here_depth.saturating_add(1);
        }
        ScopeEntry { target, here }
    }

    fn exit_name(&mut self, entered: ScopeEntry) {
        if entered.target {
            self.target_depth = self.target_depth.saturating_sub(1);
        }
        if entered.here {
            self.here_depth = self.here_depth.saturating_sub(1);
        }
    }
}

fn span_key(span: Span) -> (u32, u32, u32, u32) {
    (span.start.line, span.start.column, span.end.line, span.end.column)
}

fn is_bare_here(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Name(name) if name == "here")
}

/// Converts a 1-based `(line, column)` [`Pos`] to a UTF-8 byte offset in `source`.
fn pos_to_byte(source: &str, pos: Pos) -> Option<usize> {
    if pos.line == 0 || pos.column == 0 {
        return None;
    }
    let mut cur_line: u32 = 1;
    let mut cur_col: u32 = 1;
    for (byte_idx, ch) in source.char_indices() {
        if cur_line == pos.line && cur_col == pos.column {
            return Some(byte_idx);
        }
        if ch == '\n' {
            cur_line = cur_line.saturating_add(1);
            cur_col = 1;
        } else {
            cur_col = cur_col.saturating_add(1);
        }
    }
    if cur_line == pos.line && cur_col == pos.column {
        Some(source.len())
    } else {
        None
    }
}

/// Converts a UTF-8 byte offset in `source` back to a 1-based [`Pos`].
fn byte_to_pos(source: &str, target_byte: usize) -> Option<Pos> {
    let prefix = source.get(..target_byte)?;
    let mut line: u32 = 1;
    let mut col: u32 = 1;
    for ch in prefix.chars() {
        if ch == '\n' {
            line = line.saturating_add(1);
            col = 1;
        } else {
            col = col.saturating_add(1);
        }
    }
    Some(Pos::new(line, col))
}

/// Returns whether `expr_span` in `source` is immediately enclosed by grouping
/// parentheses `(...)`.
fn is_wrapped_in_parens(source: &str, span: Span) -> bool {
    let Some(start) = pos_to_byte(source, span.start) else {
        return false;
    };
    let Some(end) = pos_to_byte(source, span.end) else {
        return false;
    };
    let before = source.get(..start).unwrap_or("").trim_end_matches([' ', '\t']);
    let after = source.get(end..).unwrap_or("").trim_start_matches([' ', '\t']);
    before.ends_with('(') && after.starts_with(')')
}

/// Computes a balanced, parenthesis-free deletion span for removing `and here`
/// (`delete_right = true`) or `here and ` (`delete_right = false`) from a
/// conjunctive expression `left and right`.
///
/// Because `primer-compile` does not retain grouping parentheses as separate
/// AST nodes, `left.span` and `right.span` exclude surrounding `(` / `)`. This
/// helper inspects the actual source text between `left.span.end` and
/// `right.span.start`, locates the `and` operator outside any parens belonging
/// to `left` or `right`, and fails closed (`None`) if the candidate deletion
/// would touch any parenthesis (in which case the caller falls back to
/// rewriting `here` to `app.open`).
fn conjunctive_delete_span(
    source: &str,
    left: &Expr,
    right: &Expr,
    delete_right: bool,
) -> Option<Span> {
    let left_start = pos_to_byte(source, left.span.start)?;
    let left_end = pos_to_byte(source, left.span.end)?;
    let right_start = pos_to_byte(source, right.span.start)?;
    let right_end = pos_to_byte(source, right.span.end)?;
    if left_end > right_start {
        return None;
    }
    // If the `here` operand itself is wrapped in parens (e.g. `(here) and a`),
    // fall back to `app.open` rather than trying to peel outer parens.
    let here_span = if delete_right { right.span } else { left.span };
    if is_wrapped_in_parens(source, here_span) {
        return None;
    }

    let between = source.get(left_end..right_start)?;
    // Find the standalone `and` keyword between `left` and `right`.
    let mut and_rel_start: Option<usize> = None;
    for (idx, _) in between.match_indices("and") {
        let before_ok = idx == 0
            || between
                .get(..idx)
                .and_then(|s| s.chars().next_back())
                .is_some_and(|c| !c.is_alphanumeric() && c != '_');
        let after_idx = idx.saturating_add(3);
        let after_ok = after_idx == between.len()
            || between
                .get(after_idx..)
                .and_then(|s| s.chars().next())
                .is_some_and(|c| !c.is_alphanumeric() && c != '_');
        if before_ok && after_ok {
            and_rel_start = Some(idx);
            break;
        }
    }
    let and_rel_start = and_rel_start?;
    let and_rel_end = and_rel_start.saturating_add(3);

    let (del_start, del_end) = if delete_right {
        // Skip any closing `)` belonging to `left`: start deleting at the
        // whitespace immediately preceding `and`.
        let pre_and = between.get(..and_rel_start)?;
        let ws_offset = pre_and.trim_end_matches([' ', '\t']).len();
        (left_end.saturating_add(ws_offset), right_end)
    } else {
        // Keep any opening `(` belonging to `right`: stop deleting right after
        // the whitespace immediately following `and`.
        let post_and = between.get(and_rel_end..)?;
        let ws_len = post_and.len().saturating_sub(post_and.trim_start_matches([' ', '\t']).len());
        (left_start, left_end.saturating_add(and_rel_end).saturating_add(ws_len))
    };

    let deleted = source.get(del_start..del_end)?;
    // Fail-closed invariant: never delete across any parenthesis or newline.
    if deleted.contains('(') || deleted.contains(')') || deleted.contains('\n') {
        return None;
    }
    Some(Span::new(
        byte_to_pos(source, del_start)?,
        byte_to_pos(source, del_end)?,
    ))
}

/// Collects `(delete_span, here_span)` pairs for every top-level conjunctive
/// `and here` / `here and` term inside `expr` that can be safely removed
/// without disturbing grouping parentheses.
fn collect_conjunctive_here(source: &str, expr: &Expr, out: &mut Vec<(Span, Span)>) {
    let ExprKind::Binary { operator: Operator::And, left, right } = &expr.kind else {
        return;
    };
    if is_bare_here(right) && !is_bare_here(left) {
        if let Some(del_span) = conjunctive_delete_span(source, left, right, true) {
            out.push((del_span, right.span));
        }
        collect_conjunctive_here(source, left, out);
    } else if is_bare_here(left) && !is_bare_here(right) {
        if let Some(del_span) = conjunctive_delete_span(source, left, right, false) {
            out.push((del_span, left.span));
        }
        collect_conjunctive_here(source, right, out);
    } else {
        collect_conjunctive_here(source, left, out);
        collect_conjunctive_here(source, right, out);
    }
}

/// Locates `keyword` immediately preceding `expr_start` on the same 1-based
/// line, returning `(ws_start_pos, kw_start_pos)` where `ws_start_pos` begins
/// the horizontal whitespace immediately preceding `keyword`.
fn find_keyword_before(source: &str, expr_start: Pos, keyword: &str) -> Option<(Pos, Pos)> {
    let line = line_text(source, expr_start.line)?;
    let prefix_chars = usize::try_from(expr_start.column.checked_sub(1)?).ok()?;
    let chars: Vec<char> = line.chars().collect();
    let mut end = prefix_chars.min(chars.len());
    while end > 0 && matches!(chars.get(end.saturating_sub(1)), Some(' ' | '\t')) {
        end = end.saturating_sub(1);
    }
    let kw_chars: Vec<char> = keyword.chars().collect();
    if end < kw_chars.len() {
        return None;
    }
    let kw_start = end.saturating_sub(kw_chars.len());
    let matched = chars
        .get(kw_start..end)
        .is_some_and(|slice| slice == kw_chars.as_slice());
    if !matched {
        return None;
    }
    // Must be preceded by whitespace (word boundary).
    if kw_start > 0 && !matches!(chars.get(kw_start.saturating_sub(1)), Some(' ' | '\t')) {
        return None;
    }
    let mut ws_start = kw_start;
    while ws_start > 0 && matches!(chars.get(ws_start.saturating_sub(1)), Some(' ' | '\t')) {
        ws_start = ws_start.saturating_sub(1);
    }
    let ws_col = u32::try_from(ws_start).ok()?.checked_add(1)?;
    let kw_col = u32::try_from(kw_start).ok()?.checked_add(1)?;
    Some((Pos::new(expr_start.line, ws_col), Pos::new(expr_start.line, kw_col)))
}

fn steps_touch_local_ui(steps: &[Step], router_names: &BTreeSet<&str>) -> bool {
    for step in steps {
        match step {
            Step::Assign { name, .. } if router_names.contains(name.text.as_str()) => return true,
            Step::Haptic { .. } => return true,
            Step::If { then, otherwise, .. } | Step::IfCase { then, otherwise, .. } => {
                if steps_touch_local_ui(then, router_names)
                    || otherwise
                        .as_ref()
                        .is_some_and(|o| steps_touch_local_ui(&o.steps, router_names))
                {
                    return true;
                }
            }
            Step::Match { cases, .. } => {
                if cases
                    .iter()
                    .any(|case| steps_touch_local_ui(&case.steps, router_names))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn migrate_component_tasks(
    ctx: &FileContext<'_>,
    comp: &Component,
    router_names: &BTreeSet<&str>,
    here_bound: bool,
    edits: &mut Vec<FileEdit>,
    reviews: &mut Vec<ManualReview>,
    handled_here_spans: &mut BTreeSet<(u32, u32, u32, u32)>,
) {
    let local_ui_actions: BTreeSet<&str> = comp
        .members
        .iter()
        .filter_map(|member| match member {
            Member::Action(act) if steps_touch_local_ui(&act.steps, router_names) => {
                Some(act.name.text.as_str())
            }
            _ => None,
        })
        .collect();

    for member in &comp.members {
        let Member::Task(task) = member else {
            continue;
        };
        let added_needs_ui = if here_bound {
            false
        } else {
            migrate_single_task(ctx, task, edits, handled_here_spans)
        };

        // Flag unmarked timed tasks targeting a local UI action for explicit
        // disambiguation (`needs ui` vs `within <dur>`).
        let has_needs_ui =
            added_needs_ui || task.needs.items.iter().any(|item| item.pattern == "ui");
        if let Some(schedule) = &task.schedule
            && !matches!(schedule.runs, Runs::Change)
            && schedule.within.is_none()
            && !has_needs_ui
            && let ExprKind::Name(action_name) = &schedule.action.kind
            && local_ui_actions.contains(action_name.as_str())
        {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: schedule.span,
                code: "capabilities-v1.timed_task_disambiguation",
                message: format!(
                    "timed task `{}` calls UI action `{action_name}` without `needs ui` or `within <dur>`",
                    task.name.text
                ),
                suggestion: Some(
                    "Add `needs ui` on the task for a foreground timer, or `within <dur> [else <action>]` on the schedule for wall-clock owed delivery."
                        .to_owned(),
                ),
            });
        }
    }
}

/// Rewrites `when here` / `when <cond> and here` / `when here and <cond>` on
/// `task` into `needs ui` when the task's schedule does not already use
/// `within <dur>` (which conflicts with `needs ui`). Returns `true` if
/// `needs ui` was added (or already satisfied).
fn migrate_single_task(
    ctx: &FileContext<'_>,
    task: &Task,
    edits: &mut Vec<FileEdit>,
    handled_here_spans: &mut BTreeSet<(u32, u32, u32, u32)>,
) -> bool {
    let Some(when_expr) = &task.when else {
        return false;
    };
    // Keep schedules that already declare `within <dur>` valid: do not convert
    // `here` into `needs ui` (let the general pass rewrite `here` to `app.open`).
    if task.schedule.as_ref().is_some_and(|s| s.within.is_some()) {
        return false;
    }
    let has_needs_ui = task.needs.items.iter().any(|item| item.pattern == "ui");

    if is_bare_here(when_expr) && !is_wrapped_in_parens(ctx.source, when_expr.span) {
        let Some((ws_start, kw_start)) =
            find_keyword_before(ctx.source, when_expr.span.start, "when")
        else {
            return false;
        };
        handled_here_spans.insert(span_key(when_expr.span));
        if has_needs_ui {
            edits.push(
                FileEdit::new(Span::new(ws_start, when_expr.span.end), "")
                    .with_label("capabilities-v1.drop-redundant-when-here"),
            );
        } else if task.needs.is_empty() && task.key.is_none() {
            edits.push(
                FileEdit::new(Span::new(kw_start, when_expr.span.end), "needs ui")
                    .with_label("capabilities-v1.when-here-to-needs-ui"),
            );
        } else if task.needs.is_empty() {
            edits.push(
                FileEdit::new(Span::new(ws_start, when_expr.span.end), "")
                    .with_label("capabilities-v1.drop-when-here"),
            );
            let header_line = task
                .key
                .as_ref()
                .map_or(when_expr.span.end.line, |k| k.span.end.line);
            if let Some(add) =
                insert_before_line_comment(ctx.source, header_line, "  needs ui".to_owned())
            {
                edits.push(add.with_label("capabilities-v1.add-needs-ui"));
            }
        } else {
            edits.push(
                FileEdit::new(Span::new(ws_start, when_expr.span.end), "")
                    .with_label("capabilities-v1.drop-when-here"),
            );
            if let Some(last_item) = task.needs.items.last() {
                let pos = last_item.span.end;
                edits.push(
                    FileEdit::new(Span::new(pos, pos), ", ui")
                        .with_label("capabilities-v1.append-needs-ui"),
                );
            }
        }
        return true;
    }

    let mut deletions = Vec::new();
    collect_conjunctive_here(ctx.source, when_expr, &mut deletions);
    if deletions.is_empty() {
        return false;
    }
    for &(_, here_span) in &deletions {
        handled_here_spans.insert(span_key(here_span));
    }

    if has_needs_ui {
        for (del_span, _) in deletions {
            edits.push(
                FileEdit::new(del_span, "").with_label("capabilities-v1.drop-and-here"),
            );
        }
        return true;
    }

    if task.needs.is_empty() {
        let header_line = task
            .key
            .as_ref()
            .map_or(when_expr.span.end.line, |k| k.span.end.line);
        let insert_edit =
            insert_before_line_comment(ctx.source, header_line, "  needs ui".to_owned());
        let mut merged_into_deletion = false;
        for (del_span, _) in deletions {
            if !merged_into_deletion
                && let Some(ref ins) = insert_edit
                && del_span.end == ins.at.start
            {
                edits.push(
                    FileEdit::new(del_span, "  needs ui")
                        .with_label("capabilities-v1.and-here-to-needs-ui"),
                );
                merged_into_deletion = true;
            } else {
                edits.push(
                    FileEdit::new(del_span, "").with_label("capabilities-v1.drop-and-here"),
                );
            }
        }
        if !merged_into_deletion
            && let Some(ins) = insert_edit
        {
            edits.push(ins.with_label("capabilities-v1.add-needs-ui"));
        }
    } else {
        for (del_span, _) in deletions {
            edits.push(FileEdit::new(del_span, "").with_label("capabilities-v1.drop-and-here"));
        }
        if let Some(last_item) = task.needs.items.last() {
            let pos = last_item.span.end;
            edits.push(
                FileEdit::new(Span::new(pos, pos), ", ui")
                    .with_label("capabilities-v1.append-needs-ui"),
            );
        }
    }

    true
}

fn is_value_bound_top_level(parsed: &primer_compile::syntax::Parsed, symbol: &str) -> bool {
    if parsed
        .file
        .uses
        .iter()
        .any(|used| used.names.iter().any(|n| n.local().text == symbol))
    {
        return true;
    }
    if parsed.file.tables.iter().any(|table| table.name.text == symbol) {
        return true;
    }
    parsed.file.declarations.iter().any(|decl| match decl {
        Declaration::Resource(d) => d.name.text == symbol,
        Declaration::Derive(d) => d.name.text == symbol,
        Declaration::Function(d) => d.name.text == symbol,
        Declaration::Shape(d) => d.name.text == symbol,
        Declaration::Enum(d) => d.name.text == symbol,
        Declaration::TypeAlias(d) => d.name.text == symbol,
        Declaration::Send(d) => d.name.text == symbol,
        Declaration::Operation(d) => d.name.text == symbol,
        Declaration::Component(_)
        | Declaration::Style(_)
        | Declaration::Event(_)
        | Declaration::Keyframes(_)
        | Declaration::Haptic(_)
        | Declaration::Tag(_)
        | Declaration::Theme(_)
        | Declaration::Font(_) => false,
    })
}

fn component_declares_name(comp: &Component, target: &str) -> bool {
    comp.members.iter().any(|member| match member {
        Member::Props { fields, .. } => fields.iter().any(|f| f.name.text == target),
        Member::State(s) => s.name.text == target,
        Member::Derive(d) => d.name.text == target,
        Member::Action(a) => a.name.text == target,
        Member::Mutation(m) => m.name.text == target,
        Member::Asked(a) => a.name.text == target,
        Member::Resource(r) => r.name.text == target,
        Member::Send(s) => s.name.text == target,
        _ => false,
    })
}

fn collect_here_in_declaration(
    decl: &Declaration,
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    match decl {
        Declaration::Component(comp) => {
            let entered_comp = scope.enter_component(comp);
            for member in &comp.members {
                match member {
                    Member::State(s) => {
                        collect_here_in_expr(&s.value, handled, scope, out);
                    }
                    Member::Derive(d) => collect_here_in_expr(&d.value, handled, scope, out),
                    Member::Action(a) => {
                        let entered_params: Vec<ScopeEntry> = a
                            .receives
                            .iter()
                            .map(|p| scope.enter_name(&p.name.text))
                            .collect();
                        collect_here_in_steps(&a.steps, handled, scope, out);
                        for entered in entered_params.into_iter().rev() {
                            scope.exit_name(entered);
                        }
                    }
                    Member::View { nodes, .. } => {
                        collect_here_in_nodes(nodes, handled, scope, out);
                    }
                    Member::Task(t) => {
                        if let Some(when) = &t.when {
                            collect_here_in_expr(when, handled, scope, out);
                        }
                        if let Some(key) = &t.key {
                            collect_here_in_expr(key, handled, scope, out);
                        }
                    }
                    Member::Asked(asked) => {
                        collect_here_in_expr(&asked.call, handled, scope, out);
                        if let Some(when) = &asked.when {
                            collect_here_in_expr(when, handled, scope, out);
                        }
                    }
                    Member::Animator(anim) => {
                        for layer in &anim.layers {
                            collect_here_in_attributes(&layer.attributes, handled, scope, out);
                            for line in &layer.lines {
                                collect_here_in_attributes(&line.attributes, handled, scope, out);
                            }
                        }
                    }
                    Member::Props { .. }
                    | Member::Slot { .. }
                    | Member::Table(_)
                    | Member::Goal(_)
                    | Member::Hearing(_)
                    | Member::Test(_)
                    | Member::Resource(_)
                    | Member::Send(_)
                    | Member::Mutation(_) => {}
                }
            }
            scope.exit_name(entered_comp);
        }
        Declaration::Derive(d) => collect_here_in_expr(&d.value, handled, scope, out),
        Declaration::Function(f) => {
            let entered_params: Vec<ScopeEntry> = f
                .parameters
                .iter()
                .map(|p| scope.enter_name(&p.name.text))
                .collect();
            collect_here_in_expr(&f.body, handled, scope, out);
            for entered in entered_params.into_iter().rev() {
                scope.exit_name(entered);
            }
        }
        Declaration::Operation(op) => {
            let entered_params: Vec<ScopeEntry> = op
                .parameters
                .iter()
                .map(|p| scope.enter_name(&p.name.text))
                .collect();
            collect_here_in_op_steps(&op.steps, handled, scope, out);
            for entered in entered_params.into_iter().rev() {
                scope.exit_name(entered);
            }
        }
        Declaration::Send(s) => {
            if let Some(body) = &s.body {
                let entered_params: Vec<ScopeEntry> = s
                    .parameters
                    .iter()
                    .map(|p| scope.enter_name(&p.name.text))
                    .collect();
                collect_here_in_steps(&body.steps, handled, scope, out);
                if let Some(answer) = &body.answer {
                    let entered_lets: Vec<ScopeEntry> = body
                        .steps
                        .iter()
                        .filter_map(|step| match step {
                            Step::Let { name, .. } => Some(scope.enter_name(&name.text)),
                            _ => None,
                        })
                        .collect();
                    collect_here_in_expr(answer, handled, scope, out);
                    for entered in entered_lets.into_iter().rev() {
                        scope.exit_name(entered);
                    }
                }
                for entered in entered_params.into_iter().rev() {
                    scope.exit_name(entered);
                }
            }
        }
        Declaration::Style(s) => {
            collect_here_in_attributes(&s.attributes, handled, scope, out);
            for part in &s.parts {
                collect_here_in_attributes(&part.attributes, handled, scope, out);
            }
        }
        Declaration::Keyframes(kf) => {
            collect_here_in_attributes(&kf.attributes, handled, scope, out);
            for frame in &kf.frames {
                collect_here_in_attributes(&frame.attributes, handled, scope, out);
            }
            for heading in &kf.headings {
                for frame in &heading.frames {
                    collect_here_in_attributes(&frame.attributes, handled, scope, out);
                }
            }
        }
        Declaration::Shape(_)
        | Declaration::Enum(_)
        | Declaration::TypeAlias(_)
        | Declaration::Resource(_)
        | Declaration::Theme(_)
        | Declaration::Font(_)
        | Declaration::Event(_)
        | Declaration::Haptic(_)
        | Declaration::Tag(_) => {}
    }
}

fn collect_here_in_attributes(
    attrs: &[Attribute],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    for attr in attrs {
        collect_here_in_expr(&attr.value, handled, scope, out);
    }
}

fn enter_pattern_names(pattern: &Pattern, scope: &mut ShadowScope<'_>) -> Vec<ScopeEntry> {
    fn collect<'a>(pattern: &'a Pattern, out: &mut Vec<&'a str>) {
        match pattern {
            Pattern::Some(name) => out.push(name.text.as_str()),
            Pattern::Variant { binders: Some(binders), .. } => {
                for b in binders {
                    if b.text != "_" {
                        out.push(b.text.as_str());
                    }
                }
            }
            Pattern::Or(alts) => {
                if let Some((_, first)) = alts.first() {
                    collect(first, out);
                }
            }
            _ => {}
        }
    }
    let mut names = Vec::new();
    collect(pattern, &mut names);
    names.into_iter().map(|n| scope.enter_name(n)).collect()
}

fn collect_here_in_nodes(
    nodes: &[Node],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    for node in nodes {
        match node {
            Node::Element(el) => {
                if let Some(args) = &el.arguments {
                    for arg in args {
                        collect_here_in_expr(&arg.value, handled, scope, out);
                    }
                }
                if let Some(content) = &el.content {
                    collect_here_in_expr(content, handled, scope, out);
                }
                collect_here_in_attributes(&el.attributes, handled, scope, out);
                collect_here_in_nodes(&el.children, handled, scope, out);
            }
            Node::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, scope, out);
                collect_here_in_nodes(then, handled, scope, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_nodes(&otherwise.nodes, handled, scope, out);
                }
            }
            Node::IfCase { head, then, otherwise, .. } => {
                collect_here_in_expr(&head.value, handled, scope, out);
                let entered = enter_pattern_names(&head.pattern, scope);
                collect_here_in_nodes(then, handled, scope, out);
                for entry in entered.into_iter().rev() {
                    scope.exit_name(entry);
                }
                if let Some(otherwise) = otherwise {
                    collect_here_in_nodes(&otherwise.nodes, handled, scope, out);
                }
            }
            Node::For { item, index, list, attributes, body, .. } => {
                collect_here_in_expr(list, handled, scope, out);
                let e1 = scope.enter_name(&item.text);
                let e2 = index.as_ref().map(|i| scope.enter_name(&i.text));
                collect_here_in_attributes(attributes, handled, scope, out);
                collect_here_in_nodes(body, handled, scope, out);
                if let Some(e2) = e2 {
                    scope.exit_name(e2);
                }
                scope.exit_name(e1);
            }
            Node::Match { value, cases, .. } => {
                collect_here_in_expr(value, handled, scope, out);
                for case in cases {
                    let entered = enter_pattern_names(&case.pattern, scope);
                    collect_here_in_nodes(&case.nodes, handled, scope, out);
                    for entry in entered.into_iter().rev() {
                        scope.exit_name(entry);
                    }
                }
            }
        }
    }
}

fn collect_here_in_steps(
    steps: &[Step],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    let mut let_entered = Vec::new();
    for step in steps {
        match step {
            Step::Assign { value, .. } => {
                collect_here_in_expr(value, handled, scope, out);
            }
            Step::Let { name, value, .. } => {
                collect_here_in_expr(value, handled, scope, out);
                let_entered.push(scope.enter_name(&name.text));
            }
            Step::Call { call, .. } | Step::Send { call, .. } => {
                collect_here_in_expr(call, handled, scope, out);
            }
            Step::Haptic { preset, intensity, .. } => {
                collect_here_in_expr(preset, handled, scope, out);
                if let Some(intensity) = intensity {
                    collect_here_in_expr(intensity, handled, scope, out);
                }
            }
            Step::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, scope, out);
                collect_here_in_steps(then, handled, scope, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_steps(&otherwise.steps, handled, scope, out);
                }
            }
            Step::IfCase { head, then, otherwise, .. } => {
                collect_here_in_expr(&head.value, handled, scope, out);
                let entered = enter_pattern_names(&head.pattern, scope);
                collect_here_in_steps(then, handled, scope, out);
                for entry in entered.into_iter().rev() {
                    scope.exit_name(entry);
                }
                if let Some(otherwise) = otherwise {
                    collect_here_in_steps(&otherwise.steps, handled, scope, out);
                }
            }
            Step::Match { value, cases, .. } => {
                collect_here_in_expr(value, handled, scope, out);
                for case in cases {
                    let entered = enter_pattern_names(&case.pattern, scope);
                    collect_here_in_steps(&case.steps, handled, scope, out);
                    for entry in entered.into_iter().rev() {
                        scope.exit_name(entry);
                    }
                }
            }
            Step::Refresh { .. } | Step::Fire { .. } => {}
        }
    }
    for entered in let_entered.into_iter().rev() {
        scope.exit_name(entered);
    }
}

fn collect_here_in_op_steps(
    steps: &[OperationStep],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    let mut let_entered = Vec::new();
    for step in steps {
        match step {
            OperationStep::Let { name, value, .. } => {
                collect_here_in_expr(value, handled, scope, out);
                let_entered.push(scope.enter_name(&name.text));
            }
            OperationStep::Expr { value, .. } => {
                collect_here_in_expr(value, handled, scope, out);
            }
            OperationStep::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, scope, out);
                collect_here_in_op_steps(then, handled, scope, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_op_steps(&otherwise.steps, handled, scope, out);
                }
            }
            OperationStep::IfCase { head, then, otherwise, .. } => {
                collect_here_in_expr(&head.value, handled, scope, out);
                let entered = enter_pattern_names(&head.pattern, scope);
                collect_here_in_op_steps(then, handled, scope, out);
                for entry in entered.into_iter().rev() {
                    scope.exit_name(entry);
                }
                if let Some(otherwise) = otherwise {
                    collect_here_in_op_steps(&otherwise.steps, handled, scope, out);
                }
            }
            OperationStep::Match { subject, cases, .. } => {
                collect_here_in_expr(subject, handled, scope, out);
                for case in cases {
                    let entered = enter_pattern_names(&case.pattern, scope);
                    collect_here_in_op_steps(&case.steps, handled, scope, out);
                    for entry in entered.into_iter().rev() {
                        scope.exit_name(entry);
                    }
                }
            }
        }
    }
    for entered in let_entered.into_iter().rev() {
        scope.exit_name(entered);
    }
}

fn collect_here_in_expr(
    expr: &Expr,
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    scope: &mut ShadowScope<'_>,
    out: &mut Vec<(Span, bool)>,
) {
    match &expr.kind {
        ExprKind::Name(name) if name == "here" => {
            if !scope.is_here_bound() && !handled.contains(&span_key(expr.span)) {
                out.push((expr.span, scope.is_shadowed()));
            }
        }
        ExprKind::Name(_)
        | ExprKind::Number(_)
        | ExprKind::Percent(_)
        | ExprKind::Rem(_)
        | ExprKind::Duration { .. }
        | ExprKind::Time { .. }
        | ExprKind::TimeOfDay { .. }
        | ExprKind::Boolean(_)
        | ExprKind::Text(_)
        | ExprKind::Color(_)
        | ExprKind::None => {}
        ExprKind::Template(parts) => {
            for part in parts {
                if let TemplatePart::Value(val) = part {
                    collect_here_in_expr(val, handled, scope, out);
                }
            }
        }
        ExprKind::List(items) => {
            for item in items {
                collect_here_in_expr(item, handled, scope, out);
            }
        }
        ExprKind::Field { of, .. } | ExprKind::Not(of) | ExprKind::Negative(of) => {
            collect_here_in_expr(of, handled, scope, out);
        }
        ExprKind::Lambda { receives, value } => {
            let entered = scope.enter_name(&receives.text);
            collect_here_in_expr(value, handled, scope, out);
            scope.exit_name(entered);
        }
        ExprKind::Index { of, index, .. } => {
            collect_here_in_expr(of, handled, scope, out);
            collect_here_in_expr(index, handled, scope, out);
        }
        ExprKind::Call { arguments, .. } => {
            for arg in arguments {
                collect_here_in_expr(&arg.value, handled, scope, out);
            }
        }
        ExprKind::QualifiedCall { target, arguments, .. } => {
            collect_here_in_expr(target, handled, scope, out);
            for arg in arguments {
                collect_here_in_expr(&arg.value, handled, scope, out);
            }
        }
        ExprKind::Is { value, .. } => {
            collect_here_in_expr(value, handled, scope, out);
        }
        ExprKind::Binary { left, right, .. } => {
            collect_here_in_expr(left, handled, scope, out);
            collect_here_in_expr(right, handled, scope, out);
        }
        ExprKind::If { condition, then, otherwise } => {
            collect_here_in_expr(condition, handled, scope, out);
            collect_here_in_expr(then, handled, scope, out);
            collect_here_in_expr(otherwise, handled, scope, out);
        }
        ExprKind::Match { value, cases, .. } => {
            collect_here_in_expr(value, handled, scope, out);
            for case in cases {
                let entered = enter_pattern_names(&case.pattern, scope);
                collect_here_in_expr(&case.value, handled, scope, out);
                for entry in entered.into_iter().rev() {
                    scope.exit_name(entry);
                }
            }
        }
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
        let normalized_pattern = match pattern {
            "device" => "client",
            "cloud" => "server",
            other => other,
        };
        let mut needs = vec![normalized_pattern.to_owned()];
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

    #[test]
    fn migrates_here_and_not_here_to_needs_ui_and_app_open_idempotently() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
use device from \"nux/app\"

routes nav
  offer \"/\"

component App
  state ready = false
  state armed = false

  task greet  when here
    change(show)

  task show  when ready and here
    change(show)

  task offer  when here and armed
    after(5m, show)

  task lapse  when ready and not here
    after(6h, give_up)

  action show
    nav = push(nav, path(\"offer\"))

  action give_up
    ready = false
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
use device, app from \"nux/app\"

routes nav
  offer \"/\"

component App
  state ready = false
  state armed = false

  task greet  needs ui
    change(show)

  task show  when ready  needs ui
    change(show)

  task offer  when armed  needs ui
    after(5m, show)

  task lapse  when ready and not app.open
    after(6h, give_up)

  action show
    nav = push(nav, path(\"offer\"))

  action give_up
    ready = false
"
        );
    }

    #[test]
    fn preserves_parentheses_existing_within_and_aliased_or_shadowed_app() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        // 1. Parenthesized conjunctions keep balanced grouping.
        let grouped = "\
routes nav
  offer \"/\"

component App
  state ready = false
  state pending = false

  task a  when here and (ready or pending)
    after(5m, show)

  task b  when (ready or pending) and here
    after(5m, show)

  task c  when here and ready
    after(1h, show)  within 6h

  action show
    nav = push(nav, path(\"offer\"))
";
        let files = vec![("main.pr".to_owned(), grouped.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("grouped idempotent");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        let after = &report.files[0].after;
        assert!(after.contains("task a  when (ready or pending)  needs ui"), "{after}");
        assert!(after.contains("task b  when (ready or pending)  needs ui"), "{after}");
        assert!(after.contains("task c  when app.open and ready\n    after(1h, show)  within 6h"), "{after}");
        assert!(primer_compile::read(after).refusals.is_empty(), "must parse cleanly:\n{after}");

        // 2. Existing `use app as presence from "nux/app"` rewrites to `presence.open`.
        let aliased = "\
use app as presence from \"nux/app\"

component App
  state missed = false
  task gone  when not here
    change(mark)
  action mark
    missed = true
";
        let aliased_report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), aliased.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("aliased idempotent");
        assert!(aliased_report.reviews.is_empty(), "{:?}", aliased_report.reviews);
        assert!(
            aliased_report.files[0].after.contains("when not presence.open"),
            "{}",
            aliased_report.files[0].after
        );
        assert_eq!(aliased_report.files[0].after.matches("from \"nux/app\"").count(), 1);

        // 3. Component-level `state app = false` shadows `app` and emits ManualReview instead of breaking.
        let shadowed = "\
component App
  state app = false
  action mark
    app = here
";
        let shadowed_report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), shadowed.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("shadowed idempotent");
        assert!(shadowed_report.files.is_empty(), "must not corrupt shadowed binding");
        assert_eq!(shadowed_report.reviews.len(), 1);
        assert_eq!(shadowed_report.reviews[0].code, "capabilities-v1.app_name_collision");
    }

    #[test]
    fn flags_unmarked_timed_ui_task_for_manual_review() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
routes nav
  offer \"/\"

component App
  state armed = false

  task nudge  when armed
    after(5m, show)

  action show
    nav = push(nav, path(\"offer\"))
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let report = run_codemod(
            codemod,
            &files,
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.files.is_empty());
        assert_eq!(report.reviews.len(), 1);
        assert_eq!(report.reviews[0].code, "capabilities-v1.timed_task_disambiguation");
    }

    #[test]
    fn migrates_here_in_resource_when_clauses() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
source lookup(): string

component App
  resource beta = lookup() when here
";
        let report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), src.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        let after = &report.files[0].after;
        assert!(after.contains("use app from \"nux/app\""), "{after}");
        assert!(after.contains("resource beta = lookup() when app.open"), "{after}");

        let aliased = "\
use app as presence from \"nux/app\"
source lookup(): string

component App
  resource beta = lookup() when here
";
        let aliased_report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), aliased.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("aliased idempotent");
        assert!(aliased_report.reviews.is_empty(), "{:?}", aliased_report.reviews);
        assert!(
            aliased_report.files[0].after.contains("resource beta = lookup() when presence.open"),
            "{}",
            aliased_report.files[0].after
        );
    }

    #[test]
    fn preserves_user_declared_here_bindings() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let cases = [
            (
                "component state here",
                "\
component App
  state here = false
  state done = false

  task greet  when here
    change(finish)

  action finish
    done = true
",
            ),
            (
                "top-level derive here",
                "\
derive here = true

component App
  derive away = not here
",
            ),
            (
                "function parameter here",
                "\
fn echo(here: boolean): boolean = here

component App
  derive x = echo(true)
",
            ),
            (
                "local let and match case here",
                "\
component App
  state flag = false
  state maybe: option<boolean> = some(true)
  derive matched = match maybe { case some(here) => here, case none => false }
  action run
    let here = true
    flag = here
",
            ),
        ];

        for (label, src) in cases {
            let report = run_codemod(
                codemod,
                &[("main.pr".to_owned(), src.to_owned())],
                MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
            )
            .unwrap_or_else(|e| panic!("{label}: {e}"));
            assert!(
                report.files.is_empty(),
                "{label}: user-declared `here` must not be rewritten: {:?}",
                report.files
            );
            assert!(
                report.reviews.is_empty(),
                "{label}: user-declared `here` must not emit reviews: {:?}",
                report.reviews
            );
        }

        // Non-value declarations named `here` (e.g. `haptic`, `keyframes`) do not
        // bind `here` in the value namespace, so legacy presence reads still migrate.
        let non_value_src = "\
haptic here = \"success\"

component App
  derive away = not here
";
        let report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), non_value_src.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("non-value haptic declaration should not block here migration");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert!(
            report.files[0].after.contains("use app from \"nux/app\""),
            "{}",
            report.files[0].after
        );
        assert!(
            report.files[0].after.contains("derive away = not app.open"),
            "{}",
            report.files[0].after
        );
    }

    #[test]
    fn migrates_side_first_externs_server_steps_and_legacy_device_cloud_caps_idempotently() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
resource client local_name: string
resource server remote_flag: boolean
source client check_local(id: string): boolean
source server hero(topic: string): Picture
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=topic)
  still
send server notify(msg: string)
  track(msg)
send legacy_hook(id: string)  needs ui, device
send legacy_cloud(id: string)  needs cloud

component App
  task t  when local_name != \"\"  needs device
    after(10s, done)
  action done  needs ui, device
    exit

test \"migrates provide\"
  provide ui, device, cloud
";
        let report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), src.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
resource local_name: string  needs client
resource remote_flag: boolean  needs server
source check_local(id: string): boolean  needs client
source hero(topic: string): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=topic)
  still
send notify(msg: string)  needs server
  track(msg)
send legacy_hook(id: string)  needs ui, client
send legacy_cloud(id: string)  needs server

component App
  task t  when local_name != \"\"  needs client
    after(10s, done)
  action done  needs ui, client
    exit

test \"migrates provide\"
  provide ui, client, server
"
        );
    }

    #[test]
    fn preserves_server_placement_when_migrating_legacy_capability_comments() {
        let codemod = find_codemod("capabilities-v1").expect("registered");
        let src = "\
// @capability orders.read effect=read
source server order(id: string): string

// @capability orders.write effect=stage_draft
send server create_order(id: string): string

// @capability orders.state effect=read
resource server latest_order: string

// @capability drafts.read effect=read
source client diff(head: number): string
";
        let report = run_codemod(
            codemod,
            &[("main.pr".to_owned(), src.to_owned())],
            MigrateOptions { verify_idempotent: true, ..MigrateOptions::default() },
        )
        .expect("idempotent");
        assert!(report.reviews.is_empty(), "{:?}", report.reviews);
        assert_eq!(report.files.len(), 1);
        assert_eq!(
            report.files[0].after,
            "\
source order(id: string): string  needs server, orders.read

send create_order(id: string): string  needs server, orders.write, draft

resource latest_order: string  needs server, orders.state

source diff(head: number): string  needs drafts.read
"
        );
    }
}
