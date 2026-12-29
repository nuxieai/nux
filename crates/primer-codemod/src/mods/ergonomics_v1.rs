//! `ergonomics-v1` — strictly behavior-preserving Wave 3 ergonomics codemod.
//!
//! Automatically unwraps `mutation m: T ... then act` handlers whose exclusive
//! 0-parameter action `act` starts with `match m` having an empty `case none`
//! arm into `action act(r: T)`, subject to:
//! 1. **Parse completeness** (no parse refusals or broken component lines),
//! 2. **Exclusive resolved handler ownership** (no other caller from `on`,
//!    `task`, controls, views, animators, other actions, or other mutations), and
//! 3. **Full lifted-binder scope safety** across ALL binders lifted out of the
//!    `case some(r)` arm (both `r` and every top-level `let <x>` inside the
//!    `some` arm) against preceding and trailing statements.
//!
//! Shared handlers, mismatched-mutation handlers, scope-conflicting handlers,
//! incomplete drafts, unpreservable comments, and non-empty `case none`
//! handlers (whose promotion changes runtime behavior on transport failures)
//! are left untouched and reported via [`ManualReview`].

use std::collections::{BTreeMap, BTreeSet};

use primer_compile::byte_range;
use primer_compile::syntax::{
    Action, Comment, Component, Declaration, Expr, ExprKind, File, Member, Mutation, Node, Pattern,
    Pos, Span, Step, StepCase, TemplatePart,
};

use crate::ast_edit::{line_char_len, line_ending, line_text, whole_line_range_span};
use crate::codemod::{Codemod, FileContext, FileTransform, ManualReview};
use crate::patch::FileEdit;

/// Behavior-preserving Wave 3 ergonomics migration (`ergonomics-v1`).
pub struct ErgonomicsV1;

impl Codemod for ErgonomicsV1 {
    fn id(&self) -> &'static str {
        "ergonomics-v1"
    }

    fn summary(&self) -> &'static str {
        "Unwrap exclusive empty-`case none` mutation `then` handlers into `action act(r: T)`."
    }

    fn description(&self) -> &'static str {
        "Rewrites exclusive 0-arg mutation `then` actions that match their mutation with an empty \
         `case none` arm into 1-arg `action act(r: T)` handlers when scope-safe. Shared handlers, \
         scope-conflicting handlers, and non-empty `case none` handlers are left untouched and \
         reported for manual review."
    }

    fn transform_file(&self, ctx: &FileContext<'_>) -> FileTransform {
        run_mutation_unwrap(ctx, false)
    }
}

/// Shared implementation for `ergonomics-v1` (`promote_dead_none == false`) and
/// `promote-dead-none-v1` (`promote_dead_none == true`).
pub(super) fn run_mutation_unwrap(
    ctx: &FileContext<'_>,
    promote_dead_none: bool,
) -> FileTransform {
    let mut edits = Vec::new();
    let mut reviews = Vec::new();

    let file_reserved = collect_file_declared_names(&ctx.parsed.file);

    for decl in &ctx.parsed.file.declarations {
        if let Declaration::Component(comp) = decl {
            transform_component(
                ctx,
                comp,
                &file_reserved,
                promote_dead_none,
                &mut edits,
                &mut reviews,
            );
        }
    }

    FileTransform { edits, reviews }
}

fn collect_file_declared_names(file: &File) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for u in &file.uses {
        for entry in &u.names {
            names.insert(entry.name.text.clone());
            if let Some(alias) = &entry.alias {
                names.insert(alias.text.clone());
            }
        }
    }
    for decl in &file.declarations {
        match decl {
            Declaration::Component(c) => {
                names.insert(c.name.text.clone());
            }
            Declaration::Shape(s) => {
                names.insert(s.name.text.clone());
            }
            Declaration::Enum(e) => {
                names.insert(e.name.text.clone());
            }
            Declaration::TypeAlias(t) => {
                names.insert(t.name.text.clone());
            }
            Declaration::Resource(r) => {
                names.insert(r.name.text.clone());
            }
            Declaration::Send(s) => {
                names.insert(s.name.text.clone());
            }
            Declaration::Function(f) => {
                names.insert(f.name.text.clone());
            }
            Declaration::Operation(o) => {
                names.insert(o.name.text.clone());
            }
            Declaration::Derive(d) => {
                names.insert(d.name.text.clone());
            }
            Declaration::Style(s) => {
                names.insert(s.name.text.clone());
            }
            Declaration::Font(f) => {
                names.insert(f.name.text.clone());
            }
            Declaration::Event(e) => {
                names.insert(e.name.text.clone());
            }
            Declaration::Keyframes(k) => {
                names.insert(k.name.text.clone());
            }
            Declaration::Haptic(h) => {
                names.insert(h.name.text.clone());
            }
            Declaration::Tag(t) => {
                names.insert(t.name.text.clone());
            }
            Declaration::Theme(_) => {}
        }
    }
    for table in &file.tables {
        names.insert(table.name.text.clone());
    }
    names
}

struct ComponentRefs {
    then_owners: BTreeMap<String, usize>,
    other_refs: BTreeSet<String>,
    all_used_names: BTreeSet<String>,
}

fn collect_pattern_binders(pattern: &Pattern, out: &mut BTreeSet<String>) {
    match pattern {
        Pattern::Some(name) => {
            out.insert(name.text.clone());
        }
        Pattern::Variant { binders: Some(binders), .. } => {
            for b in binders {
                if b.text != "_" {
                    out.insert(b.text.clone());
                }
            }
        }
        Pattern::Or(alts) => {
            for (_, alt) in alts {
                collect_pattern_binders(alt, out);
            }
        }
        _ => {}
    }
}

fn collect_expr_refs(expr: &Expr, out: &mut BTreeSet<String>) {
    match &expr.kind {
        ExprKind::Name(name) => {
            out.insert(name.clone());
        }
        ExprKind::Call { name, arguments } => {
            out.insert(name.text.clone());
            for arg in arguments {
                collect_expr_refs(&arg.value, out);
            }
        }
        ExprKind::QualifiedCall { target, arguments, .. } => {
            collect_expr_refs(target, out);
            for arg in arguments {
                collect_expr_refs(&arg.value, out);
            }
        }
        ExprKind::Is { value, qualifier, .. } => {
            collect_expr_refs(value, out);
            if let Some(q) = qualifier {
                out.insert(q.text.clone());
            }
        }
        ExprKind::Template(parts) => {
            for part in parts {
                if let TemplatePart::Value(v) = part {
                    collect_expr_refs(v, out);
                }
            }
        }
        ExprKind::List(items) => {
            for item in items {
                collect_expr_refs(item, out);
            }
        }
        ExprKind::Field { of, .. } | ExprKind::Not(of) | ExprKind::Negative(of) => {
            collect_expr_refs(of, out);
        }
        ExprKind::Index { of, index, .. } => {
            collect_expr_refs(of, out);
            collect_expr_refs(index, out);
        }
        ExprKind::Lambda { receives, value } => {
            out.insert(receives.text.clone());
            collect_expr_refs(value, out);
        }
        ExprKind::Binary { left, right, .. } => {
            collect_expr_refs(left, out);
            collect_expr_refs(right, out);
        }
        ExprKind::If { condition, then, otherwise } => {
            collect_expr_refs(condition, out);
            collect_expr_refs(then, out);
            collect_expr_refs(otherwise, out);
        }
        ExprKind::Match { value, cases, .. } => {
            collect_expr_refs(value, out);
            for case in cases {
                collect_expr_refs(&case.value, out);
            }
        }
        ExprKind::Number(_)
        | ExprKind::Percent(_)
        | ExprKind::Rem(_)
        | ExprKind::Duration { .. }
        | ExprKind::Time { .. }
        | ExprKind::TimeOfDay { .. }
        | ExprKind::Text(_)
        | ExprKind::Color(_)
        | ExprKind::Boolean(_)
        | ExprKind::None => {}
    }
}

fn collect_view_refs(nodes: &[Node], out: &mut BTreeSet<String>) {
    for node in nodes {
        match node {
            Node::Element(el) => {
                if let Some(args) = &el.arguments {
                    for arg in args {
                        collect_expr_refs(&arg.value, out);
                    }
                }
                if let Some(content) = &el.content {
                    collect_expr_refs(content, out);
                }
                for attr in &el.attributes {
                    collect_expr_refs(&attr.value, out);
                }
                for part in &el.parts {
                    for attr in &part.attributes {
                        collect_expr_refs(&attr.value, out);
                    }
                }
                collect_view_refs(&el.children, out);
            }
            Node::If { condition, then, otherwise, .. } => {
                collect_expr_refs(condition, out);
                collect_view_refs(then, out);
                if let Some(els) = otherwise {
                    collect_view_refs(&els.nodes, out);
                }
            }
            Node::IfCase { head, then, otherwise, .. } => {
                collect_expr_refs(&head.value, out);
                collect_pattern_binders(&head.pattern, out);
                collect_view_refs(then, out);
                if let Some(els) = otherwise {
                    collect_view_refs(&els.nodes, out);
                }
            }
            Node::For { list, attributes, body, .. } => {
                collect_expr_refs(list, out);
                for attr in attributes {
                    collect_expr_refs(&attr.value, out);
                }
                collect_view_refs(body, out);
            }
            Node::Match { value, cases, .. } => {
                collect_expr_refs(value, out);
                for case in cases {
                    collect_view_refs(&case.nodes, out);
                }
            }
        }
    }
}

fn collect_action_call_refs(
    steps: &[Step],
    other_refs: &mut BTreeSet<String>,
    all_names: &mut BTreeSet<String>,
) {
    for step in steps {
        match step {
            Step::Call { call, .. } => {
                match &call.kind {
                    ExprKind::Name(name) => {
                        other_refs.insert(name.clone());
                    }
                    ExprKind::Call { name, .. } => {
                        other_refs.insert(name.text.clone());
                    }
                    _ => collect_expr_refs(call, other_refs),
                }
                collect_expr_refs(call, all_names);
            }
            Step::Assign { name, value, .. } => {
                all_names.insert(name.text.clone());
                collect_expr_refs(value, all_names);
            }
            Step::Send { mutation, call, .. } => {
                all_names.insert(mutation.text.clone());
                collect_expr_refs(call, all_names);
            }
            Step::Let { name, value, .. } => {
                all_names.insert(name.text.clone());
                collect_expr_refs(value, all_names);
            }
            Step::Refresh { read, .. } => {
                all_names.insert(read.text.clone());
            }
            Step::Fire { trigger, .. } => {
                all_names.insert(trigger.text.clone());
            }
            Step::Haptic { preset, intensity, .. } => {
                collect_expr_refs(preset, all_names);
                if let Some(i) = intensity {
                    collect_expr_refs(i, all_names);
                }
            }
            Step::If { condition, then, otherwise, .. } => {
                collect_expr_refs(condition, all_names);
                collect_action_call_refs(then, other_refs, all_names);
                if let Some(els) = otherwise {
                    collect_action_call_refs(&els.steps, other_refs, all_names);
                }
            }
            Step::IfCase { head, then, otherwise, .. } => {
                collect_expr_refs(&head.value, all_names);
                collect_pattern_binders(&head.pattern, all_names);
                collect_action_call_refs(then, other_refs, all_names);
                if let Some(els) = otherwise {
                    collect_action_call_refs(&els.steps, other_refs, all_names);
                }
            }
            Step::Match { value, cases, .. } => {
                collect_expr_refs(value, all_names);
                for case in cases {
                    collect_pattern_binders(&case.pattern, all_names);
                    collect_action_call_refs(&case.steps, other_refs, all_names);
                }
            }
        }
    }
}

fn collect_component_refs(comp: &Component) -> ComponentRefs {
    let mut then_owners: BTreeMap<String, usize> = BTreeMap::new();
    let mut other_refs = BTreeSet::new();
    let mut all_used_names = BTreeSet::new();

    for member in &comp.members {
        match member {
            Member::Props { fields, .. } => {
                for f in fields {
                    all_used_names.insert(f.name.text.clone());
                    if let Some(default) = &f.default {
                        collect_expr_refs(default, &mut all_used_names);
                    }
                }
            }
            Member::State(s) => {
                all_used_names.insert(s.name.text.clone());
                collect_expr_refs(&s.value, &mut all_used_names);
            }
            Member::Derive(d) => {
                all_used_names.insert(d.name.text.clone());
                collect_expr_refs(&d.value, &mut all_used_names);
            }
            Member::Asked(a) => {
                all_used_names.insert(a.name.text.clone());
                collect_expr_refs(&a.call, &mut all_used_names);
                if let Some(when) = &a.when {
                    collect_expr_refs(when, &mut all_used_names);
                }
            }
            Member::Mutation(m) => {
                all_used_names.insert(m.name.text.clone());
                if let Some(then) = &m.then {
                    let count = then_owners.entry(then.action.text.clone()).or_insert(0);
                    *count = count.saturating_add(1);
                    all_used_names.insert(then.action.text.clone());
                }
                if let Some(else_action) = &m.else_action {
                    other_refs.insert(else_action.action.text.clone());
                    all_used_names.insert(else_action.action.text.clone());
                }
            }
            Member::Action(act) => {
                all_used_names.insert(act.name.text.clone());
                collect_action_call_refs(&act.steps, &mut other_refs, &mut all_used_names);
            }
            Member::Hearing(h) => {
                if let Some(otherwise) = &h.otherwise {
                    other_refs.insert(otherwise.text.clone());
                    all_used_names.insert(otherwise.text.clone());
                }
                if let Some(action) = &h.action {
                    collect_expr_refs(action, &mut other_refs);
                    collect_expr_refs(action, &mut all_used_names);
                }
            }
            Member::Task(t) => {
                all_used_names.insert(t.name.text.clone());
                if let Some(when) = &t.when {
                    collect_expr_refs(when, &mut all_used_names);
                }
                if let Some(key) = &t.key {
                    collect_expr_refs(key, &mut all_used_names);
                }
                if let Some(sched) = &t.schedule {
                    collect_expr_refs(&sched.action, &mut other_refs);
                    collect_expr_refs(&sched.action, &mut all_used_names);
                    if let Some(otherwise) = &sched.otherwise {
                        other_refs.insert(otherwise.text.clone());
                        all_used_names.insert(otherwise.text.clone());
                    }
                }
            }
            Member::View { nodes, .. } => {
                collect_view_refs(nodes, &mut other_refs);
                collect_view_refs(nodes, &mut all_used_names);
            }
            Member::Animator(anim) => {
                for layer in &anim.layers {
                    for attr in &layer.attributes {
                        collect_expr_refs(&attr.value, &mut other_refs);
                        collect_expr_refs(&attr.value, &mut all_used_names);
                    }
                    for line in &layer.lines {
                        for attr in &line.attributes {
                            collect_expr_refs(&attr.value, &mut other_refs);
                            collect_expr_refs(&attr.value, &mut all_used_names);
                        }
                    }
                }
            }
            Member::Slot { .. }
            | Member::Table(_)
            | Member::Goal(_)
            | Member::Test(_)
            | Member::Resource(_)
            | Member::Send(_) => {}
        }
    }

    ComponentRefs { then_owners, other_refs, all_used_names }
}

/// Checks whether `expr` reads any name in `targets` that is not shadowed by
/// `shadowed`.
fn expr_reads_any(
    expr: &Expr,
    targets: &BTreeSet<&str>,
    shadowed: &BTreeSet<String>,
) -> bool {
    match &expr.kind {
        ExprKind::Name(name) => {
            !shadowed.contains(name) && targets.contains(name.as_str())
        }
        ExprKind::Call { name, arguments } => {
            (!shadowed.contains(&name.text) && targets.contains(name.text.as_str()))
                || arguments
                    .iter()
                    .any(|arg| expr_reads_any(&arg.value, targets, shadowed))
        }
        ExprKind::QualifiedCall { target, arguments, .. } => {
            expr_reads_any(target, targets, shadowed)
                || arguments
                    .iter()
                    .any(|arg| expr_reads_any(&arg.value, targets, shadowed))
        }
        ExprKind::Is { value, qualifier, .. } => {
            expr_reads_any(value, targets, shadowed)
                || qualifier
                    .as_ref()
                    .is_some_and(|q| !shadowed.contains(&q.text) && targets.contains(q.text.as_str()))
        }
        ExprKind::Template(parts) => parts.iter().any(|part| match part {
            TemplatePart::Text(_) => false,
            TemplatePart::Value(v) => expr_reads_any(v, targets, shadowed),
        }),
        ExprKind::List(items) => items.iter().any(|e| expr_reads_any(e, targets, shadowed)),
        ExprKind::Field { of, .. } | ExprKind::Not(of) | ExprKind::Negative(of) => {
            expr_reads_any(of, targets, shadowed)
        }
        ExprKind::Index { of, index, .. } => {
            expr_reads_any(of, targets, shadowed) || expr_reads_any(index, targets, shadowed)
        }
        ExprKind::Lambda { receives, value } => {
            let mut inner = shadowed.clone();
            inner.insert(receives.text.clone());
            expr_reads_any(value, targets, &inner)
        }
        ExprKind::Binary { left, right, .. } => {
            expr_reads_any(left, targets, shadowed) || expr_reads_any(right, targets, shadowed)
        }
        ExprKind::If { condition, then, otherwise } => {
            expr_reads_any(condition, targets, shadowed)
                || expr_reads_any(then, targets, shadowed)
                || expr_reads_any(otherwise, targets, shadowed)
        }
        ExprKind::Match { value, cases, .. } => {
            if expr_reads_any(value, targets, shadowed) {
                return true;
            }
            cases.iter().any(|case| {
                let mut inner = shadowed.clone();
                collect_pattern_binders(&case.pattern, &mut inner);
                expr_reads_any(&case.value, targets, &inner)
            })
        }
        ExprKind::Number(_)
        | ExprKind::Percent(_)
        | ExprKind::Rem(_)
        | ExprKind::Duration { .. }
        | ExprKind::Time { .. }
        | ExprKind::TimeOfDay { .. }
        | ExprKind::Text(_)
        | ExprKind::Color(_)
        | ExprKind::Boolean(_)
        | ExprKind::None => false,
    }
}

/// Checks whether any step in `steps` reads, writes, sends into, or redeclares
/// any name in `targets` (respecting inner block-scoped `let` / `case some`
/// shadowing).
fn steps_reference_any(
    steps: &[Step],
    targets: &BTreeSet<&str>,
    outer_shadowed: &BTreeSet<String>,
) -> bool {
    let mut shadowed = outer_shadowed.clone();
    for step in steps {
        match step {
            Step::Assign { name, value, .. } => {
                if targets.contains(name.text.as_str())
                    || expr_reads_any(value, targets, &shadowed)
                {
                    return true;
                }
            }
            Step::Send { mutation, call, .. } => {
                if targets.contains(mutation.text.as_str())
                    || expr_reads_any(call, targets, &shadowed)
                {
                    return true;
                }
            }
            Step::Call { call, .. } => {
                if expr_reads_any(call, targets, &shadowed) {
                    return true;
                }
            }
            Step::Let { name, value, .. } => {
                if expr_reads_any(value, targets, &shadowed) {
                    return true;
                }
                if targets.contains(name.text.as_str()) {
                    return true;
                }
                shadowed.insert(name.text.clone());
            }
            Step::Refresh { read, .. } => {
                if targets.contains(read.text.as_str()) {
                    return true;
                }
            }
            Step::Fire { .. } => {}
            Step::Haptic { preset, intensity, .. } => {
                if expr_reads_any(preset, targets, &shadowed)
                    || intensity
                        .as_ref()
                        .is_some_and(|i| expr_reads_any(i, targets, &shadowed))
                {
                    return true;
                }
            }
            Step::If { condition, then, otherwise, .. } => {
                if expr_reads_any(condition, targets, &shadowed)
                    || steps_reference_any(then, targets, &shadowed)
                    || otherwise
                        .as_ref()
                        .is_some_and(|els| steps_reference_any(&els.steps, targets, &shadowed))
                {
                    return true;
                }
            }
            Step::IfCase { head, then, otherwise, .. } => {
                if expr_reads_any(&head.value, targets, &shadowed) {
                    return true;
                }
                let mut case_shadowed = shadowed.clone();
                collect_pattern_binders(&head.pattern, &mut case_shadowed);
                if steps_reference_any(then, targets, &case_shadowed)
                    || otherwise
                        .as_ref()
                        .is_some_and(|els| steps_reference_any(&els.steps, targets, &shadowed))
                {
                    return true;
                }
            }
            Step::Match { value, cases, .. } => {
                if expr_reads_any(value, targets, &shadowed) {
                    return true;
                }
                for case in cases {
                    let mut case_shadowed = shadowed.clone();
                    collect_pattern_binders(&case.pattern, &mut case_shadowed);
                    if steps_reference_any(&case.steps, targets, &case_shadowed) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Checks whether ANY step in `steps` assigns to `name`, sends into `name`,
/// refreshes `name`, or calls `pending(name)`/`failed(name)`/`failure(name)`.
fn steps_write_or_query_target(steps: &[Step], name: &str) -> bool {
    fn expr_queries(expr: &Expr, target: &str) -> bool {
        match &expr.kind {
            ExprKind::Call { name, arguments } => {
                if matches!(name.text.as_str(), "pending" | "failed" | "failure")
                    && arguments.iter().any(|arg| {
                        matches!(&arg.value.kind, ExprKind::Name(n) if n == target)
                    })
                {
                    return true;
                }
                arguments.iter().any(|arg| expr_queries(&arg.value, target))
            }
            ExprKind::QualifiedCall { target: base, arguments, .. } => {
                expr_queries(base, target)
                    || arguments.iter().any(|arg| expr_queries(&arg.value, target))
            }
            ExprKind::Is { value, .. } => expr_queries(value, target),
            ExprKind::Template(parts) => parts.iter().any(|p| match p {
                TemplatePart::Text(_) => false,
                TemplatePart::Value(v) => expr_queries(v, target),
            }),
            ExprKind::List(items) => items.iter().any(|e| expr_queries(e, target)),
            ExprKind::Field { of, .. } | ExprKind::Not(of) | ExprKind::Negative(of) => {
                expr_queries(of, target)
            }
            ExprKind::Index { of, index, .. } => {
                expr_queries(of, target) || expr_queries(index, target)
            }
            ExprKind::Lambda { value, .. } => expr_queries(value, target),
            ExprKind::Binary { left, right, .. } => {
                expr_queries(left, target) || expr_queries(right, target)
            }
            ExprKind::If { condition, then, otherwise } => {
                expr_queries(condition, target)
                    || expr_queries(then, target)
                    || expr_queries(otherwise, target)
            }
            ExprKind::Match { value, cases, .. } => {
                expr_queries(value, target)
                    || cases.iter().any(|c| expr_queries(&c.value, target))
            }
            _ => false,
        }
    }

    for step in steps {
        match step {
            Step::Assign { name: target, value, .. } => {
                if target.text == name || expr_queries(value, name) {
                    return true;
                }
            }
            Step::Send { mutation, call, .. } => {
                if mutation.text == name || expr_queries(call, name) {
                    return true;
                }
            }
            Step::Refresh { read, .. } => {
                if read.text == name {
                    return true;
                }
            }
            Step::Call { call, .. } => {
                if expr_queries(call, name) {
                    return true;
                }
            }
            Step::Let { value, .. } => {
                if expr_queries(value, name) {
                    return true;
                }
            }
            Step::Haptic { preset, intensity, .. } => {
                if expr_queries(preset, name)
                    || intensity.as_ref().is_some_and(|i| expr_queries(i, name))
                {
                    return true;
                }
            }
            Step::If { condition, then, otherwise, .. } => {
                if expr_queries(condition, name)
                    || steps_write_or_query_target(then, name)
                    || otherwise
                        .as_ref()
                        .is_some_and(|els| steps_write_or_query_target(&els.steps, name))
                {
                    return true;
                }
            }
            Step::IfCase { head, then, otherwise, .. } => {
                if expr_queries(&head.value, name)
                    || steps_write_or_query_target(then, name)
                    || otherwise
                        .as_ref()
                        .is_some_and(|els| steps_write_or_query_target(&els.steps, name))
                {
                    return true;
                }
            }
            Step::Match { value, cases, .. } => {
                if expr_queries(value, name)
                    || cases
                        .iter()
                        .any(|c| steps_write_or_query_target(&c.steps, name))
                {
                    return true;
                }
            }
            Step::Fire { .. } => {}
        }
    }
    false
}

fn step_span(step: &Step) -> Span {
    match step {
        Step::Assign { span, .. }
        | Step::Call { span, .. }
        | Step::Send { span, .. }
        | Step::Let { span, .. }
        | Step::Refresh { span, .. }
        | Step::Fire { span, .. }
        | Step::Haptic { span, .. }
        | Step::If { span, .. }
        | Step::IfCase { span, .. }
        | Step::Match { span, .. } => *span,
    }
}

/// Dedents lines in `start_line..=end_line` so the minimum indentation of
/// executable (non-blank, non-comment-only) lines becomes `target_indent`
/// spaces. Comment-only lines that sit shallower than the executable base are
/// aligned to `target_indent` while deeper comments preserve their relative
/// indentation.
fn dedent_line_block(
    source: &str,
    start_line: u32,
    end_line: u32,
    target_indent: usize,
    nl: &str,
) -> Option<String> {
    if start_line == 0 || start_line > end_line {
        return None;
    }
    let mut raw_lines = Vec::new();
    let mut code_min_indent: Option<usize> = None;
    let mut comment_min_indent: Option<usize> = None;
    let mut line = start_line;
    while line <= end_line {
        let text = line_text(source, line)?;
        let trimmed = text.trim_start();
        if !trimmed.is_empty() {
            let leading = text.len().saturating_sub(text.trim_start_matches(' ').len());
            if trimmed.starts_with("//") {
                comment_min_indent = Some(match comment_min_indent {
                    Some(cur) => cur.min(leading),
                    None => leading,
                });
            } else {
                code_min_indent = Some(match code_min_indent {
                    Some(cur) => cur.min(leading),
                    None => leading,
                });
            }
        }
        raw_lines.push(text);
        if line == end_line {
            break;
        }
        line = line.saturating_add(1);
    }
    let base = code_min_indent.or(comment_min_indent).unwrap_or(0);
    let pad = " ".repeat(target_indent);
    let mut out = String::new();
    for (idx, text) in raw_lines.iter().enumerate() {
        if idx > 0 {
            out.push_str(nl);
        }
        let trimmed = text.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let leading = text.len().saturating_sub(text.trim_start_matches(' ').len());
        let stripped = if leading >= base {
            text.get(base..).unwrap_or(trimmed)
        } else {
            trimmed
        };
        out.push_str(&pad);
        out.push_str(stripped);
    }
    Some(out)
}

/// Formats comments attached to a `case` header, indented to `target_indent`.
fn format_comments(comments: &[Comment], target_indent: usize, nl: &str) -> Option<String> {
    if comments.is_empty() {
        return None;
    }
    let pad = " ".repeat(target_indent);
    let mut out = String::new();
    for (idx, comment) in comments.iter().enumerate() {
        if idx > 0 {
            out.push_str(nl);
        }
        out.push_str(&pad);
        out.push_str("//");
        out.push_str(&comment.text);
    }
    Some(out)
}

/// Extracts the rewritten body of a `StepCase` (supporting both multi-line
/// indented blocks and inline `case ... => step` arms) and prepends any
/// comments attached to the `case` header.
///
/// Returns `Ok(None)` ONLY when `case.steps.is_empty()` and `case.comments.is_empty()`.
/// Returns `Err(())` if `case.steps` is non-empty but source extraction fails.
fn extract_case_body(
    source: &str,
    case: &StepCase,
    target_indent: usize,
    nl: &str,
) -> Result<Option<String>, ()> {
    let header_comments = format_comments(&case.comments, target_indent, nl);
    if case.steps.is_empty() {
        return Ok(header_comments);
    }

    let body = if case.at.end.line < case.span.end.line {
        let start_line = case.at.end.line.saturating_add(1);
        let end_line = case.span.end.line;
        dedent_line_block(source, start_line, end_line, target_indent, nl).ok_or(())?
    } else {
        // Inline `case some(res) => step` or `case none => step` arm.
        let first = case.steps.first().ok_or(())?;
        let last = case.steps.last().ok_or(())?;
        let steps_span = Span::new(step_span(first).start, step_span(last).end);
        let (start_b, end_b) = byte_range(source, steps_span).ok_or(())?;
        let raw = source.get(start_b..end_b).ok_or(())?.trim();
        if raw.is_empty() {
            return Err(());
        }
        let pad = " ".repeat(target_indent);
        format!("{pad}{raw}")
    };

    match header_comments {
        Some(c) => Ok(Some(format!("{c}{nl}{body}"))),
        None => Ok(Some(body)),
    }
}

/// Returns true when `line` contains a `//` comment outside string literals.
fn line_has_comment(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i = i.saturating_add(2);
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i = i.saturating_add(1);
            continue;
        }
        match b {
            b'"' | b'`' => {
                in_quote = Some(b);
                i = i.saturating_add(1);
            }
            b'/' if bytes.get(i.saturating_add(1)) == Some(&b'/') => return true,
            _ => i = i.saturating_add(1),
        }
    }
    false
}

/// Checks whether a `match` block contains any comment lines or trailing
/// header comments inside `match_span` that would NOT be preserved by copying
/// `some_case` (and `none_case` when `include_none` is true).
fn has_unpreserved_match_comments(
    source: &str,
    match_span: Span,
    some_case: &StepCase,
    none_case: &StepCase,
    include_none: bool,
) -> bool {
    let mut preserved_lines: BTreeSet<u32> = BTreeSet::new();
    for c in &some_case.comments {
        preserved_lines.insert(c.span.start.line);
    }
    if some_case.at.end.line < some_case.span.end.line {
        let mut l = some_case.at.end.line.saturating_add(1);
        while l <= some_case.span.end.line {
            preserved_lines.insert(l);
            if l == some_case.span.end.line {
                break;
            }
            l = l.saturating_add(1);
        }
    }
    if include_none {
        for c in &none_case.comments {
            preserved_lines.insert(c.span.start.line);
        }
        if none_case.at.end.line < none_case.span.end.line {
            let mut l = none_case.at.end.line.saturating_add(1);
            while l <= none_case.span.end.line {
                preserved_lines.insert(l);
                if l == none_case.span.end.line {
                    break;
                }
                l = l.saturating_add(1);
            }
        }
    }

    let mut line = match_span.start.line;
    while line <= match_span.end.line {
        if let Some(text) = line_text(source, line)
            && !preserved_lines.contains(&line)
            && line_has_comment(text)
        {
            return true;
        }
        if line == match_span.end.line {
            break;
        }
        line = line.saturating_add(1);
    }
    false
}

/// Returns the header replacement span for `action name`, `action name()`,
/// `action name ()`, or a multiline empty parameter list `action name(\n)`.
/// Returns `Err(())` if an empty parameter list contains comments or unexpected
/// tokens that cannot be safely replaced without data loss.
fn action_header_replace_span(source: &str, name_span: Span) -> Result<Span, ()> {
    let (_, after_name) = byte_range(source, name_span).ok_or(())?;
    let rest = source.get(after_name..).ok_or(())?;
    let mut line = name_span.end.line;
    let mut col = name_span.end.column;
    let mut chars = rest.chars().peekable();

    // Optional horizontal spaces/tabs before `(` on the same line.
    while let Some(&c) = chars.peek() {
        if c == ' ' || c == '\t' {
            chars.next();
            col = col.saturating_add(1);
        } else {
            break;
        }
    }
    if chars.peek() != Some(&'(') {
        return Ok(name_span);
    }
    chars.next();
    col = col.saturating_add(1);

    // Consume whitespace/newlines inside the empty parameter list.
    while let Some(&c) = chars.peek() {
        match c {
            ' ' | '\t' | '\r' => {
                chars.next();
                col = col.saturating_add(1);
            }
            '\n' => {
                chars.next();
                line = line.saturating_add(1);
                col = 1;
            }
            ')' => {
                chars.next();
                col = col.saturating_add(1);
                return Ok(Span::new(name_span.start, Pos::new(line, col)));
            }
            _ => return Err(()),
        }
    }
    Err(())
}

fn leading_spaces(source: &str, line: u32) -> usize {
    line_text(source, line)
        .map(|text| text.len().saturating_sub(text.trim_start_matches(' ').len()))
        .unwrap_or(0)
}

fn find_some_and_none_cases(cases: &[StepCase]) -> Option<(&StepCase, &str, &StepCase)> {
    if cases.len() != 2 {
        return None;
    }
    let mut some_arm: Option<(&StepCase, &str)> = None;
    let mut none_arm: Option<&StepCase> = None;
    for case in cases {
        match &case.pattern {
            Pattern::Some(binder) => {
                if some_arm.is_some() {
                    return None;
                }
                some_arm = Some((case, binder.text.as_str()));
            }
            Pattern::None => {
                if none_arm.is_some() {
                    return None;
                }
                none_arm = Some(case);
            }
            _ => return None,
        }
    }
    let (s, binder) = some_arm?;
    let n = none_arm?;
    Some((s, binder, n))
}

fn transform_component(
    ctx: &FileContext<'_>,
    comp: &Component,
    file_reserved: &BTreeSet<String>,
    promote_dead_none: bool,
    edits: &mut Vec<FileEdit>,
    reviews: &mut Vec<ManualReview>,
) {
    let mut actions_by_name: BTreeMap<&str, &Action> = BTreeMap::new();
    let mut mutations: Vec<&Mutation> = Vec::new();
    let mut mutation_names: BTreeSet<&str> = BTreeSet::new();
    for member in &comp.members {
        match member {
            Member::Action(act) => {
                actions_by_name.insert(act.name.text.as_str(), act);
            }
            Member::Mutation(m) => {
                mutations.push(m);
                mutation_names.insert(m.name.text.as_str());
            }
            _ => {}
        }
    }

    if mutations.is_empty() {
        return;
    }

    // 0. Parse-completeness guard: never rewrite mutations when the parser
    //    recovered from refusals or omitted broken lines in this file/component.
    let has_parse_errors = !ctx.parsed.refusals.is_empty()
        || !ctx.parsed.file.broken.is_empty()
        || !comp.broken.is_empty();
    if has_parse_errors {
        let has_then = mutations.iter().any(|m| m.then.is_some());
        if has_then {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: comp.name.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.parse_errors"
                } else {
                    "ergonomics_v1.parse_errors"
                },
                message: format!(
                    "Skipped mutation migration in `{}` because the file has parse errors; fix syntax errors first so incomplete statements are never dropped",
                    comp.name.text
                ),
                suggestion: Some("Run `nux check` to resolve parse errors before re-running this codemod.".to_owned()),
            });
        }
        return;
    }

    let refs = collect_component_refs(comp);
    let mut reserved_names: BTreeSet<String> = file_reserved.clone();
    reserved_names.extend(refs.all_used_names.iter().cloned());
    let nl = line_ending(ctx.source);

    for mutation in mutations {
        let Some(then_at) = &mutation.then else {
            continue;
        };
        let act_name = then_at.action.text.as_str();
        let Some(&act) = actions_by_name.get(act_name) else {
            continue;
        };
        // Skip actions that already accept parameters (idempotent).
        if !act.receives.is_empty() || !act.untyped.is_empty() {
            continue;
        }
        // Locate top-level `match <mutation>` step, or detect a match against
        // a different declared mutation.
        let mut match_candidate: Option<(usize, Span, &StepCase, &str, &StepCase)> = None;
        let mut mismatched_other: Option<(Span, &str)> = None;
        for (idx, step) in act.steps.iter().enumerate() {
            if let Step::Match { span, value, cases, broken, .. } = step
                && !*broken
                && let ExprKind::Name(n) = &value.kind
            {
                if n == &mutation.name.text {
                    if let Some((some_case, binder, none_case)) = find_some_and_none_cases(cases) {
                        match_candidate = Some((idx, *span, some_case, binder, none_case));
                    }
                    break;
                } else if mutation_names.contains(n.as_str()) && mismatched_other.is_none() {
                    mismatched_other = Some((*span, n.as_str()));
                }
            }
        }
        let Some((match_idx, match_span, some_case, binder, none_case)) = match_candidate else {
            if let Some((mismatch_span, other_mut)) = mismatched_other {
                reviews.push(ManualReview {
                    file: ctx.path.to_owned(),
                    at: mismatch_span,
                    code: if promote_dead_none {
                        "promote_dead_none_v1.mismatched_mutation_match"
                    } else {
                        "ergonomics_v1.mismatched_mutation_match"
                    },
                    message: format!(
                        "`{act_name}` is the `then` handler of `{}` but matches mutation `{other_mut}` instead",
                        mutation.name.text
                    ),
                    suggestion: Some(format!(
                        "Verify whether `{act_name}` should match `{}` or be wired to `{other_mut}`.",
                        mutation.name.text
                    )),
                });
            }
            continue;
        };

        let none_is_empty = none_case.steps.is_empty();
        // `promote-dead-none-v1` only acts on non-empty `case none` arms.
        if promote_dead_none && none_is_empty {
            continue;
        }

        // 1. Exclusive-owner guard.
        let then_count = refs.then_owners.get(act_name).copied().unwrap_or(0);
        let has_other_caller = refs.other_refs.contains(act_name);
        if then_count != 1 || has_other_caller {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: act.name.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.shared_then_handler"
                } else {
                    "ergonomics_v1.shared_then_handler"
                },
                message: format!(
                    "`{act_name}` is used by callers other than `{}`'s `then`, so its arity cannot be changed automatically",
                    mutation.name.text
                ),
                suggestion: Some(format!(
                    "Extract a dedicated 1-parameter `then` handler for `{}` if you want to unwrap `match {}`.",
                    mutation.name.text, mutation.name.text
                )),
            });
            continue;
        }

        // 2. Non-empty `case none` under behavior-preserving `ergonomics-v1`: report only.
        if !none_is_empty && !promote_dead_none {
            let suggested_else = format!("{act_name}_failed");
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: none_case.at,
                code: "ergonomics_v1.dead_none_branch",
                message: format!(
                    "`{act_name}` has a non-empty `case none` on `{}` which never ran on transport failures; moving it changes runtime behavior",
                    mutation.name.text
                ),
                suggestion: Some(format!(
                    "Add `else {suggested_else}` on `mutation {}` (or run `promote-dead-none-v1` after review) and move the `case none` steps into `action {suggested_else}`.",
                    mutation.name.text
                )),
            });
            continue;
        }

        // 3. Comment-preservation guard: never silently delete comments attached
        //    to removed `case none` or unpreserved lines inside the `match`.
        if has_unpreserved_match_comments(
            ctx.source,
            match_span,
            some_case,
            none_case,
            promote_dead_none,
        ) {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: match_span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.unpreserved_comments"
                } else {
                    "ergonomics_v1.unpreserved_comments"
                },
                message: format!(
                    "`match {}` in `{act_name}` has comments on a removed `case` line that would be lost by unwrapping",
                    mutation.name.text
                ),
                suggestion: Some("Move or remove comments on `case none` before re-running this codemod.".to_owned()),
            });
            continue;
        }

        // 4. Full lifted-binder scope-safety guard.
        let mut lifted_binders: BTreeSet<&str> = BTreeSet::new();
        lifted_binders.insert(binder);
        for step in &some_case.steps {
            if let Step::Let { name, .. } = step {
                lifted_binders.insert(name.text.as_str());
            }
        }
        let preceding = act.steps.get(..match_idx).unwrap_or(&[]);
        let trailing = act
            .steps
            .get(match_idx.saturating_add(1)..)
            .unwrap_or(&[]);
        let empty_shadow = BTreeSet::new();
        let binder_set: BTreeSet<&str> = BTreeSet::from([binder]);

        let mut scope_conflict = false;
        if steps_write_or_query_target(&act.steps, binder) {
            scope_conflict = true;
        }
        if some_case
            .steps
            .iter()
            .any(|s| matches!(s, Step::Let { name, .. } if name.text == binder))
        {
            scope_conflict = true;
        }
        if steps_reference_any(preceding, &binder_set, &empty_shadow)
            || preceding
                .iter()
                .any(|s| matches!(s, Step::Let { name, .. } if lifted_binders.contains(name.text.as_str())))
        {
            scope_conflict = true;
        }
        if steps_reference_any(trailing, &lifted_binders, &empty_shadow) {
            scope_conflict = true;
        }

        if scope_conflict {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: act.name.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.scope_conflict"
                } else {
                    "ergonomics_v1.scope_conflict"
                },
                message: format!(
                    "Unwrapping `match {}` in `{act_name}` would cause a binder or shadowing conflict with surrounding statements",
                    mutation.name.text
                ),
                suggestion: Some(format!(
                    "Rename conflicting local bindings or parameter `{binder}` manually before unwrapping `{act_name}`."
                )),
            });
            continue;
        }

        let Some((type_start, type_end)) = byte_range(ctx.source, mutation.is.span) else {
            continue;
        };
        let Some(type_text) = ctx.source.get(type_start..type_end) else {
            continue;
        };

        let match_indent = leading_spaces(ctx.source, match_span.start.line);
        let act_indent = leading_spaces(ctx.source, act.span.start.line);
        let body_indent = act_indent.saturating_add(2);

        // Extract `some` arm body (supporting both multi-line blocks and inline `=>` arms).
        let Ok(some_body_text) = extract_case_body(ctx.source, some_case, match_indent, nl) else {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: some_case.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.extract_failed"
                } else {
                    "ergonomics_v1.extract_failed"
                },
                message: format!(
                    "Could not safely extract the `case some({binder})` body in `{act_name}`"
                ),
                suggestion: None,
            });
            continue;
        };

        // Ensure `act` does not end up with zero executable steps (Parser rejects empty `action`).
        if some_case.steps.is_empty() && preceding.is_empty() && trailing.is_empty() {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: act.name.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.empty_then_body"
                } else {
                    "ergonomics_v1.empty_then_body"
                },
                message: format!(
                    "`{act_name}` has an empty `case some` body, so removing `match {}` would leave an empty action",
                    mutation.name.text
                ),
                suggestion: Some(format!(
                    "Remove `then {act_name}` on `mutation {}` if no success action is needed.",
                    mutation.name.text
                )),
            });
            continue;
        }

        let Ok(header_span) = action_header_replace_span(ctx.source, act.name.span) else {
            reviews.push(ManualReview {
                file: ctx.path.to_owned(),
                at: act.name.span,
                code: if promote_dead_none {
                    "promote_dead_none_v1.extract_failed"
                } else {
                    "ergonomics_v1.extract_failed"
                },
                message: format!(
                    "Could not safely rewrite the empty parameter list on `action {act_name}` without losing comments or formatting"
                ),
                suggestion: None,
            });
            continue;
        };

        if promote_dead_none {
            if mutation.else_action.is_some() {
                reviews.push(ManualReview {
                    file: ctx.path.to_owned(),
                    at: none_case.at,
                    code: "promote_dead_none_v1.existing_else",
                    message: format!(
                        "`mutation {}` already declares an `else` handler; merge the `case none` steps manually",
                        mutation.name.text
                    ),
                    suggestion: None,
                });
                continue;
            }
            let failed_name = format!("{act_name}_failed");
            if reserved_names.contains(&failed_name) {
                reviews.push(ManualReview {
                    file: ctx.path.to_owned(),
                    at: none_case.at,
                    code: "promote_dead_none_v1.name_collision",
                    message: format!(
                        "Cannot generate `action {failed_name}` because `{failed_name}` is already declared or referenced in this file"
                    ),
                    suggestion: None,
                });
                continue;
            }
            let pre_lets: BTreeSet<&str> = preceding
                .iter()
                .filter_map(|s| match s {
                    Step::Let { name, .. } => Some(name.text.as_str()),
                    _ => None,
                })
                .collect();
            if !pre_lets.is_empty()
                && steps_reference_any(&none_case.steps, &pre_lets, &empty_shadow)
            {
                reviews.push(ManualReview {
                    file: ctx.path.to_owned(),
                    at: none_case.at,
                    code: "promote_dead_none_v1.captures_outer_let",
                    message: format!(
                        "`case none` in `{act_name}` references a `let` declared before `match {}` and cannot be extracted automatically",
                        mutation.name.text
                    ),
                    suggestion: None,
                });
                continue;
            }
            let Ok(Some(none_body_text)) =
                extract_case_body(ctx.source, none_case, body_indent, nl)
            else {
                reviews.push(ManualReview {
                    file: ctx.path.to_owned(),
                    at: none_case.span,
                    code: "promote_dead_none_v1.extract_failed",
                    message: format!(
                        "Could not safely extract the `case none` body in `{act_name}`"
                    ),
                    suggestion: None,
                });
                continue;
            };
            let Some(mut_raw_line) = line_text(ctx.source, mutation.span.start.line) else {
                continue;
            };
            let Some(mut_line_len) = line_char_len(ctx.source, mutation.span.start.line) else {
                continue;
            };
            let mut_indent = mut_raw_line
                .bytes()
                .take_while(|b| *b == b' ')
                .count();
            let formatted_mut_line = primer_fmt::format_line_snippet(
                &format!("{} else {failed_name}", mut_raw_line.trim()),
                mut_indent,
            );
            let mut_edit = FileEdit::new(
                Span::new(
                    Pos::new(mutation.span.start.line, 1),
                    Pos::new(mutation.span.start.line, mut_line_len.saturating_add(1)),
                ),
                formatted_mut_line,
            );

            reserved_names.insert(failed_name.clone());
            let act_pad = " ".repeat(act_indent);
            let new_else_action =
                format!("{nl}{nl}{act_pad}action {failed_name}{nl}{none_body_text}");

            edits.push(mut_edit.with_label("promote-dead-none-v1"));
            edits.push(
                FileEdit::new(
                    header_span,
                    format!("{}({binder}: {type_text})", act.name.text),
                )
                .with_label("promote-dead-none-v1"),
            );

            let match_start = match_span.start.line;
            let match_end = match_span.end.line;
            let act_end = act.span.end.line;

            if let Some(some_text) = some_body_text {
                let Some(end_len) = line_char_len(ctx.source, match_end) else {
                    continue;
                };
                let replace_span = Span::new(
                    Pos::new(match_start, 1),
                    Pos::new(match_end, end_len.saturating_add(1)),
                );
                if match_end == act_end {
                    edits.push(
                        FileEdit::new(replace_span, format!("{some_text}{new_else_action}"))
                            .with_label("promote-dead-none-v1"),
                    );
                } else {
                    edits.push(
                        FileEdit::new(replace_span, some_text).with_label("promote-dead-none-v1"),
                    );
                    if let Some(act_end_len) = line_char_len(ctx.source, act_end) {
                        let insert_pos = Pos::new(act_end, act_end_len.saturating_add(1));
                        edits.push(
                            FileEdit::new(Span::new(insert_pos, insert_pos), new_else_action)
                                .with_label("promote-dead-none-v1"),
                        );
                    }
                }
            } else if let Some(del_span) = whole_line_range_span(ctx.source, match_start, match_end)
            {
                if match_end == act_end {
                    edits.push(
                        FileEdit::new(del_span, format!("{new_else_action}{nl}"))
                            .with_label("promote-dead-none-v1"),
                    );
                } else {
                    edits.push(FileEdit::new(del_span, "").with_label("promote-dead-none-v1"));
                    if let Some(act_end_len) = line_char_len(ctx.source, act_end) {
                        let insert_pos = Pos::new(act_end, act_end_len.saturating_add(1));
                        edits.push(
                            FileEdit::new(Span::new(insert_pos, insert_pos), new_else_action)
                                .with_label("promote-dead-none-v1"),
                        );
                    }
                }
            }
        } else {
            // Strictly behavior-preserving unwrap (`ergonomics-v1`).
            edits.push(
                FileEdit::new(
                    header_span,
                    format!("{}({binder}: {type_text})", act.name.text),
                )
                .with_label("ergonomics-v1"),
            );
            let match_start = match_span.start.line;
            let match_end = match_span.end.line;
            if let Some(some_text) = some_body_text {
                if let Some(end_len) = line_char_len(ctx.source, match_end) {
                    let replace_span = Span::new(
                        Pos::new(match_start, 1),
                        Pos::new(match_end, end_len.saturating_add(1)),
                    );
                    edits.push(FileEdit::new(replace_span, some_text).with_label("ergonomics-v1"));
                }
            } else if let Some(del_span) = whole_line_range_span(ctx.source, match_start, match_end)
            {
                edits.push(FileEdit::new(del_span, "").with_label("ergonomics-v1"));
            }
        }
    }
}
