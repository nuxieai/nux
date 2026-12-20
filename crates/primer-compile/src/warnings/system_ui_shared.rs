//! Shared branch-aware, prop- and list-resolving text collector for `system.fake_*` warnings.

use std::collections::BTreeMap;

use crate::check::meter::Meter;
use crate::checked::{
    Checked, ComponentDecl, ComponentId, ElementDecl, Expr, ExprKind, Fill, Part, Read, ViewNode,
};
use crate::syntax::Span;

const MAX_BRANCHES: usize = 16;
const MAX_USE_DEPTH: usize = 4;

#[derive(Clone)]
pub(super) struct CollectedText {
    pub span: Span,
    pub lower: String,
}

#[derive(Clone, Default)]
struct EvalEnv<'a> {
    props: BTreeMap<usize, &'a Expr>,
    param0: Option<&'a Expr>,
}

/// Collects mutually compatible visible text snapshots for `component`'s view.
/// Mutually exclusive `if`/`else` and `match` branches are forked into separate
/// snapshots (capped at `MAX_BRANCHES`) so labels that can never render together
/// never combine to trigger a multi-text heuristic.
pub(super) fn collect_visible_branches(
    program: &Checked,
    component: &ComponentDecl,
    meter: &Meter,
) -> Vec<Vec<CollectedText>> {
    let mut branches = vec![Vec::new()];
    let env = EvalEnv::default();
    for node in meter.each(&component.view) {
        collect_node(program, node, &env, 0, meter, &mut branches);
    }
    branches
}

fn collect_node<'a>(
    program: &'a Checked,
    node: &'a ViewNode,
    env: &EvalEnv<'a>,
    depth: usize,
    meter: &Meter,
    branches: &mut Vec<Vec<CollectedText>>,
) {
    match node {
        ViewNode::Element(element) => {
            collect_element_text(element, env, meter, branches);
            for child in meter.each(&element.children) {
                collect_node(program, child, env, depth, meter, branches);
            }
        }
        ViewNode::Use(used) => {
            if depth < MAX_USE_DEPTH
                && let Some(target) = program.components.get(used.component.0)
                && !program.files.get(target.file.0).is_some_and(|f| f.shipped)
            {
                let mut child_env = EvalEnv::default();
                for (idx, fill) in meter.each(&used.fills).enumerate() {
                    if let Fill::Value(expr) = fill {
                        child_env.props.insert(idx, expr);
                    }
                }
                if !child_env.props.is_empty() {
                    collect_component_body(
                        program,
                        used.component,
                        &child_env,
                        depth.saturating_add(1),
                        used.span,
                        meter,
                        branches,
                    );
                }
            }
            for child in meter.each(&used.children) {
                collect_node(program, child, env, depth, meter, branches);
            }
        }
        ViewNode::If { then, otherwise, .. } => {
            if let Some(other) = otherwise {
                let mut left = branches.clone();
                collect_node(program, then, env, depth, meter, &mut left);
                let mut right = branches.clone();
                collect_node(program, other, env, depth, meter, &mut right);
                left.extend(right);
                left.truncate(MAX_BRANCHES);
                *branches = left;
            } else {
                collect_node(program, then, env, depth, meter, branches);
            }
        }
        ViewNode::Match { cases, .. } => {
            if cases.is_empty() {
                return;
            }
            let base = branches.clone();
            let mut merged = Vec::new();
            for case in meter.each(cases) {
                if merged.len() >= MAX_BRANCHES {
                    break;
                }
                let mut branch_set = base.clone();
                collect_node(program, &case.shows, env, depth, meter, &mut branch_set);
                merged.extend(branch_set);
            }
            merged.truncate(MAX_BRANCHES);
            *branches = merged;
        }
        ViewNode::For(rows) => {
            if let ExprKind::List(items) = &unwrap_trivial(&rows.list).kind {
                for item_expr in meter.each(items) {
                    let mut iter_env = env.clone();
                    iter_env.param0 = Some(item_expr);
                    if rows.inline {
                        for child in meter.each(&rows.body) {
                            collect_node(program, child, &iter_env, depth, meter, branches);
                        }
                    } else if depth < MAX_USE_DEPTH {
                        let mut child_env = EvalEnv::default();
                        for (idx, fill) in meter.each(&rows.row.fills).enumerate() {
                            if let Fill::Value(expr) = fill {
                                let resolved = resolve_param0(expr, item_expr);
                                child_env.props.insert(idx, resolved);
                            }
                        }
                        collect_component_body(
                            program,
                            rows.row.component,
                            &child_env,
                            depth.saturating_add(1),
                            rows.span,
                            meter,
                            branches,
                        );
                    }
                }
            } else {
                for child in meter.each(&rows.body) {
                    collect_node(program, child, env, depth, meter, branches);
                }
                for child in meter.each(&rows.row.children) {
                    collect_node(program, child, env, depth, meter, branches);
                }
            }
        }
        ViewNode::Children { .. } => {}
    }
}

fn collect_component_body<'a>(
    program: &'a Checked,
    component_id: ComponentId,
    child_env: &EvalEnv<'a>,
    depth: usize,
    anchor_span: Span,
    meter: &Meter,
    branches: &mut Vec<Vec<CollectedText>>,
) {
    let Some(target) = program.components.get(component_id.0) else { return };
    if program.files.get(target.file.0).is_some_and(|f| f.shipped) {
        return;
    }
    let before_lens: Vec<usize> = branches.iter().map(Vec::len).collect(); // unmetered: capped at MAX_BRANCHES (16)
    for node in meter.each(&target.view) {
        collect_node(program, node, child_env, depth, meter, branches);
    }
    // Re-anchor newly collected texts from the called component onto the caller's Use/For span
    // so every warning span belongs to the caller's file.
    for (idx, branch) in branches.iter_mut().enumerate() {
        // unmetered: capped at MAX_BRANCHES (16)
        let start = before_lens.get(idx).copied().unwrap_or(0);
        if let Some(added) = branch.get_mut(start..) {
            for item in meter.each(added) {
                item.span = anchor_span;
            }
        }
    }
}

fn collect_element_text<'a>(
    element: &'a ElementDecl,
    env: &EvalEnv<'a>,
    meter: &Meter,
    branches: &mut Vec<Vec<CollectedText>>,
) {
    let Some(content) = &element.content else { return };
    let variants = eval_expr_variants(content.expr(), env, meter);
    if variants.is_empty() {
        return;
    }
    if variants.len() == 1 {
        if let Some(text) = variants.first() {
            let lower = normalize_quotes(&text.to_lowercase());
            if !lower.trim().is_empty() {
                for branch in branches.iter_mut() {
                    // unmetered: capped at MAX_BRANCHES (16)
                    branch.push(CollectedText {
                        span: element.span,
                        lower: lower.clone(),
                    });
                }
            }
        }
        return;
    }
    let base = branches.clone();
    let mut expanded = Vec::new();
    for text in meter.each(&variants) {
        if expanded.len() >= MAX_BRANCHES {
            break;
        }
        let lower = normalize_quotes(&text.to_lowercase());
        for branch in &base {
            // unmetered: capped at MAX_BRANCHES (16)
            if expanded.len() >= MAX_BRANCHES {
                break;
            }
            let mut copy = branch.clone();
            if !lower.trim().is_empty() {
                copy.push(CollectedText {
                    span: element.span,
                    lower: lower.clone(),
                });
            }
            expanded.push(copy);
        }
    }
    if !expanded.is_empty() {
        *branches = expanded;
    }
}

fn eval_expr_variants<'a>(expr: &'a Expr, env: &EvalEnv<'a>, meter: &Meter) -> Vec<String> {
    match &expr.kind {
        ExprKind::Text(text) => vec![text.clone()],
        ExprKind::Template(parts) => {
            let mut joined = String::new();
            for part in meter.each(parts) {
                match part {
                    Part::Text(s) => joined.push_str(s),
                    Part::Value(inner) => {
                        let resolved = eval_expr_variants(inner, env, meter);
                        if let Some(first) = resolved.first() {
                            joined.push_str(first);
                        } else if !joined.ends_with(' ') {
                            joined.push(' ');
                        }
                    }
                }
            }
            if joined.trim().is_empty() { Vec::new() } else { vec![joined] }
        }
        ExprKind::Read(Read::Prop(idx)) => env
            .props
            .get(idx)
            .map(|filled| eval_expr_variants(filled, &EvalEnv::default(), meter))
            .unwrap_or_default(),
        ExprKind::Read(Read::Parameter(0)) => env
            .param0
            .map(|item| eval_expr_variants(item, &EvalEnv::default(), meter))
            .unwrap_or_default(),
        ExprKind::As(inner) | ExprKind::Unwrap(inner) => eval_expr_variants(inner, env, meter),
        ExprKind::If { then, otherwise, .. } => {
            let mut out = eval_expr_variants(then, env, meter);
            out.extend(eval_expr_variants(otherwise, env, meter));
            out.truncate(MAX_BRANCHES);
            out
        }
        ExprKind::Match { cases, .. } => {
            let mut out = Vec::new();
            for case in meter.each(cases) {
                if out.len() >= MAX_BRANCHES {
                    break;
                }
                out.extend(eval_expr_variants(&case.value, env, meter));
            }
            out.truncate(MAX_BRANCHES);
            out
        }
        _ => Vec::new(),
    }
}

fn unwrap_trivial(mut expr: &Expr) -> &Expr {
    loop {
        match &expr.kind {
            ExprKind::As(inner) | ExprKind::Unwrap(inner) => expr = inner,
            _ => return expr,
        }
    }
}

fn resolve_param0<'a>(expr: &'a Expr, item: &'a Expr) -> &'a Expr {
    match &unwrap_trivial(expr).kind {
        ExprKind::Read(Read::Parameter(0)) => item,
        _ => expr,
    }
}

fn normalize_quotes(input: &str) -> String {
    input
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
}

/// Returns `true` when `haystack` contains `word` as a whole word (bounded by
/// non-ASCII-alphanumeric characters or string edges).
pub(super) fn contains_whole_word(haystack: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = haystack.get(start..).and_then(|s| s.find(word)) {
        let abs_start = start.saturating_add(offset);
        let abs_end = abs_start.saturating_add(word.len());
        let left_ok = haystack
            .get(..abs_start)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let right_ok = haystack
            .get(abs_end..)
            .and_then(|s| s.chars().next())
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        start = abs_start.saturating_add(1);
    }
    false
}
