//! Shared O(N)-bounded, guard-aware, slot-aware, prop-forwarding view analyzer
//! for `system.fake_*` compiler warnings.
//!
//! Instead of cloning accumulated `Vec<String>` buffers across branches (which
//! would be quadratic), each warning detector implements [`Summary`]: a small,
//! fixed-size state struct whose merge and deduplication cost is O(1).

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::check::meter::Meter;
use crate::checked::{
    Call, Case, Checked, ElementDecl, Expr, ExprKind, Fill, Part, Pattern, Read, Shown, To, Ty,
    ViewNode,
};
use crate::syntax::{Operator, Span};

const MAX_STATES: usize = 8;
const MAX_GUARDS: usize = 8;
const MAX_USE_DEPTH: usize = 4;
const MAX_TEMPLATE_VARIANTS: usize = 4;
const MAX_EXPR_DEPTH: usize = 16;
const MAX_EXPR_VARIANTS: usize = 8;
const MAX_FOR_EXPANSIONS: usize = 64;
const EXPR_WORK_BUDGET: u64 = 2_048;

/// Origin kind of a resolved text piece. Non-content kinds are consumed only
/// by `system.fake_keyboard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextKind {
    Content,
    ButtonLabel,
    ButtonId,
}

/// A resolved text span originating from either static text in `file` or a
/// caller-supplied prop/route fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TextSite {
    pub file: usize,
    pub span: Span,
}

/// One resolved piece of static/folded text along with its provenance.
pub(super) struct TextPiece {
    pub site: TextSite,
    pub lower: String,
    pub kind: TextKind,
}

/// Canonical identifier for a simple boolean guard expression within a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GuardAtom {
    Prop(usize, usize),      // (component_idx, prop_idx)
    State(usize, usize),     // (component_idx, state_idx)
    Derive(usize, usize),    // (component_idx, derive_idx)
    Cond(usize, u32, u32),   // (instance_id, line, col) inside a derive
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct GuardSet {
    entries: BTreeMap<GuardAtom, bool>,
}

impl GuardSet {
    fn compatible_with(&self, other: &GuardSet) -> bool {
        for (k, v) in &self.entries {
            // unmetered: capped at MAX_GUARDS (8)
            if let Some(ov) = other.entries.get(k)
                && ov != v
            {
                return false;
            }
        }
        true
    }

    fn with_guard(&self, atom: GuardAtom, truth: bool) -> Option<Self> {
        if let Some(&existing) = self.entries.get(&atom) {
            if existing != truth {
                return None;
            }
            return Some(self.clone());
        }
        let mut next = self.clone();
        if next.entries.len() < MAX_GUARDS {
            next.entries.insert(atom, truth);
        }
        Some(next)
    }

    fn merge(&self, other: &GuardSet) -> Option<Self> {
        if !self.compatible_with(other) {
            return None;
        }
        let mut next = self.clone();
        for (&k, &v) in &other.entries {
            // unmetered: capped at MAX_GUARDS (8)
            if next.entries.len() >= MAX_GUARDS {
                break;
            }
            next.entries.insert(k, v);
        }
        Some(next)
    }

    fn complementary_atom(&self, other: &GuardSet) -> Option<GuardAtom> {
        if self.entries.len() != other.entries.len() { return None; }
        let mut diff = None;
        for (&k, &v) in &self.entries {
            // unmetered: capped at MAX_GUARDS (8)
            if *other.entries.get(&k)? != v {
                if diff.is_some() { return None; }
                diff = Some(k);
            }
        }
        diff
    }
}

/// Fixed-size detector summary folded over a view subtree.
pub(super) trait Summary: Clone + Default + PartialEq {
    type Hit: Clone;

    /// Whether this detector consumes `button` `label=` and textless `id=` metadata.
    fn wants_button_metadata() -> bool { false }

    /// Incorporates one resolved text piece into this summary.
    /// Returns `Some(hit)` immediately for standalone single-text detections so
    /// they can never be dropped by branch caps.
    fn feed(&mut self, piece: &TextPiece, meter: &Meter) -> Option<Self::Hit>;

    /// Combines two compatible sibling summaries (left followed by right).
    fn combine(&self, other: &Self, meter: &Meter) -> Self;

    /// Evaluates multi-text patterns on a finished compatible summary.
    fn finish(&self) -> Option<Self::Hit>;
}

#[derive(Clone)]
struct Guarded<S> {
    guards: GuardSet,
    summary: S,
}

impl<S: Default> Default for Guarded<S> {
    fn default() -> Self {
        Self { guards: GuardSet::default(), summary: S::default() }
    }
}

#[derive(Clone)]
struct BoundExpr<'a> {
    expr: &'a Expr,
    env: Rc<EvalEnv<'a>>,
    site: TextSite,
}

#[derive(Clone)]
struct SlotFrame<'a> {
    children: &'a [ViewNode],
    env: Rc<EvalEnv<'a>>,
}

#[derive(Clone, Default)]
struct EvalEnv<'a> {
    component_idx: Option<usize>,
    file: usize,
    instance_id: usize,
    in_derive: bool,
    props: BTreeMap<usize, BoundExpr<'a>>,
    params: BTreeMap<usize, BoundExpr<'a>>,
    matched: BTreeMap<usize, BoundExpr<'a>>,
    for_index: Option<usize>,
    slot: Option<SlotFrame<'a>>,
}

struct WalkCtx<'a, S: Summary> {
    program: &'a Checked,
    meter: &'a Meter,
    standalone_hits: Vec<S::Hit>,
    active_guards: GuardSet,
    resolved_texts: usize,
    next_instance: usize,
    for_budget: usize,
}

fn walk_root<'a, S: Summary>(
    program: &'a Checked,
    meter: &'a Meter,
    view: &'a [ViewNode],
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
    all_hits: &mut Vec<S::Hit>,
) {
    let mut ctx = WalkCtx::<S> {
        program, meter, standalone_hits: Vec::new(), active_guards: GuardSet::default(),
        resolved_texts: 0, next_instance: 1, for_budget: MAX_FOR_EXPANSIONS,
    };
    let states = eval_nodes(&mut ctx, view, env, depth);
    all_hits.extend(ctx.standalone_hits);
    for state in states {
        // unmetered: capped at MAX_STATES (8)
        if let Some(hit) = state.summary.finish() { all_hits.push(hit); }
    }
}

/// Runs detector `S` across all user components and root stack routes in `program`.
pub(super) fn run_detector<S: Summary>(
    program: &Checked,
    meter: &Meter,
) -> Vec<S::Hit> {
    let mut all_hits = Vec::new();
    for (comp_idx, component) in meter.each(&program.components).enumerate() {
        if program.files.get(component.file.0).is_some_and(|file| file.shipped) {
            continue;
        }
        let env = Rc::new(EvalEnv { component_idx: Some(comp_idx), file: component.file.0, ..EvalEnv::default() });
        walk_root::<S>(program, meter, &component.view, &env, 0, &mut all_hits);
        if let Some(router) = &component.router {
            for route in meter.each(&router.routes) {
                let Some(target) = program.components.get(route.component.0) else { continue };
                if program.files.get(target.file.0).is_some_and(|f| f.shipped) { continue; }
                let site = TextSite { file: component.file.0, span: route.span };
                let child_env = build_child_env(route.component.0, target.file.0, 0, &route.fills, &env, site, None, meter);
                walk_root::<S>(program, meter, &target.view, &child_env, 1, &mut all_hits);
            }
        }
    }
    all_hits
}

fn eval_nodes<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    nodes: &'a [ViewNode],
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Vec<Guarded<S>> {
    let mut acc = vec![Guarded::<S>::default()];
    for node in ctx.meter.each(nodes) {
        let piece_states = eval_node(ctx, node, env, depth);
        acc = combine_sequential(&acc, &piece_states, ctx.meter);
    }
    acc
}

fn eval_node<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    node: &'a ViewNode,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Vec<Guarded<S>> {
    match node {
        ViewNode::Element(element) => {
            let before = ctx.resolved_texts;
            let mut acc = eval_element_text(ctx, element, env);
            if !element.children.is_empty() {
                let kids = eval_nodes(ctx, &element.children, env, depth);
                acc = combine_sequential(&acc, &kids, ctx.meter);
            }
            if S::wants_button_metadata()
                && ctx.resolved_texts == before
                && element.read_as_button()
                && button_label_expr(element, ctx.meter).is_none()
                && let Some(letter) = element.id.as_ref().and_then(|id| button_id_letter(&id.text))
            {
                let piece = TextPiece { site: TextSite { file: env.file, span: element.span }, lower: letter.to_string(), kind: TextKind::ButtonId };
                let mut summary = S::default();
                if let Some(hit) = summary.feed(&piece, ctx.meter) { ctx.standalone_hits.push(hit); }
                acc = combine_sequential(&acc, &[Guarded { guards: GuardSet::default(), summary }], ctx.meter);
            }
            acc
        }
        ViewNode::Use(used) => {
            if depth >= MAX_USE_DEPTH {
                return vec![Guarded::default()];
            }
            let Some(target) = ctx.program.components.get(used.component.0) else {
                return vec![Guarded::default()];
            };
            if ctx.program.files.get(target.file.0).is_some_and(|f| f.shipped) {
                return vec![Guarded::default()];
            }
            let slot = if used.children.is_empty() {
                None
            } else {
                Some(SlotFrame { children: &used.children, env: Rc::clone(env) })
            };
            let use_site = TextSite { file: env.file, span: used.span };
            let inst = ctx.next_instance;
            ctx.next_instance = ctx.next_instance.saturating_add(1);
            let child_env = build_child_env(used.component.0, target.file.0, inst, &used.fills, env, use_site, slot, ctx.meter);
            eval_nodes(ctx, &target.view, &child_env, depth.saturating_add(1))
        }
        ViewNode::Children { .. } => {
            if let Some(slot) = &env.slot { eval_nodes(ctx, slot.children, &slot.env, depth) } else { vec![Guarded::default()] }
        }
        ViewNode::If { condition, then, otherwise, .. } => {
            let local_meter = Meter::new(EXPR_WORK_BUDGET);
            let ex = ExprCtx { program: ctx.program, meter: &local_meter };
            let site = TextSite { file: env.file, span: condition.span };
            let mut out = Vec::new();
            let mut eval_branch = |node: Option<&'a ViewNode>, g: Option<(GuardAtom, bool)>| {
                let saved = ctx.active_guards.clone();
                if let Some((a, t)) = g {
                    let Some(updated) = ctx.active_guards.with_guard(a, t) else { return };
                    ctx.active_guards = updated;
                }
                let states = node.map_or_else(|| vec![Guarded::default()], |n| eval_node(ctx, n, env, depth));
                ctx.active_guards = saved;
                for mut st in states {
                    // unmetered: capped at MAX_STATES (8)
                    if let Some((a, t)) = g {
                        let Some(updated) = st.guards.with_guard(a, t) else { continue };
                        st.guards = updated;
                    }
                    push_dedup(&mut out, st);
                }
            };
            match extract_guard(ex, condition, env, site, 0) {
                ExtractedGuard::Always(true) => return eval_node(ctx, then, env, depth),
                ExtractedGuard::Always(false) => return otherwise.as_deref().map_or_else(|| vec![Guarded::default()], |o| eval_node(ctx, o, env, depth)),
                ExtractedGuard::Atom(a, t) => {
                    eval_branch(Some(then), Some((a, t)));
                    eval_branch(otherwise.as_deref(), Some((a, !t)));
                }
                ExtractedGuard::Unknown => {
                    eval_branch(Some(then), None);
                    eval_branch(otherwise.as_deref(), None);
                }
            }
            if out.is_empty() { vec![Guarded::default()] } else { out }
        }
        ViewNode::Match { cases, .. } => {
            if cases.is_empty() { return vec![Guarded::default()]; }
            let mut out = Vec::new();
            for case in ctx.meter.each(cases) {
                for st in eval_node(ctx, &case.shows, env, depth) {
                    // unmetered: capped at MAX_STATES (8)
                    push_dedup(&mut out, st);
                }
            }
            if out.is_empty() { vec![Guarded::default()] } else { out }
        }
        ViewNode::For(rows) => {
            let local_meter = Meter::new(EXPR_WORK_BUDGET);
            let ex = ExprCtx { program: ctx.program, meter: &local_meter };
            let for_site = TextSite { file: env.file, span: rows.span };
            let mut out = Vec::new();
            for list in resolve_list_branches(ex, &rows.list, env, for_site, 0) {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                let Some(next_active) = ctx.active_guards.merge(&list.guards) else { continue };
                let saved = std::mem::replace(&mut ctx.active_guards, next_active);
                let acc = match list.items {
                    Some(items) if items.is_empty() || ctx.for_budget > 0 => {
                        let take = items.len().min(40).min(ctx.for_budget);
                        ctx.for_budget = ctx.for_budget.saturating_sub(take);
                        let mut acc = vec![Guarded::<S>::default()];
                        for (idx, item_expr) in ctx.meter.each(items.get(..take).unwrap_or(items)).enumerate() {
                            let bound = BoundExpr { expr: item_expr, env: Rc::clone(&list.env), site: list.site };
                            let iter = eval_for_iteration(ctx, rows, env, Some(bound), rows.index.is_some().then_some(idx), for_site, depth);
                            acc = combine_sequential(&acc, &iter, ctx.meter);
                        }
                        acc
                    }
                    _ => eval_for_iteration(ctx, rows, env, None, None, for_site, depth),
                };
                ctx.active_guards = saved;
                for mut st in acc {
                    // unmetered: capped at MAX_STATES (8)
                    let Some(updated) = st.guards.merge(&list.guards) else { continue };
                    st.guards = updated;
                    push_dedup(&mut out, st);
                }
            }
            simplify_states(&mut out);
            if out.is_empty() { vec![Guarded::default()] } else { out }
        }
    }
}

fn eval_for_iteration<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    rows: &'a crate::checked::ForDecl,
    env: &Rc<EvalEnv<'a>>,
    item: Option<BoundExpr<'a>>,
    for_index: Option<usize>,
    for_site: TextSite,
    depth: usize,
) -> Vec<Guarded<S>> {
    let mut iter_env = (**env).clone();
    if let Some(bound) = item { iter_env.params.insert(0, bound); } else { iter_env.params.remove(&0); }
    iter_env.for_index = for_index;
    let iter_rc = Rc::new(iter_env);
    if rows.inline { return eval_nodes(ctx, &rows.body, &iter_rc, depth); }
    if depth >= MAX_USE_DEPTH { return vec![Guarded::default()]; }
    let Some(target) = ctx.program.components.get(rows.row.component.0) else { return vec![Guarded::default()]; };
    if ctx.program.files.get(target.file.0).is_some_and(|f| f.shipped) { return vec![Guarded::default()]; }
    let slot = (!rows.row.children.is_empty()).then(|| SlotFrame { children: &rows.row.children, env: Rc::clone(&iter_rc) });
    let inst = ctx.next_instance;
    ctx.next_instance = ctx.next_instance.saturating_add(1);
    let child_env = build_child_env(rows.row.component.0, target.file.0, inst, &rows.row.fills, &iter_rc, for_site, slot, ctx.meter);
    eval_nodes(ctx, &target.view, &child_env, depth.saturating_add(1))
}

#[allow(clippy::too_many_arguments)]
fn build_child_env<'a>(
    target_comp_idx: usize, target_file: usize, instance_id: usize, fills: &'a [Fill],
    caller_env: &Rc<EvalEnv<'a>>, caller_site: TextSite, slot: Option<SlotFrame<'a>>, meter: &Meter,
) -> Rc<EvalEnv<'a>> {
    let mut props = BTreeMap::new();
    for (idx, fill) in meter.each(fills).enumerate() {
        if let Fill::Value(expr) = fill {
            props.insert(idx, BoundExpr { expr, env: Rc::clone(caller_env), site: caller_site });
        }
    }
    Rc::new(EvalEnv { component_idx: Some(target_comp_idx), file: target_file, instance_id, props, slot, ..EvalEnv::default() })
}

fn button_label_expr<'a>(element: &'a ElementDecl, meter: &Meter) -> Option<&'a Expr> {
    meter.each(&element.attributes).find_map(|attr| match &attr.value {
        Shown::Fixed(expr) | Shown::Bound(expr) if attr.name.text == crate::words::LABEL => Some(expr),
        _ => None,
    })
}

fn button_id_letter(id: &str) -> Option<char> {
    let &[b0, b1, b2, b3, b4] = id.as_bytes() else { return None };
    let ch = if [b0, b1, b2].eq_ignore_ascii_case(b"key") && matches!(b3, b'_' | b'-') { b4 }
        else if matches!(b1, b'_' | b'-') && [b2, b3, b4].eq_ignore_ascii_case(b"key") { b0 }
        else { return None };
    ch.is_ascii_alphabetic().then_some(char::from(ch.to_ascii_lowercase()))
}

#[derive(Clone, Copy)]
struct ExprCtx<'a, 'm> {
    program: &'a Checked,
    meter: &'m Meter,
}

fn eval_element_text<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    element: &'a ElementDecl,
    env: &Rc<EvalEnv<'a>>,
) -> Vec<Guarded<S>> {
    let local_meter = Meter::new(EXPR_WORK_BUDGET);
    let ex = ExprCtx { program: ctx.program, meter: &local_meter };
    let own_site = TextSite { file: env.file, span: element.span };
    let mut kind = TextKind::Content;
    let mut variants = element
        .content
        .as_ref()
        .map(|c| eval_expr_variants(ex, c.expr(), env, own_site, 0))
        .unwrap_or_default();
    if variants.is_empty()
        && S::wants_button_metadata()
        && element.read_as_button()
        && let Some(label_expr) = button_label_expr(element, ctx.meter)
    {
        kind = TextKind::ButtonLabel;
        variants = eval_expr_variants(ex, label_expr, env, own_site, 0);
    }
    if variants.is_empty() { return vec![Guarded::default()]; }
    let mut out = Vec::new();
    for variant in ctx.meter.each(&variants) {
        if !ctx.active_guards.compatible_with(&variant.guards) { continue; }
        let Some(raw) = &variant.text else {
            push_dedup(&mut out, Guarded { guards: variant.guards.clone(), summary: S::default() });
            continue;
        };
        if !local_meter.charge(raw.len()) { break; }
        let lower = normalize_quotes(&raw.to_lowercase());
        if lower.trim().is_empty() {
            push_dedup(&mut out, Guarded { guards: variant.guards.clone(), summary: S::default() });
            continue;
        }
        ctx.resolved_texts = ctx.resolved_texts.saturating_add(1);
        let piece = TextPiece { site: variant.site, lower, kind };
        let mut summary = S::default();
        if let Some(hit) = summary.feed(&piece, ctx.meter) { ctx.standalone_hits.push(hit); }
        push_dedup(&mut out, Guarded { guards: variant.guards.clone(), summary });
    }
    if out.iter().all(|st| st.summary == S::default()) {
        // unmetered: capped at MAX_STATES (8)
        return vec![Guarded::default()];
    }
    simplify_states(&mut out);
    if out.is_empty() { vec![Guarded::default()] } else { out }
}

#[derive(Clone)]
struct EvalVariant { text: Option<String>, site: TextSite, guards: GuardSet }

struct BoundList<'a> { items: Option<&'a [Expr]>, env: Rc<EvalEnv<'a>>, site: TextSite, guards: GuardSet }

struct MatchedArm<'a> { expr: &'a Expr, env: Rc<EvalEnv<'a>>, guards: GuardSet, unresolved: bool }

fn resolve_step<'a>(ex: ExprCtx<'a, '_>, expr: &'a Expr, env: &Rc<EvalEnv<'a>>, site: TextSite) -> Option<BoundExpr<'a>> {
    match &expr.kind {
        ExprKind::Read(Read::Prop(idx)) => env.props.get(idx).cloned(),
        ExprKind::Read(Read::Parameter(idx)) => env.params.get(idx).cloned(),
        ExprKind::Read(Read::Matched(id)) => env.matched.get(id).cloned().or_else(|| {
            ex.program.matched_subject(*id).map(|e| BoundExpr { expr: e, env: Rc::clone(env), site })
        }),
        ExprKind::Read(Read::Derive(idx)) => {
            let decl = ex.program.components.get(env.component_idx?)?.derives.get(*idx)?;
            let next_env = Rc::new(EvalEnv {
                component_idx: env.component_idx, file: env.file, instance_id: env.instance_id,
                in_derive: true, props: env.props.clone(), ..EvalEnv::default()
            });
            Some(BoundExpr { expr: &decl.value, env: next_env, site })
        }
        ExprKind::Read(Read::Fact(id)) => {
            let fact = ex.program.facts.get(id.0)?;
            if ex.program.files.get(fact.file.0).is_some_and(|f| f.shipped) { return None; }
            Some(BoundExpr { expr: &fact.value, env: Rc::new(EvalEnv { file: fact.file.0, ..EvalEnv::default() }), site })
        }
        ExprKind::Call(Call::Function { function, arguments }) => {
            let decl = ex.program.functions.get(function.0)?;
            if ex.program.files.get(decl.file.0).is_some_and(|f| f.shipped) { return None; }
            let mut params = BTreeMap::new();
            for arg in ex.meter.each(arguments) {
                let To::Parameter(idx) = arg.to;
                params.insert(idx, BoundExpr { expr: &arg.value, env: Rc::clone(env), site });
            }
            Some(BoundExpr { expr: &decl.body, env: Rc::new(EvalEnv { file: decl.file.0, params, ..EvalEnv::default() }), site })
        }
        _ => None,
    }
}

fn bind_matched<'a>(env: &Rc<EvalEnv<'a>>, declares: Option<usize>, bound: BoundExpr<'a>) -> Rc<EvalEnv<'a>> {
    let Some(id) = declares else { return Rc::clone(env); };
    let mut next = (**env).clone();
    next.matched.insert(id, bound);
    Rc::new(next)
}

type ExprBranch<'a> = (&'a Expr, Option<(GuardAtom, bool)>);

fn extract_guard<'a>(ex: ExprCtx<'a, '_>, expr: &'a Expr, env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize) -> ExtractedGuard {
    if depth > MAX_EXPR_DEPTH || !ex.meter.charge(1) { return ExtractedGuard::Unknown; }
    let expr = unwrap_trivial(expr);
    match &expr.kind {
        ExprKind::Boolean(b) => ExtractedGuard::Always(*b),
        ExprKind::Not(inner) => match extract_guard(ex, inner, env, site, depth.saturating_add(1)) {
            ExtractedGuard::Always(b) => ExtractedGuard::Always(!b),
            ExtractedGuard::Atom(a, t) => ExtractedGuard::Atom(a, !t),
            ExtractedGuard::Unknown => ExtractedGuard::Unknown,
        },
        ExprKind::Read(Read::Parameter(_) | Read::Fact(_)) => resolve_step(ex, expr, env, site)
            .map_or(ExtractedGuard::Unknown, |b| extract_guard(ex, b.expr, &b.env, b.site, depth.saturating_add(1))),
        ExprKind::Read(Read::Prop(i) | Read::Derive(i)) => {
            if let Some(b) = resolve_step(ex, expr, env, site) {
                let resolved = extract_guard(ex, b.expr, &b.env, b.site, depth.saturating_add(1));
                if !matches!(resolved, ExtractedGuard::Unknown) { return resolved; }
            }
            let is_prop = matches!(expr.kind, ExprKind::Read(Read::Prop(_)));
            env.component_idx.map_or(ExtractedGuard::Unknown, |c| ExtractedGuard::Atom(
                if is_prop { GuardAtom::Prop(c, *i) } else { GuardAtom::Derive(c, *i) }, true
            ))
        }
        ExprKind::Read(Read::State(i)) => env.component_idx.map_or(ExtractedGuard::Unknown, |c| ExtractedGuard::Atom(GuardAtom::State(c, *i), true)),
        _ if env.in_derive && env.params.is_empty() && env.matched.is_empty() && env.for_index.is_none() => {
            ExtractedGuard::Atom(GuardAtom::Cond(env.instance_id, expr.span.start.line, expr.span.start.column), true)
        }
        _ => ExtractedGuard::Unknown,
    }
}

fn is_known_some(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::None => false,
        ExprKind::As(inner) if matches!(e.ty, Ty::Optional(_)) => !matches!(inner.ty, Ty::Optional(_)) || is_known_some(inner),
        ExprKind::As(inner) | ExprKind::Unwrap(inner) => is_known_some(inner),
        _ => !matches!(e.ty, Ty::Optional(_)),
    }
}

fn match_known_case(cases: &[Case], known_some: bool) -> Option<&Case> {
    cases.iter().find(|c| if known_some { c.pattern == Pattern::Else } else { matches!(c.pattern, Pattern::None | Pattern::NotGiven) })
    // unmetered: optional match has at most 2 cases
}

fn if_branches<'a>(
    ex: ExprCtx<'a, '_>, cond: &'a Expr, then: &'a Expr, otherwise: &'a Expr,
    env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize,
) -> [Option<ExprBranch<'a>>; 2] {
    match extract_guard(ex, cond, env, site, depth.saturating_add(1)) {
        ExtractedGuard::Always(true) => [Some((then, None)), None],
        ExtractedGuard::Always(false) => [Some((otherwise, None)), None],
        ExtractedGuard::Atom(a, t) => [Some((then, Some((a, t)))), Some((otherwise, Some((a, !t))))],
        ExtractedGuard::Unknown => [Some((then, None)), Some((otherwise, None))],
    }
}

fn resolve_index_match<'a>(
    ex: ExprCtx<'a, '_>, mut subject: &'a Expr, cases: &'a [Case],
    env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize,
) -> Option<Vec<MatchedArm<'a>>> {
    if !matches!(subject.ty, Ty::Optional(_)) {
        return None;
    }
    let (mut cur_env, mut cur_site, mut steps) = (Rc::clone(env), site, depth);
    let (of, index) = loop {
        // unmetered: capped at MAX_EXPR_DEPTH (16)
        if steps > MAX_EXPR_DEPTH || !ex.meter.charge(1) { return None; }
        steps = steps.saturating_add(1);
        if is_known_some(subject) || matches!(unwrap_trivial(subject).kind, ExprKind::None) {
            let known_some = is_known_some(subject);
            let case = match_known_case(cases, known_some)?;
            let case_env = if known_some { bind_matched(env, case.declares, BoundExpr { expr: subject, env: cur_env, site: cur_site }) } else { Rc::clone(env) };
            return Some(vec![MatchedArm { expr: &case.value, env: case_env, guards: GuardSet::default(), unresolved: false }]);
        }
        subject = unwrap_trivial(subject);
        if let ExprKind::Index { of, index } = &subject.kind { break (of, index); }
        let next = resolve_step(ex, subject, &cur_env, cur_site)?;
        (subject, cur_env, cur_site) = (next.expr, next.env, next.site);
    };
    let idx = eval_const_index(ex, index, &cur_env, cur_site, depth.saturating_add(1))?;
    let mut arms = Vec::new();
    for list in resolve_list_branches(ex, of, &cur_env, cur_site, depth.saturating_add(1)) {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        let elem = list.items.and_then(|items| items.get(idx));
        let known_some = elem.is_some_and(is_known_some);
        let known_none = list.items.is_some() && elem.is_none_or(|e| matches!(unwrap_trivial(e).kind, ExprKind::None));
        if known_some || known_none {
            let Some(case) = match_known_case(cases, known_some) else { continue };
            let case_env = match (known_some, elem) {
                (true, Some(e)) => bind_matched(env, case.declares, BoundExpr { expr: e, env: Rc::clone(&list.env), site: list.site }),
                _ => Rc::clone(env),
            };
            arms.push(MatchedArm { expr: &case.value, env: case_env, guards: list.guards, unresolved: false });
        } else {
            for case in ex.meter.each(cases) {
                let case_env = match (case.pattern == Pattern::Else, elem) {
                    (true, Some(e)) => bind_matched(env, case.declares, BoundExpr { expr: e, env: Rc::clone(&list.env), site: list.site }),
                    _ => Rc::clone(env),
                };
                arms.push(MatchedArm { expr: &case.value, env: case_env, guards: list.guards.clone(), unresolved: true });
            }
        }
    }
    Some(arms)
}

fn eval_const_index<'a>(ex: ExprCtx<'a, '_>, expr: &'a Expr, env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize) -> Option<usize> {
    if depth > MAX_EXPR_DEPTH || !ex.meter.charge(1) { return None; }
    let expr = unwrap_trivial(expr);
    if let Some(b) = resolve_step(ex, expr, env, site) {
        return eval_const_index(ex, b.expr, &b.env, b.site, depth.saturating_add(1));
    }
    match &expr.kind {
        ExprKind::Number(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n <= 1024.0 => {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(*n as usize)
        }
        ExprKind::Read(Read::Parameter(1)) => env.for_index,
        ExprKind::Binary { operator: op @ (Operator::Add | Operator::Subtract), left, right } => {
            let l = eval_const_index(ex, left, env, site, depth.saturating_add(1))?;
            let r = eval_const_index(ex, right, env, site, depth.saturating_add(1))?;
            if *op == Operator::Add { l.checked_add(r) } else { l.checked_sub(r) }
        }
        _ => None,
    }
}

fn resolve_list_branches<'a>(ex: ExprCtx<'a, '_>, expr: &'a Expr, env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize) -> Vec<BoundList<'a>> {
    if !ex.meter.charge(1) { return Vec::new(); }
    if depth > MAX_EXPR_DEPTH {
        return vec![BoundList { items: None, env: Rc::clone(env), site, guards: GuardSet::default() }];
    }
    let expr = unwrap_trivial(expr);
    if let Some(b) = resolve_step(ex, expr, env, site) {
        return resolve_list_branches(ex, b.expr, &b.env, b.site, depth.saturating_add(1));
    }
    match &expr.kind {
        ExprKind::List(items) => vec![BoundList { items: Some(items), env: Rc::clone(env), site, guards: GuardSet::default() }],
        ExprKind::If { condition, then, otherwise } => {
            let mut out = Vec::new();
            for (branch, g) in if_branches(ex, condition, then, otherwise, env, site, depth).into_iter().flatten() {
                // unmetered: at most 2 if branches
                for mut list in resolve_list_branches(ex, branch, env, site, depth.saturating_add(1)) {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if let Some((a, t)) = g {
                        let Some(updated) = list.guards.with_guard(a, t) else { continue };
                        list.guards = updated;
                    }
                    if out.len() < MAX_EXPR_VARIANTS { out.push(list); }
                }
            }
            out
        }
        ExprKind::Match { value, cases } => {
            let mut out = Vec::new();
            if let Some(arms) = resolve_index_match(ex, value, cases, env, site, depth) {
                for arm in ex.meter.each(arms) {
                    for mut list in resolve_list_branches(ex, arm.expr, &arm.env, site, depth.saturating_add(1)) {
                        // unmetered: capped at MAX_EXPR_VARIANTS (8)
                        let Some(merged) = arm.guards.merge(&list.guards) else { continue };
                        list.guards = merged;
                        if out.len() < MAX_EXPR_VARIANTS { out.push(list); }
                    }
                }
                return out;
            }
            for case in ex.meter.each(cases) {
                if out.len() >= MAX_EXPR_VARIANTS { break; }
                let case_env = bind_matched(env, case.declares, BoundExpr { expr: value, env: Rc::clone(env), site });
                for list in resolve_list_branches(ex, &case.value, &case_env, site, depth.saturating_add(1)) {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if out.len() < MAX_EXPR_VARIANTS { out.push(list); }
                }
            }
            out
        }
        _ => vec![BoundList { items: None, env: Rc::clone(env), site, guards: GuardSet::default() }],
    }
}

fn push_merged(out: &mut Vec<EvalVariant>, variants: Vec<EvalVariant>, guards: &GuardSet) {
    for mut v in variants {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        let Some(merged) = guards.merge(&v.guards) else { continue };
        v.guards = merged;
        if out.len() < MAX_EXPR_VARIANTS { out.push(v); }
    }
}

fn eval_expr_variants<'a>(ex: ExprCtx<'a, '_>, expr: &'a Expr, env: &Rc<EvalEnv<'a>>, site: TextSite, depth: usize) -> Vec<EvalVariant> {
    if depth > MAX_EXPR_DEPTH || !ex.meter.charge(1) { return Vec::new(); }
    let expr = unwrap_trivial(expr);
    if let Some(b) = resolve_step(ex, expr, env, site) {
        return eval_expr_variants(ex, b.expr, &b.env, b.site, depth.saturating_add(1));
    }
    match &expr.kind {
        ExprKind::Text(text) => {
            if !ex.meter.charge(text.len()) { return Vec::new(); }
            vec![EvalVariant { text: Some(text.clone()), site, guards: GuardSet::default() }]
        }
        ExprKind::Template(parts) => {
            let mut variants = vec![EvalVariant { text: Some(String::new()), site, guards: GuardSet::default() }];
            for part in ex.meter.each(parts) {
                match part {
                    Part::Text(s) => {
                        if !ex.meter.charge(s.len()) { return Vec::new(); }
                        for v in &mut variants {
                            // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                            if let Some(t) = &mut v.text { t.push_str(s); }
                        }
                    }
                    Part::Value(inner) => {
                        let resolved = eval_expr_variants(ex, inner, env, site, depth.saturating_add(1));
                        if resolved.is_empty() {
                            for v in &mut variants {
                                // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                                if let Some(t) = &mut v.text && !t.ends_with(' ') { t.push(' '); }
                            }
                        } else {
                            let mut next = Vec::new();
                            for base in &variants {
                                // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                                let Some(bt) = &base.text else { continue };
                                for r in ex.meter.each(&resolved) {
                                    if next.len() >= MAX_TEMPLATE_VARIANTS { break; }
                                    let Some(guards) = base.guards.merge(&r.guards) else { continue };
                                    let add = r.text.as_deref().unwrap_or(" ");
                                    if !ex.meter.charge(bt.len().saturating_add(add.len())) { break; }
                                    let mut text = bt.clone();
                                    if r.text.is_some() { text.push_str(add); } else if !text.ends_with(' ') { text.push(' '); }
                                    next.push(EvalVariant { text: Some(text), site: if r.site != site { r.site } else { base.site }, guards });
                                }
                            }
                            if !next.is_empty() { variants = next; }
                        }
                    }
                }
            }
            if variants.iter().all(|v| v.text.as_deref().is_none_or(|s| s.trim().is_empty())) { Vec::new() } else { variants }
        }
        ExprKind::Index { of, index } => {
            let Some(idx) = eval_const_index(ex, index, env, site, depth.saturating_add(1)) else { return Vec::new(); };
            let (mut out, mut missing) = (Vec::new(), Vec::new());
            for list in resolve_list_branches(ex, of, env, site, depth.saturating_add(1)) {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                let Some(elem) = list.items.and_then(|items| items.get(idx)) else { missing.push(list.guards); continue; };
                push_merged(&mut out, eval_expr_variants(ex, elem, &list.env, list.site, depth.saturating_add(1)), &list.guards);
            }
            if !out.is_empty() {
                for guards in missing {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if out.len() < MAX_EXPR_VARIANTS { out.push(EvalVariant { text: None, site, guards }); }
                }
            }
            out
        }
        ExprKind::Binary { operator: Operator::Otherwise, left, right } => {
            let left_v = eval_expr_variants(ex, left, env, site, depth.saturating_add(1));
            if !left_v.is_empty() { left_v } else { eval_expr_variants(ex, right, env, site, depth.saturating_add(1)) }
        }
        ExprKind::If { condition, then, otherwise } => {
            let mut per_branch = Vec::new();
            let mut any_resolved = false;
            for (branch, g) in if_branches(ex, condition, then, otherwise, env, site, depth).into_iter().flatten() {
                // unmetered: at most 2 if branches
                let vs = eval_expr_variants(ex, branch, env, site, depth.saturating_add(1));
                any_resolved |= !vs.is_empty();
                per_branch.push((vs, g));
            }
            if !any_resolved { return Vec::new(); }
            let mut out = Vec::new();
            for (vs, g) in per_branch {
                // unmetered: at most 2 if branches
                let branch_g = g.and_then(|(a, t)| GuardSet::default().with_guard(a, t)).unwrap_or_default();
                if vs.is_empty() {
                    if out.len() < MAX_EXPR_VARIANTS { out.push(EvalVariant { text: None, site, guards: branch_g }); }
                } else {
                    push_merged(&mut out, vs, &branch_g);
                }
            }
            out
        }
        ExprKind::Match { value, cases } => {
            let mut out = Vec::new();
            if let Some(arms) = resolve_index_match(ex, value, cases, env, site, depth) {
                for arm in ex.meter.each(arms) {
                    let vs = eval_expr_variants(ex, arm.expr, &arm.env, site, depth.saturating_add(1));
                    if vs.is_empty() && (arm.unresolved || !arm.guards.entries.is_empty()) && out.len() < MAX_EXPR_VARIANTS {
                        out.push(EvalVariant { text: None, site, guards: arm.guards });
                    } else {
                        push_merged(&mut out, vs, &arm.guards);
                    }
                }
                return out;
            }
            for case in ex.meter.each(cases) {
                if out.len() >= MAX_EXPR_VARIANTS { break; }
                let case_env = bind_matched(env, case.declares, BoundExpr { expr: value, env: Rc::clone(env), site });
                out.extend(eval_expr_variants(ex, &case.value, &case_env, site, depth.saturating_add(1)));
            }
            out.truncate(MAX_EXPR_VARIANTS);
            out
        }
        _ => Vec::new(),
    }
}

enum ExtractedGuard { Always(bool), Atom(GuardAtom, bool), Unknown }

fn simplify_states<S: Summary>(states: &mut Vec<Guarded<S>>) {
    let mut out = Vec::new();
    let mut consumed = [false; MAX_STATES];
    for (i, st) in states.iter().enumerate() {
        // unmetered: capped at MAX_STATES (8)
        if consumed.get(i).copied().unwrap_or(false) { continue; }
        let partner = (i.saturating_add(1)..states.len()).find_map(|j| {
            // unmetered: capped at MAX_STATES (8)
            if consumed.get(j).copied().unwrap_or(false) { return None; }
            let o = states.get(j)?;
            (o.summary == st.summary).then(|| st.guards.complementary_atom(&o.guards)).flatten().map(|atom| (j, atom))
        });
        if let Some((j, atom)) = partner {
            if let Some(slot) = consumed.get_mut(j) { *slot = true; }
            let mut guards = st.guards.clone();
            guards.entries.remove(&atom);
            push_dedup(&mut out, Guarded { guards, summary: st.summary.clone() });
        } else {
            push_dedup(&mut out, st.clone());
        }
    }
    if out.iter().any(|st| st.guards.entries.is_empty() && st.summary != S::default()) {
        // unmetered: capped at MAX_STATES (8)
        out.retain(|st| st.summary != S::default());
    }
    *states = out;
}

fn combine_sequential<S: Summary>(
    left: &[Guarded<S>],
    right: &[Guarded<S>],
    meter: &Meter,
) -> Vec<Guarded<S>> {
    if right.len() == 1
        && let Some(only) = right.first()
        && only.guards.entries.is_empty()
        && only.summary == S::default()
    {
        return left.to_vec();
    }
    let mut out = Vec::new();
    for l in left {
        // unmetered: capped at MAX_STATES (8)
        for r in right {
            // unmetered: capped at MAX_STATES (8)
            if out.len() >= MAX_STATES {
                return out;
            }
            if let Some(guards) = l.guards.merge(&r.guards) {
                let summary = l.summary.combine(&r.summary, meter);
                push_dedup(&mut out, Guarded { guards, summary });
            }
        }
    }
    if out.is_empty() { vec![Guarded::default()] } else { out }
}

fn push_dedup<S: PartialEq>(list: &mut Vec<Guarded<S>>, candidate: Guarded<S>) {
    if list.len() >= MAX_STATES {
        return;
    }
    if !list.iter().any(|existing| existing.guards == candidate.guards && existing.summary == candidate.summary) {
        // unmetered: capped at MAX_STATES (8)
        list.push(candidate);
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
