//! Shared O(N)-bounded, guard-aware, slot-aware, prop-forwarding view analyzer
//! for `system.fake_*` compiler warnings.
//!
//! Instead of cloning accumulated `Vec<String>` buffers across branches (which
//! would be quadratic), each warning detector implements [`Summary`]: a small,
//! fixed-size state struct whose merge and deduplication cost is O(1).
//!
//! View traversal runs on an explicit heap stack ([`ViewFrame`]) so deeply
//! nested view trees consume O(1) Rust call-stack space.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::check::meter::Meter;
use crate::checked::{
    Call, Checked, Chosen, ElementDecl, Expr, ExprKind, Field, Fill, Part, Pattern, Read, ShapeId,
    Shown, To, Ty, ViewNode,
};
use crate::syntax::{Operator, Span, Text};

const MAX_STATES: usize = 8;
const MAX_GUARDS: usize = 8;
const MAX_USE_DEPTH: usize = 6;
const MAX_EXPR_DEPTH: usize = 16;
const MAX_EXPR_VARIANTS: usize = 8;
const MAX_TEMPLATE_VARIANTS: usize = 4;
const MAX_TEXT_BYTES: usize = 512;

/// A resolved text span originating from either static text in `file` or a
/// caller-supplied prop/route fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TextSite {
    pub file: usize,
    pub span: Span,
}

/// Provenance of a resolved text piece within a view element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextKind {
    /// Visible element content (`text "..."`, `text expr`, `button text=...`).
    Content,
    /// Accessible `label=` attribute on a `button` element.
    ButtonLabel,
    /// Fallback `id=` attribute on a `button` element with no statically
    /// resolvable content, child text, or `label=`.
    ButtonId,
}

/// One resolved piece of static/folded text along with its provenance.
pub(super) struct TextPiece {
    pub site: TextSite,
    pub lower: String,
    pub kind: TextKind,
    /// True when the text came from a partially resolved or truncated template
    /// (unresolved interpolations replaced by spaces). Detectors should avoid
    /// exact short-token matches on approximate text.
    pub approx: bool,
}

/// Canonical variable slot within a mounted component instance for guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum VarSlot {
    Prop(usize, usize, usize),   // (instance_id, component_idx, prop_idx)
    State(usize, usize, usize),  // (instance_id, component_idx, state_idx)
    Derive(usize, usize, usize), // (instance_id, component_idx, derive_idx)
}

/// Constant value compared against a [`VarSlot`] in an equality guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GuardValue<'a> {
    Bool(bool),
    Int(i64),
    FloatBits(u64),
    Text(&'a str),
    None,
}

/// Canonical identifier for a simple guard predicate within a mounted instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GuardAtom<'a> {
    Bool(VarSlot),
    Eq(VarSlot, GuardValue<'a>),
    /// Unmodeled boolean expression at `(pure_scope, file, span_start, span_end)`
    /// in pure component/helper scope (no loop or match locals), invariant across
    /// repeated reads of the same component instance/call site in one render.
    ExprCond(usize, usize, u32, u32, u32, u32),
    /// Unmodeled optional match subject presence at `(pure_scope, file, span_start, span_end)`
    /// in pure component/helper scope (`true` = `none`, `false` = `some`).
    ExprNone(usize, usize, u32, u32, u32, u32),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct GuardSet<'a> {
    entries: BTreeMap<GuardAtom<'a>, bool>,
}

impl<'a> GuardSet<'a> {
    fn with_guard(&self, atom: GuardAtom<'a>, truth: bool) -> Option<Self> {
        for (&existing_atom, &existing_truth) in &self.entries {
            // unmetered: capped at MAX_GUARDS (8)
            if existing_atom == atom {
                return (existing_truth == truth).then(|| self.clone());
            }
            if truth
                && existing_truth
                && let (GuardAtom::Eq(s1, v1), GuardAtom::Eq(s2, v2)) = (atom, existing_atom)
                && s1 == s2
                && v1 != v2
            {
                return None;
            }
        }
        // `slot == v2` already implies `slot != v1` (for `v1 != v2`), so do not
        // spend a guard slot on the redundant negation.
        if !truth
            && let GuardAtom::Eq(slot, _) = atom
            && self.entries.iter().any(|(&k, &v)| {
                // unmetered: capped at MAX_GUARDS (8)
                v && matches!(k, GuardAtom::Eq(other_slot, _) if other_slot == slot)
            })
        {
            return Some(self.clone());
        }
        let mut next = self.clone();
        if truth && let GuardAtom::Eq(slot, _) = atom {
            // Prune now-redundant `slot != other` entries when adding `slot == val`.
            next.entries.retain(|&k, v| {
                // unmetered: capped at MAX_GUARDS (8)
                *v || !matches!(k, GuardAtom::Eq(other_slot, _) if other_slot == slot)
            });
        }
        if next.entries.len() < MAX_GUARDS {
            next.entries.insert(atom, truth);
        }
        Some(next)
    }

    fn merge(&self, other: &GuardSet<'a>) -> Option<Self> {
        let mut next = self.clone();
        for (&k, &v) in &other.entries {
            // unmetered: capped at MAX_GUARDS (8)
            next = next.with_guard(k, v)?;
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

    /// Relative strength of accumulated multi-text evidence so branch truncation
    /// retains the most informative guard-compatible summaries.
    fn evidence_score(&self) -> u32 {
        0
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Guarded<'a, S> {
    guards: GuardSet<'a>,
    summary: S,
    /// Only tracked while inside a `button` element: whether this guarded path
    /// rendered any non-empty statically resolved text (`content`, child text,
    /// or `label=`). Cleared on exiting the outermost `button`.
    has_text: bool,
    /// Only tracked while inside a `button` element: whether this guarded path
    /// read an unbound prop or unfilled standalone `children` slot while
    /// resolving text. Suppresses standalone `id=` fallback until callers bind
    /// their fills. Cleared on exiting the outermost `button`.
    has_unbound_input: bool,
}

impl<S: Default> Default for Guarded<'_, S> {
    fn default() -> Self {
        Self {
            guards: GuardSet::default(),
            summary: S::default(),
            has_text: false,
            has_unbound_input: false,
        }
    }
}

#[derive(Clone)]
struct BoundExpr<'a> {
    expr: &'a Expr,
    env: Rc<EvalEnv<'a>>,
    site: TextSite,
}

#[derive(Clone)]
enum EvalValue<'a> {
    /// Exact statically resolved text (safe for `==` / `!=` and exact key matching).
    Text(Cow<'a, str>),
    /// Approximate text from a partially resolved or truncated template: usable
    /// for phrase/substring detectors, never for exact equality or short key matching.
    ApproxText(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    None,
    /// Reachable optional value known to be present (`some(...)`), whose inner
    /// payload is not statically known. Never matches `none` / `== none`.
    SomeUnknown,
    /// Reachable runtime value whose concrete value is not statically known.
    /// Kept explicitly so sibling resolved branches are never mistaken as exhaustive.
    Unknown,
    List(&'a [Expr], Rc<EvalEnv<'a>>),
    Shape(ShapeId, &'a [Expr], Rc<EvalEnv<'a>>),
}

#[derive(Clone)]
struct GuardedValue<'a> {
    value: EvalValue<'a>,
    site: TextSite,
    guards: GuardSet<'a>,
}

#[derive(Clone)]
enum BoundParam<'a> {
    Expr(BoundExpr<'a>),
    Value(EvalValue<'a>, TextSite),
    UnboundProp,
}

#[derive(Clone)]
struct SlotFrame<'a> {
    children: &'a [ViewNode],
    env: Rc<EvalEnv<'a>>,
}

type ScopeKey = (usize, usize, u32, u32, u32, u32);

#[derive(Clone, Default)]
struct EvalEnv<'a> {
    instance_id: usize,
    /// Interned deterministic scope id for pure component/helper-call reads.
    /// `None` inside top-level `Fact`s or helper calls invoked from dynamic loop/match scopes.
    pure_scope: Option<usize>,
    /// Root component's interned pure scope id (restored when entering a `Read::Derive`).
    comp_pure_scope: Option<usize>,
    component_idx: Option<usize>,
    file: usize,
    props: BTreeMap<usize, BoundExpr<'a>>,
    params: BTreeMap<usize, BoundParam<'a>>,
    for_depth: usize,
    matched: BTreeMap<usize, GuardedValue<'a>>,
    slot: Option<SlotFrame<'a>>,
}

struct WalkCtx<'a, S: Summary> {
    program: &'a Checked,
    meter: &'a Meter,
    standalone_hits: Vec<S::Hit>,
    next_instance_id: usize,
    scope_interner: BTreeMap<ScopeKey, usize>,
    in_button: bool,
    unbound_prop_read: bool,
}

impl<S: Summary> WalkCtx<'_, S> {
    fn alloc_instance_id(&mut self) -> usize {
        let id = self.next_instance_id;
        self.next_instance_id = self.next_instance_id.saturating_add(1);
        id
    }

    fn intern_scope(&mut self, parent_scope: usize, file: usize, span: Span) -> usize {
        let key: ScopeKey = (
            parent_scope,
            file,
            span.start.line,
            span.start.column,
            span.end.line,
            span.end.column,
        );
        if let Some(&id) = self.scope_interner.get(&key) {
            return id;
        }
        let next = self.scope_interner.len().saturating_add(1);
        self.scope_interner.insert(key, next);
        next
    }

    fn intern_instance_scope(&mut self, instance_id: usize) -> usize {
        let key: ScopeKey = (0, instance_id, 0, 0, 0, 0);
        if let Some(&id) = self.scope_interner.get(&key) {
            return id;
        }
        let next = self.scope_interner.len().saturating_add(1);
        self.scope_interner.insert(key, next);
        next
    }

    fn intern_fact_scope(&mut self, fact_id: usize) -> usize {
        let key: ScopeKey = (usize::MAX, fact_id, 0, 0, 0, 0);
        if let Some(&id) = self.scope_interner.get(&key) {
            return id;
        }
        let next = self.scope_interner.len().saturating_add(1);
        self.scope_interner.insert(key, next);
        next
    }
}

/// Runs detector `S` across all user components and root stack routes in `program`.
pub(super) fn run_detector<S: Summary>(
    program: &Checked,
    meter: &Meter,
) -> Vec<S::Hit> {
    let mut all_hits = Vec::new();
    let empty_enclosing = GuardSet::default();
    for (comp_idx, component) in meter.each(&program.components).enumerate() {
        if program.files.get(component.file.0).is_some_and(|file| file.shipped) {
            continue;
        }
        let mut ctx = WalkCtx::<S> {
            program,
            meter,
            standalone_hits: Vec::new(),
            next_instance_id: 1,
            scope_interner: BTreeMap::new(),
            in_button: false,
            unbound_prop_read: false,
        };
        let root_scope = ctx.intern_instance_scope(0);
        let env = Rc::new(EvalEnv {
            instance_id: 0,
            pure_scope: Some(root_scope),
            comp_pure_scope: Some(root_scope),
            component_idx: Some(comp_idx),
            file: component.file.0,
            props: BTreeMap::new(),
            params: BTreeMap::new(),
            for_depth: 0,
            matched: BTreeMap::new(),
            slot: None,
        });
        let states = eval_view(&mut ctx, &component.view, &env, &empty_enclosing, 0);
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
                let mut route_ctx = WalkCtx::<S> {
                    program,
                    meter,
                    standalone_hits: Vec::new(),
                    next_instance_id: 1,
                    scope_interner: BTreeMap::new(),
                    in_button: false,
                    unbound_prop_read: false,
                };
                let parent_scope = route_ctx.intern_instance_scope(0);
                let route_parent_env = Rc::new(EvalEnv {
                    instance_id: 0,
                    pure_scope: Some(parent_scope),
                    comp_pure_scope: Some(parent_scope),
                    component_idx: Some(comp_idx),
                    file: component.file.0,
                    props: BTreeMap::new(),
                    params: BTreeMap::new(),
                    for_depth: 0,
                    matched: BTreeMap::new(),
                    slot: None,
                });
                let child_instance = route_ctx.alloc_instance_id();
                let child_scope = route_ctx.intern_instance_scope(child_instance);
                let child_env = build_child_env(
                    child_instance,
                    child_scope,
                    route.component.0,
                    target.file.0,
                    &route.fills,
                    &route_parent_env,
                    route_site,
                    None,
                    meter,
                );
                let route_states =
                    eval_view(&mut route_ctx, &target.view, &child_env, &empty_enclosing, 1);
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

enum ForListEntry<'a> {
    Static {
        items: &'a [Expr],
        list_env: Rc<EvalEnv<'a>>,
        guard: GuardSet<'a>,
    },
    Dynamic {
        guard: GuardSet<'a>,
        from_truncation: bool,
    },
}

#[derive(Clone)]
struct BranchArm<'a> {
    node: Option<&'a ViewNode>,
    guard: GuardSet<'a>,
    enclosing: GuardSet<'a>,
    /// True when evaluating this branch's enclosing condition(s) inside a
    /// `button` read an unbound prop (suppressing standalone `id=` fallback).
    cond_unbound: bool,
}

enum ViewFrame<'a, S> {
    Seq {
        nodes: &'a [ViewNode],
        idx: usize,
        env: Rc<EvalEnv<'a>>,
        enclosing: GuardSet<'a>,
        depth: usize,
        acc: Vec<Guarded<'a, S>>,
    },
    AfterElement {
        element: &'a ElementDecl,
        env: Rc<EvalEnv<'a>>,
        enclosing: GuardSet<'a>,
        prefix: Vec<Guarded<'a, S>>,
        prev_in_button: bool,
    },
    Branches {
        arms: Vec<BranchArm<'a>>,
        next_idx: usize,
        env: Rc<EvalEnv<'a>>,
        depth: usize,
        active_arm: Option<(GuardSet<'a>, bool)>,
        out: Vec<Guarded<'a, S>>,
    },
    ForLists {
        rows: &'a crate::checked::ForDecl,
        env: Rc<EvalEnv<'a>>,
        enclosing: GuardSet<'a>,
        for_site: TextSite,
        depth: usize,
        lists: Vec<ForListEntry<'a>>,
        list_idx: usize,
        item_idx: usize,
        in_item: bool,
        iter_acc: Vec<Guarded<'a, S>>,
        out: Vec<Guarded<'a, S>>,
        truncated: bool,
        list_unbound_prop: bool,
    },
}

/// Evaluates `root_nodes` iteratively using an explicit heap frame stack so
/// arbitrarily deep element trees cannot overflow the compiler's call stack.
fn eval_view<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    root_nodes: &'a [ViewNode],
    root_env: &Rc<EvalEnv<'a>>,
    root_enclosing: &GuardSet<'a>,
    root_depth: usize,
) -> Vec<Guarded<'a, S>> {
    let mut stack = vec![ViewFrame::Seq {
        nodes: root_nodes,
        idx: 0,
        env: Rc::clone(root_env),
        enclosing: root_enclosing.clone(),
        depth: root_depth,
        acc: vec![Guarded::default()],
    }];
    let mut pending: Option<Vec<Guarded<'a, S>>> = None;

    'frames: while let Some(frame) = stack.pop() {
        if ctx.meter.out() {
            ctx.in_button = false;
            return vec![Guarded::default()];
        }
        match frame {
            ViewFrame::Seq { nodes, mut idx, env, enclosing, depth, mut acc } => {
                if let Some(child_states) = pending.take() {
                    preserve_orphaned_hits(ctx, &enclosing, &acc, &child_states);
                    acc = combine_sequential(&acc, &child_states, ctx.meter);
                }
                if let Some(node) = nodes.get(idx) {
                    if !ctx.meter.charge(1) {
                        ctx.in_button = false;
                        return vec![Guarded::default()];
                    }
                    idx = idx.saturating_add(1);
                    stack.push(ViewFrame::Seq {
                        nodes,
                        idx,
                        env: Rc::clone(&env),
                        enclosing: enclosing.clone(),
                        depth,
                        acc,
                    });
                    dispatch_node(ctx, node, env, enclosing, depth, &mut stack, &mut pending);
                } else {
                    pending = Some(acc);
                }
            }
            ViewFrame::AfterElement { element, env, enclosing, prefix, prev_in_button } => {
                let child_states = pending.take().unwrap_or_else(|| vec![Guarded::default()]);
                preserve_orphaned_hits(ctx, &enclosing, &prefix, &child_states);
                let mut acc = combine_sequential(&prefix, &child_states, ctx.meter);
                if element.tag.text == crate::words::BUTTON {
                    acc = finish_button_element(ctx, element, &env, &enclosing, acc, prev_in_button);
                } else {
                    ctx.in_button = prev_in_button;
                }
                pending = Some(acc);
            }
            ViewFrame::Branches { arms, mut next_idx, env, depth, active_arm, mut out } => {
                if let Some((guard, cond_unbound)) = active_arm {
                    let arm_states = pending.take().unwrap_or_else(|| vec![Guarded::default()]);
                    for st in arm_states {
                        // unmetered: capped at MAX_STATES (8)
                        if let Some(guards) = st.guards.merge(&guard) {
                            push_unique(
                                &mut out,
                                Guarded {
                                    guards,
                                    summary: st.summary,
                                    has_text: st.has_text,
                                    has_unbound_input: st.has_unbound_input || cond_unbound,
                                },
                            );
                        }
                    }
                }
                while let Some(arm) = arms.get(next_idx).cloned() {
                    if !ctx.meter.charge(1) {
                        ctx.in_button = false;
                        return vec![Guarded::default()];
                    }
                    next_idx = next_idx.saturating_add(1);
                    if let Some(node) = arm.node {
                        stack.push(ViewFrame::Branches {
                            arms,
                            next_idx,
                            env: Rc::clone(&env),
                            depth,
                            active_arm: Some((arm.guard, arm.cond_unbound)),
                            out,
                        });
                        dispatch_node(ctx, node, env, arm.enclosing, depth, &mut stack, &mut pending);
                        continue 'frames;
                    }
                    push_unique(
                        &mut out,
                        Guarded {
                            guards: arm.guard,
                            has_unbound_input: arm.cond_unbound,
                            ..Guarded::default()
                        },
                    );
                }
                pending = Some(normalize_states(out));
            }
            ViewFrame::ForLists {
                rows,
                env,
                enclosing,
                for_site,
                depth,
                lists,
                mut list_idx,
                mut item_idx,
                in_item,
                mut iter_acc,
                mut out,
                truncated,
                list_unbound_prop,
            } => {
                if in_item {
                    let iter_states = pending.take().unwrap_or_else(|| vec![Guarded::default()]);
                    preserve_orphaned_hits(ctx, &enclosing, &iter_acc, &iter_states);
                    iter_acc = combine_sequential(&iter_acc, &iter_states, ctx.meter);
                }
                let list_unbound_flag = ctx.in_button && list_unbound_prop;
                while let Some(entry) = lists.get(list_idx) {
                    // unmetered: lists capped at MAX_EXPR_VARIANTS (8)
                    match entry {
                        ForListEntry::Static { items, list_env, guard } => {
                            let Some(lv_enclosing) = enclosing.merge(guard) else {
                                list_idx = list_idx.saturating_add(1);
                                item_idx = 0;
                                iter_acc = vec![Guarded::default()];
                                continue;
                            };
                            if let Some(item_expr) = items.get(item_idx) {
                                if !ctx.meter.charge(1) {
                                    ctx.in_button = false;
                                    return vec![Guarded::default()];
                                }
                                let cur_idx = item_idx;
                                let item_param = BoundParam::Expr(BoundExpr {
                                    expr: item_expr,
                                    env: Rc::clone(list_env),
                                    site: for_site,
                                });
                                item_idx = item_idx.saturating_add(1);
                                let iter_env = Rc::clone(&env);
                                stack.push(ViewFrame::ForLists {
                                    rows,
                                    env,
                                    enclosing,
                                    for_site,
                                    depth,
                                    lists,
                                    list_idx,
                                    item_idx,
                                    in_item: true,
                                    iter_acc,
                                    out,
                                    truncated,
                                    list_unbound_prop,
                                });
                                dispatch_for_iteration(
                                    ctx,
                                    rows,
                                    &iter_env,
                                    Some(item_param),
                                    rows.index.is_some().then_some(cur_idx),
                                    for_site,
                                    lv_enclosing,
                                    depth,
                                    &mut stack,
                                    &mut pending,
                                );
                                continue 'frames;
                            }
                            for st in iter_acc {
                                // unmetered: capped at MAX_STATES (8)
                                if let Some(guards) = st.guards.merge(guard) {
                                    push_unique(
                                        &mut out,
                                        Guarded {
                                            guards,
                                            summary: st.summary,
                                            has_text: st.has_text,
                                            has_unbound_input: st.has_unbound_input
                                                || list_unbound_flag,
                                        },
                                    );
                                }
                            }
                            list_idx = list_idx.saturating_add(1);
                            item_idx = 0;
                            iter_acc = vec![Guarded::default()];
                        }
                        ForListEntry::Dynamic { guard, from_truncation } => {
                            let Some(lv_enclosing) = enclosing.merge(guard) else {
                                list_idx = list_idx.saturating_add(1);
                                item_idx = 0;
                                iter_acc = vec![Guarded::default()];
                                continue;
                            };
                            if item_idx == 0 {
                                item_idx = 1;
                                let item_param = list_unbound_prop.then_some(BoundParam::UnboundProp);
                                let iter_env = Rc::clone(&env);
                                stack.push(ViewFrame::ForLists {
                                    rows,
                                    env,
                                    enclosing,
                                    for_site,
                                    depth,
                                    lists,
                                    list_idx,
                                    item_idx,
                                    in_item: true,
                                    iter_acc,
                                    out,
                                    truncated,
                                    list_unbound_prop,
                                });
                                dispatch_for_iteration(
                                    ctx,
                                    rows,
                                    &iter_env,
                                    item_param,
                                    None,
                                    for_site,
                                    lv_enclosing,
                                    depth,
                                    &mut stack,
                                    &mut pending,
                                );
                                continue 'frames;
                            }
                            let dyn_unbound_flag =
                                list_unbound_flag || (ctx.in_button && *from_truncation);
                            for st in iter_acc {
                                // unmetered: capped at MAX_STATES (8)
                                if let Some(guards) = st.guards.merge(guard) {
                                    push_unique(
                                        &mut out,
                                        Guarded {
                                            guards,
                                            summary: st.summary,
                                            has_text: st.has_text,
                                            has_unbound_input: st.has_unbound_input
                                                || dyn_unbound_flag,
                                        },
                                    );
                                }
                            }
                            list_idx = list_idx.saturating_add(1);
                            item_idx = 0;
                            iter_acc = vec![Guarded::default()];
                        }
                    }
                }
                if truncated
                    && !out.iter().any(|s| {
                        // unmetered: capped at MAX_STATES * MAX_EXPR_VARIANTS
                        s.guards.entries.is_empty()
                            && s.summary == S::default()
                            && !s.has_text
                            && s.has_unbound_input == ctx.in_button
                    })
                {
                    out.push(Guarded { has_unbound_input: ctx.in_button, ..Guarded::default() });
                }
                pending = Some(normalize_states(out));
            }
        }
    }
    pending.unwrap_or_else(|| vec![Guarded::default()])
}

fn dispatch_node<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    node: &'a ViewNode,
    env: Rc<EvalEnv<'a>>,
    enclosing: GuardSet<'a>,
    depth: usize,
    stack: &mut Vec<ViewFrame<'a, S>>,
    pending: &mut Option<Vec<Guarded<'a, S>>>,
) {
    match node {
        ViewNode::Element(element) => {
            let is_button = element.tag.text == crate::words::BUTTON;
            if !is_button && element.content.is_none() {
                if element.children.is_empty() {
                    *pending = Some(vec![Guarded::default()]);
                } else {
                    stack.push(ViewFrame::Seq {
                        nodes: &element.children,
                        idx: 0,
                        env,
                        enclosing,
                        depth,
                        acc: vec![Guarded::default()],
                    });
                }
                return;
            }
            let prev_in_button = ctx.in_button;
            if is_button {
                ctx.in_button = true;
            }
            let prefix = if let Some(content) = &element.content {
                let own_site = TextSite { file: env.file, span: element.span };
                eval_text_expr(ctx, content.expr(), &env, own_site, &enclosing, TextKind::Content)
            } else {
                vec![Guarded::default()]
            };
            if element.children.is_empty() && !is_button {
                ctx.in_button = prev_in_button;
                *pending = Some(prefix);
                return;
            }
            stack.push(ViewFrame::AfterElement {
                element,
                env: Rc::clone(&env),
                enclosing: enclosing.clone(),
                prefix,
                prev_in_button,
            });
            if !element.children.is_empty() {
                stack.push(ViewFrame::Seq {
                    nodes: &element.children,
                    idx: 0,
                    env,
                    enclosing,
                    depth,
                    acc: vec![Guarded::default()],
                });
            } else {
                *pending = Some(vec![Guarded::default()]);
            }
        }
        ViewNode::Use(used) => {
            if depth >= MAX_USE_DEPTH {
                *pending = Some(vec![Guarded::default()]);
                return;
            }
            let Some(target) = ctx.program.components.get(used.component.0) else {
                *pending = Some(vec![Guarded::default()]);
                return;
            };
            if ctx.program.files.get(target.file.0).is_some_and(|f| f.shipped) {
                *pending = Some(vec![Guarded::default()]);
                return;
            }
            let slot = if used.children.is_empty() {
                None
            } else {
                Some(SlotFrame { children: &used.children, env: Rc::clone(&env) })
            };
            let use_site = TextSite { file: env.file, span: used.span };
            let child_instance = ctx.alloc_instance_id();
            let child_scope = ctx.intern_instance_scope(child_instance);
            let child_env = build_child_env(
                child_instance,
                child_scope,
                used.component.0,
                target.file.0,
                &used.fills,
                &env,
                use_site,
                slot,
                ctx.meter,
            );
            stack.push(ViewFrame::Seq {
                nodes: &target.view,
                idx: 0,
                env: child_env,
                enclosing,
                depth: depth.saturating_add(1),
                acc: vec![Guarded::default()],
            });
        }
        ViewNode::Children { .. } => {
            if let Some(slot) = &env.slot {
                stack.push(ViewFrame::Seq {
                    nodes: slot.children,
                    idx: 0,
                    env: Rc::clone(&slot.env),
                    enclosing,
                    depth,
                    acc: vec![Guarded::default()],
                });
            } else {
                *pending = Some(vec![Guarded {
                    has_unbound_input: ctx.in_button && env.instance_id == 0,
                    ..Guarded::default()
                }]);
            }
        }
        ViewNode::If { span, condition, then, otherwise, .. } => {
            let cond_site = TextSite { file: env.file, span: *span };
            let arms = build_if_arms(ctx, condition, then, otherwise.as_deref(), &env, cond_site, &enclosing);
            if arms.is_empty() {
                *pending = Some(vec![Guarded::default()]);
            } else {
                stack.push(ViewFrame::Branches {
                    arms,
                    next_idx: 0,
                    env,
                    depth,
                    active_arm: None,
                    out: Vec::new(),
                });
            }
        }
        ViewNode::Match { span, chosen, arm, cases, .. } => {
            if cases.is_empty() {
                *pending = Some(vec![Guarded::default()]);
                return;
            }
            let match_site = TextSite { file: env.file, span: *span };
            let arms = build_match_arms(ctx, chosen, arm, cases, &env, match_site, &enclosing);
            if arms.is_empty() {
                *pending = Some(vec![Guarded::default()]);
            } else {
                stack.push(ViewFrame::Branches {
                    arms,
                    next_idx: 0,
                    env,
                    depth,
                    active_arm: None,
                    out: Vec::new(),
                });
            }
        }
        ViewNode::For(rows) => {
            let for_site = TextSite { file: env.file, span: rows.span };
            let prev_unbound = ctx.unbound_prop_read;
            ctx.unbound_prop_read = false;
            let (list_vals, truncated) =
                eval_expr_values(ctx, &rows.list, &env, for_site, &enclosing, 0);
            let list_unbound_prop = ctx.unbound_prop_read;
            ctx.unbound_prop_read = prev_unbound;
            let has_list = list_vals
                .iter()
                .any(|lv| matches!(lv.value, EvalValue::List(..))); // unmetered: capped at MAX_EXPR_VARIANTS (8)
            let lists = if !has_list {
                vec![ForListEntry::Dynamic {
                    guard: GuardSet::default(),
                    from_truncation: truncated,
                }]
            } else {
                let mut entries = Vec::new();
                let mut has_unconditional_dynamic = false;
                for lv in list_vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    match lv.value {
                        EvalValue::List(items, list_env) => {
                            entries.push(ForListEntry::Static { items, list_env, guard: lv.guards });
                        }
                        EvalValue::Unknown => {
                            if lv.guards.entries.is_empty() {
                                has_unconditional_dynamic = true;
                            }
                            entries.push(ForListEntry::Dynamic {
                                guard: lv.guards,
                                from_truncation: false,
                            });
                        }
                        _ => {}
                    }
                }
                // When list alternatives were truncated past MAX_EXPR_VARIANTS,
                // run one dynamic iteration for the omitted alternatives so
                // loop-body detections reachable via omitted lists are preserved.
                if truncated && !has_unconditional_dynamic {
                    entries.push(ForListEntry::Dynamic {
                        guard: GuardSet::default(),
                        from_truncation: true,
                    });
                }
                entries
            };
            stack.push(ViewFrame::ForLists {
                rows,
                env,
                enclosing,
                for_site,
                depth,
                lists,
                list_idx: 0,
                item_idx: 0,
                in_item: false,
                iter_acc: vec![Guarded::default()],
                out: Vec::new(),
                truncated,
                list_unbound_prop,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_for_iteration<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    rows: &'a crate::checked::ForDecl,
    env: &Rc<EvalEnv<'a>>,
    item: Option<BoundParam<'a>>,
    index: Option<usize>,
    for_site: TextSite,
    enclosing: GuardSet<'a>,
    depth: usize,
    stack: &mut Vec<ViewFrame<'a, S>>,
    pending: &mut Option<Vec<Guarded<'a, S>>>,
) {
    let mut iter_env = (**env).clone();
    let base = iter_env.for_depth.saturating_mul(2);
    iter_env.for_depth = iter_env.for_depth.saturating_add(1);
    if let Some(item_param) = item {
        iter_env.params.insert(base, item_param);
    } else {
        iter_env.params.remove(&base);
    }
    let idx_slot = base.saturating_add(1);
    if let Some(idx) = index.and_then(|u| i64::try_from(u).ok()) {
        iter_env.params.insert(idx_slot, BoundParam::Value(EvalValue::Int(idx), for_site));
    } else {
        iter_env.params.remove(&idx_slot);
    }
    let iter_rc = Rc::new(iter_env);
    if rows.inline {
        stack.push(ViewFrame::Seq {
            nodes: &rows.body,
            idx: 0,
            env: iter_rc,
            enclosing,
            depth,
            acc: vec![Guarded::default()],
        });
        return;
    }
    if depth >= MAX_USE_DEPTH {
        *pending = Some(vec![Guarded::default()]);
        return;
    }
    let Some(target) = ctx.program.components.get(rows.row.component.0) else {
        *pending = Some(vec![Guarded::default()]);
        return;
    };
    if ctx.program.files.get(target.file.0).is_some_and(|f| f.shipped) {
        *pending = Some(vec![Guarded::default()]);
        return;
    }
    let slot = if rows.row.children.is_empty() {
        None
    } else {
        Some(SlotFrame { children: &rows.row.children, env: Rc::clone(&iter_rc) })
    };
    let child_instance = ctx.alloc_instance_id();
    let child_scope = ctx.intern_instance_scope(child_instance);
    let child_env = build_child_env(
        child_instance,
        child_scope,
        rows.row.component.0,
        target.file.0,
        &rows.row.fills,
        &iter_rc,
        for_site,
        slot,
        ctx.meter,
    );
    stack.push(ViewFrame::Seq {
        nodes: &target.view,
        idx: 0,
        env: child_env,
        enclosing,
        depth: depth.saturating_add(1),
        acc: vec![Guarded::default()],
    });
}

fn build_if_arms<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    condition: &'a Expr,
    then: &'a ViewNode,
    otherwise: Option<&'a ViewNode>,
    env: &Rc<EvalEnv<'a>>,
    cond_site: TextSite,
    enclosing: &GuardSet<'a>,
) -> Vec<BranchArm<'a>> {
    let mut arms = Vec::new();
    let prev_unbound = ctx.unbound_prop_read;
    ctx.unbound_prop_read = false;
    let plan = eval_condition_plan(ctx, condition, env, cond_site, enclosing, 0);
    let cond_unbound = ctx.in_button && ctx.unbound_prop_read;
    ctx.unbound_prop_read = prev_unbound;
    match plan {
        ConditionPlan::Always(true) => {
            arms.push(BranchArm {
                node: Some(then),
                guard: GuardSet::default(),
                enclosing: enclosing.clone(),
                cond_unbound,
            });
        }
        ConditionPlan::Always(false) => {
            arms.push(BranchArm {
                node: otherwise,
                guard: GuardSet::default(),
                enclosing: enclosing.clone(),
                cond_unbound,
            });
        }
        ConditionPlan::Atom(atom, truth) => {
            if let Some(then_guard) = GuardSet::default().with_guard(atom, truth)
                && let Some(then_enc) = enclosing.with_guard(atom, truth)
            {
                arms.push(BranchArm {
                    node: Some(then),
                    guard: then_guard,
                    enclosing: then_enc,
                    cond_unbound,
                });
            }
            if let Some(else_guard) = GuardSet::default().with_guard(atom, !truth)
                && let Some(else_enc) = enclosing.with_guard(atom, !truth)
            {
                arms.push(BranchArm {
                    node: otherwise,
                    guard: else_guard,
                    enclosing: else_enc,
                    cond_unbound,
                });
            }
        }
        ConditionPlan::Guarded { then_guards, else_guards } => {
            for tg in then_guards {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                if let Some(enc) = enclosing.merge(&tg) {
                    arms.push(BranchArm {
                        node: Some(then),
                        guard: tg,
                        enclosing: enc,
                        cond_unbound,
                    });
                }
            }
            for eg in else_guards {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                if let Some(enc) = enclosing.merge(&eg) {
                    arms.push(BranchArm {
                        node: otherwise,
                        guard: eg,
                        enclosing: enc,
                        cond_unbound,
                    });
                }
            }
        }
        ConditionPlan::Unknown => {
            arms.push(BranchArm {
                node: Some(then),
                guard: GuardSet::default(),
                enclosing: enclosing.clone(),
                cond_unbound,
            });
            arms.push(BranchArm {
                node: otherwise,
                guard: GuardSet::default(),
                enclosing: enclosing.clone(),
                cond_unbound,
            });
        }
    }
    arms
}

fn build_match_arms<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    chosen: &'a Chosen,
    arm: &'a Expr,
    cases: &'a [crate::checked::ShownCase],
    env: &Rc<EvalEnv<'a>>,
    match_site: TextSite,
    enclosing: &GuardSet<'a>,
) -> Vec<BranchArm<'a>> {
    let mut arms = Vec::new();
    match chosen {
        Chosen::Conditions { otherwise } => {
            let cond_count = cases.len().saturating_sub(usize::from(*otherwise));
            let mut conditions: Vec<&'a Expr> = Vec::new();
            let mut cur = unwrap_trivial(arm);
            while conditions.len() < cond_count && ctx.meter.charge(1) {
                let ExprKind::If { condition, otherwise: next, .. } = &cur.kind else {
                    break;
                };
                conditions.push(condition);
                cur = unwrap_trivial(next);
            }
            let mut live_prior: Vec<GuardSet<'a>> = vec![GuardSet::default()];
            let mut fall_through = true;
            let mut acc_cond_unbound = false;
            for (idx, cond) in ctx.meter.each(conditions.iter().enumerate()) {
                let Some(case) = cases.get(idx) else {
                    break;
                };
                let cond_enclosing = if let [only] = live_prior.as_slice() {
                    let Some(merged) = enclosing.merge(only) else {
                        fall_through = false;
                        break;
                    };
                    merged
                } else {
                    enclosing.clone()
                };
                let prev_unbound = ctx.unbound_prop_read;
                ctx.unbound_prop_read = false;
                let plan = eval_condition_plan(ctx, cond, env, match_site, &cond_enclosing, 0);
                let step_unbound = ctx.in_button && ctx.unbound_prop_read;
                ctx.unbound_prop_read = prev_unbound;
                acc_cond_unbound |= step_unbound;
                match plan {
                    ConditionPlan::Always(true) => {
                        for pg in &live_prior {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if let Some(enc) = enclosing.merge(pg) {
                                arms.push(BranchArm {
                                    node: Some(case.shows.as_ref()),
                                    guard: pg.clone(),
                                    enclosing: enc,
                                    cond_unbound: acc_cond_unbound,
                                });
                            }
                        }
                        fall_through = false;
                        break;
                    }
                    ConditionPlan::Always(false) => {}
                    ConditionPlan::Atom(atom, truth) => {
                        let mut next_prior = Vec::new();
                        for pg in &live_prior {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if let Some(arm_g) = pg.with_guard(atom, truth)
                                && let Some(enc) = enclosing.merge(&arm_g)
                            {
                                arms.push(BranchArm {
                                    node: Some(case.shows.as_ref()),
                                    guard: arm_g,
                                    enclosing: enc,
                                    cond_unbound: acc_cond_unbound,
                                });
                            }
                            if let Some(neg_g) = pg.with_guard(atom, !truth)
                                && enclosing.merge(&neg_g).is_some()
                                && !next_prior.contains(&neg_g)
                            {
                                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                                next_prior.push(neg_g);
                            }
                        }
                        if next_prior.is_empty() {
                            fall_through = false;
                            break;
                        }
                        live_prior = next_prior;
                    }
                    ConditionPlan::Guarded { then_guards, else_guards } => {
                        for pg in &live_prior {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            for tg in &then_guards {
                                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                                if let Some(arm_g) = pg.merge(tg)
                                    && let Some(enc) = enclosing.merge(&arm_g)
                                {
                                    arms.push(BranchArm {
                                        node: Some(case.shows.as_ref()),
                                        guard: arm_g,
                                        enclosing: enc,
                                        cond_unbound: acc_cond_unbound,
                                    });
                                }
                            }
                        }
                        let mut next_prior = Vec::new();
                        let mut capped = false;
                        'outer: for pg in &live_prior {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            for eg in &else_guards {
                                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                                if let Some(neg_g) = pg.merge(eg)
                                    && enclosing.merge(&neg_g).is_some()
                                    && !next_prior.contains(&neg_g)
                                {
                                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                                    if next_prior.len() >= MAX_EXPR_VARIANTS {
                                        capped = true;
                                        break 'outer;
                                    }
                                    next_prior.push(neg_g);
                                }
                            }
                        }
                        if !capped {
                            if next_prior.is_empty() {
                                fall_through = false;
                                break;
                            }
                            live_prior = next_prior;
                        }
                    }
                    ConditionPlan::Unknown => {
                        for pg in &live_prior {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if let Some(enc) = enclosing.merge(pg) {
                                arms.push(BranchArm {
                                    node: Some(case.shows.as_ref()),
                                    guard: pg.clone(),
                                    enclosing: enc,
                                    cond_unbound: acc_cond_unbound,
                                });
                            }
                        }
                    }
                }
            }
            if fall_through {
                let tail = if *otherwise { cases.last().map(|c| c.shows.as_ref()) } else { None };
                for pg in live_prior {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if let Some(enc) = enclosing.merge(&pg) {
                        arms.push(BranchArm {
                            node: tail,
                            guard: pg,
                            enclosing: enc,
                            cond_unbound: acc_cond_unbound,
                        });
                    }
                }
            }
        }
        Chosen::Value(_) => {
            let prev_unbound = ctx.unbound_prop_read;
            ctx.unbound_prop_read = false;
            let (arm_vals, arm_trunc) = eval_expr_values(ctx, arm, env, match_site, enclosing, 0);
            let cond_unbound = ctx.in_button && ctx.unbound_prop_read;
            ctx.unbound_prop_read = prev_unbound;
            let all_resolved_ints = !arm_trunc
                && !arm_vals.is_empty()
                && arm_vals.iter().all(|v| matches!(v.value, EvalValue::Int(_))); // unmetered: capped at MAX_EXPR_VARIANTS (8)
            if all_resolved_ints {
                for av in arm_vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    let EvalValue::Int(arm_idx) = av.value else {
                        continue;
                    };
                    let Some(arm_enc) = enclosing.merge(&av.guards) else {
                        continue;
                    };
                    let maybe_node = usize::try_from(arm_idx)
                        .ok()
                        .and_then(|u| cases.get(u))
                        .map(|c| c.shows.as_ref());
                    arms.push(BranchArm {
                        node: maybe_node,
                        guard: av.guards,
                        enclosing: arm_enc,
                        cond_unbound,
                    });
                }
            } else {
                for case in ctx.meter.each(cases) {
                    arms.push(BranchArm {
                        node: Some(case.shows.as_ref()),
                        guard: GuardSet::default(),
                        enclosing: enclosing.clone(),
                        cond_unbound,
                    });
                }
            }
        }
    }
    arms
}

fn finish_button_element<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    element: &'a ElementDecl,
    env: &Rc<EvalEnv<'a>>,
    enclosing: &GuardSet<'a>,
    mut acc: Vec<Guarded<'a, S>>,
    prev_in_button: bool,
) -> Vec<Guarded<'a, S>> {
    if let Some((label_expr, label_span)) = button_label_expr(element, ctx.meter) {
        let label_site = TextSite { file: env.file, span: label_span };
        let label_states = eval_text_expr(
            ctx,
            label_expr,
            env,
            label_site,
            enclosing,
            TextKind::ButtonLabel,
        );
        acc = combine_sequential(&acc, &label_states, ctx.meter);
    }
    if let Some(id) = &element.id
        && acc.iter().any(|st| {
            // unmetered: capped at MAX_STATES (8)
            !st.has_text && !st.has_unbound_input
        })
        && let Some(id_summary) = eval_button_id_summary(ctx, id, env)
    {
        for st in &mut acc {
            // unmetered: capped at MAX_STATES (8)
            if !st.has_text && !st.has_unbound_input {
                st.summary = st.summary.combine(&id_summary, ctx.meter);
            }
        }
    }
    ctx.in_button = prev_in_button;
    if !prev_in_button {
        for st in &mut acc {
            // unmetered: capped at MAX_STATES (8)
            st.has_text = false;
            st.has_unbound_input = false;
        }
        acc = normalize_states(acc);
    }
    acc
}

#[allow(clippy::too_many_arguments)]
fn build_child_env<'a>(
    instance_id: usize,
    pure_scope: usize,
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
        instance_id,
        pure_scope: Some(pure_scope),
        comp_pure_scope: Some(pure_scope),
        component_idx: Some(target_comp_idx),
        file: target_file,
        props,
        params: BTreeMap::new(),
        for_depth: 0,
        matched: BTreeMap::new(),
        slot,
    })
}

fn button_label_expr<'a>(element: &'a ElementDecl, meter: &Meter) -> Option<(&'a Expr, Span)> {
    for attr in meter.each(&element.attributes) {
        if attr.name.text == crate::words::LABEL
            && let Shown::Fixed(expr) | Shown::Bound(expr) = &attr.value
        {
            return Some((expr, attr.span));
        }
    }
    None
}

fn eval_button_id_summary<S: Summary>(
    ctx: &mut WalkCtx<'_, S>,
    id: &Text,
    env: &Rc<EvalEnv<'_>>,
) -> Option<S> {
    if !ctx.meter.charge(id.text.len()) {
        return None;
    }
    let lower = id.text.to_lowercase();
    if lower.trim().is_empty() {
        return None;
    }
    let piece = TextPiece {
        site: TextSite { file: env.file, span: id.span },
        lower,
        kind: TextKind::ButtonId,
        approx: false,
    };
    let mut summary = S::default();
    if let Some(hit) = summary.feed(&piece, ctx.meter) {
        ctx.standalone_hits.push(hit);
    }
    Some(summary)
}

fn eval_text_expr<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    own_site: TextSite,
    enclosing: &GuardSet<'a>,
    kind: TextKind,
) -> Vec<Guarded<'a, S>> {
    let prev_unbound = ctx.unbound_prop_read;
    ctx.unbound_prop_read = false;
    let (values, truncated) = eval_expr_values(ctx, expr, env, own_site, enclosing, 0);
    let saw_unbound_input = ctx.unbound_prop_read;
    ctx.unbound_prop_read = prev_unbound;
    let unbound_flag = ctx.in_button && saw_unbound_input;
    if values.is_empty() {
        return vec![Guarded {
            has_unbound_input: ctx.in_button && (saw_unbound_input || truncated),
            ..Guarded::default()
        }];
    }
    let mut out = Vec::new();
    for gv in &values {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        if enclosing.merge(&gv.guards).is_none() {
            continue;
        }
        let (text, approx) = match &gv.value {
            EvalValue::Text(text) => (text.as_ref(), false),
            EvalValue::ApproxText(text) => (text.as_str(), true),
            EvalValue::Unknown | EvalValue::SomeUnknown => {
                push_unique(
                    &mut out,
                    Guarded {
                        guards: gv.guards.clone(),
                        summary: S::default(),
                        has_text: false,
                        has_unbound_input: unbound_flag,
                    },
                );
                continue;
            }
            _ => continue,
        };
        if !ctx.meter.charge(text.len()) {
            return vec![Guarded::default()];
        }
        let lower = normalize_quotes(&text.to_lowercase());
        if lower.trim().is_empty() {
            push_unique(
                &mut out,
                Guarded {
                    guards: gv.guards.clone(),
                    summary: S::default(),
                    has_text: false,
                    has_unbound_input: unbound_flag,
                },
            );
            continue;
        }
        let piece = TextPiece { site: gv.site, lower, kind, approx };
        let mut summary = S::default();
        if let Some(hit) = summary.feed(&piece, ctx.meter) {
            ctx.standalone_hits.push(hit);
        }
        push_unique(
            &mut out,
            Guarded {
                guards: gv.guards.clone(),
                summary,
                has_text: ctx.in_button,
                has_unbound_input: false,
            },
        );
    }
    if truncated
        && !out.iter().any(|s| {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            s.guards.entries.is_empty()
                && s.summary == S::default()
                && !s.has_text
                && s.has_unbound_input == ctx.in_button
        })
    {
        // Truncated variants may all have been non-empty text; never invent an
        // empty-caption button state from a variant cap.
        out.push(Guarded { has_unbound_input: ctx.in_button, ..Guarded::default() });
    }
    normalize_states(out)
}

fn push_capped<'a>(out: &mut Vec<GuardedValue<'a>>, truncated: &mut bool, value: GuardedValue<'a>) {
    if out.len() >= MAX_EXPR_VARIANTS {
        *truncated = true;
        return;
    }
    out.push(value);
}

fn eval_expr_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    if depth > MAX_EXPR_DEPTH || !ctx.meter.charge(1) {
        return (Vec::new(), false);
    }
    match &expr.kind {
        ExprKind::Text(text) => (
            vec![GuardedValue {
                value: EvalValue::Text(Cow::Borrowed(text.as_str())),
                site,
                guards: GuardSet::default(),
            }],
            false,
        ),
        ExprKind::Number(n) => {
            if let Some(i) = exact_int(*n) {
                (
                    vec![GuardedValue {
                        value: EvalValue::Int(i),
                        site,
                        guards: GuardSet::default(),
                    }],
                    false,
                )
            } else if n.is_finite() {
                (
                    vec![GuardedValue {
                        value: EvalValue::Float(*n),
                        site,
                        guards: GuardSet::default(),
                    }],
                    false,
                )
            } else {
                (Vec::new(), false)
            }
        }
        ExprKind::Boolean(b) => (
            vec![GuardedValue {
                value: EvalValue::Bool(*b),
                site,
                guards: GuardSet::default(),
            }],
            false,
        ),
        ExprKind::None => (
            vec![GuardedValue {
                value: EvalValue::None,
                site,
                guards: GuardSet::default(),
            }],
            false,
        ),
        ExprKind::List(items) => (
            vec![GuardedValue {
                value: EvalValue::List(items.as_slice(), Rc::clone(env)),
                site,
                guards: GuardSet::default(),
            }],
            false,
        ),
        ExprKind::Call(Call::Shape { shape, fields }) => (
            vec![GuardedValue {
                value: EvalValue::Shape(*shape, fields.as_slice(), Rc::clone(env)),
                site,
                guards: GuardSet::default(),
            }],
            false,
        ),
        ExprKind::Template(parts) => eval_template_values(ctx, parts, env, site, enclosing, depth),
        ExprKind::Read(read) => eval_read_values(ctx, read, env, site, enclosing, depth),
        ExprKind::As(inner) => {
            let (mut vals, truncated) =
                eval_expr_values(ctx, inner, env, site, enclosing, depth.saturating_add(1));
            if matches!(expr.ty, Ty::Optional(_)) && !matches!(inner.ty, Ty::Optional(_)) {
                if vals.is_empty() {
                    return (
                        vec![GuardedValue {
                            value: EvalValue::SomeUnknown,
                            site,
                            guards: GuardSet::default(),
                        }],
                        truncated,
                    );
                }
                for gv in &mut vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if matches!(gv.value, EvalValue::Unknown) {
                        gv.value = EvalValue::SomeUnknown;
                    }
                }
            }
            (vals, truncated)
        }
        ExprKind::Unwrap(inner) => {
            let (vals, truncated) =
                eval_expr_values(ctx, inner, env, site, enclosing, depth.saturating_add(1));
            let mut out = Vec::new();
            for mut gv in vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                match gv.value {
                    EvalValue::None => continue,
                    EvalValue::SomeUnknown => gv.value = EvalValue::Unknown,
                    _ => {}
                }
                out.push(gv);
            }
            (out, truncated)
        }
        ExprKind::Given { value, equal } => {
            let (vals, truncated) =
                eval_expr_values(ctx, value, env, site, enclosing, depth.saturating_add(1));
            let mut out = Vec::new();
            for gv in vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                let folded = match gv.value {
                    EvalValue::None => EvalValue::Bool(*equal),
                    EvalValue::Unknown => EvalValue::Unknown,
                    _ => EvalValue::Bool(!*equal),
                };
                out.push(GuardedValue { value: folded, site: gv.site, guards: gv.guards });
            }
            (out, truncated)
        }
        ExprKind::Not(inner) => {
            let (vals, truncated) =
                eval_expr_values(ctx, inner, env, site, enclosing, depth.saturating_add(1));
            let mut out = Vec::new();
            for gv in vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                let value = match gv.value {
                    EvalValue::Bool(b) => EvalValue::Bool(!b),
                    _ => EvalValue::Unknown,
                };
                out.push(GuardedValue { value, site: gv.site, guards: gv.guards });
            }
            (out, truncated)
        }
        ExprKind::Negative(inner) => {
            let (vals, truncated) =
                eval_expr_values(ctx, inner, env, site, enclosing, depth.saturating_add(1));
            let mut out = Vec::new();
            for gv in vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                let value =
                    eval_as_f64(&gv.value).map_or(EvalValue::Unknown, |n| eval_from_f64(-n));
                out.push(GuardedValue { value, site: gv.site, guards: gv.guards });
            }
            (out, truncated)
        }
        ExprKind::Field { of, field: Field::Shape { shape, index } } => {
            eval_shape_field_values(ctx, of, *shape, *index, env, site, enclosing, depth)
        }
        ExprKind::Index { of, index } => {
            eval_index_values(ctx, of, index, env, site, enclosing, depth)
        }
        ExprKind::Call(Call::Function { function, arguments }) => {
            let Some(func) = ctx.program.functions.get(function.0) else {
                return (Vec::new(), false);
            };
            let mut fn_params = BTreeMap::new();
            for arg in ctx.meter.each(arguments) {
                let To::Parameter(param_idx) = arg.to;
                fn_params.insert(
                    param_idx,
                    BoundParam::Expr(BoundExpr {
                        expr: &arg.value,
                        env: Rc::clone(env),
                        site,
                    }),
                );
            }
            let call_scope = pure_scope_id(env)
                .map(|parent_scope| ctx.intern_scope(parent_scope, env.file, expr.span));
            let fn_env = Rc::new(EvalEnv {
                instance_id: 0,
                pure_scope: call_scope,
                comp_pure_scope: None,
                component_idx: None,
                file: func.file.0,
                props: BTreeMap::new(),
                params: fn_params,
                for_depth: 0,
                matched: BTreeMap::new(),
                slot: None,
            });
            eval_expr_values(ctx, &func.body, &fn_env, site, enclosing, depth.saturating_add(1))
        }
        ExprKind::Binary { operator, left, right } => {
            eval_binary_values(ctx, *operator, left, right, env, site, enclosing, depth)
        }
        ExprKind::If { condition, then, otherwise } => {
            eval_if_expr_values(ctx, condition, then, otherwise, env, site, enclosing, depth)
        }
        ExprKind::Match { value, cases } => {
            eval_match_expr_values(ctx, value, cases, env, site, enclosing, depth)
        }
        _ => (Vec::new(), false),
    }
}

fn eval_read_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    read: &'a Read,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    match read {
        Read::Prop(idx) => {
            if let Some(bound) = env.props.get(idx) {
                eval_expr_values(
                    ctx,
                    bound.expr,
                    &bound.env,
                    bound.site,
                    enclosing,
                    depth.saturating_add(1),
                )
            } else {
                ctx.unbound_prop_read = true;
                (Vec::new(), false)
            }
        }
        Read::Parameter(idx) => match env.params.get(idx) {
            Some(BoundParam::Expr(bound)) => eval_expr_values(
                ctx,
                bound.expr,
                &bound.env,
                bound.site,
                enclosing,
                depth.saturating_add(1),
            ),
            Some(BoundParam::Value(val, param_site)) => (
                vec![GuardedValue {
                    value: val.clone(),
                    site: *param_site,
                    guards: GuardSet::default(),
                }],
                false,
            ),
            Some(BoundParam::UnboundProp) => {
                ctx.unbound_prop_read = true;
                (Vec::new(), false)
            }
            None => (Vec::new(), false),
        },
        Read::Derive(idx) => {
            let Some(comp_idx) = env.component_idx else {
                return (Vec::new(), false);
            };
            let Some(derive) = ctx
                .program
                .components
                .get(comp_idx)
                .and_then(|comp| comp.derives.get(*idx))
            else {
                return (Vec::new(), false);
            };
            let derive_env = component_scope_env(env);
            eval_expr_values(ctx, &derive.value, &derive_env, site, enclosing, depth.saturating_add(1))
        }
        Read::Fact(fact_id) => {
            let Some(fact) = ctx.program.facts.get(fact_id.0) else {
                return (Vec::new(), false);
            };
            let fact_scope = ctx.intern_fact_scope(fact_id.0);
            let fact_env = Rc::new(EvalEnv {
                instance_id: 0,
                pure_scope: Some(fact_scope),
                comp_pure_scope: None,
                component_idx: None,
                file: fact.file.0,
                props: BTreeMap::new(),
                params: BTreeMap::new(),
                for_depth: 0,
                matched: BTreeMap::new(),
                slot: None,
            });
            eval_expr_values(ctx, &fact.value, &fact_env, site, enclosing, depth.saturating_add(1))
        }
        Read::Matched(id) => {
            if let Some(bound) = env.matched.get(id) {
                return (vec![bound.clone()], false);
            }
            let Some(subject) = ctx.program.matched_subject(*id) else {
                return (Vec::new(), false);
            };
            let (vals, truncated) =
                eval_expr_values(ctx, subject, env, site, enclosing, depth.saturating_add(1));
            let mut out = Vec::new();
            for mut gv in vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                match gv.value {
                    EvalValue::None => continue,
                    EvalValue::SomeUnknown => gv.value = EvalValue::Unknown,
                    _ => {}
                }
                out.push(gv);
            }
            (out, truncated)
        }
        Read::Value { of, value } => ctx
            .program
            .members(*of)
            .get(*value)
            .map(|member| {
                (
                    vec![GuardedValue {
                        value: EvalValue::Text(Cow::Borrowed(member.as_str())),
                        site,
                        guards: GuardSet::default(),
                    }],
                    false,
                )
            })
            .unwrap_or_default(),
        // `state` holds mount-initialized mutable instance state rather than
        // reactive derivations; keep it symbolic (guards only) rather than
        // folding its initializer under live view guards.
        _ => (Vec::new(), false),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_shape_field_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    of: &'a Expr,
    shape: ShapeId,
    index: usize,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    let (parents, mut truncated) =
        eval_expr_values(ctx, of, env, site, enclosing, depth.saturating_add(1));
    let mut out = Vec::new();
    for parent in &parents {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        let Some(parent_enclosing) = enclosing.merge(&parent.guards) else {
            continue;
        };
        match &parent.value {
            EvalValue::Shape(s, fields, shape_env) if *s == shape => {
                let Some(field_expr) = fields.get(index) else {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Unknown,
                            site: parent.site,
                            guards: parent.guards.clone(),
                        },
                    );
                    continue;
                };
                let (field_vals, field_trunc) = eval_expr_values(
                    ctx,
                    field_expr,
                    shape_env,
                    parent.site,
                    &parent_enclosing,
                    depth.saturating_add(1),
                );
                truncated |= field_trunc;
                if field_vals.is_empty() {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Unknown,
                            site: parent.site,
                            guards: parent.guards.clone(),
                        },
                    );
                } else {
                    for fv in field_vals {
                        // unmetered: capped at MAX_EXPR_VARIANTS (8)
                        if let Some(guards) = parent.guards.merge(&fv.guards) {
                            push_capped(
                                &mut out,
                                &mut truncated,
                                GuardedValue { value: fv.value, site: fv.site, guards },
                            );
                        }
                    }
                }
            }
            _ => {
                push_capped(
                    &mut out,
                    &mut truncated,
                    GuardedValue {
                        value: EvalValue::Unknown,
                        site: parent.site,
                        guards: parent.guards.clone(),
                    },
                );
            }
        }
    }
    (out, truncated)
}

fn eval_index_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    of: &'a Expr,
    index: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    let (lists, mut truncated) =
        eval_expr_values(ctx, of, env, site, enclosing, depth.saturating_add(1));
    if lists.is_empty() {
        return (Vec::new(), truncated);
    }
    let (indices, idx_trunc) =
        eval_expr_values(ctx, index, env, site, enclosing, depth.saturating_add(1));
    truncated |= idx_trunc;
    if indices.is_empty() {
        return (Vec::new(), truncated);
    }
    let mut out = Vec::new();
    for lv in &lists {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        for iv in &indices {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            let Some(base_guards) = lv.guards.merge(&iv.guards) else {
                continue;
            };
            let Some(item_enclosing) = enclosing.merge(&base_guards) else {
                continue;
            };
            match (&lv.value, &iv.value) {
                (EvalValue::List(items, list_env), EvalValue::Int(i)) => {
                    if let Some(item_expr) = usize::try_from(*i).ok().and_then(|u| items.get(u)) {
                        // Lists of optional elements flatten `T??` into `T?` on `.at(i)`,
                        // so only non-optional element types are guaranteed present (`some`).
                        let guaranteed_some = !matches!(item_expr.ty, Ty::Optional(_));
                        let (item_vals, item_trunc) = eval_expr_values(
                            ctx,
                            item_expr,
                            list_env,
                            site,
                            &item_enclosing,
                            depth.saturating_add(1),
                        );
                        truncated |= item_trunc;
                        if item_vals.is_empty() {
                            push_capped(
                                &mut out,
                                &mut truncated,
                                GuardedValue {
                                    value: if guaranteed_some {
                                        EvalValue::SomeUnknown
                                    } else {
                                        EvalValue::Unknown
                                    },
                                    site,
                                    guards: base_guards,
                                },
                            );
                        } else {
                            for mut item in item_vals {
                                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                                if guaranteed_some && matches!(item.value, EvalValue::Unknown) {
                                    item.value = EvalValue::SomeUnknown;
                                }
                                if let Some(guards) = base_guards.merge(&item.guards) {
                                    push_capped(
                                        &mut out,
                                        &mut truncated,
                                        GuardedValue { value: item.value, site: item.site, guards },
                                    );
                                }
                            }
                        }
                    } else {
                        push_capped(
                            &mut out,
                            &mut truncated,
                            GuardedValue { value: EvalValue::None, site, guards: base_guards },
                        );
                    }
                }
                (EvalValue::List(_, _), EvalValue::Float(_)) => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue { value: EvalValue::None, site, guards: base_guards },
                    );
                }
                _ => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue { value: EvalValue::Unknown, site, guards: base_guards },
                    );
                }
            }
        }
    }
    (out, truncated)
}

#[allow(clippy::too_many_arguments)]
fn eval_if_expr_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    condition: &'a Expr,
    then: &'a Expr,
    otherwise: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    match eval_condition_plan(ctx, condition, env, site, enclosing, depth.saturating_add(1)) {
        ConditionPlan::Always(true) => {
            eval_expr_values(ctx, then, env, site, enclosing, depth.saturating_add(1))
        }
        ConditionPlan::Always(false) => {
            eval_expr_values(ctx, otherwise, env, site, enclosing, depth.saturating_add(1))
        }
        ConditionPlan::Atom(atom, truth) => {
            let then_guards = GuardSet::default().with_guard(atom, truth).into_iter().collect();
            let else_guards = GuardSet::default().with_guard(atom, !truth).into_iter().collect();
            eval_guarded_if_expr(ctx, then, otherwise, then_guards, else_guards, env, site, enclosing, depth)
        }
        ConditionPlan::Guarded { then_guards, else_guards } => {
            eval_guarded_if_expr(ctx, then, otherwise, then_guards, else_guards, env, site, enclosing, depth)
        }
        ConditionPlan::Unknown => {
            let (then_vals, mut truncated) =
                eval_expr_values(ctx, then, env, site, enclosing, depth.saturating_add(1));
            let (else_vals, else_trunc) =
                eval_expr_values(ctx, otherwise, env, site, enclosing, depth.saturating_add(1));
            truncated |= else_trunc;
            if then_vals.is_empty() && else_vals.is_empty() {
                return (Vec::new(), truncated);
            }
            let mut out = Vec::new();
            if then_vals.is_empty() {
                push_capped(
                    &mut out,
                    &mut truncated,
                    GuardedValue { value: EvalValue::Unknown, site, guards: GuardSet::default() },
                );
            } else {
                for v in then_vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    push_capped(&mut out, &mut truncated, v);
                }
            }
            if else_vals.is_empty() {
                push_capped(
                    &mut out,
                    &mut truncated,
                    GuardedValue { value: EvalValue::Unknown, site, guards: GuardSet::default() },
                );
            } else {
                for v in else_vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    push_capped(&mut out, &mut truncated, v);
                }
            }
            (out, truncated)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_guarded_if_expr<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    then: &'a Expr,
    otherwise: &'a Expr,
    then_guards: Vec<GuardSet<'a>>,
    else_guards: Vec<GuardSet<'a>>,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut saw_concrete = false;
    let mut unknown_guards: Vec<GuardSet<'a>> = Vec::new();

    for (branch_expr, branch_guards) in [(then, then_guards), (otherwise, else_guards)] {
        // unmetered: fixed 2-arm array
        for bg in branch_guards {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            let Some(branch_enc) = enclosing.merge(&bg) else {
                continue;
            };
            let (vals, branch_trunc) =
                eval_expr_values(ctx, branch_expr, env, site, &branch_enc, depth.saturating_add(1));
            truncated |= branch_trunc;
            if vals.is_empty() {
                unknown_guards.push(bg);
            } else {
                saw_concrete = true;
                for v in vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    if let Some(guards) = v.guards.merge(&bg) {
                        push_capped(
                            &mut out,
                            &mut truncated,
                            GuardedValue { value: v.value, site: v.site, guards },
                        );
                    }
                }
            }
        }
    }

    if !saw_concrete {
        return (Vec::new(), truncated);
    }
    for ug in unknown_guards {
        // unmetered: capped at MAX_EXPR_VARIANTS * 2
        push_capped(
            &mut out,
            &mut truncated,
            GuardedValue { value: EvalValue::Unknown, site, guards: ug },
        );
    }
    (out, truncated)
}

fn eval_match_expr_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    value: &'a Expr,
    cases: &'a [crate::checked::Case],
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    let (subjects, mut truncated) =
        eval_expr_values(ctx, value, env, site, enclosing, depth.saturating_add(1));
    if subjects.is_empty() {
        let none_atom = extract_match_none_atom(ctx, value, env, depth.saturating_add(1));
        return eval_unresolved_match_cases(
            ctx,
            cases,
            none_atom,
            &GuardSet::default(),
            env,
            site,
            enclosing,
            depth,
            truncated,
        );
    }
    let none_atom = subjects
        .iter()
        .any(|sv| matches!(sv.value, EvalValue::Unknown))
        .then(|| extract_match_none_atom(ctx, value, env, depth.saturating_add(1)))
        .flatten();
    let mut out = Vec::new();
    for sv in &subjects {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        let Some(sv_enclosing) = enclosing.merge(&sv.guards) else {
            continue;
        };
        if matches!(sv.value, EvalValue::Unknown) {
            let (case_vals, case_trunc) = eval_unresolved_match_cases(
                ctx,
                cases,
                none_atom,
                &sv.guards,
                env,
                site,
                &sv_enclosing,
                depth,
                false,
            );
            truncated |= case_trunc;
            if case_vals.is_empty() {
                push_capped(
                    &mut out,
                    &mut truncated,
                    GuardedValue { value: EvalValue::Unknown, site, guards: sv.guards.clone() },
                );
            } else {
                for cv in case_vals {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    push_capped(&mut out, &mut truncated, cv);
                }
            }
            continue;
        }
        let is_none = matches!(sv.value, EvalValue::None);
        let matched_case = ctx.meter.each(cases).find(|c| match c.pattern {
            Pattern::None | Pattern::NotGiven => is_none,
            Pattern::Else => !is_none,
        });
        let Some(case) = matched_case else {
            continue;
        };
        let case_env = if !is_none && let Some(decl_id) = case.declares {
            let mut next = (**env).clone();
            let bound_value = if matches!(sv.value, EvalValue::SomeUnknown) {
                EvalValue::Unknown
            } else {
                sv.value.clone()
            };
            next.matched.insert(
                decl_id,
                GuardedValue { value: bound_value, site: sv.site, guards: GuardSet::default() },
            );
            Rc::new(next)
        } else {
            Rc::clone(env)
        };
        let (case_vals, case_trunc) = eval_expr_values(
            ctx,
            &case.value,
            &case_env,
            site,
            &sv_enclosing,
            depth.saturating_add(1),
        );
        truncated |= case_trunc;
        if case_vals.is_empty() {
            push_capped(
                &mut out,
                &mut truncated,
                GuardedValue { value: EvalValue::Unknown, site, guards: sv.guards.clone() },
            );
        } else {
            for cv in case_vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                if let Some(guards) = sv.guards.merge(&cv.guards) {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue { value: cv.value, site: cv.site, guards },
                    );
                }
            }
        }
    }
    (out, truncated)
}

#[allow(clippy::too_many_arguments)]
fn eval_unresolved_match_cases<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    cases: &'a [crate::checked::Case],
    none_atom: Option<GuardAtom<'a>>,
    base_guards: &GuardSet<'a>,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
    mut truncated: bool,
) -> (Vec<GuardedValue<'a>>, bool) {
    let mut out = Vec::new();
    let mut saw_concrete = false;
    let mut unresolved_guards: Vec<GuardSet<'a>> = Vec::new();
    let mut saw_none = false;
    let mut saw_else = false;

    for case in ctx.meter.each(cases) {
        let is_none_arm = matches!(case.pattern, Pattern::None | Pattern::NotGiven);
        if is_none_arm {
            if saw_none {
                continue;
            }
            saw_none = true;
        } else {
            if saw_else {
                continue;
            }
            saw_else = true;
        }
        let arm_guards = if let Some(atom) = none_atom {
            let Some(g) = base_guards.with_guard(atom, is_none_arm) else {
                continue;
            };
            g
        } else {
            base_guards.clone()
        };
        let Some(arm_enclosing) = enclosing.merge(&arm_guards) else {
            continue;
        };
        let (case_vals, case_trunc) = eval_expr_values(
            ctx,
            &case.value,
            env,
            site,
            &arm_enclosing,
            depth.saturating_add(1),
        );
        truncated |= case_trunc;
        if case_vals.is_empty() {
            unresolved_guards.push(arm_guards);
        } else {
            saw_concrete = true;
            for cv in case_vals {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                if let Some(guards) = arm_guards.merge(&cv.guards) {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue { value: cv.value, site: cv.site, guards },
                    );
                }
            }
        }
    }
    if !saw_concrete {
        return (Vec::new(), truncated);
    }
    for ug in unresolved_guards {
        // unmetered: at most 2 option arms (`none` / `some`)
        push_capped(
            &mut out,
            &mut truncated,
            GuardedValue { value: EvalValue::Unknown, site, guards: ug },
        );
    }
    (out, truncated)
}

fn eval_template_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    parts: &'a [Part],
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    #[derive(Clone)]
    struct TplAcc<'a> {
        text: String,
        approx: bool,
        site: TextSite,
        guards: GuardSet<'a>,
    }
    struct ResolvedPart<'a> {
        text: Option<(Cow<'a, str>, bool)>,
        site: TextSite,
        guards: GuardSet<'a>,
    }
    let mut variants = vec![TplAcc {
        text: String::new(),
        approx: false,
        site,
        guards: GuardSet::default(),
    }];
    let mut truncated = false;
    for part in ctx.meter.each(parts) {
        match part {
            Part::Text(s) => {
                for v in &mut variants {
                    // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                    if !push_bounded_str(&mut v.text, s, ctx.meter) {
                        v.approx = true;
                    }
                }
            }
            Part::Value(inner) => {
                let (resolved, inner_trunc) =
                    eval_expr_values(ctx, inner, env, site, enclosing, depth.saturating_add(1));
                truncated |= inner_trunc;
                let mut part_resolved: Vec<ResolvedPart<'a>> = Vec::new();
                for gv in resolved {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    match gv.value {
                        EvalValue::Text(t) => part_resolved.push(ResolvedPart {
                            text: Some((t, false)),
                            site: gv.site,
                            guards: gv.guards,
                        }),
                        EvalValue::ApproxText(t) => part_resolved.push(ResolvedPart {
                            text: Some((Cow::Owned(t), true)),
                            site: gv.site,
                            guards: gv.guards,
                        }),
                        EvalValue::Int(i) => part_resolved.push(ResolvedPart {
                            text: Some((Cow::Owned(i.to_string()), false)),
                            site: gv.site,
                            guards: gv.guards,
                        }),
                        EvalValue::Float(f) => {
                            if let Some(num) = primer_plan::Number::new(f) {
                                part_resolved.push(ResolvedPart {
                                    text: Some((Cow::Owned(num.text()), false)),
                                    site: gv.site,
                                    guards: gv.guards,
                                });
                            } else {
                                part_resolved.push(ResolvedPart {
                                    text: None,
                                    site: gv.site,
                                    guards: gv.guards,
                                });
                            }
                        }
                        _ => part_resolved.push(ResolvedPart {
                            text: None,
                            site: gv.site,
                            guards: gv.guards,
                        }),
                    }
                }
                if part_resolved.is_empty() {
                    for v in &mut variants {
                        // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                        v.approx = true;
                        if !v.text.ends_with(' ') {
                            let _ = push_bounded_str(&mut v.text, " ", ctx.meter);
                        }
                    }
                } else {
                    let mut next = Vec::new();
                    for base in &variants {
                        // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
                        for rp in &part_resolved {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if next.len() >= MAX_TEMPLATE_VARIANTS {
                                truncated = true;
                                break;
                            }
                            let Some(guards) = base.guards.merge(&rp.guards) else {
                                continue;
                            };
                            let mut combined = base.clone();
                            match &rp.text {
                                Some((t, is_approx)) => {
                                    let appended_full =
                                        push_bounded_str(&mut combined.text, t.as_ref(), ctx.meter);
                                    if *is_approx || !appended_full {
                                        combined.approx = true;
                                    }
                                }
                                None => {
                                    combined.approx = true;
                                    if !combined.text.ends_with(' ') {
                                        let _ = push_bounded_str(&mut combined.text, " ", ctx.meter);
                                    }
                                }
                            }
                            if rp.site != site {
                                combined.site = rp.site;
                            }
                            combined.guards = guards;
                            next.push(combined);
                        }
                    }
                    variants = next;
                }
            }
        }
    }
    let mut out = Vec::new();
    for v in variants {
        // unmetered: capped at MAX_TEMPLATE_VARIANTS (4)
        if !v.approx {
            out.push(GuardedValue {
                value: EvalValue::Text(Cow::Owned(v.text)),
                site: v.site,
                guards: v.guards,
            });
        } else if !v.text.trim().is_empty() {
            out.push(GuardedValue {
                value: EvalValue::ApproxText(v.text),
                site: v.site,
                guards: v.guards,
            });
        } else {
            out.push(GuardedValue { value: EvalValue::Unknown, site: v.site, guards: v.guards });
        }
    }
    (out, truncated)
}

/// Appends up to `MAX_TEXT_BYTES` bytes into `dst`, returning `true` iff the
/// entire `src` slice was appended without truncation or meter exhaustion.
fn push_bounded_str(dst: &mut String, src: &str, meter: &Meter) -> bool {
    if src.is_empty() {
        return true;
    }
    let remaining = MAX_TEXT_BYTES.saturating_sub(dst.len());
    if remaining == 0 {
        return false;
    }
    let (slice, full) = if src.len() <= remaining {
        (src, true)
    } else {
        let mut end = remaining;
        while end > 0 && !src.is_char_boundary(end) {
            // unmetered: at most 3 UTF-8 continuation bytes
            end = end.saturating_sub(1);
        }
        (src.get(..end).unwrap_or(""), false)
    };
    if !meter.charge(slice.len()) {
        return false;
    }
    dst.push_str(slice);
    full
}

#[allow(clippy::too_many_arguments)]
fn eval_binary_values<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    operator: Operator,
    left: &'a Expr,
    right: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> (Vec<GuardedValue<'a>>, bool) {
    if operator == Operator::Otherwise {
        let (left_vals, mut truncated) =
            eval_expr_values(ctx, left, env, site, enclosing, depth.saturating_add(1));
        if left_vals.is_empty() {
            let (right_vals, right_trunc) =
                eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1));
            if right_vals.is_empty() {
                return (Vec::new(), truncated || right_trunc);
            }
            let mut out = right_vals;
            truncated |= right_trunc;
            push_capped(
                &mut out,
                &mut truncated,
                GuardedValue { value: EvalValue::Unknown, site, guards: GuardSet::default() },
            );
            return (out, truncated);
        }
        let mut out = Vec::new();
        let mut right_cache: Option<(Vec<GuardedValue<'a>>, bool)> = None;
        for lv in left_vals {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            match lv.value {
                EvalValue::None => {
                    let (r_vals, r_trunc) = right_cache.get_or_insert_with(|| {
                        eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1))
                    });
                    truncated |= *r_trunc;
                    if r_vals.is_empty() {
                        push_capped(
                            &mut out,
                            &mut truncated,
                            GuardedValue { value: EvalValue::Unknown, site, guards: lv.guards },
                        );
                    } else {
                        for rv in r_vals.iter() {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if let Some(guards) = lv.guards.merge(&rv.guards) {
                                push_capped(
                                    &mut out,
                                    &mut truncated,
                                    GuardedValue { value: rv.value.clone(), site: rv.site, guards },
                                );
                            }
                        }
                    }
                }
                EvalValue::Unknown => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Unknown,
                            site: lv.site,
                            guards: lv.guards.clone(),
                        },
                    );
                    let (r_vals, r_trunc) = right_cache.get_or_insert_with(|| {
                        eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1))
                    });
                    truncated |= *r_trunc;
                    for rv in r_vals.iter() {
                        // unmetered: capped at MAX_EXPR_VARIANTS (8)
                        if let Some(guards) = lv.guards.merge(&rv.guards) {
                            push_capped(
                                &mut out,
                                &mut truncated,
                                GuardedValue { value: rv.value.clone(), site: rv.site, guards },
                            );
                        }
                    }
                }
                EvalValue::SomeUnknown => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Unknown,
                            site: lv.site,
                            guards: lv.guards,
                        },
                    );
                }
                _ => push_capped(&mut out, &mut truncated, lv),
            }
        }
        return (out, truncated);
    }

    if matches!(operator, Operator::And | Operator::Or) {
        let short_val = operator == Operator::Or;
        let (left_vals, mut truncated) =
            eval_expr_values(ctx, left, env, site, enclosing, depth.saturating_add(1));
        if left_vals.is_empty() {
            let (right_vals, right_trunc) =
                eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1));
            if !right_trunc
                && let [only] = right_vals.as_slice()
                && only.guards.entries.is_empty()
                && matches!(only.value, EvalValue::Bool(b) if b == short_val)
            {
                return (right_vals, false);
            }
            return (Vec::new(), truncated || right_trunc);
        }
        let mut out = Vec::new();
        let mut right_cache: Option<(Vec<GuardedValue<'a>>, bool)> = None;
        for lv in &left_vals {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            match lv.value {
                EvalValue::Bool(b) if b == short_val => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Bool(short_val),
                            site,
                            guards: lv.guards.clone(),
                        },
                    );
                }
                EvalValue::Bool(_) => {
                    let (r_vals, r_trunc) = right_cache.get_or_insert_with(|| {
                        eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1))
                    });
                    truncated |= *r_trunc;
                    if r_vals.is_empty() {
                        push_capped(
                            &mut out,
                            &mut truncated,
                            GuardedValue {
                                value: EvalValue::Unknown,
                                site,
                                guards: lv.guards.clone(),
                            },
                        );
                    } else {
                        for rv in r_vals.iter() {
                            // unmetered: capped at MAX_EXPR_VARIANTS (8)
                            if let Some(guards) = lv.guards.merge(&rv.guards) {
                                let value = match rv.value {
                                    EvalValue::Bool(rb) => EvalValue::Bool(rb),
                                    _ => EvalValue::Unknown,
                                };
                                push_capped(
                                    &mut out,
                                    &mut truncated,
                                    GuardedValue { value, site, guards },
                                );
                            }
                        }
                    }
                }
                _ => {
                    push_capped(
                        &mut out,
                        &mut truncated,
                        GuardedValue {
                            value: EvalValue::Unknown,
                            site,
                            guards: lv.guards.clone(),
                        },
                    );
                }
            }
        }
        return (out, truncated);
    }

    let (left_vals, mut truncated) =
        eval_expr_values(ctx, left, env, site, enclosing, depth.saturating_add(1));
    if left_vals.is_empty() {
        return (Vec::new(), truncated);
    }
    let (right_vals, right_trunc) =
        eval_expr_values(ctx, right, env, site, enclosing, depth.saturating_add(1));
    truncated |= right_trunc;
    if right_vals.is_empty() {
        return (Vec::new(), truncated);
    }
    let mut out = Vec::new();
    for lv in &left_vals {
        // unmetered: capped at MAX_EXPR_VARIANTS (8)
        for rv in &right_vals {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            let Some(guards) = lv.guards.merge(&rv.guards) else {
                continue;
            };
            let value = if let (Some(a), Some(b)) = (eval_as_f64(&lv.value), eval_as_f64(&rv.value))
            {
                match operator {
                    Operator::Add => eval_from_f64(a + b),
                    Operator::Subtract => eval_from_f64(a - b),
                    Operator::Multiply => eval_from_f64(a * b),
                    Operator::Divide => eval_from_f64(if b == 0.0 { 0.0 } else { a / b }),
                    Operator::Remainder => eval_from_f64(if b == 0.0 { 0.0 } else { a % b }),
                    Operator::Equal => EvalValue::Bool(a == b),
                    Operator::NotEqual => EvalValue::Bool(a != b),
                    Operator::Less => EvalValue::Bool(a < b),
                    Operator::AtMost => EvalValue::Bool(a <= b),
                    Operator::Greater => EvalValue::Bool(a > b),
                    Operator::AtLeast => EvalValue::Bool(a >= b),
                    _ => EvalValue::Unknown,
                }
            } else {
                match (operator, &lv.value, &rv.value) {
                    (Operator::Equal, EvalValue::None, EvalValue::None) => EvalValue::Bool(true),
                    (Operator::NotEqual, EvalValue::None, EvalValue::None) => {
                        EvalValue::Bool(false)
                    }
                    (Operator::Equal, EvalValue::None, other)
                    | (Operator::Equal, other, EvalValue::None)
                        if !matches!(other, EvalValue::Unknown) =>
                    {
                        EvalValue::Bool(false)
                    }
                    (Operator::NotEqual, EvalValue::None, other)
                    | (Operator::NotEqual, other, EvalValue::None)
                        if !matches!(other, EvalValue::Unknown) =>
                    {
                        EvalValue::Bool(true)
                    }
                    (Operator::Equal, EvalValue::Text(a), EvalValue::Text(b)) => {
                        if !ctx.meter.charge(a.len().min(b.len()).saturating_add(1)) {
                            return (out, true);
                        }
                        EvalValue::Bool(a.as_ref() == b.as_ref())
                    }
                    (Operator::NotEqual, EvalValue::Text(a), EvalValue::Text(b)) => {
                        if !ctx.meter.charge(a.len().min(b.len()).saturating_add(1)) {
                            return (out, true);
                        }
                        EvalValue::Bool(a.as_ref() != b.as_ref())
                    }
                    (Operator::Equal, EvalValue::Bool(a), EvalValue::Bool(b)) => {
                        EvalValue::Bool(a == b)
                    }
                    (Operator::NotEqual, EvalValue::Bool(a), EvalValue::Bool(b)) => {
                        EvalValue::Bool(a != b)
                    }
                    _ => EvalValue::Unknown,
                }
            };
            push_capped(&mut out, &mut truncated, GuardedValue { value, site, guards });
        }
    }
    (out, truncated)
}

enum ConditionPlan<'a> {
    Always(bool),
    Atom(GuardAtom<'a>, bool),
    /// Resolved disjoint guard sets under which the condition evaluates to
    /// `true` (`then_guards`) vs `false` (`else_guards`).
    Guarded {
        then_guards: Vec<GuardSet<'a>>,
        else_guards: Vec<GuardSet<'a>>,
    },
    Unknown,
}

fn eval_condition_plan<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    condition: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    site: TextSite,
    enclosing: &GuardSet<'a>,
    depth: usize,
) -> ConditionPlan<'a> {
    if depth > MAX_EXPR_DEPTH || !ctx.meter.charge(1) {
        return ConditionPlan::Unknown;
    }
    let (vals, truncated) =
        eval_expr_values(ctx, condition, env, site, enclosing, depth.saturating_add(1));
    if !truncated && !vals.is_empty() {
        let mut then_guards: Vec<GuardSet<'a>> = Vec::new();
        let mut else_guards: Vec<GuardSet<'a>> = Vec::new();
        let mut all_bool = true;
        for v in &vals {
            // unmetered: capped at MAX_EXPR_VARIANTS (8)
            if enclosing.merge(&v.guards).is_none() {
                continue;
            }
            match v.value {
                EvalValue::Bool(true) => {
                    if !then_guards.contains(&v.guards) {
                        // unmetered: capped at MAX_EXPR_VARIANTS (8)
                        then_guards.push(v.guards.clone());
                    }
                }
                EvalValue::Bool(false) => {
                    if !else_guards.contains(&v.guards) {
                        // unmetered: capped at MAX_EXPR_VARIANTS (8)
                        else_guards.push(v.guards.clone());
                    }
                }
                _ => {
                    all_bool = false;
                    break;
                }
            }
        }
        if all_bool && (!then_guards.is_empty() || !else_guards.is_empty()) {
            if else_guards.is_empty() {
                return ConditionPlan::Always(true);
            }
            if then_guards.is_empty() {
                return ConditionPlan::Always(false);
            }
            let disjoint = then_guards.iter().all(|tg| {
                // unmetered: capped at MAX_EXPR_VARIANTS (8)
                else_guards.iter().all(|eg| {
                    // unmetered: capped at MAX_EXPR_VARIANTS (8)
                    tg.merge(eg).is_none()
                })
            });
            if disjoint {
                if let ([tg], [eg]) = (then_guards.as_slice(), else_guards.as_slice())
                    && tg.entries.len() == 1
                    && eg.entries.len() == 1
                    && let (Some((&t_atom, &t_val)), Some((&e_atom, &e_val))) =
                        (tg.entries.iter().next(), eg.entries.iter().next())
                    && t_atom == e_atom
                    && t_val == !e_val
                {
                    return ConditionPlan::Atom(t_atom, t_val);
                }
                return ConditionPlan::Guarded { then_guards, else_guards };
            }
        }
    }
    extract_guard(ctx, condition, env, depth.saturating_add(1))
}

fn extract_guard<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> ConditionPlan<'a> {
    if depth > MAX_EXPR_DEPTH || !ctx.meter.charge(1) {
        return ConditionPlan::Unknown;
    }
    match &unwrap_trivial(expr).kind {
        ExprKind::Boolean(b) => ConditionPlan::Always(*b),
        ExprKind::Not(inner) => match extract_guard(ctx, inner, env, depth.saturating_add(1)) {
            ConditionPlan::Always(b) => ConditionPlan::Always(!b),
            ConditionPlan::Atom(atom, truth) => ConditionPlan::Atom(atom, !truth),
            ConditionPlan::Guarded { then_guards, else_guards } => {
                ConditionPlan::Guarded { then_guards: else_guards, else_guards: then_guards }
            }
            ConditionPlan::Unknown => ConditionPlan::Unknown,
        },
        ExprKind::Read(Read::Prop(i)) => {
            if let Some(bound) = env.props.get(i) {
                let inner = extract_guard(ctx, bound.expr, &bound.env, depth.saturating_add(1));
                if !matches!(inner, ConditionPlan::Unknown) {
                    return inner;
                }
            }
            if let Some(comp_idx) = env.component_idx {
                ConditionPlan::Atom(
                    GuardAtom::Bool(VarSlot::Prop(env.instance_id, comp_idx, *i)),
                    true,
                )
            } else {
                ConditionPlan::Unknown
            }
        }
        ExprKind::Read(Read::Parameter(i)) => match env.params.get(i) {
            Some(BoundParam::Expr(bound)) => {
                extract_guard(ctx, bound.expr, &bound.env, depth.saturating_add(1))
            }
            Some(BoundParam::Value(EvalValue::Bool(b), _)) => ConditionPlan::Always(*b),
            _ => ConditionPlan::Unknown,
        },
        ExprKind::Read(Read::State(i)) => {
            if let Some(comp_idx) = env.component_idx {
                ConditionPlan::Atom(
                    GuardAtom::Bool(VarSlot::State(env.instance_id, comp_idx, *i)),
                    true,
                )
            } else {
                ConditionPlan::Unknown
            }
        }
        ExprKind::Read(Read::Derive(i)) => {
            if let Some(comp_idx) = env.component_idx {
                if let Some(derive) = ctx
                    .program
                    .components
                    .get(comp_idx)
                    .and_then(|comp| comp.derives.get(*i))
                {
                    let derive_env = component_scope_env(env);
                    let inner =
                        extract_guard(ctx, &derive.value, &derive_env, depth.saturating_add(1));
                    if !matches!(inner, ConditionPlan::Unknown) {
                        return inner;
                    }
                }
                ConditionPlan::Atom(
                    GuardAtom::Bool(VarSlot::Derive(env.instance_id, comp_idx, *i)),
                    true,
                )
            } else {
                ConditionPlan::Unknown
            }
        }
        ExprKind::Given { value, equal } => {
            extract_var_slot(ctx, value, env, depth.saturating_add(1)).map_or_else(
                || component_expr_cond(expr, env),
                |slot| ConditionPlan::Atom(GuardAtom::Eq(slot, GuardValue::None), *equal),
            )
        }
        ExprKind::Binary { operator, left, right }
            if matches!(operator, Operator::Equal | Operator::NotEqual) =>
        {
            let eq = *operator == Operator::Equal;
            if let (Some(l_lit), Some(r_lit)) = (
                extract_guard_literal(ctx, left, env, depth.saturating_add(1)),
                extract_guard_literal(ctx, right, env, depth.saturating_add(1)),
            ) {
                return ConditionPlan::Always(if eq { l_lit == r_lit } else { l_lit != r_lit });
            }
            extract_eq_guard(ctx, left, right, eq, env, depth.saturating_add(1))
                .or_else(|| extract_eq_guard(ctx, right, left, eq, env, depth.saturating_add(1)))
                .unwrap_or_else(|| component_expr_cond(expr, env))
        }
        _ => component_expr_cond(expr, env),
    }
}

fn pure_scope_id(env: &EvalEnv<'_>) -> Option<usize> {
    if env.for_depth == 0 { env.pure_scope } else { None }
}

fn component_scope_env<'a>(env: &Rc<EvalEnv<'a>>) -> Rc<EvalEnv<'a>> {
    if env.params.is_empty()
        && env.for_depth == 0
        && env.matched.is_empty()
        && env.pure_scope == env.comp_pure_scope
    {
        Rc::clone(env)
    } else {
        Rc::new(EvalEnv {
            instance_id: env.instance_id,
            pure_scope: env.comp_pure_scope,
            comp_pure_scope: env.comp_pure_scope,
            component_idx: env.component_idx,
            file: env.file,
            props: env.props.clone(),
            params: BTreeMap::new(),
            for_depth: 0,
            matched: BTreeMap::new(),
            slot: env.slot.clone(),
        })
    }
}

fn component_expr_cond<'a>(expr: &'a Expr, env: &EvalEnv<'a>) -> ConditionPlan<'a> {
    let Some(scope) = pure_scope_id(env) else {
        return ConditionPlan::Unknown;
    };
    let span = unwrap_trivial(expr).span;
    ConditionPlan::Atom(
        GuardAtom::ExprCond(
            scope,
            env.file,
            span.start.line,
            span.start.column,
            span.end.line,
            span.end.column,
        ),
        true,
    )
}

fn extract_match_none_atom<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    value: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Option<GuardAtom<'a>> {
    if let Some(slot) = extract_var_slot(ctx, value, env, depth) {
        return Some(GuardAtom::Eq(slot, GuardValue::None));
    }
    if let Some(scope) = pure_scope_id(env) {
        let span = unwrap_trivial(value).span;
        return Some(GuardAtom::ExprNone(
            scope,
            env.file,
            span.start.line,
            span.start.column,
            span.end.line,
            span.end.column,
        ));
    }
    None
}

fn invert_condition_plan<'a>(plan: ConditionPlan<'a>) -> ConditionPlan<'a> {
    match plan {
        ConditionPlan::Always(b) => ConditionPlan::Always(!b),
        ConditionPlan::Atom(atom, truth) => ConditionPlan::Atom(atom, !truth),
        ConditionPlan::Guarded { then_guards, else_guards } => {
            ConditionPlan::Guarded { then_guards: else_guards, else_guards: then_guards }
        }
        ConditionPlan::Unknown => ConditionPlan::Unknown,
    }
}

fn extract_eq_guard<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    var_expr: &'a Expr,
    lit_expr: &'a Expr,
    eq: bool,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Option<ConditionPlan<'a>> {
    let lit = extract_guard_literal(ctx, lit_expr, env, depth)?;
    if let GuardValue::Bool(b) = lit
        && !matches!(var_expr.ty, Ty::Optional(_))
    {
        let plan = extract_guard(ctx, var_expr, env, depth);
        if !matches!(plan, ConditionPlan::Unknown) {
            return Some(if eq == b { plan } else { invert_condition_plan(plan) });
        }
    }
    let slot = extract_var_slot(ctx, var_expr, env, depth)?;
    match lit {
        GuardValue::Bool(b) if !matches!(var_expr.ty, Ty::Optional(_)) => {
            Some(ConditionPlan::Atom(GuardAtom::Bool(slot), if eq { b } else { !b }))
        }
        other => Some(ConditionPlan::Atom(GuardAtom::Eq(slot, other), eq)),
    }
}

fn extract_var_slot<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Option<VarSlot> {
    if depth > MAX_EXPR_DEPTH || !ctx.meter.charge(1) {
        return None;
    }
    match &unwrap_trivial(expr).kind {
        ExprKind::Read(Read::Prop(i)) => {
            if let Some(bound) = env.props.get(i)
                && let Some(inner) =
                    extract_var_slot(ctx, bound.expr, &bound.env, depth.saturating_add(1))
            {
                return Some(inner);
            }
            env.component_idx.map(|comp_idx| VarSlot::Prop(env.instance_id, comp_idx, *i))
        }
        ExprKind::Read(Read::Parameter(i)) => match env.params.get(i) {
            Some(BoundParam::Expr(bound)) => {
                extract_var_slot(ctx, bound.expr, &bound.env, depth.saturating_add(1))
            }
            _ => None,
        },
        ExprKind::Read(Read::State(i)) => {
            env.component_idx.map(|comp_idx| VarSlot::State(env.instance_id, comp_idx, *i))
        }
        ExprKind::Read(Read::Derive(i)) => {
            let comp_idx = env.component_idx?;
            if let Some(derive) = ctx
                .program
                .components
                .get(comp_idx)
                .and_then(|comp| comp.derives.get(*i))
                && let Some(inner) =
                    extract_var_slot(ctx, &derive.value, env, depth.saturating_add(1))
            {
                return Some(inner);
            }
            Some(VarSlot::Derive(env.instance_id, comp_idx, *i))
        }
        _ => None,
    }
}

fn extract_guard_literal<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    expr: &'a Expr,
    env: &Rc<EvalEnv<'a>>,
    depth: usize,
) -> Option<GuardValue<'a>> {
    if depth > MAX_EXPR_DEPTH || !ctx.meter.charge(1) {
        return None;
    }
    match &unwrap_trivial(expr).kind {
        ExprKind::Boolean(b) => Some(GuardValue::Bool(*b)),
        ExprKind::None => Some(GuardValue::None),
        ExprKind::Number(n) => guard_number(*n),
        ExprKind::Negative(inner) => match &unwrap_trivial(inner).kind {
            ExprKind::Number(n) => guard_number(-*n),
            _ => None,
        },
        ExprKind::Text(s) => {
            if s.len() > MAX_TEXT_BYTES || !ctx.meter.charge(s.len()) {
                return None;
            }
            Some(GuardValue::Text(s.as_str()))
        }
        ExprKind::Read(Read::Value { of, value }) => {
            let member = ctx.program.members(*of).get(*value)?;
            if member.len() > MAX_TEXT_BYTES || !ctx.meter.charge(member.len()) {
                return None;
            }
            Some(GuardValue::Text(member.as_str()))
        }
        _ => {
            let site = TextSite { file: env.file, span: expr.span };
            let empty = GuardSet::default();
            let (vals, truncated) =
                eval_expr_values(ctx, expr, env, site, &empty, depth.saturating_add(1));
            if truncated {
                return None;
            }
            let [only] = vals.as_slice() else {
                return None;
            };
            if !only.guards.entries.is_empty() {
                return None;
            }
            match &only.value {
                EvalValue::Bool(b) => Some(GuardValue::Bool(*b)),
                EvalValue::None => Some(GuardValue::None),
                EvalValue::Int(n) => Some(GuardValue::Int(*n)),
                EvalValue::Float(f) => guard_number(*f),
                EvalValue::Text(Cow::Borrowed(s)) => {
                    if s.len() > MAX_TEXT_BYTES || !ctx.meter.charge(s.len()) {
                        return None;
                    }
                    Some(GuardValue::Text(s))
                }
                _ => None,
            }
        }
    }
}

fn guard_number(n: f64) -> Option<GuardValue<'static>> {
    if !n.is_finite() {
        return None;
    }
    if let Some(i) = exact_int(n) {
        Some(GuardValue::Int(i))
    } else {
        let normalized = if n == 0.0 { 0.0 } else { n };
        Some(GuardValue::FloatBits(normalized.to_bits()))
    }
}

fn eval_as_f64(value: &EvalValue<'_>) -> Option<f64> {
    match value {
        EvalValue::Int(i) => i32::try_from(*i).ok().map(f64::from),
        EvalValue::Float(f) => Some(*f),
        _ => None,
    }
}

fn eval_from_f64(n: f64) -> EvalValue<'static> {
    let saturated = primer_plan::Number::saturate(n).get();
    if let Some(i) = exact_int(saturated) {
        EvalValue::Int(i)
    } else {
        EvalValue::Float(saturated)
    }
}

fn exact_int(n: f64) -> Option<i64> {
    if !n.is_finite() || n.fract() != 0.0 || n < f64::from(i32::MIN) || n > f64::from(i32::MAX) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let truncated = n as i32;
    Some(i64::from(truncated))
}

/// Preserves any already-complete, reachable detection on `left` or `right`
/// that has no compatible partner on the opposite side (which can only occur
/// when the opposite side was truncated by `MAX_STATES`).
fn preserve_orphaned_hits<'a, S: Summary>(
    ctx: &mut WalkCtx<'a, S>,
    enclosing: &GuardSet<'a>,
    left: &[Guarded<'a, S>],
    right: &[Guarded<'a, S>],
) {
    for r in right {
        // unmetered: capped at MAX_STATES (8)
        if enclosing.merge(&r.guards).is_some()
            && !left.iter().any(|l| {
                // unmetered: capped at MAX_STATES (8)
                l.guards.merge(&r.guards).is_some()
            })
            && let Some(hit) = r.summary.finish()
        {
            ctx.standalone_hits.push(hit);
        }
    }
    for l in left {
        // unmetered: capped at MAX_STATES (8)
        if enclosing.merge(&l.guards).is_some()
            && !right.iter().any(|r| {
                // unmetered: capped at MAX_STATES (8)
                l.guards.merge(&r.guards).is_some()
            })
            && let Some(hit) = l.summary.finish()
        {
            ctx.standalone_hits.push(hit);
        }
    }
}

fn combine_sequential<'a, S: Summary>(
    left: &[Guarded<'a, S>],
    right: &[Guarded<'a, S>],
    meter: &Meter,
) -> Vec<Guarded<'a, S>> {
    if right.len() == 1
        && let Some(only) = right.first()
        && only.guards.entries.is_empty()
        && only.summary == S::default()
        && !only.has_text
        && !only.has_unbound_input
    {
        return left.to_vec();
    }
    if left.len() == 1
        && let Some(only) = left.first()
        && only.guards.entries.is_empty()
        && only.summary == S::default()
        && !only.has_text
        && !only.has_unbound_input
    {
        return right.to_vec();
    }
    let mut candidates = Vec::new();
    for l in left {
        // unmetered: capped at MAX_STATES (8)
        for r in right {
            // unmetered: capped at MAX_STATES (8)
            if let Some(guards) = l.guards.merge(&r.guards) {
                let summary = l.summary.combine(&r.summary, meter);
                push_unique(
                    &mut candidates,
                    Guarded {
                        guards,
                        summary,
                        has_text: l.has_text || r.has_text,
                        has_unbound_input: l.has_unbound_input || r.has_unbound_input,
                    },
                );
            }
        }
    }
    normalize_states(candidates)
}

fn push_unique<'a, S: PartialEq>(list: &mut Vec<Guarded<'a, S>>, candidate: Guarded<'a, S>) {
    if !list.iter().any(|existing| existing == &candidate) {
        // unmetered: bounded by MAX_STATES^2 (64)
        list.push(candidate);
    }
}

fn normalize_states<'a, S: Summary>(mut states: Vec<Guarded<'a, S>>) -> Vec<Guarded<'a, S>> {
    // If no branch in this subtree contributed any detector evidence or
    // in-button text-resolution distinction, drop internal branch guards so
    // unrelated multi-way conditions cannot falsely contradict sibling subtrees.
    if states.is_empty()
        || states
            .iter()
            .all(|s| s.summary == S::default() && !s.has_text && !s.has_unbound_input)
    {
        // unmetered: bounded by MAX_STATES^2 (64)
        return vec![Guarded::default()];
    }
    collapse_complementary(&mut states);
    if states.len() > MAX_STATES {
        // unmetered: bounded by MAX_STATES^2 (64)
        states.sort_by_key(|a| {
            std::cmp::Reverse((
                u8::from(a.summary.finish().is_some()),
                a.summary.evidence_score(),
                u8::from(!a.has_text && !a.has_unbound_input),
            ))
        });
        states.truncate(MAX_STATES);
    }
    if states.is_empty() { vec![Guarded::default()] } else { states }
}

/// Collapses pairs `(G ∪ {atom=true}, S, flags)` and `(G ∪ {atom=false}, S, flags)`
/// with identical remaining guards `G`, identical summary `S`, and identical
/// in-button flags into `(G, S, flags)`.
fn collapse_complementary<'a, S: PartialEq>(states: &mut Vec<Guarded<'a, S>>) {
    let mut changed = true;
    let mut passes = 0usize;
    while changed && passes < MAX_GUARDS {
        // unmetered: at most MAX_GUARDS (8) passes over <= MAX_STATES^2 (64) states
        changed = false;
        passes = passes.saturating_add(1);
        let mut i = 0usize;
        while i < states.len() {
            // unmetered: bounded by MAX_STATES^2 (64)
            let mut merged_j: Option<(usize, GuardSet<'a>)> = None;
            let mut j = i.saturating_add(1);
            while j < states.len() {
                // unmetered: bounded by MAX_STATES^2 (64)
                if let (Some(a), Some(b)) = (states.get(i), states.get(j))
                    && a.summary == b.summary
                    && a.has_text == b.has_text
                    && a.has_unbound_input == b.has_unbound_input
                    && let Some(common) = complementary_common_guards(&a.guards, &b.guards)
                {
                    merged_j = Some((j, common));
                    break;
                }
                j = j.saturating_add(1);
            }
            if let Some((j_idx, common)) = merged_j {
                states.remove(j_idx);
                if let Some(slot) = states.get_mut(i) {
                    slot.guards = common;
                }
                let dup = states
                    .iter()
                    .enumerate()
                    .any(|(k, other)| k != i && states.get(i).is_some_and(|cur| cur == other)); // unmetered: bounded by MAX_STATES^2 (64)
                if dup {
                    states.remove(i);
                }
                changed = true;
            } else {
                i = i.saturating_add(1);
            }
        }
    }
}

fn complementary_common_guards<'a>(a: &GuardSet<'a>, b: &GuardSet<'a>) -> Option<GuardSet<'a>> {
    if a.entries.len() != b.entries.len() {
        return None;
    }
    let mut diff_key: Option<GuardAtom<'a>> = None;
    for (&k, v_a) in &a.entries {
        // unmetered: capped at MAX_GUARDS (8)
        let v_b = b.entries.get(&k)?;
        if v_a != v_b {
            if diff_key.is_some() {
                return None;
            }
            diff_key = Some(k);
        }
    }
    let flip = diff_key?;
    let mut common = a.clone();
    common.entries.remove(&flip);
    Some(common)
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
