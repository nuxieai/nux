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
    Checked, ElementDecl, Expr, ExprKind, Fill, Part, Read, ViewNode,
};
use crate::syntax::Span;

const MAX_STATES: usize = 8;
const MAX_GUARDS: usize = 8;
const MAX_USE_DEPTH: usize = 4;
const MAX_TEMPLATE_VARIANTS: usize = 4;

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
    pub guard: Option<(GuardAtom, bool)>,
}

/// Canonical identifier for a simple boolean guard expression within a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GuardAtom {
    Prop(usize, usize),   // (component_idx, prop_idx)
    State(usize, usize),  // (component_idx, state_idx)
    Derive(usize, usize), // (component_idx, derive_idx)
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
}

/// Fixed-size detector summary folded over a view subtree.
pub(super) trait Summary: Clone + Default + PartialEq {
    type Hit: Clone;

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
    component_idx: usize,
    file: usize,
    props: BTreeMap<usize, BoundExpr<'a>>,
    param0: Option<BoundExpr<'a>>,
    slot: Option<SlotFrame<'a>>,
}

struct WalkCtx<'a, S: Summary> {
    program: &'a Checked,
    meter: &'a Meter,
    standalone_hits: Vec<S::Hit>,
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
        let env = Rc::new(EvalEnv {
            component_idx: comp_idx,
            file: component.file.0,
            props: BTreeMap::new(),
            param0: None,
            slot: None,
        });
        let mut ctx = WalkCtx::<S> { program, meter, standalone_hits: Vec::new() };
        let states = eval_nodes(&mut ctx, &component.view, &env, 0);
        all_hits.extend(ctx.standalone_hits);
        for state in states {
            // unmetered: capped at MAX_STATES (8)
            if let Some(hit) = state.summary.finish() {
                all_hits.push(hit);
            }
        }

        // Also inspect every stack route's component with its route-level prop fills.
        if let Some(router) = &component.router {
            for route in meter.each(&router.routes) {
                let Some(target) = program.components.get(route.component.0) else { continue };
                if program.files.get(target.file.0).is_some_and(|f| f.shipped) {
                    continue;
                }
                let route_site = TextSite { file: component.file.0, span: route.span };
                let child_env = build_child_env(
                    route.component.0,
                    target.file.0,
                    &route.fills,
                    &env,
                    route_site,
                    None,
                    meter,
                );
                let mut route_ctx = WalkCtx::<S> { program, meter, standalone_hits: Vec::new() };
                let route_states = eval_nodes(&mut route_ctx, &target.view, &child_env, 1);
                all_hits.extend(route_ctx.standalone_hits);
                for state in route_states {
                    // unmetered: capped at MAX_STATES (8)
                    if let Some(hit) = state.summary.finish() {
                        all_hits.push(hit);
                    }
                }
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
            let mut acc = eval_element_text(ctx, element, env);
            if !element.children.is_empty() {
                let kids = eval_nodes(ctx, &element.children, env, depth);
                acc = combine_sequential(&acc, &kids, ctx.meter);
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
            let child_env = build_child_env(
                used.component.0,
                target.file.0,
                &used.fills,
                env,
                use_site,
                slot,
                ctx.meter,
            );
            eval_nodes(ctx, &target.view, &child_env, depth.saturating_add(1))
        }
        ViewNode::Children { .. } => {
            if let Some(slot) = &env.slot {
                eval_nodes(ctx, slot.children, &slot.env, depth)
            } else {
                vec![Guarded::default()]
            }
        }
        ViewNode::If { condition, then, otherwise, .. } => {
            match extract_guard(condition, env.component_idx) {
                ExtractedGuard::Always(true) => eval_node(ctx, then, env, depth),
                ExtractedGuard::Always(false) => {
                    if let Some(other) = otherwise {
                        eval_node(ctx, other, env, depth)
                    } else {
                        vec![Guarded::default()]
                    }
                }
                ExtractedGuard::Atom(atom, truth) => {
                    let mut out = Vec::new();
                    for mut st in eval_node(ctx, then, env, depth) {
                        // unmetered: capped at MAX_STATES (8)
                        if let Some(g) = st.guards.with_guard(atom, truth) {
                            st.guards = g;
                            push_dedup(&mut out, st);
                        }
                    }
                    let else_states = if let Some(other) = otherwise {
                        eval_node(ctx, other, env, depth)
                    } else {
                        vec![Guarded::default()]
                    };
                    for mut st in else_states {
                        // unmetered: capped at MAX_STATES (8)
                        if let Some(g) = st.guards.with_guard(atom, !truth) {
                            st.guards = g;
                            push_dedup(&mut out, st);
                        }
                    }
                    if out.is_empty() { vec![Guarded::default()] } else { out }
                }
                ExtractedGuard::Unknown => {
                    let mut out = eval_node(ctx, then, env, depth);
                    let else_states = if let Some(other) = otherwise {
                        eval_node(ctx, other, env, depth)
                    } else {
                        vec![Guarded::default()]
                    };
                    for st in else_states {
                        // unmetered: capped at MAX_STATES (8)
                        push_dedup(&mut out, st);
                    }
                    out
                }
            }
        }
        ViewNode::Match { cases, .. } => {
            if cases.is_empty() {
                return vec![Guarded::default()];
            }
            let mut out = Vec::new();
            for case in ctx.meter.each(cases) {
                let arm = eval_node(ctx, &case.shows, env, depth);
                for st in arm {
                    // unmetered: capped at MAX_STATES (8)
                    push_dedup(&mut out, st);
                }
            }
            if out.is_empty() { vec![Guarded::default()] } else { out }
        }
        ViewNode::For(rows) => {
            let for_site = TextSite { file: env.file, span: rows.span };
            if let ExprKind::List(items) = &unwrap_trivial(&rows.list).kind {
                let mut acc = vec![Guarded::<S>::default()];
                for item_expr in ctx.meter.each(items) {
                    let item_bound = BoundExpr {
                        expr: item_expr,
                        env: Rc::clone(env),
                        site: for_site,
                    };
                    let iter_states = eval_for_iteration(ctx, rows, env, Some(item_bound), for_site, depth);
                    acc = combine_sequential(&acc, &iter_states, ctx.meter);
                }
                acc
            } else {
                // Non-literal list: evaluate body/row once with unresolved item so constant
                // fills and static labels inside the loop remain visible.
                eval_for_iteration(ctx, rows, env, None, for_site, depth)
            }
        }
    }
}

fn eval_for_iteration<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    rows: &'a crate::checked::ForDecl,
    env: &Rc<EvalEnv<'a>>,
    item: Option<BoundExpr<'a>>,
    for_site: TextSite,
    depth: usize,
) -> Vec<Guarded<S>> {
    let mut iter_env = (**env).clone();
    iter_env.param0 = item;
    let iter_rc = Rc::new(iter_env);
    if rows.inline {
        return eval_nodes(ctx, &rows.body, &iter_rc, depth);
    }
    if depth >= MAX_USE_DEPTH {
        return vec![Guarded::default()];
    }
    let Some(target) = ctx.program.components.get(rows.row.component.0) else {
        return vec![Guarded::default()];
    };
    if ctx.program.files.get(target.file.0).is_some_and(|f| f.shipped) {
        return vec![Guarded::default()];
    }
    let slot = if rows.row.children.is_empty() {
        None
    } else {
        Some(SlotFrame { children: &rows.row.children, env: Rc::clone(&iter_rc) })
    };
    let child_env = build_child_env(
        rows.row.component.0,
        target.file.0,
        &rows.row.fills,
        &iter_rc,
        for_site,
        slot,
        ctx.meter,
    );
    eval_nodes(ctx, &target.view, &child_env, depth.saturating_add(1))
}

#[allow(clippy::too_many_arguments)]
fn build_child_env<'a>(
    target_comp_idx: usize,
    target_file: usize,
    fills: &'a [Fill],
    caller_env: &Rc<EvalEnv<'a>>,
    caller_site: TextSite,
    slot: Option<SlotFrame<'a>>,
    meter: &Meter,
) -> Rc<EvalEnv<'a>> {
    let mut props = BTreeMap::new();
    for (idx, fill) in meter.each(fills).enumerate() {
        if let Fill::Value(expr) = fill {
            props.insert(
                idx,
                BoundExpr {
                    expr,
                    env: Rc::clone(caller_env),
                    site: caller_site,
                },
            );
        }
    }
    Rc::new(EvalEnv {
        component_idx: target_comp_idx,
        file: target_file,
        props,
        param0: None,
        slot,
    })
}

fn eval_element_text<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    element: &'a ElementDecl,
    env: &Rc<EvalEnv<'a>>,
) -> Vec<Guarded<S>> {
    let Some(content) = &element.content else {
        return vec![Guarded::default()];
    };
    let own_site = TextSite { file: env.file, span: element.span };
    let variants = eval_expr_variants(content.expr(), env, own_site, 0, ctx.meter);
    if variants.is_empty() {
        return vec![Guarded::default()];
    }
    let mut out = Vec::new();
    for variant in ctx.meter.each(&variants) {
        let lower = normalize_quotes(&variant.text.to_lowercase());
        if lower.trim().is_empty() {
            push_dedup(&mut out, Guarded::default());
            continue;
        }
        let piece = TextPiece {
            site: variant.site,
            lower,
            guard: variant.guard,
        };
        let mut guards = GuardSet::default();
        if let Some((atom, truth)) = piece.guard {
            if let Some(updated) = guards.with_guard(atom, truth) {
                guards = updated;
            } else {
                continue;
            }
        }
        let mut summary = S::default();
        if let Some(hit) = summary.feed(&piece, ctx.meter) {
            ctx.standalone_hits.push(hit);
        }
        push_dedup(&mut out, Guarded { guards, summary });
    }
    if out.is_empty() { vec![Guarded::default()] } else { out }
}

#[derive(Clone)]
struct EvalVariant {
    text: String,
    site: TextSite,
    guard: Option<(GuardAtom, bool)>,
}

fn eval_expr_variants<'a>(
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    depth: usize,
    meter: &Meter,
) -> Vec<EvalVariant> {
    if depth > MAX_USE_DEPTH.saturating_add(4) {
        return Vec::new();
    }
    match &expr.kind {
        ExprKind::Text(text) => vec![EvalVariant { text: text.clone(), site, guard: None }],
        ExprKind::Template(parts) => {
            let mut variants: Vec<EvalVariant> = vec![EvalVariant {
                text: String::new(),
                site,
                guard: None,
            }];
            for part in meter.each(parts) {
                match part {
                    Part::Text(s) => {
                        for v in &mut variants {
                            // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                            v.text.push_str(s);
                        }
                    }
                    Part::Value(inner) => {
                        let resolved = eval_expr_variants(inner, env, site, depth.saturating_add(1), meter);
                        if resolved.is_empty() {
                            for v in &mut variants {
                                // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                                if !v.text.ends_with(' ') {
                                    v.text.push(' ');
                                }
                            }
                        } else {
                            let mut next = Vec::new();
                            for base in &variants {
                                // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                                for r in meter.each(&resolved) {
                                    if next.len() >= MAX_TEMPLATE_VARIANTS {
                                        break;
                                    }
                                    let mut combined = base.clone();
                                    combined.text.push_str(&r.text);
                                    if r.site != site {
                                        combined.site = r.site;
                                    }
                                    if combined.guard.is_none() {
                                        combined.guard = r.guard;
                                    }
                                    next.push(combined);
                                }
                            }
                            if !next.is_empty() {
                                variants = next;
                            }
                        }
                    }
                }
            }
            variants
                .into_iter()
                .filter(|v| !v.text.trim().is_empty())
                .collect()
        }
        ExprKind::Read(Read::Prop(idx)) => env
            .props
            .get(idx)
            .map(|bound| {
                eval_expr_variants(
                    bound.expr,
                    &bound.env,
                    bound.site,
                    depth.saturating_add(1),
                    meter,
                )
            })
            .unwrap_or_default(),
        ExprKind::Read(Read::Parameter(0)) => env
            .param0
            .as_ref()
            .map(|bound| {
                eval_expr_variants(
                    bound.expr,
                    &bound.env,
                    bound.site,
                    depth.saturating_add(1),
                    meter,
                )
            })
            .unwrap_or_default(),
        ExprKind::As(inner) | ExprKind::Unwrap(inner) => {
            eval_expr_variants(inner, env, site, depth.saturating_add(1), meter)
        }
        ExprKind::If { condition, then, otherwise } => {
            match extract_guard(condition, env.component_idx) {
                ExtractedGuard::Always(true) => {
                    eval_expr_variants(then, env, site, depth.saturating_add(1), meter)
                }
                ExtractedGuard::Always(false) => {
                    eval_expr_variants(otherwise, env, site, depth.saturating_add(1), meter)
                }
                ExtractedGuard::Atom(atom, truth) => {
                    let mut out = Vec::new();
                    for mut v in eval_expr_variants(then, env, site, depth.saturating_add(1), meter) {
                        // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                        if v.guard.is_none() {
                            v.guard = Some((atom, truth));
                        }
                        if out.len() < MAX_TEMPLATE_VARIANTS {
                            out.push(v);
                        }
                    }
                    for mut v in eval_expr_variants(otherwise, env, site, depth.saturating_add(1), meter) {
                        // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                        if v.guard.is_none() {
                            v.guard = Some((atom, !truth));
                        }
                        if out.len() < MAX_TEMPLATE_VARIANTS {
                            out.push(v);
                        }
                    }
                    out
                }
                ExtractedGuard::Unknown => {
                    let mut out = eval_expr_variants(then, env, site, depth.saturating_add(1), meter);
                    out.extend(eval_expr_variants(otherwise, env, site, depth.saturating_add(1), meter));
                    out.truncate(MAX_TEMPLATE_VARIANTS);
                    out
                }
            }
        }
        ExprKind::Match { cases, .. } => {
            let mut out = Vec::new();
            for case in meter.each(cases) {
                if out.len() >= MAX_TEMPLATE_VARIANTS {
                    break;
                }
                out.extend(eval_expr_variants(&case.value, env, site, depth.saturating_add(1), meter));
            }
            out.truncate(MAX_TEMPLATE_VARIANTS);
            out
        }
        _ => Vec::new(),
    }
}

enum ExtractedGuard {
    Always(bool),
    Atom(GuardAtom, bool),
    Unknown,
}

fn extract_guard(expr: &Expr, comp_idx: usize) -> ExtractedGuard {
    match &unwrap_trivial(expr).kind {
        ExprKind::Boolean(b) => ExtractedGuard::Always(*b),
        ExprKind::Not(inner) => match extract_guard(inner, comp_idx) {
            ExtractedGuard::Always(b) => ExtractedGuard::Always(!b),
            ExtractedGuard::Atom(atom, truth) => ExtractedGuard::Atom(atom, !truth),
            ExtractedGuard::Unknown => ExtractedGuard::Unknown,
        },
        ExprKind::Read(Read::Prop(i)) => ExtractedGuard::Atom(GuardAtom::Prop(comp_idx, *i), true),
        ExprKind::Read(Read::State(i)) => ExtractedGuard::Atom(GuardAtom::State(comp_idx, *i), true),
        ExprKind::Read(Read::Derive(i)) => ExtractedGuard::Atom(GuardAtom::Derive(comp_idx, *i), true),
        _ => ExtractedGuard::Unknown,
    }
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
