//! `capabilities-v1` codemod:
//! 1. Upgrades legacy `// @capability ...` comment pragmas and redundant
//!    `client` extern keywords on library `resource`, `source`, `send`, and
//!    `tag` declarations to first-class brace-free `needs` clauses.
//! 2. Migrates legacy `here` / `not here` presence checks to `needs ui` on
//!    tasks (`when here`, `when <cond> and here`, `when here and <cond>`) and
//!    `app.open` (+ `use app from "nux/app"`) for remaining expressions such as
//!    `not here` or `since(here)`.
//! 3. Emits `ManualReview` items for unmarked timed tasks targeting a local UI
//!    action that must choose between `needs ui` (foreground timer) and
//!    `within <dur>` (wall-clock timer with owed delivery).

use std::collections::BTreeSet;

use primer_compile::syntax::{
    Attribute, Comment, Component, Declaration, Expr, ExprKind, Member, Node, OperationStep,
    Operator, Pos, Runs, Side, Span, Step, Task, TemplatePart,
};

use crate::ast_edit::{add_use_import, delete_lines, is_locally_bound, line_text};
use crate::codemod::{Codemod, FileContext, FileTransform, ManualReview};
use crate::patch::FileEdit;

/// Migrates `// @capability` comments, host `client` externs, and legacy
/// `here` / `not here` presence checks to first-class `needs` clauses and
/// `app.open`.
pub struct CapabilitiesV1;

impl Codemod for CapabilitiesV1 {
    fn id(&self) -> &'static str {
        "capabilities-v1"
    }

    fn summary(&self) -> &'static str {
        "Upgrade `// @capability` comments, host `client` externs, and `here` checks to `needs` / `app.open`."
    }

    fn description(&self) -> &'static str {
        "Rewrites legacy `// @capability <id> effect=<read|stage_draft|host_ui> draft_required=<true|false>` \
         comments on `resource`, `source`, `send`, and `tag` declarations into brace-free `needs` clauses, \
         removes redundant `client` placement keywords on host-provided externs, and migrates `here` / `not here` \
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
                Declaration::Component(comp) => {
                    migrate_component_tasks(
                        ctx,
                        comp,
                        &router_names,
                        &mut edits,
                        &mut reviews,
                        &mut handled_here_spans,
                    );
                }
                _ => {}
            }
        }

        // Rewrite all remaining `here` references (e.g. `not here`, `since(here)`)
        // to `app.open` and import `app` from `"nux/app"`.
        let mut remaining_here = Vec::new();
        for decl in &ctx.parsed.file.declarations {
            collect_here_in_declaration(decl, &handled_here_spans, &mut remaining_here);
        }
        if !remaining_here.is_empty() {
            let app_imported_from_nux_app = ctx.parsed.file.uses.iter().any(|u| {
                u.from.text == "nux/app"
                    && u.names
                        .iter()
                        .any(|n| n.name.text == "app" && n.local().text == "app")
            });
            if !app_imported_from_nux_app && is_locally_bound(ctx.parsed, "app") {
                for span in remaining_here {
                    reviews.push(ManualReview {
                        file: ctx.path.to_owned(),
                        at: span,
                        code: "capabilities-v1.app_name_collision",
                        message: "cannot rewrite `here` to `app.open` because `app` is already bound in this file".to_owned(),
                        suggestion: Some(
                            "Import `app as app_state from \"nux/app\"` and replace `here` with `app_state.open`."
                                .to_owned(),
                        ),
                    });
                }
            } else {
                for span in remaining_here {
                    edits.push(
                        FileEdit::new(span, "app.open")
                            .with_label("capabilities-v1.here-to-app-open"),
                    );
                }
                if !app_imported_from_nux_app
                    && let Some(use_edit) = add_use_import(ctx.parsed, ctx.source, "nux/app", "app")
                {
                    edits.push(use_edit.with_label("capabilities-v1.import-app"));
                }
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

fn span_key(span: Span) -> (u32, u32, u32, u32) {
    (span.start.line, span.start.column, span.end.line, span.end.column)
}

fn is_bare_here(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Name(name) if name == "here")
}

/// Returns true if `expr` is `here` or a conjunction consisting solely of `here`.
fn is_only_here(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(name) => name == "here",
        ExprKind::Binary { operator: Operator::And, left, right } => {
            is_only_here(left) && is_only_here(right)
        }
        _ => false,
    }
}

/// Marks every `Name("here")` span inside `expr` as handled.
fn mark_all_here(expr: &Expr, handled: &mut BTreeSet<(u32, u32, u32, u32)>) {
    match &expr.kind {
        ExprKind::Name(name) if name == "here" => {
            handled.insert(span_key(expr.span));
        }
        ExprKind::Binary { left, right, .. } => {
            mark_all_here(left, handled);
            mark_all_here(right, handled);
        }
        _ => {}
    }
}

/// Collects `(delete_span, here_span)` pairs for every top-level conjunctive
/// `and here` / `here and` term inside `expr`.
fn collect_conjunctive_here(expr: &Expr, out: &mut Vec<(Span, Span)>) {
    let ExprKind::Binary { operator: Operator::And, left, right } = &expr.kind else {
        return;
    };
    if is_bare_here(right) && !is_only_here(left) {
        out.push((Span::new(left.span.end, right.span.end), right.span));
        collect_conjunctive_here(left, out);
    } else if is_bare_here(left) && !is_only_here(right) {
        out.push((Span::new(left.span.start, right.span.start), left.span));
        collect_conjunctive_here(right, out);
    } else {
        collect_conjunctive_here(left, out);
        collect_conjunctive_here(right, out);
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
            Step::If { then, otherwise, .. } => {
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
        let added_needs_ui = migrate_single_task(ctx, task, edits, handled_here_spans);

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
/// `task` into `needs ui`. Returns `true` if `needs ui` was added (or already
/// present and satisfied).
fn migrate_single_task(
    ctx: &FileContext<'_>,
    task: &Task,
    edits: &mut Vec<FileEdit>,
    handled_here_spans: &mut BTreeSet<(u32, u32, u32, u32)>,
) -> bool {
    let Some(when_expr) = &task.when else {
        return false;
    };
    let has_needs_ui = task.needs.items.iter().any(|item| item.pattern == "ui");

    if is_only_here(when_expr) {
        let Some((ws_start, kw_start)) =
            find_keyword_before(ctx.source, when_expr.span.start, "when")
        else {
            return false;
        };
        mark_all_here(when_expr, handled_here_spans);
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
    collect_conjunctive_here(when_expr, &mut deletions);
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

fn collect_here_in_declaration(
    decl: &Declaration,
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    out: &mut Vec<Span>,
) {
    match decl {
        Declaration::Component(comp) => {
            for member in &comp.members {
                match member {
                    Member::State(s) => {
                        collect_here_in_expr(&s.value, handled, out);
                    }
                    Member::Derive(d) => collect_here_in_expr(&d.value, handled, out),
                    Member::Action(a) => collect_here_in_steps(&a.steps, handled, out),
                    Member::View { nodes, .. } => collect_here_in_nodes(nodes, handled, out),
                    Member::Task(t) => {
                        if let Some(when) = &t.when {
                            collect_here_in_expr(when, handled, out);
                        }
                        if let Some(key) = &t.key {
                            collect_here_in_expr(key, handled, out);
                        }
                    }
                    Member::Asked(asked) => collect_here_in_expr(&asked.call, handled, out),
                    Member::Animator(anim) => {
                        for layer in &anim.layers {
                            collect_here_in_attributes(&layer.attributes, handled, out);
                            for line in &layer.lines {
                                collect_here_in_attributes(&line.attributes, handled, out);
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
        }
        Declaration::Derive(d) => collect_here_in_expr(&d.value, handled, out),
        Declaration::Function(f) => collect_here_in_expr(&f.body, handled, out),
        Declaration::Operation(op) => collect_here_in_op_steps(&op.steps, handled, out),
        Declaration::Send(s) => {
            if let Some(body) = &s.body {
                collect_here_in_steps(&body.steps, handled, out);
            }
        }
        Declaration::Style(s) => {
            collect_here_in_attributes(&s.attributes, handled, out);
            for part in &s.parts {
                collect_here_in_attributes(&part.attributes, handled, out);
            }
        }
        Declaration::Keyframes(kf) => {
            collect_here_in_attributes(&kf.attributes, handled, out);
            for frame in &kf.frames {
                collect_here_in_attributes(&frame.attributes, handled, out);
            }
            for heading in &kf.headings {
                for frame in &heading.frames {
                    collect_here_in_attributes(&frame.attributes, handled, out);
                }
            }
        }
        Declaration::Shape(_)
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
    out: &mut Vec<Span>,
) {
    for attr in attrs {
        collect_here_in_expr(&attr.value, handled, out);
    }
}

fn collect_here_in_nodes(
    nodes: &[Node],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    out: &mut Vec<Span>,
) {
    for node in nodes {
        match node {
            Node::Element(el) => {
                if let Some(args) = &el.arguments {
                    for arg in args {
                        collect_here_in_expr(&arg.value, handled, out);
                    }
                }
                if let Some(content) = &el.content {
                    collect_here_in_expr(content, handled, out);
                }
                collect_here_in_attributes(&el.attributes, handled, out);
                collect_here_in_nodes(&el.children, handled, out);
            }
            Node::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, out);
                collect_here_in_nodes(then, handled, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_nodes(&otherwise.nodes, handled, out);
                }
            }
            Node::For { list, attributes, body, .. } => {
                collect_here_in_expr(list, handled, out);
                collect_here_in_attributes(attributes, handled, out);
                collect_here_in_nodes(body, handled, out);
            }
            Node::Match { value, cases, .. } => {
                collect_here_in_expr(value, handled, out);
                for case in cases {
                    collect_here_in_nodes(&case.nodes, handled, out);
                }
            }
        }
    }
}

fn collect_here_in_steps(
    steps: &[Step],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    out: &mut Vec<Span>,
) {
    for step in steps {
        match step {
            Step::Assign { value, .. } | Step::Let { value, .. } => {
                collect_here_in_expr(value, handled, out);
            }
            Step::Call { call, .. } | Step::Send { call, .. } => {
                collect_here_in_expr(call, handled, out);
            }
            Step::Haptic { preset, intensity, .. } => {
                collect_here_in_expr(preset, handled, out);
                if let Some(intensity) = intensity {
                    collect_here_in_expr(intensity, handled, out);
                }
            }
            Step::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, out);
                collect_here_in_steps(then, handled, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_steps(&otherwise.steps, handled, out);
                }
            }
            Step::Match { value, cases, .. } => {
                collect_here_in_expr(value, handled, out);
                for case in cases {
                    collect_here_in_steps(&case.steps, handled, out);
                }
            }
            Step::Refresh { .. } | Step::Fire { .. } => {}
        }
    }
}

fn collect_here_in_op_steps(
    steps: &[OperationStep],
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    out: &mut Vec<Span>,
) {
    for step in steps {
        match step {
            OperationStep::Let { value, .. } | OperationStep::Expr { value, .. } => {
                collect_here_in_expr(value, handled, out);
            }
            OperationStep::If { condition, then, otherwise, .. } => {
                collect_here_in_expr(condition, handled, out);
                collect_here_in_op_steps(then, handled, out);
                if let Some(otherwise) = otherwise {
                    collect_here_in_op_steps(&otherwise.steps, handled, out);
                }
            }
            OperationStep::Match { subject, cases, .. } => {
                collect_here_in_expr(subject, handled, out);
                for case in cases {
                    collect_here_in_op_steps(&case.steps, handled, out);
                }
            }
        }
    }
}

fn collect_here_in_expr(
    expr: &Expr,
    handled: &BTreeSet<(u32, u32, u32, u32)>,
    out: &mut Vec<Span>,
) {
    match &expr.kind {
        ExprKind::Name(name) if name == "here" => {
            if !handled.contains(&span_key(expr.span)) {
                out.push(expr.span);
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
                    collect_here_in_expr(val, handled, out);
                }
            }
        }
        ExprKind::List(items) => {
            for item in items {
                collect_here_in_expr(item, handled, out);
            }
        }
        ExprKind::Field { of, .. }
        | ExprKind::Not(of)
        | ExprKind::Negative(of)
        | ExprKind::Lambda { value: of, .. } => {
            collect_here_in_expr(of, handled, out);
        }
        ExprKind::Index { of, index, .. } => {
            collect_here_in_expr(of, handled, out);
            collect_here_in_expr(index, handled, out);
        }
        ExprKind::Call { arguments, .. } => {
            for arg in arguments {
                collect_here_in_expr(&arg.value, handled, out);
            }
        }
        ExprKind::Binary { left, right, .. } => {
            collect_here_in_expr(left, handled, out);
            collect_here_in_expr(right, handled, out);
        }
        ExprKind::If { condition, then, otherwise } => {
            collect_here_in_expr(condition, handled, out);
            collect_here_in_expr(then, handled, out);
            collect_here_in_expr(otherwise, handled, out);
        }
        ExprKind::Match { value, cases, .. } => {
            collect_here_in_expr(value, handled, out);
            for case in cases {
                collect_here_in_expr(&case.value, handled, out);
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
}
