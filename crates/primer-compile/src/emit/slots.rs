//! Lowering of passed `children` on component uses (`UseDecl::children`) into
//! synthetic wholly-made slot fill components (`UseDecl::slot_fill`).
//!
//! Runs before `Emit::new` when any use in the program passes child elements.
//! When no use passes children, returns `Cow::Borrowed(program)` with zero
//! allocation and zero overhead.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::check::meter::Meter;
use crate::checked::{
    AttributeDecl, Call, Checked, ComponentDecl, ComponentId, Content, ElementDecl, Environed, Expr, ExprKind, FaceDecl, FaceFile, FieldDecl, Fill,
    ForDecl, MatchedExtract, OverrideContent, Part, Press, Read, RouterCall, Scheme, Shown, SlotConst, Step as ActionStep, Ty, UseDecl,
    UseOverride, ViewNode, eval_slot_const, match_slot_case, reachable_folded_arms, slot_const_of_literal,
};
use crate::syntax::{Name, Operator, Pos, Span};
use crate::words;

/// Metadata recorded during slot lowering for test path resolution in
/// [`super::test`]. Kept internal to `emit` so [`Checked`] stays untouched.
#[derive(Default)]
pub(super) struct LoweredInfo {
    /// Checked component ids (in the lowered program) that underwent
    /// enhanced-slot specialization or finalization, where fallback
    /// replacement or `has_slot` folding may prune elements/uses.
    pub(super) specialized: HashSet<ComponentId>,
    /// `(lowered_checked_comp, if_span) -> taken_arm` for every `ViewNode::If`
    /// or constant `ViewNode::Match` eliminated at compile time by `has_slot`
    /// folding (`Some(arm)` = taken arm, `None` = all arms dropped).
    pub(super) folded_ifs: HashMap<(ComponentId, Span), Option<u32>>,
    /// `(lowered_checked_comp, if_span)` for every `ViewNode::If` whose empty
    /// `then` branch was dropped and `else` branch promoted to arm `0` under a
    /// negated condition.
    pub(super) flipped_ifs: HashSet<(ComponentId, Span)>,
    /// `(lowered_checked_comp, element_span) -> literal` for elements whose
    /// text/input content folded to a static string literal via `has_slot`.
    pub(super) folded_text: HashMap<(ComponentId, Span), String>,
    /// `owner_checked_comp -> Vec<(fb_use_span, fb_checked_comp)>` for packed
    /// synthetic fallback components (`$fb_K`) introduced in place of multi-node
    /// or control-flow fallback arms.
    pub(super) fallback_uses: HashMap<ComponentId, Vec<(Span, ComponentId)>>,
    /// Set of synthetic `$fb_K` fallback components created by `pack_branch_node`.
    fallback_components: HashSet<ComponentId>,
}

/// Specialization context propagated into synthetic `$slot_*` / `$for_*` / `$fb_*`
/// components created while lowering a specialized component's view.
#[derive(Clone, Copy)]
struct SpecContext<'a> {
    specialized: bool,
    folded: &'a HashMap<Span, Option<u32>>,
    flipped: &'a HashSet<Span>,
    folded_text: &'a HashMap<Span, String>,
}

fn record_owned_flipped_ifs(
    meter: &Meter,
    comp_id: ComponentId,
    nodes: &[ViewNode],
    flipped: &HashSet<Span>,
    out: &mut HashSet<(ComponentId, Span)>,
) {
    if flipped.is_empty() {
        return;
    }
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => record_owned_flipped_ifs(meter, comp_id, &el.children, flipped, out),
            ViewNode::If { span, then, otherwise, .. } => {
                if flipped.contains(span) {
                    out.insert((comp_id, *span));
                }
                record_owned_flipped_ifs(meter, comp_id, core::slice::from_ref(then.as_ref()), flipped, out);
                if let Some(side) = otherwise {
                    record_owned_flipped_ifs(meter, comp_id, core::slice::from_ref(side.as_ref()), flipped, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    record_owned_flipped_ifs(meter, comp_id, core::slice::from_ref(&case.shows), flipped, out);
                }
            }
            ViewNode::Children { fallback, .. } => record_owned_flipped_ifs(meter, comp_id, fallback, flipped, out),
            ViewNode::Use(_) | ViewNode::For(_) => {}
        }
    }
}

fn record_owned_folded_text(
    meter: &Meter,
    comp_id: ComponentId,
    nodes: &[ViewNode],
    folded_text: &HashMap<Span, String>,
    out: &mut HashMap<(ComponentId, Span), String>,
) {
    if folded_text.is_empty() {
        return;
    }
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => {
                if let Some(text) = folded_text.get(&el.span) {
                    meter.charge(text.len().saturating_add(1));
                    out.insert((comp_id, el.span), text.clone());
                }
                record_owned_folded_text(meter, comp_id, &el.children, folded_text, out);
            }
            ViewNode::If { then, otherwise, .. } => {
                record_owned_folded_text(meter, comp_id, core::slice::from_ref(then.as_ref()), folded_text, out);
                if let Some(side) = otherwise {
                    record_owned_folded_text(meter, comp_id, core::slice::from_ref(side.as_ref()), folded_text, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    record_owned_folded_text(meter, comp_id, core::slice::from_ref(&case.shows), folded_text, out);
                }
            }
            ViewNode::Children { fallback, .. } => record_owned_folded_text(meter, comp_id, fallback, folded_text, out),
            ViewNode::Use(_) | ViewNode::For(_) => {}
        }
    }
}

fn record_spec_info(
    meter: &Meter,
    comp_id: ComponentId,
    view: &[ViewNode],
    ctx: SpecContext<'_>,
    info: &mut LoweredInfo,
) {
    if !ctx.specialized {
        return;
    }
    info.specialized.insert(comp_id);
    for (&span, &arm) in meter.each(ctx.folded.iter()) {
        info.folded_ifs.insert((comp_id, span), arm);
    }
    record_owned_flipped_ifs(meter, comp_id, view, ctx.flipped, &mut info.flipped_ifs);
    record_owned_folded_text(meter, comp_id, view, ctx.folded_text, &mut info.folded_text);
}

/// Lower all non-empty `UseDecl::children` and named slots in `program` into
/// synthetic wholly-made `ComponentDecl`s attached via `UseDecl::slot_fill`
/// (or via a specialized receiver clone when needed).
pub(super) fn lower<'p>(program: &'p Checked, meter: &Meter) -> Cow<'p, Checked> {
    lower_with_info(program, meter).0
}

pub(super) fn lower_with_info<'p>(program: &'p Checked, meter: &Meter) -> (Cow<'p, Checked>, LoweredInfo) {
    if !needs_lowering(program, meter) {
        return (Cow::Borrowed(program), LoweredInfo::default());
    }
    let mut out = program.clone();
    let mut info = LoweredInfo::default();
    let original_count = program.components.len();
    let mut extra: Vec<ComponentDecl> = Vec::new();
    let empty_folded: HashMap<Span, Option<u32>> = HashMap::new();
    let empty_flipped: HashSet<Span> = HashSet::new();
    let empty_folded_text: HashMap<Span, String> = HashMap::new();
    let plain_ctx = SpecContext {
        specialized: false,
        folded: &empty_folded,
        flipped: &empty_flipped,
        folded_text: &empty_folded_text,
    };
    for comp_idx in meter.each(0..original_count) {
        if receiver_uses_enhanced_slots(program, meter, comp_idx) {
            continue;
        }
        let Some(caller) = program.components.get(comp_idx) else { continue };
        let Some(view) = out.components.get_mut(comp_idx).map(|c| core::mem::take(&mut c.view)) else {
            continue;
        };
        let mut view = view;
        lower_nodes(
            program,
            meter,
            caller,
            original_count,
            &mut extra,
            &mut out.matched,
            &mut out.matched_extract,
            &mut info,
            plain_ctx,
            &mut view,
            0,
            0,
        );
        let mut carrier_uses = Vec::new();
        if caller.transferable.is_some()
            && caller.slot.is_some()
            && receiver_needs_specialization(program, meter, comp_idx)
        {
            wrap_transferable_children(
                meter,
                caller.file,
                caller.span,
                caller.name.span,
                &caller.name.text,
                original_count,
                &mut extra,
                &mut view,
                &mut carrier_uses,
            );
        }
        if let Some(comp) = out.components.get_mut(comp_idx) {
            comp.view = view;
            if !carrier_uses.is_empty() {
                comp.slot_uses.extend(meter.each(carrier_uses));
            }
        }
    }
    // Finalize any unspecialized original enhanced components (e.g. unplaced
    // editor artboards): materialize fallback nodes and lower inner uses.
    for comp_idx in meter.each(0..original_count) {
        if meter.out() {
            break;
        }
        if !receiver_uses_enhanced_slots(program, meter, comp_idx) {
            continue;
        }
        let Some(comp) = out.components.get_mut(comp_idx) else {
            continue;
        };
        let empty_filled: BTreeSet<Option<String>> = BTreeSet::new();
        let (folded_text_map, folded_cond_spans) = if comp.uses_has_slot {
            fold_has_slot_in_component(
                comp,
                &empty_filled,
                &mut out.matched,
                &mut out.matched_extract,
                meter,
            )
        } else {
            (HashMap::new(), HashSet::new())
        };
        let mut view = core::mem::take(&mut comp.view);
        comp.slots = Vec::new();
        let empty_slots: BTreeMap<Option<String>, SlotSpec> = BTreeMap::new();
        let mut direct_uses = Vec::new();
        let mut fwd_spans = Vec::new();
        let mut folded = Vec::new();
        let mut flipped = Vec::new();
        specialize_slots_in_nodes(
            program,
            meter,
            comp,
            &empty_slots,
            original_count,
            &mut extra,
            &mut out.matched,
            &mut out.matched_extract,
            &mut info,
            &folded_text_map,
            &folded_cond_spans,
            &mut view,
            false,
            0,
            0,
            &mut direct_uses,
            &mut fwd_spans,
            &mut folded,
            &mut flipped,
        );
        let folded_map: HashMap<Span, Option<u32>> = meter.each(folded).collect();
        let flipped_set: HashSet<Span> = meter.each(flipped).collect();
        let spec_ctx = SpecContext {
            specialized: true,
            folded: &folded_map,
            flipped: &flipped_set,
            folded_text: &folded_text_map,
        };
        lower_nodes(
            program,
            meter,
            comp,
            original_count,
            &mut extra,
            &mut out.matched,
            &mut out.matched_extract,
            &mut info,
            spec_ctx,
            &mut view,
            0,
            0,
        );
        comp.view = view;
        let cid = ComponentId(comp_idx);
        record_spec_info(meter, cid, &comp.view, spec_ctx, &mut info);
    }
    out.components.append(&mut extra);
    if !info.fallback_components.is_empty() {
        for comp_idx in meter.each(0..out.components.len()) {
            if let Some(comp) = out.components.get(comp_idx) {
                let mut found = Vec::new();
                collect_fallback_uses_in_nodes(meter, &info.fallback_components, &comp.view, &mut found);
                if !found.is_empty() {
                    info.fallback_uses.insert(ComponentId(comp_idx), found);
                }
            }
        }
    }
    (Cow::Owned(out), info)
}

fn component_uses_enhanced_slots(comp: &ComponentDecl) -> bool {
    comp.uses_has_slot || comp.slots.iter().any(|s| s.name.is_some() || s.has_fallback)
}

fn receiver_uses_enhanced_slots(program: &Checked, meter: &Meter, comp_idx: usize) -> bool {
    let mut visited = Vec::new();
    receiver_uses_enhanced_slots_rec(program, meter, comp_idx, &mut visited)
}

fn receiver_uses_enhanced_slots_rec(
    program: &Checked,
    meter: &Meter,
    comp_idx: usize,
    visited: &mut Vec<usize>,
) -> bool {
    meter.charge(visited.len().saturating_add(1));
    if visited.contains(&comp_idx) || visited.len() > program.max_view_depth() as usize {
        return false;
    }
    let Some(comp) = program.components.get(comp_idx) else {
        return false;
    };
    if component_uses_enhanced_slots(comp) {
        return true;
    }
    visited.push(comp_idx);
    let forwarded = nodes_forward_to_enhanced(program, meter, &comp.view, visited);
    visited.pop();
    forwarded
}

fn nodes_forward_to_enhanced(
    program: &Checked,
    meter: &Meter,
    nodes: &[ViewNode],
    visited: &mut Vec<usize>,
) -> bool {
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                if meter.each(&used.named_slots).any(|sf| nodes_have_children_placeholder(meter, &sf.nodes))
                    || (nodes_have_children_placeholder(meter, &used.children)
                        && receiver_uses_enhanced_slots_rec(program, meter, used.component.0, visited))
                {
                    return true;
                }
                stack.extend(meter.each(&used.children));
                for sf in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&sf.nodes));
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    stack.extend(meter.each(&row.body));
                } else {
                    if meter.each(&row.row.named_slots).any(|sf| nodes_have_children_placeholder(meter, &sf.nodes))
                        || (nodes_have_children_placeholder(meter, &row.row.children)
                            && receiver_uses_enhanced_slots_rec(program, meter, row.row.component.0, visited))
                    {
                        return true;
                    }
                    stack.extend(meter.each(&row.row.children));
                    for sf in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&sf.nodes));
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::Children { fallback, .. } => stack.extend(meter.each(fallback)),
        }
    }
    false
}

fn needs_lowering(program: &Checked, meter: &Meter) -> bool {
    for comp in meter.each(&program.components) {
        if component_uses_enhanced_slots(comp) || nodes_need_lowering(&comp.view, meter) {
            return true;
        }
    }
    false
}

fn nodes_need_lowering(nodes: &[ViewNode], meter: &Meter) -> bool {
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                if !used.children.is_empty() || !used.named_slots.is_empty() || !used.overrides.is_empty() {
                    return true;
                }
            }
            ViewNode::For(row) => {
                if row.inline || !row.row.children.is_empty() || !row.row.named_slots.is_empty() || !row.row.overrides.is_empty() {
                    return true;
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::Children { slot, fallback, .. } => {
                if slot.is_some() || !fallback.is_empty() {
                    return true;
                }
            }
        }
    }
    false
}

fn collect_fallback_uses_in_nodes(
    meter: &Meter,
    fb_components: &HashSet<ComponentId>,
    nodes: &[ViewNode],
    out: &mut Vec<(Span, ComponentId)>,
) {
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => collect_fallback_uses_in_nodes(meter, fb_components, &el.children, out),
            ViewNode::Use(used) => {
                if fb_components.contains(&used.component) {
                    out.push((used.span, used.component));
                }
                collect_fallback_uses_in_nodes(meter, fb_components, &used.children, out);
                for sf in meter.each(&used.named_slots) {
                    collect_fallback_uses_in_nodes(meter, fb_components, &sf.nodes, out);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                collect_fallback_uses_in_nodes(meter, fb_components, core::slice::from_ref(then.as_ref()), out);
                if let Some(side) = otherwise {
                    collect_fallback_uses_in_nodes(meter, fb_components, core::slice::from_ref(side.as_ref()), out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    collect_fallback_uses_in_nodes(meter, fb_components, core::slice::from_ref(&case.shows), out);
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    collect_fallback_uses_in_nodes(meter, fb_components, &row.body, out);
                } else {
                    if fb_components.contains(&row.row.component) {
                        out.push((row.row.span, row.row.component));
                    }
                    collect_fallback_uses_in_nodes(meter, fb_components, &row.row.children, out);
                    for sf in meter.each(&row.row.named_slots) {
                        collect_fallback_uses_in_nodes(meter, fb_components, &sf.nodes, out);
                    }
                }
            }
            ViewNode::Children { fallback, .. } => collect_fallback_uses_in_nodes(meter, fb_components, fallback, out),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_nodes(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    spec_ctx: SpecContext<'_>,
    nodes: &mut [ViewNode],
    in_for: u32,
    spec_depth: usize,
) {
    if meter.out() {
        return;
    }
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => {
                lower_nodes(program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx, &mut el.children, in_for, spec_depth);
            }
            ViewNode::Use(used) => {
                lower_use(program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx, used, in_for, spec_depth);
            }
            ViewNode::For(row) => {
                lower_for(
                    program,
                    meter,
                    caller,
                    base_components,
                    extra,
                    matched_exprs,
                    matched_extract,
                    info,
                    spec_ctx,
                    row,
                    in_for,
                    spec_depth,
                );
            }
            ViewNode::If { then, otherwise, .. } => {
                lower_nodes(
                    program,
                    meter,
                    caller,
                    base_components,
                    extra,
                    matched_exprs,
                    matched_extract,
                    info,
                    spec_ctx,
                    core::slice::from_mut(then.as_mut()),
                    in_for,
                    spec_depth,
                );
                if let Some(otherwise) = otherwise {
                    lower_nodes(
                        program,
                        meter,
                        caller,
                        base_components,
                        extra,
                        matched_exprs,
                        matched_extract,
                        info,
                        spec_ctx,
                        core::slice::from_mut(otherwise.as_mut()),
                        in_for,
                        spec_depth,
                    );
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    lower_nodes(
                        program,
                        meter,
                        caller,
                        base_components,
                        extra,
                        matched_exprs,
                        matched_extract,
                        info,
                        spec_ctx,
                        core::slice::from_mut(case.shows.as_mut()),
                        in_for,
                        spec_depth,
                    );
                }
            }
            ViewNode::Children { fallback, .. } => {
                lower_nodes(program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx, fallback, in_for, spec_depth);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_for(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    spec_ctx: SpecContext<'_>,
    rows: &mut ForDecl,
    in_for: u32,
    spec_depth: usize,
) {
    if !rows.inline {
        lower_use(
            program,
            meter,
            caller,
            base_components,
            extra,
            matched_exprs,
            matched_extract,
            info,
            spec_ctx,
            &mut rows.row,
            in_for.saturating_add(1),
            spec_depth,
        );
        return;
    }
    let mut body = core::mem::take(&mut rows.body);
    let mut cap = Capture {
        meter,
        caller,
        prop_base: 0,
        props: Vec::new(),
        fills: Vec::new(),
        values: BTreeMap::new(),
        actions: BTreeMap::new(),
        bound_matched: HashSet::new(),
        capture_params_below: (in_for as usize).saturating_add(1).saturating_mul(2),
        has_children: false,
    };
    cap.rewrite_nodes(&mut body, matched_exprs);

    let synth_name = format!("{}$for_{}", caller.name.text, extra.len());
    meter.charge(synth_name.len().saturating_add(1));
    let mut synth = ComponentDecl {
        file: caller.file,
        span: rows.span,
        name: Name {
            span: rows.span,
            text: synth_name.clone(),
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: cap.has_children.then_some(rows.span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: None,
        slot_uses: Vec::new(),
        props: cap.props,
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: Vec::new(),
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    };
    lower_nodes(
        program,
        meter,
        &synth,
        base_components,
        extra,
        matched_exprs,
        matched_extract,
        info,
        spec_ctx,
        &mut body,
        0,
        spec_depth,
    );
    let mut forwarded_uses = Vec::new();
    collect_slot_target_uses(meter, base_components, extra, &body, &mut forwarded_uses);
    let synth_index = base_components.saturating_add(extra.len());
    let final_name = format!("{}$for_{}", caller.name.text, extra.len());
    meter.charge(final_name.len().saturating_add(1));
    synth.name.text = final_name.clone();
    synth.slot_uses = forwarded_uses;
    synth.view = body;
    let synth_cid = ComponentId(synth_index);
    record_spec_info(meter, synth_cid, &synth.view, spec_ctx, info);
    extra.push(synth);

    rows.row = UseDecl {
        span: rows.span,
        name: Name {
            span: rows.span,
            text: final_name,
        },
        component: synth_cid,
        id: None,
        shared_element: None,
        fills: cap.fills,
        attributes: Vec::new(),
        scheme: None,
        server: false,
        children: if cap.has_children {
            vec![ViewNode::Children { span: rows.span, slot: None, fallback: Vec::new() }]
        } else {
            Vec::new()
        },
        named_slots: Vec::new(),
        overrides: Vec::new(),
        slot_fill: None,
        slot_target: None,
        named_slot_targets: Vec::new(),
        placement_carrier: false,
    };
    rows.inline = false;
    if cap.has_children {
        lower_use(
            program,
            meter,
            caller,
            base_components,
            extra,
            matched_exprs,
            matched_extract,
            info,
            spec_ctx,
            &mut rows.row,
            in_for.saturating_add(1),
            spec_depth,
        );
    }
}

struct BuiltSlotFill {
    id: ComponentId,
    name: String,
    props: Vec<FieldDecl>,
    fills: Vec<Fill>,
    has_children: bool,
}

/// Shared synthetic `$slot_*` component builder used by both `lower_use`
/// (bare default slot) and `lower_enhanced_use` (named slots / fallbacks).
#[allow(clippy::too_many_arguments)]
fn build_slot_fill_component(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    spec_ctx: SpecContext<'_>,
    slot_span: Span,
    name_span: Span,
    mut body: Vec<ViewNode>,
    slot_fill_owner: Option<ComponentId>,
    clone_props: bool,
    in_for: u32,
    spec_depth: usize,
) -> BuiltSlotFill {
    let mut cap = Capture {
        meter,
        caller,
        prop_base: 0,
        props: Vec::new(),
        fills: Vec::new(),
        values: BTreeMap::new(),
        actions: BTreeMap::new(),
        bound_matched: HashSet::new(),
        capture_params_below: (in_for as usize).saturating_mul(2),
        has_children: false,
    };
    cap.rewrite_nodes(&mut body, matched_exprs);

    let provisional_name = format!("{}$slot_{}", caller.name.text, extra.len());
    meter.charge(provisional_name.len().saturating_add(1));
    let spec_props = if clone_props {
        meter.charge(cap.props.len());
        cap.props.clone()
    } else {
        Vec::new()
    };
    let mut synth = ComponentDecl {
        file: caller.file,
        span: slot_span,
        name: Name {
            span: name_span,
            text: provisional_name,
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: cap.has_children.then_some(slot_span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: Some(slot_fill_owner),
        slot_uses: Vec::new(),
        props: cap.props,
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: Vec::new(),
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    };
    lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, matched_extract, info, spec_ctx, &mut body, 0, spec_depth);
    let mut forwarded_uses = Vec::new();
    collect_slot_target_uses(meter, base_components, extra, &body, &mut forwarded_uses);

    let bare_forwarder = body.len() == 1 && matches!(body.first(), Some(ViewNode::Children { .. }));
    let (has_local_color, uniform_scheme, needs_carrier) = if cap.has_children && !bare_forwarder {
        slot_children_local_context(program, meter, &body)
    } else {
        (false, None, false)
    };
    let synth_index = base_components.saturating_add(extra.len());
    let synth_name = if bare_forwarder {
        format!("{}$slot_fwd_{}", caller.name.text, extra.len())
    } else if has_local_color || needs_carrier {
        format!("{}$slot_scoped_{}", caller.name.text, extra.len())
    } else if let Some(scheme) = uniform_scheme {
        match scheme {
            Scheme::Dark => format!("{}$slot_scheme_dark_{}", caller.name.text, extra.len()),
            Scheme::Light => format!("{}$slot_scheme_light_{}", caller.name.text, extra.len()),
        }
    } else {
        format!("{}$slot_{}", caller.name.text, extra.len())
    };
    meter.charge(synth_name.len().saturating_add(1));
    synth.name.text = synth_name.clone();
    synth.slot_uses = forwarded_uses;
    synth.view = body;
    let synth_cid = ComponentId(synth_index);
    record_spec_info(meter, synth_cid, &synth.view, spec_ctx, info);
    let local_synth_idx = extra.len();
    extra.push(synth);
    if needs_carrier
        && let Some(mut synth_view) = extra.get_mut(local_synth_idx).map(|c| core::mem::take(&mut c.view))
    {
        let mut carrier_uses = Vec::new();
        if nodes_have_children_placeholder(meter, &synth_view) {
            wrap_transferable_children(
                meter,
                caller.file,
                slot_span,
                name_span,
                &synth_name,
                base_components,
                extra,
                &mut synth_view,
                &mut carrier_uses,
            );
        }
        if let Some(comp) = extra.get_mut(local_synth_idx) {
            comp.slot_uses.extend(meter.each(carrier_uses));
            comp.view = synth_view;
        }
    }

    BuiltSlotFill {
        id: synth_cid,
        name: synth_name,
        props: spec_props,
        fills: cap.fills,
        has_children: cap.has_children,
    }
}

fn push_passthrough_forward_fill(
    meter: &Meter,
    caller: &ComponentDecl,
    used: &UseDecl,
    spec_id: ComponentId,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
) -> ComponentId {
    let fwd_index = base_components.saturating_add(extra.len());
    let fwd_name = format!("{}$slot_fwd_{}", caller.name.text, extra.len());
    meter.charge(fwd_name.len().saturating_add(1));
    extra.push(ComponentDecl {
        file: caller.file,
        span: used.span,
        name: Name {
            span: used.name.span,
            text: fwd_name,
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: Some(used.span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: Some(Some(spec_id)),
        slot_uses: Vec::new(),
        props: Vec::new(),
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: vec![ViewNode::Children { span: used.span, slot: None, fallback: Vec::new() }],
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    });
    ComponentId(fwd_index)
}

#[allow(clippy::too_many_arguments)]
fn lower_use(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    spec_ctx: SpecContext<'_>,
    used: &mut UseDecl,
    in_for: u32,
    spec_depth: usize,
) {
    if meter.out() {
        return;
    }
    let enhanced = !used.named_slots.is_empty()
        || !used.overrides.is_empty()
        || receiver_uses_enhanced_slots(program, meter, used.component.0);
    if used.children.is_empty() && used.named_slots.is_empty() && used.overrides.is_empty() && !enhanced {
        return;
    }
    if enhanced {
        lower_enhanced_use(program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx, used, in_for, spec_depth);
        return;
    }
    let children = core::mem::take(&mut used.children);
    // Never specialize a `transferable` receiver: both ends of a `move` must
    // share the same `ComponentId` so `moves::carry` preserves live state.
    let receiver_opt = program.components.get(used.component.0);
    let wants_specialize = receiver_opt.is_some_and(|r| r.transferable.is_none())
        && spec_depth < program.max_view_depth() as usize
        && receiver_needs_specialization(program, meter, used.component.0);
    let specialize = wants_specialize
        && receiver_opt.is_some_and(|receiver| charge_component_clone(meter, receiver));

    let built = build_slot_fill_component(
        program,
        meter,
        caller,
        base_components,
        extra,
        matched_exprs,
        matched_extract,
        info,
        spec_ctx,
        used.span,
        used.name.span,
        children,
        if specialize { None } else { Some(used.component) },
        specialize,
        in_for,
        spec_depth,
    );

    if !specialize {
        used.slot_fill = Some((built.id, built.fills));
        return;
    }
    let Some(receiver) = receiver_opt else {
        used.slot_fill = Some((built.id, built.fills));
        return;
    };
    let mut spec_comp = receiver.clone();
    spec_comp.slot = built.has_children.then_some(used.span);
    spec_comp.slot_fill = None;
    spec_comp.slot_uses = Vec::new();
    spec_comp.tests = Vec::new();
    let forward_fills = append_forwarded_slot_props(meter, &mut spec_comp, built.props);
    used.fills.extend(meter.each(built.fills));

    let mut direct_slot_uses: Vec<(Span, ComponentId)> = Vec::new();
    let mut forward_use_spans: Vec<Span> = Vec::new();
    replace_children_with_use(
        meter,
        &mut spec_comp.view,
        built.id,
        &built.name,
        &forward_fills,
        built.has_children,
        false,
        &mut direct_slot_uses,
        &mut forward_use_spans,
    );

    let mut spec_view = core::mem::take(&mut spec_comp.view);
    let empty_folded: HashMap<Span, Option<u32>> = HashMap::new();
    let empty_flipped: HashSet<Span> = HashSet::new();
    let empty_folded_text: HashMap<Span, String> = HashMap::new();
    let receiver_ctx = SpecContext {
        specialized: false,
        folded: &empty_folded,
        flipped: &empty_flipped,
        folded_text: &empty_folded_text,
    };
    lower_nodes(
        program,
        meter,
        &spec_comp,
        base_components,
        extra,
        matched_exprs,
        matched_extract,
        info,
        receiver_ctx,
        &mut spec_view,
        0,
        spec_depth.saturating_add(1),
    );
    spec_comp.view = spec_view;
    spec_comp.slot_uses = direct_slot_uses;
    if !forward_use_spans.is_empty() {
        collect_forwarded_slot_uses(meter, &spec_comp.view, &forward_use_spans, &mut spec_comp.slot_uses);
    }

    let spec_index = base_components.saturating_add(extra.len());
    let spec_name = format!("{}$spec_{}", receiver.name.text, extra.len());
    meter.charge(spec_name.len().saturating_add(1));
    spec_comp.name.text = spec_name;
    extra.push(spec_comp);

    used.component = ComponentId(spec_index);
    used.slot_target = Some(built.id);
    if built.has_children {
        let fwd_id = push_passthrough_forward_fill(meter, caller, used, ComponentId(spec_index), base_components, extra);
        used.slot_fill = Some((fwd_id, Vec::new()));
    } else {
        used.slot_fill = None;
    }
}

fn append_forwarded_slot_props(
    meter: &Meter,
    spec_comp: &mut ComponentDecl,
    spec_props: Vec<FieldDecl>,
) -> Vec<Fill> {
    let extra_prop_base = spec_comp.props.len();
    let mut forward_fills = Vec::new();
    for (offset, prop) in meter.each(spec_props.iter().enumerate()) {
        let prop_idx = extra_prop_base.saturating_add(offset);
        if matches!(prop.ty, Ty::Action(_)) {
            forward_fills.push(Fill::Prop {
                span: prop.span,
                prop: prop_idx,
                leading: Vec::new(),
            });
        } else {
            forward_fills.push(Fill::Value(Expr {
                span: prop.span,
                ty: prop.ty.clone(),
                kind: ExprKind::Read(Read::Prop(prop_idx)),
            }));
        }
    }
    spec_comp.props.extend(meter.each(spec_props));
    forward_fills
}

struct SlotSpec {
    fill_id: ComponentId,
    fill_name: String,
    forward_fills: Vec<Fill>,
    has_children: bool,
}

#[allow(clippy::too_many_arguments)]
fn lower_enhanced_use(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    spec_ctx: SpecContext<'_>,
    used: &mut UseDecl,
    in_for: u32,
    spec_depth: usize,
) {
    let Some(receiver) = program.components.get(used.component.0) else {
        used.children.clear();
        used.named_slots.clear();
        used.overrides.clear();
        return;
    };
    if spec_depth >= program.max_view_depth() as usize || !charge_component_clone(meter, receiver) {
        used.children.clear();
        used.named_slots.clear();
        used.overrides.clear();
        return;
    }
    let mut spec_comp = receiver.clone();
    spec_comp.transferable = None;
    spec_comp.slot_fill = None;
    spec_comp.slot_uses = Vec::new();
    spec_comp.tests = Vec::new();

    let mut slot_specs: BTreeMap<Option<String>, SlotSpec> = BTreeMap::new();
    let mut any_has_children = false;

    let default_children = core::mem::take(&mut used.children);
    if !default_children.is_empty() {
        let built = build_slot_fill_component(
            program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx,
            used.span, used.name.span, default_children, None, true, in_for, spec_depth,
        );
        let forward_fills = append_forwarded_slot_props(meter, &mut spec_comp, built.props);
        used.fills.extend(meter.each(built.fills));
        used.slot_target = Some(built.id);
        any_has_children |= built.has_children;
        slot_specs.insert(None, SlotSpec {
            fill_id: built.id,
            fill_name: built.name,
            forward_fills,
            has_children: built.has_children,
        });
    }
    let named_slots = core::mem::take(&mut used.named_slots);
    for named in meter.each(named_slots) {
        if named.nodes.is_empty() {
            continue;
        }
        let slot_name = named.name.text.clone();
        let built = build_slot_fill_component(
            program, meter, caller, base_components, extra, matched_exprs, matched_extract, info, spec_ctx,
            named.span, used.name.span, named.nodes, None, true, in_for, spec_depth,
        );
        let forward_fills = append_forwarded_slot_props(meter, &mut spec_comp, built.props);
        used.fills.extend(meter.each(built.fills));
        used.named_slot_targets.push((slot_name.clone(), built.id));
        any_has_children |= built.has_children;
        slot_specs.insert(Some(slot_name), SlotSpec {
            fill_id: built.id,
            fill_name: built.name,
            forward_fills,
            has_children: built.has_children,
        });
    }

    let filled_keys: BTreeSet<Option<String>> = meter.each(slot_specs.keys()).cloned().collect();
    let (mut folded_text_map, folded_cond_spans) = if spec_comp.uses_has_slot {
        fold_has_slot_in_component(
            &mut spec_comp,
            &filled_keys,
            matched_exprs,
            matched_extract,
            meter,
        )
    } else {
        (HashMap::new(), HashSet::new())
    };

    let mut overrides = core::mem::take(&mut used.overrides);
    if !overrides.is_empty() {
        let mut cap = Capture {
            meter,
            caller,
            prop_base: spec_comp.props.len(),
            props: Vec::new(),
            fills: Vec::new(),
            values: BTreeMap::new(),
            actions: BTreeMap::new(),
            bound_matched: HashSet::new(),
            capture_params_below: (in_for as usize).saturating_mul(2),
            has_children: false,
        };
        for ov in meter.each(overrides.iter_mut()) {
            cap.rewrite_override(ov);
        }
        spec_comp.props.extend(meter.each(cap.props));
        used.fills.extend(meter.each(cap.fills));
    }

    spec_comp.slot = any_has_children.then_some(used.span);
    spec_comp.slots = Vec::new();

    let mut spec_view = core::mem::take(&mut spec_comp.view);
    if !overrides.is_empty() {
        apply_overrides_to_nodes(meter, &program.fonts, &mut spec_view, overrides, &mut folded_text_map);
    }
    let mut direct_slot_uses: Vec<(Span, ComponentId)> = Vec::new();
    let mut forward_use_spans: Vec<Span> = Vec::new();
    let mut folded: Vec<(Span, Option<u32>)> = Vec::new();
    let mut flipped: Vec<Span> = Vec::new();
    specialize_slots_in_nodes(
        program,
        meter,
        &spec_comp,
        &slot_specs,
        base_components,
        extra,
        matched_exprs,
        matched_extract,
        info,
        &folded_text_map,
        &folded_cond_spans,
        &mut spec_view,
        false,
        0,
        spec_depth.saturating_add(1),
        &mut direct_slot_uses,
        &mut forward_use_spans,
        &mut folded,
        &mut flipped,
    );
    let folded_map: HashMap<Span, Option<u32>> = meter.each(folded).collect();
    let flipped_set: HashSet<Span> = meter.each(flipped).collect();
    let receiver_spec_ctx = SpecContext {
        specialized: true,
        folded: &folded_map,
        flipped: &flipped_set,
        folded_text: &folded_text_map,
    };
    lower_nodes(
        program,
        meter,
        &spec_comp,
        base_components,
        extra,
        matched_exprs,
        matched_extract,
        info,
        receiver_spec_ctx,
        &mut spec_view,
        0,
        spec_depth.saturating_add(1),
    );
    spec_comp.view = spec_view;
    spec_comp.slot_uses = direct_slot_uses;
    if !forward_use_spans.is_empty() {
        collect_forwarded_slot_uses(meter, &spec_comp.view, &forward_use_spans, &mut spec_comp.slot_uses);
    }

    let spec_index = base_components.saturating_add(extra.len());
    let spec_name = format!("{}$spec_{}", receiver.name.text, extra.len());
    meter.charge(spec_name.len().saturating_add(1));
    spec_comp.name.text = spec_name;
    let spec_cid = ComponentId(spec_index);
    record_spec_info(meter, spec_cid, &spec_comp.view, receiver_spec_ctx, info);
    extra.push(spec_comp);

    used.component = spec_cid;
    if any_has_children {
        let fwd_id = push_passthrough_forward_fill(meter, caller, used, spec_cid, base_components, extra);
        used.slot_fill = Some((fwd_id, Vec::new()));
    } else {
        used.slot_fill = None;
    }
}

fn apply_overrides_to_nodes(
    meter: &Meter,
    fonts: &[(String, Vec<FaceFile>)],
    nodes: &mut [ViewNode],
    overrides: Vec<UseOverride>,
    folded_text_map: &mut HashMap<Span, String>,
) {
    let mut touched_face = false;
    for ov in meter.each(overrides) {
        if ov.target.text == words::ROOT {
            if nodes.len() == 1 {
                match &mut nodes[0] {
                    ViewNode::Element(el) => patch_element_with_override(meter, el, ov, folded_text_map, &mut touched_face),
                    ViewNode::Use(inner) => inner.overrides.push(ov),
                    _ => {}
                }
            }
            continue;
        }
        let mut pending = Some(ov);
        apply_one_override_in_nodes(meter, nodes, &mut pending, folded_text_map, &mut touched_face);
    }
    if touched_face {
        recompute_faces_in_nodes(meter, fonts, nodes);
    }
}

fn apply_one_override_in_nodes(
    meter: &Meter,
    nodes: &mut [ViewNode],
    pending: &mut Option<UseOverride>,
    folded_text_map: &mut HashMap<Span, String>,
    touched_face: &mut bool,
) {
    if pending.is_none() {
        return;
    }
    let (seg, rest) = {
        let Some(ov) = pending.as_ref() else { return };
        match ov.target.text.split_once('.') {
            Some((s, r)) => (s.to_owned(), Some(r.to_owned())),
            None => (ov.target.text.clone(), None),
        }
    };
    for node in meter.each(nodes.iter_mut()) {
        if pending.is_none() {
            return;
        }
        match node {
            ViewNode::Element(el) => {
                if rest.is_none() && el.id.as_ref().is_some_and(|id| id.text == seg) {
                    if let Some(ov) = pending.take() {
                        patch_element_with_override(meter, el, ov, folded_text_map, touched_face);
                    }
                    return;
                }
                apply_one_override_in_nodes(meter, &mut el.children, pending, folded_text_map, touched_face);
            }
            ViewNode::Use(inner) => {
                if inner.id.as_ref().is_some_and(|id| id.text == seg) {
                    if let Some(mut ov) = pending.take() {
                        ov.target.text = match rest {
                            Some(ref r) => r.clone(),
                            None => words::ROOT.to_owned(),
                        };
                        ov.inline_root = false;
                        inner.overrides.push(ov);
                    }
                    return;
                }
                apply_one_override_in_nodes(meter, &mut inner.children, pending, folded_text_map, touched_face);
                for sf in meter.each(inner.named_slots.iter_mut()) {
                    apply_one_override_in_nodes(meter, &mut sf.nodes, pending, folded_text_map, touched_face);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                apply_one_override_in_nodes(meter, core::slice::from_mut(then.as_mut()), pending, folded_text_map, touched_face);
                if let Some(other) = otherwise {
                    apply_one_override_in_nodes(meter, core::slice::from_mut(other.as_mut()), pending, folded_text_map, touched_face);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    apply_one_override_in_nodes(meter, core::slice::from_mut(case.shows.as_mut()), pending, folded_text_map, touched_face);
                }
            }
            ViewNode::Children { fallback, .. } => {
                apply_one_override_in_nodes(meter, fallback, pending, folded_text_map, touched_face);
            }
            ViewNode::For(_) => {}
        }
    }
}

fn patch_element_with_override(
    meter: &Meter,
    el: &mut ElementDecl,
    ov: UseOverride,
    folded_text_map: &mut HashMap<Span, String>,
    touched_face: &mut bool,
) {
    crate::check::expand_collapsed_shorthands(meter, &mut el.attributes);
    for raw in meter.each(&el.raw_border_widths) {
        if !charge_attribute_clone(meter, raw) {
            return;
        }
        meter.charge(el.attributes.len());
        el.attributes.retain(|existing| existing.name.text != raw.name.text); // unmetered: charged above
        el.attributes.push(raw.clone());
    }
    if el.paragraph() {
        let mut inherited_for_runs: Vec<AttributeDecl> = Vec::new();
        let mut para_attrs: Vec<AttributeDecl> = Vec::new();
        for attr in meter.each(ov.attributes) {
            let name = attr.name.text.as_str();
            if name == words::FONT_FAMILY || name == words::FONT_STYLE {
                *touched_face = true;
                if !charge_attribute_clone(meter, &attr) {
                    return;
                }
                meter.charge(el.face_from.len());
                el.face_from.retain(|existing| existing.name.text != name); // unmetered: charged above
                el.face_from.push(attr.clone());
                inherited_for_runs.push(attr);
            } else if words::PARAGRAPH_INHERITED.contains(&name) { // unmetered: eight words
                if name == words::FONT_WEIGHT {
                    *touched_face = true;
                }
                inherited_for_runs.push(attr);
            } else if name == words::WHITE_SPACE {
                if !charge_attribute_clone(meter, &attr) {
                    return;
                }
                inherited_for_runs.push(attr.clone());
                para_attrs.push(attr);
            } else {
                para_attrs.push(attr);
            }
        }
        for attr in meter.each(para_attrs) {
            if words::BORDER_WIDTH_SIDES.contains(&attr.name.text.as_str()) { // unmetered: four sides
                if !charge_attribute_clone(meter, &attr) {
                    return;
                }
                meter.charge(el.raw_border_widths.len());
                el.raw_border_widths.retain(|existing| existing.name.text != attr.name.text); // unmetered: charged above
                el.raw_border_widths.push(attr.clone());
            }
            meter.charge(el.attributes.len());
            el.attributes.retain(|existing| existing.name.text != attr.name.text); // unmetered: charged above
            el.attributes.push(attr);
        }
        if !inherited_for_runs.is_empty() {
            patch_paragraph_runs_with_override(meter, &mut el.children, &inherited_for_runs);
        }
    } else {
        for attr in meter.each(ov.attributes) {
            let name = attr.name.text.as_str();
            if el.run {
                meter.charge(el.run_inherited.len());
                el.run_inherited.retain(|k| k != name); // unmetered: charged above
                meter.charge(el.run_own_attributes.len());
                el.run_own_attributes.retain(|a| a.name.text != name); // unmetered: charged above
            }
            if name == words::FONT_FAMILY || name == words::FONT_STYLE {
                *touched_face = true;
                meter.charge(el.face_from.len());
                el.face_from.retain(|existing| existing.name.text != name); // unmetered: charged above
                el.face_from.push(attr);
            } else {
                if name == words::FONT_WEIGHT {
                    *touched_face = true;
                }
                if words::BORDER_WIDTH_SIDES.contains(&name) { // unmetered: four sides
                    if !charge_attribute_clone(meter, &attr) {
                        return;
                    }
                    meter.charge(el.raw_border_widths.len());
                    el.raw_border_widths.retain(|existing| existing.name.text != name); // unmetered: charged above
                    el.raw_border_widths.push(attr.clone());
                }
                meter.charge(el.attributes.len());
                el.attributes.retain(|existing| existing.name.text != name); // unmetered: charged above
                el.attributes.push(attr);
            }
        }
    }
    let newly_folded_raw = crate::check::raw_border_widths_before_fold(meter, el.disabled.as_ref(), &el.attributes);
    for raw in meter.each(newly_folded_raw) {
        if !charge_attribute_clone(meter, &raw) {
            return;
        }
        meter.charge(el.raw_border_widths.len());
        el.raw_border_widths.retain(|existing| existing.name.text != raw.name.text); // unmetered: charged above
        el.raw_border_widths.push(raw);
    }
    crate::check::resolve_borders_and_shorthands(meter, el.disabled.as_ref(), &mut el.attributes);
    if let Some(press) = ov.press {
        el.press = Some(press);
    }
    if let Some(content) = ov.content {
        match content {
            OverrideContent::Text { span, text } => {
                meter.charge(text.len().saturating_add(1));
                folded_text_map.insert(el.span, text.clone());
                el.content = Some(Content::Fixed(Expr {
                    span,
                    ty: Ty::Text,
                    kind: ExprKind::Text(text),
                }));
            }
            OverrideContent::Image { mut picture, .. } => {
                if let Some(orig) = &el.picture {
                    picture.fit = orig.fit;
                }
                el.picture = Some(picture);
                el.picture_placeholder = false;
            }
            OverrideContent::Symbol { symbol, .. } => {
                el.symbol = Some(symbol);
            }
        }
    }
    if let Some((size, least, written)) = ov.symbol_box
        && let Some(sym) = &mut el.symbol
    {
        sym.size = size;
        sym.least = least;
        sym.written = written;
    }
}

fn fill_unset_shown(meter: &Meter, own: &Shown, fallback: &Shown) -> Shown {
    meter.charge(1);
    match own {
        Shown::Unset => fallback.clone(),
        Shown::Chosen { condition, then, otherwise } => Shown::Chosen {
            condition: condition.clone(),
            then: Box::new(fill_unset_shown(meter, then, fallback)),
            otherwise: Box::new(fill_unset_shown(meter, otherwise, fallback)),
        },
        _ => own.clone(),
    }
}

fn patch_paragraph_runs_with_override(
    meter: &Meter,
    nodes: &mut [ViewNode],
    inherited: &[AttributeDecl],
) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(run_el) if run_el.run => {
                for attr in meter.each(inherited) {
                    let name = attr.name.text.as_str();
                    let is_face_from = name == words::FONT_FAMILY || name == words::FONT_STYLE;
                    if let Some(own_raw) = meter.each(&run_el.run_own_attributes).find(|a| a.name.text == name).cloned() {
                        if !charge_attribute_clone(meter, &own_raw) || !charge_attribute_clone(meter, attr) {
                            return;
                        }
                        let mut merged = own_raw;
                        merged.value = fill_unset_shown(meter, &merged.value, &attr.value);
                        if is_face_from {
                            meter.charge(run_el.face_from.len());
                            run_el.face_from.retain(|a| a.name.text != name); // unmetered: charged above
                            run_el.face_from.push(merged);
                        } else {
                            meter.charge(run_el.attributes.len());
                            run_el.attributes.retain(|a| a.name.text != name); // unmetered: charged above
                            run_el.attributes.push(merged);
                        }
                        continue;
                    }
                    let existing = if is_face_from {
                        meter.each(&run_el.face_from).any(|a| a.name.text == name)
                    } else {
                        meter.each(&run_el.attributes).any(|a| a.name.text == name)
                    };
                    let was_inherited = meter.each(&run_el.run_inherited).any(|k| k == name);
                    if existing && !was_inherited {
                        continue;
                    }
                    if !charge_attribute_clone(meter, attr) {
                        return;
                    }
                    if is_face_from {
                        meter.charge(run_el.face_from.len());
                        run_el.face_from.retain(|a| a.name.text != name); // unmetered: charged above
                        run_el.face_from.push(attr.clone());
                    } else {
                        meter.charge(run_el.attributes.len());
                        run_el.attributes.retain(|a| a.name.text != name); // unmetered: charged above
                        run_el.attributes.push(attr.clone());
                    }
                    if !was_inherited {
                        meter.charge(name.len());
                        run_el.run_inherited.push(name.to_owned());
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                patch_paragraph_runs_with_override(meter, core::slice::from_mut(then.as_mut()), inherited);
                if let Some(other) = otherwise {
                    patch_paragraph_runs_with_override(meter, core::slice::from_mut(other.as_mut()), inherited);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    patch_paragraph_runs_with_override(meter, core::slice::from_mut(case.shows.as_mut()), inherited);
                }
            }
            _ => {}
        }
    }
}

fn recompute_faces_in_nodes(meter: &Meter, fonts: &[(String, Vec<FaceFile>)], nodes: &mut [ViewNode]) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => {
                if el.shows_text() && !el.paragraph() {
                    if let Some(style) = meter.each(&el.face_from).find(|a| a.name.text == words::FONT_STYLE)
                        && !charge_attribute_clone(meter, style)
                    {
                        return;
                    }
                    el.face = crate::check::select_face(meter, fonts, el.disabled.as_ref(), &el.face_from, &el.attributes);
                }
                recompute_faces_in_nodes(meter, fonts, &mut el.children);
            }
            ViewNode::If { then, otherwise, .. } => {
                recompute_faces_in_nodes(meter, fonts, core::slice::from_mut(then.as_mut()));
                if let Some(other) = otherwise {
                    recompute_faces_in_nodes(meter, fonts, core::slice::from_mut(other.as_mut()));
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    recompute_faces_in_nodes(meter, fonts, core::slice::from_mut(case.shows.as_mut()));
                }
            }
            ViewNode::Children { fallback, .. } => {
                recompute_faces_in_nodes(meter, fonts, fallback);
            }
            ViewNode::Use(inner) => {
                recompute_faces_in_nodes(meter, fonts, &mut inner.children);
                for sf in meter.each(inner.named_slots.iter_mut()) {
                    recompute_faces_in_nodes(meter, fonts, &mut sf.nodes);
                }
            }
            ViewNode::For(_) => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn specialize_slots_in_nodes(
    program: &Checked,
    meter: &Meter,
    owner: &ComponentDecl,
    slot_specs: &BTreeMap<Option<String>, SlotSpec>,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    owner_folded_text: &HashMap<Span, String>,
    folded_cond_spans: &HashSet<Span>,
    nodes: &mut Vec<ViewNode>,
    in_use_children: bool,
    in_for: u32,
    spec_depth: usize,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
    folded_ifs: &mut Vec<(Span, Option<u32>)>,
    flipped_ifs: &mut Vec<Span>,
) -> bool {
    let mut replaced = false;
    let input = core::mem::take(nodes);
    let mut out = Vec::with_capacity(input.len());
    for node in meter.each(input) {
        match node {
            ViewNode::Children { span, slot, mut fallback } => {
                let key = slot.as_ref().map(|n| n.text.clone());
                if let Some(spec) = slot_specs.get(&key) {
                    meter.charge(spec.fill_name.len().saturating_add(spec.forward_fills.len()));
                    out.push(ViewNode::Use(UseDecl {
                        span,
                        name: Name {
                            span,
                            text: spec.fill_name.clone(),
                        },
                        component: spec.fill_id,
                        id: None,
                        shared_element: None,
                        fills: spec.forward_fills.clone(),
                        attributes: Vec::new(),
                        scheme: None,
                        server: false,
                        children: if spec.has_children {
                            vec![ViewNode::Children { span, slot: None, fallback: Vec::new() }]
                        } else {
                            Vec::new()
                        },
                        named_slots: Vec::new(),
                        overrides: Vec::new(),
                        slot_fill: None,
                        slot_target: Some(spec.fill_id),
                        named_slot_targets: Vec::new(),
                        placement_carrier: false,
                    }));
                    if !in_use_children {
                        direct_slot_uses.push((span, spec.fill_id));
                    }
                    replaced = true;
                } else if !fallback.is_empty() {
                    if specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        &mut fallback, in_use_children, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    ) {
                        replaced = true;
                    }
                    out.extend(meter.each(fallback));
                }
            }
            ViewNode::Element(mut el) => {
                if specialize_slots_in_nodes(
                    program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                    &mut el.children, in_use_children, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                ) {
                    replaced = true;
                }
                out.push(ViewNode::Element(el));
            }
            ViewNode::Use(mut used) => {
                let mut had = specialize_slots_in_nodes(
                    program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                    &mut used.children, true, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                );
                let mut kept_named = Vec::with_capacity(used.named_slots.len());
                for mut sf in meter.each(core::mem::take(&mut used.named_slots)) {
                    if specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        &mut sf.nodes, true, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    ) {
                        had = true;
                    }
                    if !sf.nodes.is_empty() {
                        kept_named.push(sf);
                    }
                }
                used.named_slots = kept_named;
                if had {
                    if !in_use_children {
                        forward_use_spans.push(used.span);
                    }
                    replaced = true;
                }
                out.push(ViewNode::Use(used));
            }
            ViewNode::For(mut row) => {
                let had = if row.inline {
                    specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        &mut row.body, true, in_for.saturating_add(1), spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    )
                } else {
                    let mut h = specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        &mut row.row.children, true, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    );
                    let mut kept_named = Vec::with_capacity(row.row.named_slots.len());
                    for mut sf in meter.each(core::mem::take(&mut row.row.named_slots)) {
                        if specialize_slots_in_nodes(
                            program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                            &mut sf.nodes, true, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                        ) {
                            h = true;
                        }
                        if !sf.nodes.is_empty() {
                            kept_named.push(sf);
                        }
                    }
                    row.row.named_slots = kept_named;
                    h
                };
                if had {
                    if !in_use_children {
                        forward_use_spans.push(row.span);
                    }
                    replaced = true;
                }
                out.push(ViewNode::For(row));
            }
            ViewNode::If { span, keep, condition, written, then, otherwise } => {
                if folded_cond_spans.contains(&span)
                    && let ExprKind::Boolean(const_cond) = condition.kind
                {
                    if const_cond {
                        let mut then_nodes = vec![*then];
                        specialize_slots_in_nodes(
                            program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                            &mut then_nodes, in_use_children, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                        );
                        folded_ifs.push((span, Some(0)));
                        out.extend(meter.each(then_nodes));
                    } else if let Some(o) = otherwise {
                        let mut else_nodes = vec![*o];
                        specialize_slots_in_nodes(
                            program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                            &mut else_nodes, in_use_children, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                        );
                        folded_ifs.push((span, Some(1)));
                        out.extend(meter.each(else_nodes));
                    } else {
                        folded_ifs.push((span, None));
                    }
                    replaced = true;
                    continue;
                }
                let mut then_nodes = vec![*then];
                let mut then_direct = Vec::new();
                let mut then_fwd = Vec::new();
                let mut then_folded = Vec::new();
                let mut then_flipped = Vec::new();
                let r1 = specialize_slots_in_nodes(
                    program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                    &mut then_nodes, in_use_children, in_for, spec_depth, &mut then_direct, &mut then_fwd, &mut then_folded, &mut then_flipped,
                );
                let mut else_nodes = otherwise.map(|o| vec![*o]);
                let mut else_direct = Vec::new();
                let mut else_fwd = Vec::new();
                let mut else_folded = Vec::new();
                let mut else_flipped = Vec::new();
                let r2 = if let Some(en) = &mut else_nodes {
                    specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        en, in_use_children, in_for, spec_depth, &mut else_direct, &mut else_fwd, &mut else_folded, &mut else_flipped,
                    )
                } else {
                    false
                };
                if r1 || r2 {
                    replaced = true;
                }
                let then_empty = then_nodes.is_empty();
                let else_empty = else_nodes.as_ref().is_none_or(Vec::is_empty);
                if then_empty && else_empty {
                    folded_ifs.push((span, None));
                    continue;
                }
                if then_empty {
                    if let Some(en) = else_nodes {
                        let else_span = Span {
                            start: Pos { line: span.start.line, column: span.start.column.saturating_add(1) },
                            end: span.end,
                        };
                        let packed = pack_branch_node(
                            program, meter, owner, else_span, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text,
                            en, in_use_children, in_for, spec_depth, else_direct, else_fwd, else_folded, else_flipped,
                            direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                        );
                        flipped_ifs.push(span);
                        let neg_cond = Expr {
                            span: condition.span,
                            ty: Ty::Boolean,
                            kind: ExprKind::Not(Box::new(condition)),
                        };
                        out.push(ViewNode::If {
                            span,
                            keep,
                            condition: neg_cond,
                            written,
                            then: Box::new(packed),
                            otherwise: None,
                        });
                    }
                    continue;
                }
                let packed_then = pack_branch_node(
                    program, meter, owner, span, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text,
                    then_nodes, in_use_children, in_for, spec_depth, then_direct, then_fwd, then_folded, then_flipped,
                    direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                );
                let packed_else = else_nodes.filter(|en| !en.is_empty()).map(|en| {
                    let else_span = Span {
                        start: Pos { line: span.start.line, column: span.start.column.saturating_add(1) },
                        end: span.end,
                    };
                    Box::new(pack_branch_node(
                        program, meter, owner, else_span, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text,
                        en, in_use_children, in_for, spec_depth, else_direct, else_fwd, else_folded, else_flipped,
                        direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    ))
                });
                out.push(ViewNode::If {
                    span,
                    keep,
                    condition,
                    written,
                    then: Box::new(packed_then),
                    otherwise: packed_else,
                });
            }
            ViewNode::Match { span, arm, chosen, mut cases } => {
                if folded_cond_spans.contains(&span)
                    && let ExprKind::Number(n) = arm.kind
                    && n.is_finite()
                    && n >= 0.0
                    && n.fract() == 0.0
                {
                    let idx = n as usize;
                    if idx < cases.len() {
                        meter.charge(idx);
                        if let Some(chosen_case) = cases.into_iter().nth(idx) {
                            let mut case_nodes = vec![*chosen_case.shows];
                            specialize_slots_in_nodes(
                                program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                                &mut case_nodes, in_use_children, in_for, spec_depth, direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                            );
                            folded_ifs.push((span, Some(u32::try_from(idx).unwrap_or(u32::MAX))));
                            out.extend(meter.each(case_nodes));
                        }
                    } else {
                        folded_ifs.push((span, None));
                    }
                    replaced = true;
                    continue;
                }
                let mut specialized_cases: Vec<(Vec<ViewNode>, Vec<(Span, ComponentId)>, Vec<Span>, Vec<(Span, Option<u32>)>, Vec<Span>)> =
                    Vec::with_capacity(cases.len());
                for case in meter.each(cases.iter_mut()) {
                    let mut case_nodes = vec![core::mem::replace(
                        case.shows.as_mut(),
                        ViewNode::Children { span: case.span, slot: None, fallback: Vec::new() },
                    )];
                    let mut case_direct = Vec::new();
                    let mut case_fwd = Vec::new();
                    let mut case_folded = Vec::new();
                    let mut case_flipped = Vec::new();
                    if specialize_slots_in_nodes(
                        program, meter, owner, slot_specs, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text, folded_cond_spans,
                        &mut case_nodes, in_use_children, in_for, spec_depth, &mut case_direct, &mut case_fwd, &mut case_folded, &mut case_flipped,
                    ) {
                        replaced = true;
                    }
                    specialized_cases.push((case_nodes, case_direct, case_fwd, case_folded, case_flipped));
                }
                let reachable = reachable_folded_arms(&arm, cases.len(), meter, 0);
                let any_reachable_survives = match &reachable {
                    Some(set) => meter.each(set).any(|&idx| {
                        specialized_cases.get(idx).is_some_and(|(nodes, ..)| !nodes.is_empty())
                    }),
                    None => meter.each(&specialized_cases).any(|(nodes, ..)| !nodes.is_empty()),
                };
                if !any_reachable_survives {
                    folded_ifs.push((span, None));
                    replaced = true;
                    continue;
                }
                for (case, (case_nodes, case_direct, case_fwd, case_folded, case_flipped)) in
                    meter.each(cases.iter_mut().zip(specialized_cases))
                {
                    *case.shows = pack_branch_node(
                        program, meter, owner, case.span, base_components, extra, matched_exprs, matched_extract, info, owner_folded_text,
                        case_nodes, in_use_children, in_for, spec_depth, case_direct, case_fwd, case_folded, case_flipped,
                        direct_slot_uses, forward_use_spans, folded_ifs, flipped_ifs,
                    );
                }
                out.push(ViewNode::Match { span, arm, chosen, cases });
            }
        }
    }
    *nodes = out;
    replaced
}

#[allow(clippy::too_many_arguments)]
fn pack_branch_node(
    program: &Checked,
    meter: &Meter,
    owner: &ComponentDecl,
    span: Span,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    info: &mut LoweredInfo,
    owner_folded_text: &HashMap<Span, String>,
    mut nodes: Vec<ViewNode>,
    in_use_children: bool,
    in_for: u32,
    spec_depth: usize,
    sub_direct: Vec<(Span, ComponentId)>,
    sub_fwd: Vec<Span>,
    sub_folded: Vec<(Span, Option<u32>)>,
    sub_flipped: Vec<Span>,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
    folded_ifs: &mut Vec<(Span, Option<u32>)>,
    flipped_ifs: &mut Vec<Span>,
) -> ViewNode {
    if nodes.len() == 1
        && matches!(
            nodes.first(),
            Some(ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::Children { .. })
        )
        && let Some(single) = nodes.pop()
    {
        direct_slot_uses.extend(meter.each(sub_direct));
        forward_use_spans.extend(meter.each(sub_fwd));
        folded_ifs.extend(meter.each(sub_folded));
        flipped_ifs.extend(meter.each(sub_flipped));
        return single;
    }
    let mut cap = Capture {
        meter,
        caller: owner,
        prop_base: 0,
        props: Vec::new(),
        fills: Vec::new(),
        values: BTreeMap::new(),
        actions: BTreeMap::new(),
        bound_matched: HashSet::new(),
        capture_params_below: (in_for as usize).saturating_mul(2),
        has_children: false,
    };
    cap.rewrite_nodes(&mut nodes, matched_exprs);
    let provisional_name = format!("{}$fb_{}", owner.name.text, extra.len());
    meter.charge(provisional_name.len().saturating_add(1));
    let mut synth = ComponentDecl {
        file: owner.file,
        span,
        name: Name {
            span,
            text: provisional_name,
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: cap.has_children.then_some(span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: None,
        slot_uses: Vec::new(),
        props: cap.props,
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: Vec::new(),
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    };
    let sub_folded_map: HashMap<Span, Option<u32>> = meter.each(sub_folded).collect();
    let sub_flipped_set: HashSet<Span> = meter.each(sub_flipped).collect();
    let fb_spec_ctx = SpecContext {
        specialized: true,
        folded: &sub_folded_map,
        flipped: &sub_flipped_set,
        folded_text: owner_folded_text,
    };
    lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, matched_extract, info, fb_spec_ctx, &mut nodes, 0, spec_depth);
    let mut slot_uses = sub_direct;
    if !sub_fwd.is_empty() {
        collect_forwarded_slot_uses(meter, &nodes, &sub_fwd, &mut slot_uses);
    }
    let synth_index = base_components.saturating_add(extra.len());
    let final_name = format!("{}$fb_{}", owner.name.text, extra.len());
    meter.charge(final_name.len().saturating_add(1));
    synth.name.text = final_name.clone();
    synth.slot_uses = slot_uses;
    synth.view = nodes;
    let has_slot_uses = !synth.slot_uses.is_empty();
    let fb_id = ComponentId(synth_index);
    info.fallback_components.insert(fb_id);
    record_spec_info(meter, fb_id, &synth.view, fb_spec_ctx, info);
    extra.push(synth);
    if !in_use_children && has_slot_uses {
        direct_slot_uses.push((span, fb_id));
    }
    ViewNode::Use(UseDecl {
        span,
        name: Name { span, text: final_name },
        component: fb_id,
        id: None,
        shared_element: None,
        fills: cap.fills,
        attributes: Vec::new(),
        scheme: None,
        server: false,
        children: if cap.has_children {
            vec![ViewNode::Children { span, slot: None, fallback: Vec::new() }]
        } else {
            Vec::new()
        },
        named_slots: Vec::new(),
        overrides: Vec::new(),
        slot_fill: None,
        slot_target: None,
        named_slot_targets: Vec::new(),
        placement_carrier: false,
    })
}

/// Wraps each direct `ViewNode::Children` in a `transferable` slotted
/// component (or a non-pure forwarding slot fill) with a per-placement carrier
/// use (`{Owner}$slot_ctx_k`) backed by one shared forwarding fill
/// (`{Owner}$slot_fwd_m`) so each placement evaluates its own live local
/// color/scheme without cloning or guessing from `instance_content`.
#[allow(clippy::too_many_arguments)]
fn wrap_transferable_children(
    meter: &Meter,
    file: crate::checked::FileId,
    span: Span,
    name_span: Span,
    name_text: &str,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    nodes: &mut [ViewNode],
    carrier_uses: &mut Vec<(Span, ComponentId)>,
) {
    let fwd_index = base_components.saturating_add(extra.len());
    let fwd_name = format!("{name_text}$slot_fwd_{}", extra.len());
    meter.charge(fwd_name.len().saturating_add(1));
    extra.push(ComponentDecl {
        file,
        span,
        name: Name {
            span: name_span,
            text: fwd_name,
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: Some(span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: Some(None),
        slot_uses: Vec::new(),
        props: Vec::new(),
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: vec![ViewNode::Children { span, slot: None, fallback: Vec::new() }],
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    });
    let fwd_id = ComponentId(fwd_index);
    wrap_transferable_nodes(meter, file, name_text, base_components, fwd_id, extra, nodes, carrier_uses);
}

#[allow(clippy::too_many_arguments)]
fn wrap_transferable_nodes(
    meter: &Meter,
    file: crate::checked::FileId,
    name_text: &str,
    base_components: usize,
    fwd_id: ComponentId,
    extra: &mut Vec<ComponentDecl>,
    nodes: &mut [ViewNode],
    carrier_uses: &mut Vec<(Span, ComponentId)>,
) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => {
                wrap_transferable_nodes(meter, file, name_text, base_components, fwd_id, extra, &mut el.children, carrier_uses);
            }
            ViewNode::If { then, otherwise, .. } => {
                wrap_transferable_nodes(meter, file, name_text, base_components, fwd_id, extra, core::slice::from_mut(then.as_mut()), carrier_uses);
                if let Some(otherwise) = otherwise {
                    wrap_transferable_nodes(meter, file, name_text, base_components, fwd_id, extra, core::slice::from_mut(otherwise.as_mut()), carrier_uses);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    wrap_transferable_nodes(meter, file, name_text, base_components, fwd_id, extra, core::slice::from_mut(&mut case.shows), carrier_uses);
                }
            }
            ViewNode::Children { span, .. } => {
                let span = *span;
                let ctx_index = base_components.saturating_add(extra.len());
                let ctx_name = format!("{name_text}$slot_ctx_{}", extra.len());
                meter.charge(ctx_name.len().saturating_add(1));
                extra.push(ComponentDecl {
                    file,
                    span,
                    name: Name {
                        span,
                        text: ctx_name.clone(),
                    },
                    root: false,
                    explicitly_exported: false,
                    transferable: None,
                    slot: Some(span),
                    slots: Vec::new(),
                    uses_has_slot: false,
                    slot_fill: None,
                    slot_uses: Vec::new(),
                    props: Vec::new(),
                    states: Vec::new(),
                    derives: Vec::new(),
                    mutations: Vec::new(),
                    reads: Vec::new(),
                    value_order: Vec::new(),
                    actions: Vec::new(),
                    router: None,
                    hearings: Vec::new(),
                    tasks: Vec::new(),
                    view: vec![ViewNode::Children { span, slot: None, fallback: Vec::new() }],
                    host_tags: Vec::new(),
                    recording: None,
                    tests: Vec::new(),
                    animator: None,
                });
                let ctx_id = ComponentId(ctx_index);
                carrier_uses.push((span, ctx_id));
                *node = ViewNode::Use(UseDecl {
                    span,
                    name: Name { span, text: ctx_name },
                    component: ctx_id,
                    id: None,
                    shared_element: None,
                    fills: Vec::new(),
                    attributes: Vec::new(),
                    scheme: None,
                    server: false,
                    children: Vec::new(),
                    named_slots: Vec::new(),
                    overrides: Vec::new(),
                    slot_fill: Some((fwd_id, Vec::new())),
                    slot_target: None,
                    named_slot_targets: Vec::new(),
                    placement_carrier: true,
                });
            }
            ViewNode::Use(_) | ViewNode::For(_) => {}
        }
    }
}

/// Charges `meter` proportionally to the full AST and payload size of `comp`
/// (states, derives, actions/steps, view expressions, and string literals)
/// before cloning it for slot specialization, returning `false` if the work
/// budget is exhausted.
fn charge_component_clone(meter: &Meter, comp: &ComponentDecl) -> bool {
    let base = 1usize
        .saturating_add(comp.name.text.len())
        .saturating_add(comp.props.len())
        .saturating_add(comp.states.len())
        .saturating_add(comp.derives.len())
        .saturating_add(comp.actions.len())
        .saturating_add(comp.hearings.len())
        .saturating_add(comp.tasks.len())
        .saturating_add(comp.mutations.len())
        .saturating_add(comp.reads.len())
        .saturating_add(comp.host_tags.len());
    if !meter.charge(base) {
        return false;
    }
    for prop in meter.each(&comp.props) {
        if !meter.charge(prop.name.text.len().saturating_add(prop.rules.len()).saturating_add(1)) {
            return false;
        }
    }
    for state in meter.each(&comp.states) {
        if !meter.charge(state.name.text.len().saturating_add(1)) || !charge_expr_clone(meter, &state.value) {
            return false;
        }
    }
    for derive in meter.each(&comp.derives) {
        if !meter.charge(derive.name.text.len().saturating_add(1)) || !charge_expr_clone(meter, &derive.value) {
            return false;
        }
    }
    for action in meter.each(&comp.actions) {
        if !meter.charge(action.name.text.len().saturating_add(action.receives.len()).saturating_add(1))
            || !charge_steps_clone(meter, &action.steps)
        {
            return false;
        }
    }
    charge_view_nodes_clone(meter, &comp.view)
}

fn charge_steps_clone(meter: &Meter, steps: &[ActionStep]) -> bool {
    let mut stack: Vec<&ActionStep> = meter.each(steps).collect();
    if meter.out() {
        return false;
    }
    // unmetered: each step pushed once after being metered
    while let Some(step) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match step {
            ActionStep::Assign { value, .. } | ActionStep::Let { value, .. } => {
                if !charge_expr_clone(meter, value) {
                    return false;
                }
            }
            ActionStep::If { condition, then, otherwise, .. } => {
                if !charge_expr_clone(meter, condition) {
                    return false;
                }
                stack.extend(meter.each(then));
                if let Some(otherwise) = otherwise {
                    stack.extend(meter.each(otherwise));
                }
            }
            ActionStep::Match { subject, cases, .. } => {
                if !charge_expr_clone(meter, subject) {
                    return false;
                }
                for case in meter.each(cases) {
                    stack.extend(meter.each(&case.steps));
                }
            }
            ActionStep::SendInto { arguments, .. } | ActionStep::Send { arguments, .. } => {
                for arg in meter.each(arguments) {
                    if !charge_expr_clone(meter, &arg.value) {
                        return false;
                    }
                }
            }
            ActionStep::Action { arguments, .. } | ActionStep::Prop { arguments, .. } => {
                for arg in meter.each(arguments) {
                    if !charge_expr_clone(meter, arg) {
                        return false;
                    }
                }
            }
            ActionStep::Request { .. } | ActionStep::Clear { .. } | ActionStep::Refresh { .. } | ActionStep::Fire { .. } => {}
            ActionStep::Haptic { preset, intensity, .. } => {
                if !charge_expr_clone(meter, preset) {
                    return false;
                }
                if let Some(intensity) = intensity
                    && !charge_expr_clone(meter, intensity)
                {
                    return false;
                }
            }
        }
        if meter.out() {
            return false;
        }
    }
    !meter.out()
}

fn charge_expr_clone(meter: &Meter, root: &Expr) -> bool {
    let mut stack: Vec<&Expr> = vec![root];
    // unmetered: each expression node pushed once and charged immediately
    while let Some(expr) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match &expr.kind {
            ExprKind::Text(text) => {
                if !meter.charge(text.len()) {
                    return false;
                }
            }
            ExprKind::Template(parts) => {
                for part in meter.each(parts) {
                    match part {
                        Part::Text(text) => {
                            if !meter.charge(text.len()) {
                                return false;
                            }
                        }
                        Part::Value(value) => stack.push(value),
                    }
                }
            }
            ExprKind::List(items) => {
                stack.extend(meter.each(items));
            }
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. }
            | ExprKind::As(of) => {
                stack.push(of);
            }
            ExprKind::Index { of, index } => {
                stack.push(of);
                stack.push(index);
            }
            ExprKind::Binary { left, right, .. } => {
                stack.push(left);
                stack.push(right);
            }
            ExprKind::If { condition, then, otherwise } => {
                stack.push(condition);
                stack.push(then);
                stack.push(otherwise);
            }
            ExprKind::Match { value, cases } => {
                stack.push(value);
                for case in meter.each(cases) {
                    stack.push(&case.value);
                }
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => {
                    for arg in meter.each(arguments) {
                        stack.push(&arg.value);
                    }
                }
                Call::Shape { spread, fields, .. } => {
                    if let Some(base) = spread.as_deref() {
                        stack.push(base);
                    }
                    stack.extend(meter.each(fields).filter_map(crate::checked::ShapeField::explicit));
                }
                Call::TaggedVariant { arguments, .. } => {
                    for arg in meter.each(arguments) {
                        stack.push(arg);
                    }
                }
                Call::Since(of)
                | Call::Valid { of, .. }
                | Call::Problem { of, .. }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => {
                    stack.push(of);
                }
                Call::BuiltinParseDigits { text, width } => {
                    stack.push(text);
                    stack.push(width);
                }
                Call::BuiltinMap { list, body, .. }
                | Call::BuiltinFilter { list, body, .. }
                | Call::BuiltinFind { list, body, .. }
                | Call::BuiltinAny { list, body, .. }
                | Call::BuiltinAll { list, body, .. }
                | Call::BuiltinCount { list, body, .. } => {
                    stack.push(list);
                    stack.push(body);
                }
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    stack.push(list);
                    stack.push(value);
                }
                Call::Router(RouterCall::Path { values, .. }) => {
                    stack.extend(meter.each(values));
                }
                Call::Router(RouterCall::Change { router, place, .. }) => {
                    stack.push(router);
                    if let Some(place) = place {
                        stack.push(place);
                    }
                }
                Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => {
                    stack.push(router);
                }
                Call::Router(RouterCall::Query { entry, .. }) => {
                    stack.push(entry);
                }
                Call::Router(RouterCall::New)
                | Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => {}
            },
            ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::Read(_)
            | ExprKind::Refused => {}
        }
        if meter.out() {
            return false;
        }
    }
    !meter.out()
}

fn charge_shown_clone(meter: &Meter, shown: &Shown) -> bool {
    let mut stack: Vec<&Shown> = vec![shown];
    // unmetered: each shown branch pushed once and charged immediately
    while let Some(cur) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match cur {
            Shown::Fixed(expr) | Shown::Bound(expr) => {
                if !charge_expr_clone(meter, expr) {
                    return false;
                }
            }
            Shown::Chosen { condition, then, otherwise } => {
                if !charge_expr_clone(meter, condition) {
                    return false;
                }
                stack.push(then);
                stack.push(otherwise);
            }
            Shown::Keyword(word) => {
                if !meter.charge(word.len()) {
                    return false;
                }
            }
            _ => {}
        }
    }
    !meter.out()
}

fn charge_attribute_clone(meter: &Meter, attr: &AttributeDecl) -> bool {
    meter.charge(attr.name.text.len().saturating_add(1))
        && charge_shown_clone(meter, &attr.value)
        && attr.disabled.as_ref().is_none_or(|d| charge_shown_clone(meter, d))
}

fn charge_content_clone(meter: &Meter, content: &Content) -> bool {
    match content {
        Content::Fixed(expr) | Content::Bound(expr) => charge_expr_clone(meter, expr),
    }
}

fn charge_press_clone(meter: &Meter, press: &Press) -> bool {
    let args = match press {
        Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
    };
    for arg in meter.each(args) {
        if !charge_expr_clone(meter, arg) {
            return false;
        }
    }
    !meter.out()
}

fn charge_fill_clone(meter: &Meter, fill: &Fill) -> bool {
    match fill {
        Fill::Value(expr) => charge_expr_clone(meter, expr),
        Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
            for arg in meter.each(leading) {
                if !charge_expr_clone(meter, arg) {
                    return false;
                }
            }
            !meter.out()
        }
        Fill::Request { .. } => meter.charge(1),
    }
}

fn charge_element_clone(meter: &Meter, root: &ElementDecl) -> bool {
    let mut parts: Vec<&ElementDecl> = vec![root];
    // unmetered: each element/svg part pushed once and charged immediately
    while let Some(el) = parts.pop() {
        if !meter.charge(
            el.tag
                .text
                .len()
                .saturating_add(el.id.as_ref().map_or(0, |id| id.text.len()))
                .saturating_add(el.tags.len())
                .saturating_add(1),
        ) {
            return false;
        }
        if let Some(content) = &el.content
            && !charge_content_clone(meter, content)
        {
            return false;
        }
        for attr in meter.each(&el.attributes) {
            if !charge_attribute_clone(meter, attr) {
                return false;
            }
        }
        if let FaceDecl::Running { slant: Some(slant), .. } = &el.face
            && !charge_attribute_clone(meter, slant)
        {
            return false;
        }
        for attr in meter.each(&el.face_from) {
            if !charge_attribute_clone(meter, attr) {
                return false;
            }
        }
        for attr in meter.each(&el.raw_border_widths) {
            if !charge_attribute_clone(meter, attr) {
                return false;
            }
        }
        for attr in meter.each(&el.run_own_attributes) {
            if !charge_attribute_clone(meter, attr) {
                return false;
            }
        }
        if let Some(disabled) = &el.disabled
            && !charge_shown_clone(meter, disabled)
        {
            return false;
        }
        if let Some(shared) = &el.shared_element
            && !charge_shown_clone(meter, shared)
        {
            return false;
        }
        for press in [&el.press, &el.swiperight, &el.swipeleft, &el.swipeup, &el.swipedown, &el.animationend, &el.animationcue, &el.transitionend, &el.blur] {
            // unmetered: fixed optional handlers
            if let Some(press) = press
                && !charge_press_clone(meter, press)
            {
                return false;
            }
        }
        if let Some(focus) = &el.focus
            && !charge_content_clone(meter, focus)
        {
            return false;
        }
        if let Some(overlay) = &el.overlay
            && overlay.dismiss.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
        {
            return false;
        }
        if let Some(input) = &el.input {
            if !charge_content_clone(meter, &input.value)
                || input.placeholder.as_ref().is_some_and(|p| !charge_content_clone(meter, p))
                || input.change.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
                || input.submit.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
            {
                return false;
            }
        }
        if let Some(scroll) = &el.scroll {
            if scroll.index.as_ref().is_some_and(|i| !charge_content_clone(meter, i))
                || scroll.scroll_to.as_ref().is_some_and(|s| !charge_content_clone(meter, s))
                || scroll.change.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
            {
                return false;
            }
        }
        if let Some(toggle) = &el.toggle {
            if !charge_content_clone(meter, &toggle.checked)
                || toggle.change.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
            {
                return false;
            }
        }
        if let Some(slider) = &el.slider {
            if !charge_content_clone(meter, &slider.value)
                || !charge_content_clone(meter, &slider.min)
                || !charge_content_clone(meter, &slider.max)
                || slider.step.as_ref().is_some_and(|s| !charge_content_clone(meter, s))
                || slider.change.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
            {
                return false;
            }
        }
        if let Some(select) = &el.select {
            if !charge_content_clone(meter, &select.value)
                || select.placeholder.as_ref().is_some_and(|p| !charge_content_clone(meter, p))
                || select.change.as_ref().is_some_and(|p| !charge_press_clone(meter, p))
            {
                return false;
            }
        }
        if let Some(option) = &el.option {
            if !charge_content_clone(meter, &option.value) || !charge_content_clone(meter, &option.label) {
                return false;
            }
        }
        if let Some(progress) = &el.progress {
            if !charge_content_clone(meter, &progress.value) || !charge_content_clone(meter, &progress.max) {
                return false;
            }
        }
        if let Some(choices) = &el.picture_choices
            && !charge_expr_clone(meter, &choices.expr)
        {
            return false;
        }
        if let Some(runtime) = &el.runtime_picture
            && !charge_expr_clone(meter, &runtime.expr)
        {
            return false;
        }
        if let Some(video) = &el.video {
            match &video.source {
                crate::checked::VideoSource::Empty => {}
                crate::checked::VideoSource::One(asset) => {
                    if !meter.charge(asset.path.len().max(1)) {
                        return false;
                    }
                }
                crate::checked::VideoSource::Choices(expr, assets) => {
                    if !charge_expr_clone(meter, expr) || !meter.charge(assets.len().max(1)) {
                        return false;
                    }
                }
                crate::checked::VideoSource::Runtime(expr) => {
                    if !charge_expr_clone(meter, expr) {
                        return false;
                    }
                }
            }
            if let Some(poster) = &video.poster {
                match poster {
                    crate::checked::VideoPoster::One(pic) => {
                        if !meter.charge(pic.path.len().max(1)) {
                            return false;
                        }
                    }
                    crate::checked::VideoPoster::Choices(expr, pics) => {
                        if !charge_expr_clone(meter, expr) || !meter.charge(pics.len().max(1)) {
                            return false;
                        }
                    }
                    crate::checked::VideoPoster::Runtime(expr) => {
                        if !charge_expr_clone(meter, expr) {
                            return false;
                        }
                    }
                }
            }
            for shown in [&video.paused, &video.muted, &video.looping, &video.volume, &video.playback_rate, &video.current_time] {
                if let Some(shown) = shown && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
            for press in [&video.ended, &video.pause, &video.playing, &video.timeupdate, &video.durationchange] {
                if let Some(press) = press && !charge_press_clone(meter, press) {
                    return false;
                }
            }
        }
        if let Some(canvas) = &el.canvas {
            if !meter.charge(canvas.script.len()) {
                return false;
            }
            for input in meter.each(&canvas.inputs) {
                let charged = match &input.value {
                    crate::checked::CanvasInputValue::Value(shown) => charge_shown_clone(meter, shown),
                    crate::checked::CanvasInputValue::Image(pic) => meter.charge(pic.path.len().max(1)),
                    crate::checked::CanvasInputValue::Video(vid) => {
                        meter.charge(vid.path.len().max(1))
                    }
                    crate::checked::CanvasInputValue::Component(_) => meter.charge(1),
                };
                if !charged {
                    return false;
                }
            }
            for ev in meter.each(&canvas.events) {
                if !meter.charge(ev.name.len().max(1)) {
                    return false;
                }
                if let Some(action) = &ev.action && !charge_press_clone(meter, action) {
                    return false;
                }
            }
        }
        if let Some(shader) = &el.shader {
            if !meter.charge(shader.path.len().max(1)) {
                return false;
            }
            for opt in [&shader.paused, &shader.time_scale, &shader.resolution_scale, &shader.depth] {
                if let Some(shown) = opt && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
            for input in meter.each(&shader.inputs) {
                if !meter.charge(input.binding_key.len().max(1)) {
                    return false;
                }
                let charged = match &input.value {
                    crate::checked::ShaderInputValue::Value(shown) => charge_shown_clone(meter, shown),
                    crate::checked::ShaderInputValue::Vec(vals) => meter.charge(vals.len().max(1)),
                    crate::checked::ShaderInputValue::Image(pic) => meter.charge(pic.path.len().max(1)),
                    crate::checked::ShaderInputValue::ImageChoices(expr, pics) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(pics).all(|pic| meter.charge(pic.path.len().max(1)))
                            && !meter.out()
                    }
                    crate::checked::ShaderInputValue::Video(vid) => meter.charge(vid.path.len().max(1)),
                    crate::checked::ShaderInputValue::VideoChoices(expr, vids) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(vids).all(|vid| meter.charge(vid.path.len().max(1)))
                            && !meter.out()
                    }
                };
                if !charged {
                    return false;
                }
            }
        }
        for effect in meter.each(&el.shader_effects) {
            if !meter.charge(effect.path.len().max(1)) {
                return false;
            }
            for opt in [&effect.enabled, &effect.max_sample_offset, &effect.paused, &effect.time_scale, &effect.resolution_scale] {
                if let Some(shown) = opt && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
            for input in meter.each(&effect.inputs) {
                if !meter.charge(input.binding_key.len().max(1)) {
                    return false;
                }
                let charged = match &input.value {
                    crate::checked::ShaderInputValue::Value(shown) => charge_shown_clone(meter, shown),
                    crate::checked::ShaderInputValue::Vec(vals) => meter.charge(vals.len().max(1)),
                    crate::checked::ShaderInputValue::Image(pic) => meter.charge(pic.path.len().max(1)),
                    crate::checked::ShaderInputValue::ImageChoices(expr, pics) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(pics).all(|pic| meter.charge(pic.path.len().max(1)))
                            && !meter.out()
                    }
                    crate::checked::ShaderInputValue::Video(vid) => meter.charge(vid.path.len().max(1)),
                    crate::checked::ShaderInputValue::VideoChoices(expr, vids) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(vids).all(|vid| meter.charge(vid.path.len().max(1)))
                            && !meter.out()
                    }
                };
                if !charged {
                    return false;
                }
            }
        }
        if let Some(paint) = &el.shader_paint {
            if !meter.charge(paint.path.len().max(1)) {
                return false;
            }
            for opt in [&paint.opacity, &paint.paused, &paint.time_scale] {
                if let Some(shown) = opt && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
            for input in meter.each(&paint.inputs) {
                if !meter.charge(input.binding_key.len().max(1)) {
                    return false;
                }
                let charged = match &input.value {
                    crate::checked::ShaderInputValue::Value(shown) => charge_shown_clone(meter, shown),
                    crate::checked::ShaderInputValue::Vec(vals) => meter.charge(vals.len().max(1)),
                    crate::checked::ShaderInputValue::Image(pic) => meter.charge(pic.path.len().max(1)),
                    crate::checked::ShaderInputValue::ImageChoices(expr, pics) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(pics).all(|pic| meter.charge(pic.path.len().max(1)))
                            && !meter.out()
                    }
                    crate::checked::ShaderInputValue::Video(vid) => meter.charge(vid.path.len().max(1)),
                    crate::checked::ShaderInputValue::VideoChoices(expr, vids) => {
                        charge_expr_clone(meter, expr)
                            && meter.each(vids).all(|vid| meter.charge(vid.path.len().max(1)))
                            && !meter.out()
                    }
                };
                if !charged {
                    return false;
                }
            }
        }
        if let Some(model) = &el.model3d {
            if !meter.charge(model.path.len().max(1)) {
                return false;
            }
            for opt in [
                &model.yaw, &model.pitch, &model.distance, &model.fov, &model.orbit,
                &model.auto_rotate, &model.exposure, &model.clip, &model.clip_time, &model.paused,
                &model.shadow,
            ] {
                if let Some(shown) = opt && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
        }
        if let Some(scene3d) = &el.scene3d {
            if !meter.charge(scene3d.script.len().max(1)) {
                return false;
            }
            for opt in [&scene3d.paused, &scene3d.time_scale, &scene3d.exposure, &scene3d.resolution_scale] {
                if let Some(shown) = opt && !charge_shown_clone(meter, shown) {
                    return false;
                }
            }
            if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &scene3d.environment
                && !charge_expr_clone(meter, expr)
            {
                return false;
            }
            for input in meter.each(&scene3d.inputs) {
                let charged = match &input.value {
                    crate::checked::Scene3dInputValue::Value(shown) => charge_shown_clone(meter, shown),
                    crate::checked::Scene3dInputValue::Image(pic) => meter.charge(pic.path.len().max(1)),
                    crate::checked::Scene3dInputValue::Video(vid) => meter.charge(vid.path.len().max(1)),
                    crate::checked::Scene3dInputValue::Model3d(p) | crate::checked::Scene3dInputValue::Material3d(p) => {
                        meter.charge(p.len().max(1))
                    }
                };
                if !charged {
                    return false;
                }
            }
            for ev in meter.each(&scene3d.events) {
                if !meter.charge(ev.name.len().max(1)) {
                    return false;
                }
                if let Some(action) = &ev.action && !charge_press_clone(meter, action) {
                    return false;
                }
            }
            for path in meter.each(scene3d.models.iter()) {
                if !meter.charge(path.len().max(1)) {
                    return false;
                }
            }
            for path in meter.each(scene3d.materials.iter()) {
                if !meter.charge(path.len().max(1)) {
                    return false;
                }
            }
            for pic in meter.each(&scene3d.images) {
                if !meter.charge(pic.path.len().max(1)) {
                    return false;
                }
            }
            for path in meter.each(scene3d.audio.iter()) {
                if !meter.charge(path.len().max(1)) {
                    return false;
                }
            }
        }
        if let Some(app) = &el.app {
            for text in [
                &app.host_module_tag,
                &app.hatch,
                &app.popover,
                &app.popover_target,
                &app.command_for,
                &app.command,
            ] {
                if let Some(s) = text && !meter.charge(s.len().max(1)) {
                    return false;
                }
            }
            for attr in meter.each(&app.data_attrs) {
                if !meter.charge(attr.name.text.len().max(1))
                    || !meter.charge(attr.binding_key.len().max(1))
                    || !charge_shown_clone(meter, &attr.value)
                {
                    return false;
                }
            }
            for ev in meter.each(&app.events) {
                if !charge_press_clone(meter, &ev.press) {
                    return false;
                }
            }
        }
        if let Some(svg) = &el.svg {
            parts.extend(meter.each(&svg.parts));
        }
        if let Some(drawn) = &el.part {
            parts.extend(meter.each(&drawn.parts));
        }
        if meter.out() {
            return false;
        }
    }
    !meter.out()
}

fn charge_view_nodes_clone(meter: &Meter, nodes: &[ViewNode]) -> bool {
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    if meter.out() {
        return false;
    }
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match node {
            ViewNode::Element(el) => {
                if !charge_element_clone(meter, el) {
                    return false;
                }
                stack.extend(meter.each(&el.children));
            }
            ViewNode::Use(used) => {
                for fill in meter.each(&used.fills) {
                    if !charge_fill_clone(meter, fill) {
                        return false;
                    }
                }
                if let Some((_, fills)) = &used.slot_fill {
                    for fill in meter.each(fills) {
                        if !charge_fill_clone(meter, fill) {
                            return false;
                        }
                    }
                }
                for attr in meter.each(&used.attributes) {
                    if !charge_attribute_clone(meter, attr) {
                        return false;
                    }
                }
                stack.extend(meter.each(&used.children));
                for sf in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&sf.nodes));
                }
            }
            ViewNode::For(row) => {
                if !charge_expr_clone(meter, &row.list) || !charge_expr_clone(meter, &row.key) {
                    return false;
                }
                for fill in meter.each(&row.row.fills) {
                    if !charge_fill_clone(meter, fill) {
                        return false;
                    }
                }
                for attr in meter.each(&row.row.attributes) {
                    if !charge_attribute_clone(meter, attr) {
                        return false;
                    }
                }
                if row.inline {
                    stack.extend(meter.each(&row.body));
                } else {
                    stack.extend(meter.each(&row.row.children));
                    for sf in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&sf.nodes));
                    }
                }
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                if !charge_expr_clone(meter, condition) {
                    return false;
                }
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                if !charge_expr_clone(meter, arm) {
                    return false;
                }
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::Children { fallback, .. } => {
                stack.extend(meter.each(fallback));
            }
        }
        if meter.out() {
            return false;
        }
    }
    !meter.out()
}

#[derive(Clone, PartialEq, Eq)]
enum ParentLayout {
    None,
    Stack { floats_first: bool },
    FlexRow,
    FlexCol,
    FlexDynamic,
    NonFlex,
}

#[derive(Clone, PartialEq, Eq)]
struct SlotPlacementSig {
    has_dynamic_color: bool,
    color_key: Option<String>,
    scheme: Option<Scheme>,
    parent_layout: ParentLayout,
}

/// Whether `receiver` (directly or through transitive slot forwarding) needs
/// use-site specialization rather than a single shared `RegionKind::Children`:
/// - any `children` placement sits under a dynamic `color=` (receiver state,
///   derive, prop, disabled or conditional style), or
/// - two or more `children` placements have differing color, scheme, or parent
///   layout contexts (`row` vs `column` for `spacer`, `stack` floating, etc.).
fn receiver_needs_specialization(program: &Checked, meter: &Meter, receiver: usize) -> bool {
    let mut visited = Vec::new();
    let mut placements = Vec::new();
    collect_receiver_placements(program, meter, receiver, &mut visited, &mut placements);
    if meter.each(&placements).any(|p| p.has_dynamic_color) {
        return true;
    }
    let Some(first) = placements.first() else {
        return false;
    };
    meter.each(placements.iter().skip(1)).any(|p| p != first)
}

fn collect_receiver_placements(
    program: &Checked,
    meter: &Meter,
    comp_idx: usize,
    visited: &mut Vec<usize>,
    out: &mut Vec<SlotPlacementSig>,
) {
    meter.charge(visited.len().saturating_add(1));
    if visited.contains(&comp_idx) || visited.len() > program.max_view_depth() as usize {
        return;
    }
    let Some(comp) = program.components.get(comp_idx) else { return };
    visited.push(comp_idx);
    scan_receiver_placements(program, meter, &comp.view, None, false, None, None, visited, out);
    visited.pop();
}

#[allow(clippy::too_many_arguments)]
fn scan_receiver_placements<'p>(
    program: &'p Checked,
    meter: &Meter,
    nodes: &'p [ViewNode],
    cur_parent: Option<&'p ElementDecl>,
    cur_floats: bool,
    cur_color: Option<&'p AttributeDecl>,
    cur_scheme: Option<Scheme>,
    visited: &mut Vec<usize>,
    out: &mut Vec<SlotPlacementSig>,
) {
    let stack = cur_parent.is_some_and(|el| el.tag.text == words::STACK);
    let pinned = |attributes: &[AttributeDecl]| {
        meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
    };
    let flow = if stack {
        meter.each(nodes).position(|node| match node {
            ViewNode::Element(element) => !pinned(&element.attributes),
            ViewNode::Use(used) => !pinned(&used.attributes),
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => false,
        })
    } else {
        None
    };
    let node_floats = if stack { flow.is_some() } else { cur_floats };
    for node in meter.each(nodes) {
        match node {
            ViewNode::Children { .. } => {
                out.push(placement_sig(program, meter, cur_parent, node_floats, cur_color, cur_scheme));
            }
            ViewNode::Element(el) => {
                let next_color = meter.each(&el.attributes).find(|a| a.name.text == "color").or(cur_color);
                let next_scheme = el.scheme.or(cur_scheme);
                scan_receiver_placements(program, meter, &el.children, Some(el), false, next_color, next_scheme, visited, out);
            }
            ViewNode::If { then, otherwise, .. } => {
                let side_floats = stack || cur_floats;
                scan_receiver_placements(program, meter, core::slice::from_ref(then.as_ref()), cur_parent, side_floats, cur_color, cur_scheme, visited, out);
                if let Some(otherwise) = otherwise {
                    scan_receiver_placements(program, meter, core::slice::from_ref(otherwise.as_ref()), cur_parent, side_floats, cur_color, cur_scheme, visited, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                let side_floats = stack || cur_floats;
                for case in meter.each(cases) {
                    scan_receiver_placements(program, meter, core::slice::from_ref(&case.shows), cur_parent, side_floats, cur_color, cur_scheme, visited, out);
                }
            }
            ViewNode::Use(used) => {
                if nodes_have_children_placeholder(meter, &used.children) {
                    let mut inner_placements = Vec::new();
                    scan_receiver_placements(program, meter, &used.children, None, false, None, None, visited, &mut inner_placements);
                    let mut target_placements = Vec::new();
                    collect_receiver_placements(program, meter, used.component.0, visited, &mut target_placements);
                    let outer_sig = placement_sig(program, meter, cur_parent, node_floats, cur_color, used.scheme.or(cur_scheme));
                    for inner in meter.each(&inner_placements) {
                        for target in meter.each(&target_placements) {
                            let has_dynamic_color = inner.has_dynamic_color || target.has_dynamic_color || outer_sig.has_dynamic_color;
                            let color_key = inner.color_key.clone().or_else(|| target.color_key.clone()).or_else(|| outer_sig.color_key.clone());
                            let scheme = inner.scheme.or(target.scheme).or(outer_sig.scheme);
                            let parent_layout = if inner.parent_layout != ParentLayout::None {
                                inner.parent_layout.clone()
                            } else if target.parent_layout != ParentLayout::None {
                                target.parent_layout.clone()
                            } else {
                                outer_sig.parent_layout.clone()
                            };
                            out.push(SlotPlacementSig {
                                has_dynamic_color,
                                color_key,
                                scheme,
                                parent_layout,
                            });
                        }
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    if nodes_have_children_placeholder(meter, &row.body) {
                        scan_receiver_placements(program, meter, &row.body, None, false, None, None, visited, out);
                    }
                } else if nodes_have_children_placeholder(meter, &row.row.children) {
                    let mut inner_placements = Vec::new();
                    scan_receiver_placements(program, meter, &row.row.children, None, false, None, None, visited, &mut inner_placements);
                    let mut target_placements = Vec::new();
                    collect_receiver_placements(program, meter, row.row.component.0, visited, &mut target_placements);
                    for inner in meter.each(&inner_placements) {
                        for target in meter.each(&target_placements) {
                            let has_dynamic_color = inner.has_dynamic_color || target.has_dynamic_color;
                            let color_key = inner.color_key.clone().or_else(|| target.color_key.clone());
                            let scheme = inner.scheme.or(target.scheme);
                            let parent_layout = if inner.parent_layout != ParentLayout::None {
                                inner.parent_layout.clone()
                            } else {
                                target.parent_layout.clone()
                            };
                            out.push(SlotPlacementSig {
                                has_dynamic_color,
                                color_key,
                                scheme,
                                parent_layout,
                            });
                        }
                    }
                }
            }
        }
    }
}

fn placement_sig(
    program: &Checked,
    meter: &Meter,
    parent: Option<&ElementDecl>,
    floats_first: bool,
    color: Option<&AttributeDecl>,
    scheme: Option<Scheme>,
) -> SlotPlacementSig {
    let (has_dynamic_color, color_key) = match color {
        None => (false, None),
        Some(attr) if attr.disabled.is_some() => (true, None),
        Some(attr) => {
            if let Some(Environed::Color(colors)) = attr.value.environed(&program.tokens) {
                let key = format!("tok:{}:{}", colors.of(Scheme::Light), colors.of(Scheme::Dark));
                meter.charge(key.len());
                (false, Some(key))
            } else if let Shown::Fixed(expr) = &attr.value
                && let Some(primer_plan::Value::Text(ref text)) = super::semantics::written(meter, expr)
            {
                let key = format!("lit:{text}");
                meter.charge(key.len());
                (false, Some(key))
            } else {
                (true, None)
            }
        }
    };
    let parent_layout = match parent {
        None => ParentLayout::None,
        Some(el) if el.tag.text == words::STACK => ParentLayout::Stack { floats_first },
        Some(el) => match super::view::direction(meter, el) {
            None => ParentLayout::NonFlex,
            Some(None) => ParentLayout::FlexDynamic,
            Some(Some(dir)) if dir.starts_with("row") => ParentLayout::FlexRow,
            Some(Some(_)) => ParentLayout::FlexCol,
        },
    };
    SlotPlacementSig {
        has_dynamic_color,
        color_key,
        scheme,
        parent_layout,
    }
}

/// Inspects direct `ViewNode::Children` placements inside a forwarding slot
/// fill's already-lowered view using [`placement_sig`], returning
/// `(has_local_color, uniform_scheme, needs_carrier)`:
/// - `has_local_color`: any direct `children` sits under an element setting
///   `color=` (so the fill must NOT blindly pass through outer color).
/// - `uniform_scheme`: when all direct `children` share one fixed
///   `color-scheme=` without a local `color=`, the fill is named
///   `$slot_scheme_dark_*` / `$slot_scheme_light_*` with zero extra nesting
///   depth and forwards outer color while supplying its fixed scheme.
/// - `needs_carrier`: any direct `children` sits under a dynamic `color=`
///   (`Bound`, `Chosen`, or `:disabled` style), or two direct `children`
///   placements have differing canonical color/scheme signatures (requiring
///   per-placement `$slot_ctx_*` carriers).
fn slot_children_local_context(program: &Checked, meter: &Meter, nodes: &[ViewNode]) -> (bool, Option<Scheme>, bool) {
    let mut stack: Vec<(&ViewNode, Option<&AttributeDecl>, Option<Scheme>)> = meter
        .each(nodes.iter().rev())
        .map(|node| (node, None, None))
        .collect();
    let mut has_local_color = false;
    let mut needs_carrier = false;
    let mut first_sig: Option<SlotPlacementSig> = None;
    // unmetered: each node pushed once after being metered
    while let Some((node, cur_color, cur_scheme)) = stack.pop() {
        match node {
            ViewNode::Children { .. } => {
                let sig = placement_sig(program, meter, None, false, cur_color, cur_scheme);
                if sig.has_dynamic_color || sig.color_key.is_some() {
                    has_local_color = true;
                }
                if sig.has_dynamic_color {
                    needs_carrier = true;
                }
                match &first_sig {
                    None => first_sig = Some(sig),
                    Some(first) if *first != sig => needs_carrier = true,
                    Some(_) => {}
                }
            }
            ViewNode::Element(el) => {
                let next_color = meter.each(&el.attributes).find(|a| a.name.text == "color").or(cur_color);
                let next_scheme = el.scheme.or(cur_scheme);
                for child in meter.each(el.children.iter().rev()) {
                    stack.push((child, next_color, next_scheme));
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                if let Some(otherwise) = otherwise {
                    stack.push((otherwise, cur_color, cur_scheme));
                }
                stack.push((then, cur_color, cur_scheme));
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter().rev()) {
                    stack.push((&case.shows, cur_color, cur_scheme));
                }
            }
            ViewNode::Use(_) | ViewNode::For(_) => {}
        }
    }
    let uniform_scheme = first_sig.and_then(|sig| sig.scheme);
    (has_local_color, uniform_scheme, needs_carrier)
}

fn nodes_have_children_placeholder(meter: &Meter, nodes: &[ViewNode]) -> bool {
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Children { .. } => return true,
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                stack.extend(meter.each(&used.children));
                for sf in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&sf.nodes));
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    stack.extend(meter.each(&row.body));
                } else {
                    stack.extend(meter.each(&row.row.children));
                    for sf in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&sf.nodes));
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn replace_children_with_use(
    meter: &Meter,
    nodes: &mut [ViewNode],
    fill_id: ComponentId,
    fill_name: &str,
    forward_fills: &[Fill],
    forward_children: bool,
    in_use_children: bool,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
) -> bool {
    let mut replaced = false;
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Children { span, .. } => {
                let span = *span;
                meter.charge(fill_name.len().saturating_add(forward_fills.len()));
                *node = ViewNode::Use(UseDecl {
                    span,
                    name: Name {
                        span,
                        text: fill_name.to_owned(),
                    },
                    component: fill_id,
                    id: None,
                    shared_element: None,
                    fills: forward_fills.to_vec(),
                    attributes: Vec::new(),
                    scheme: None,
                    server: false,
                    children: if forward_children {
                        vec![ViewNode::Children { span, slot: None, fallback: Vec::new() }]
                    } else {
                        Vec::new()
                    },
                    named_slots: Vec::new(),
                    overrides: Vec::new(),
                    slot_fill: None,
                    slot_target: Some(fill_id),
                    named_slot_targets: Vec::new(),
                    placement_carrier: false,
                });
                if !in_use_children {
                    direct_slot_uses.push((span, fill_id));
                }
                replaced = true;
            }
            ViewNode::Element(el) => {
                if replace_children_with_use(meter, &mut el.children, fill_id, fill_name, forward_fills, forward_children, in_use_children, direct_slot_uses, forward_use_spans) {
                    replaced = true;
                }
            }
            ViewNode::Use(used) => {
                let had = replace_children_with_use(meter, &mut used.children, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans);
                if had {
                    if !in_use_children {
                        forward_use_spans.push(used.span);
                    }
                    replaced = true;
                }
            }
            ViewNode::For(row) => {
                let had = if row.inline {
                    replace_children_with_use(meter, &mut row.body, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans)
                } else {
                    replace_children_with_use(meter, &mut row.row.children, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans)
                };
                if had {
                    if !in_use_children {
                        forward_use_spans.push(row.span);
                    }
                    replaced = true;
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                if replace_children_with_use(meter, core::slice::from_mut(then.as_mut()), fill_id, fill_name, forward_fills, forward_children, in_use_children, direct_slot_uses, forward_use_spans) {
                    replaced = true;
                }
                if let Some(otherwise) = otherwise
                    && replace_children_with_use(meter, core::slice::from_mut(otherwise.as_mut()), fill_id, fill_name, forward_fills, forward_children, in_use_children, direct_slot_uses, forward_use_spans)
                {
                    replaced = true;
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    if replace_children_with_use(meter, core::slice::from_mut(case.shows.as_mut()), fill_id, fill_name, forward_fills, forward_children, in_use_children, direct_slot_uses, forward_use_spans) {
                        replaced = true;
                    }
                }
            }
        }
    }
    replaced
}

fn collect_slot_target_uses(
    meter: &Meter,
    base_components: usize,
    extra: &[ComponentDecl],
    nodes: &[ViewNode],
    out: &mut Vec<(Span, ComponentId)>,
) {
    let carries_slot_target = |comp: ComponentId| -> bool {
        comp.0
            .checked_sub(base_components)
            .and_then(|idx| extra.get(idx))
            .is_some_and(|c| !c.slot_uses.is_empty())
    };
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                if used.slot_target.is_some()
                    || !used.named_slot_targets.is_empty()
                    || carries_slot_target(used.component)
                    || used.slot_fill.as_ref().is_some_and(|(fill, _)| carries_slot_target(*fill))
                {
                    out.push((used.span, used.component));
                }
            }
            ViewNode::For(row) => {
                if row.row.slot_target.is_some()
                    || !row.row.named_slot_targets.is_empty()
                    || carries_slot_target(row.row.component)
                    || row.row.slot_fill.as_ref().is_some_and(|(fill, _)| carries_slot_target(*fill))
                {
                    out.push((row.span, row.row.component));
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

fn collect_forwarded_slot_uses(meter: &Meter, nodes: &[ViewNode], spans: &[Span], out: &mut Vec<(Span, ComponentId)>) {
    let mut stack: Vec<&ViewNode> = meter.each(nodes).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                if meter.each(spans).any(|s| *s == used.span) {
                    out.push((used.span, used.component));
                }
            }
            ViewNode::For(row) => {
                if meter.each(spans).any(|s| *s == row.span) {
                    out.push((row.span, row.row.component));
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

trait ExprMutVisitor {
    fn visit_expr(&mut self, expr: &mut Expr) -> bool;
    fn visit_element_content(&mut self, _el_span: Span, content: &mut Content) {
        self.visit_content(content);
    }
    fn visit_content(&mut self, content: &mut Content);
    fn visit_shown(&mut self, shown: &mut Shown);
    fn visit_attribute(&mut self, attr: &mut AttributeDecl) {
        self.visit_shown(&mut attr.value);
        if let Some(disabled) = &mut attr.disabled {
            self.visit_shown(disabled);
        }
    }
    fn visit_press(&mut self, press: &mut Press);
    fn visit_fill(&mut self, fill: &mut Fill);
}

fn walk_element_fields_mut(meter: &Meter, el: &mut ElementDecl, v: &mut impl ExprMutVisitor) {
    if let Some(content) = &mut el.content {
        v.visit_element_content(el.span, content);
    }
    for attr in meter.each(el.attributes.iter_mut()) {
        v.visit_attribute(attr);
    }
    if let FaceDecl::Running { slant: Some(slant), .. } = &mut el.face {
        v.visit_attribute(slant);
    }
    for attr in meter.each(el.face_from.iter_mut()) {
        v.visit_attribute(attr);
    }
    for attr in meter.each(el.raw_border_widths.iter_mut()) {
        v.visit_attribute(attr);
    }
    for attr in meter.each(el.run_own_attributes.iter_mut()) {
        v.visit_attribute(attr);
    }
    if let Some(disabled) = &mut el.disabled {
        v.visit_shown(disabled);
    }
    if let Some(shared) = &mut el.shared_element {
        v.visit_shown(shared);
    }
    for press in [
        &mut el.press,
        &mut el.swiperight,
        &mut el.swipeleft,
        &mut el.swipeup,
        &mut el.swipedown,
        &mut el.animationend,
        &mut el.animationcue,
        &mut el.transitionend,
        &mut el.blur,
    ]
    .into_iter()
    .flatten()
    {
        v.visit_press(press);
    }
    if let Some(focus) = &mut el.focus {
        v.visit_content(focus);
    }
    if let Some(overlay) = &mut el.overlay
        && let Some(dismiss) = &mut overlay.dismiss
    {
        v.visit_press(dismiss);
    }
    if let Some(input) = &mut el.input {
        v.visit_element_content(el.span, &mut input.value);
        if let Some(placeholder) = &mut input.placeholder {
            v.visit_content(placeholder);
        }
        if let Some(change) = &mut input.change {
            v.visit_press(change);
        }
        if let Some(submit) = &mut input.submit {
            v.visit_press(submit);
        }
    }
    if let Some(scroll) = &mut el.scroll {
        if let Some(index) = &mut scroll.index {
            v.visit_content(index);
        }
        if let Some(scroll_to) = &mut scroll.scroll_to {
            v.visit_content(scroll_to);
        }
        if let Some(change) = &mut scroll.change {
            v.visit_press(change);
        }
    }
    if let Some(toggle) = &mut el.toggle {
        v.visit_content(&mut toggle.checked);
        if let Some(change) = &mut toggle.change {
            v.visit_press(change);
        }
    }
    if let Some(slider) = &mut el.slider {
        v.visit_content(&mut slider.value);
        v.visit_content(&mut slider.min);
        v.visit_content(&mut slider.max);
        if let Some(step) = &mut slider.step {
            v.visit_content(step);
        }
        if let Some(change) = &mut slider.change {
            v.visit_press(change);
        }
    }
    if let Some(progress) = &mut el.progress {
        v.visit_content(&mut progress.value);
        v.visit_content(&mut progress.max);
    }
    if let Some(select) = &mut el.select {
        v.visit_content(&mut select.value);
        if let Some(placeholder) = &mut select.placeholder {
            v.visit_content(placeholder);
        }
        if let Some(change) = &mut select.change {
            v.visit_press(change);
        }
    }
    if let Some(option) = &mut el.option {
        v.visit_content(&mut option.value);
        v.visit_content(&mut option.label);
    }
    if let Some(choices) = &mut el.picture_choices {
        v.visit_expr(&mut choices.expr);
    }
    if let Some(runtime) = &mut el.runtime_picture {
        v.visit_expr(&mut runtime.expr);
    }
    if let Some(video) = &mut el.video {
        match &mut video.source {
            crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                v.visit_expr(expr);
            }
            crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
        }
        if let Some(crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr)) = &mut video.poster {
            v.visit_expr(expr);
        }
        for shown in [
            &mut video.paused,
            &mut video.muted,
            &mut video.looping,
            &mut video.volume,
            &mut video.playback_rate,
            &mut video.current_time,
        ]
        .into_iter()
        .flatten()
        {
            v.visit_shown(shown);
        }
        for press in [
            &mut video.ended,
            &mut video.pause,
            &mut video.playing,
            &mut video.timeupdate,
            &mut video.durationchange,
        ]
        .into_iter()
        .flatten()
        {
            v.visit_press(press);
        }
    }
    if let Some(canvas) = &mut el.canvas {
        for input in meter.each(canvas.inputs.iter_mut()) {
            if let crate::checked::CanvasInputValue::Value(shown) = &mut input.value {
                v.visit_shown(shown);
            }
        }
        for ev in meter.each(canvas.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                v.visit_press(action);
            }
        }
    }
    if let Some(shader) = &mut el.shader {
        for shown in [&mut shader.paused, &mut shader.time_scale, &mut shader.resolution_scale, &mut shader.depth]
            .into_iter()
            .flatten()
        {
            v.visit_shown(shown);
        }
        for input in meter.each(shader.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => v.visit_shown(shown),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    v.visit_expr(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    for effect in meter.each(el.shader_effects.iter_mut()) {
        for shown in [
            &mut effect.enabled,
            &mut effect.max_sample_offset,
            &mut effect.paused,
            &mut effect.time_scale,
            &mut effect.resolution_scale,
        ]
        .into_iter()
        .flatten()
        {
            v.visit_shown(shown);
        }
        for input in meter.each(effect.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => v.visit_shown(shown),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    v.visit_expr(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(paint) = &mut el.shader_paint {
        for shown in [&mut paint.opacity, &mut paint.paused, &mut paint.time_scale].into_iter().flatten() {
            v.visit_shown(shown);
        }
        for input in meter.each(paint.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => v.visit_shown(shown),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    v.visit_expr(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(model) = &mut el.model3d {
        for shown in [
            &mut model.yaw,
            &mut model.pitch,
            &mut model.distance,
            &mut model.fov,
            &mut model.orbit,
            &mut model.auto_rotate,
            &mut model.exposure,
            &mut model.clip,
            &mut model.clip_time,
            &mut model.paused,
            &mut model.shadow,
        ]
        .into_iter()
        .flatten()
        {
            v.visit_shown(shown);
        }
    }
    if let Some(scene3d) = &mut el.scene3d {
        for shown in [
            &mut scene3d.paused,
            &mut scene3d.time_scale,
            &mut scene3d.exposure,
            &mut scene3d.resolution_scale,
        ]
        .into_iter()
        .flatten()
        {
            v.visit_shown(shown);
        }
        if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &mut scene3d.environment {
            v.visit_expr(expr);
        }
        for input in meter.each(scene3d.inputs.iter_mut()) {
            if let crate::checked::Scene3dInputValue::Value(shown) = &mut input.value {
                v.visit_shown(shown);
            }
        }
        for ev in meter.each(scene3d.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                v.visit_press(action);
            }
        }
    }
    if let Some(app) = &mut el.app {
        for attr in meter.each(app.data_attrs.iter_mut()) {
            v.visit_shown(&mut attr.value);
        }
        for ev in meter.each(app.events.iter_mut()) {
            v.visit_press(&mut ev.press);
        }
    }
    if let Some(svg) = &mut el.svg {
        for part in meter.each(svg.parts.iter_mut()) {
            walk_element_fields_mut(meter, part, v);
        }
    }
    if let Some(drawn) = &mut el.part {
        for part in meter.each(drawn.parts.iter_mut()) {
            walk_element_fields_mut(meter, part, v);
        }
    }
}

fn fold_has_slot_in_component(
    comp: &mut ComponentDecl,
    filled: &BTreeSet<Option<String>>,
    matched_exprs: &mut Vec<Option<Expr>>,
    matched_extract: &mut Vec<Option<MatchedExtract>>,
    meter: &Meter,
) -> (HashMap<Span, String>, HashSet<Span>) {
    let mut folder = HasSlotFolder {
        meter,
        filled,
        matched_exprs,
        matched_extract,
        matched_remap: HashMap::new(),
        folded_text: HashMap::new(),
        folded_cond_spans: HashSet::new(),
    };
    for state in meter.each(comp.states.iter_mut()) {
        folder.visit_expr(&mut state.value);
    }
    for derive in meter.each(comp.derives.iter_mut()) {
        folder.visit_expr(&mut derive.value);
    }
    for action in meter.each(comp.actions.iter_mut()) {
        folder.fold_steps(&mut action.steps);
    }
    for read in meter.each(comp.reads.iter_mut()) {
        for arg in meter.each(read.arguments.iter_mut()) {
            folder.visit_expr(&mut arg.value);
        }
        if let Some(when) = &mut read.when {
            folder.visit_expr(when);
        }
    }
    for task in meter.each(comp.tasks.iter_mut()) {
        folder.visit_expr(&mut task.when);
        if let Some(key) = &mut task.key {
            folder.visit_expr(key);
        }
        folder.visit_expr(&mut task.waits);
        folder.visit_expr(&mut task.open);
    }
    folder.fold_nodes(&mut comp.view);
    comp.uses_has_slot = false;
    (folder.folded_text, folder.folded_cond_spans)
}

struct HasSlotFolder<'a> {
    meter: &'a Meter,
    filled: &'a BTreeSet<Option<String>>,
    matched_exprs: &'a mut Vec<Option<Expr>>,
    matched_extract: &'a mut Vec<Option<MatchedExtract>>,
    matched_remap: HashMap<usize, usize>,
    folded_text: HashMap<Span, String>,
    folded_cond_spans: HashSet<Span>,
}

impl<'a> HasSlotFolder<'a> {
    fn fold_nodes(&mut self, nodes: &mut [ViewNode]) {
        for node in self.meter.each(nodes.iter_mut()) {
            match node {
                ViewNode::Element(el) => {
                    walk_element_fields_mut(self.meter, el, self);
                    self.fold_nodes(&mut el.children);
                }
                ViewNode::Use(used) => self.fold_use(used),
                ViewNode::For(row) => {
                    self.visit_expr(&mut row.list);
                    self.visit_expr(&mut row.key);
                    if row.inline {
                        self.fold_nodes(&mut row.body);
                    } else {
                        self.fold_use(&mut row.row);
                    }
                }
                ViewNode::If { span, condition, then, otherwise, .. } => {
                    if self.visit_expr(condition) {
                        self.folded_cond_spans.insert(*span);
                    }
                    self.fold_nodes(core::slice::from_mut(then.as_mut()));
                    if let Some(other) = otherwise {
                        self.fold_nodes(core::slice::from_mut(other.as_mut()));
                    }
                }
                ViewNode::Match { span, arm, cases, .. } => {
                    if self.visit_expr(arm) {
                        self.folded_cond_spans.insert(*span);
                    }
                    if let ExprKind::Match { cases: arm_cases, .. } = &mut arm.kind {
                        for arm_case in self.meter.each(arm_cases.iter_mut()) {
                            if let Some(id) = &mut arm_case.declares {
                                self.remap_matched_id(id);
                            }
                            for (id, _) in self.meter.each(arm_case.bindings.iter_mut()) {
                                self.remap_matched_id(id);
                            }
                        }
                    }
                    for case in self.meter.each(cases.iter_mut()) {
                        self.fold_nodes(core::slice::from_mut(case.shows.as_mut()));
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    self.fold_nodes(fallback);
                }
            }
        }
    }

    fn fold_use(&mut self, used: &mut UseDecl) {
        for fill in self.meter.each(used.fills.iter_mut()) {
            self.visit_fill(fill);
        }
        if let Some((_, slot_fills)) = &mut used.slot_fill {
            for fill in self.meter.each(slot_fills.iter_mut()) {
                self.visit_fill(fill);
            }
        }
        for attr in self.meter.each(used.attributes.iter_mut()) {
            self.visit_attribute(attr);
        }
        if let Some(shared) = &mut used.shared_element {
            self.visit_shown(shared);
        }
        self.fold_nodes(&mut used.children);
        for sf in self.meter.each(used.named_slots.iter_mut()) {
            self.fold_nodes(&mut sf.nodes);
        }
        for ov in self.meter.each(used.overrides.iter_mut()) {
            for attr in self.meter.each(ov.attributes.iter_mut()) {
                self.visit_attribute(attr);
            }
            if let Some(press) = &mut ov.press {
                self.visit_press(press);
            }
        }
    }

    fn fold_steps(&mut self, steps: &mut Vec<ActionStep>) {
        let input = core::mem::take(steps);
        let mut out = Vec::with_capacity(input.len());
        for mut step in self.meter.each(input) {
            match &mut step {
                ActionStep::Assign { value, .. } | ActionStep::Let { value, .. } => {
                    self.visit_expr(value);
                }
                ActionStep::If { condition, then, otherwise, .. } => {
                    let cond_folded = self.visit_expr(condition);
                    self.fold_steps(then);
                    if let Some(other) = otherwise {
                        self.fold_steps(other);
                    }
                    if cond_folded && let ExprKind::Boolean(b) = condition.kind {
                        if b {
                            out.extend(self.meter.each(core::mem::take(then)));
                        } else if let Some(other) = otherwise.take() {
                            out.extend(self.meter.each(other));
                        }
                        continue;
                    }
                }
                ActionStep::Match { subject, cases, .. } => {
                    self.visit_expr(subject);
                    for case in self.meter.each(cases.iter_mut()) {
                        self.fold_steps(&mut case.steps);
                    }
                }
                ActionStep::SendInto { arguments, .. } | ActionStep::Send { arguments, .. } => {
                    for arg in self.meter.each(arguments.iter_mut()) {
                        self.visit_expr(&mut arg.value);
                    }
                }
                ActionStep::Action { arguments, .. } | ActionStep::Prop { arguments, .. } => {
                    for arg in self.meter.each(arguments.iter_mut()) {
                        self.visit_expr(arg);
                    }
                }
                ActionStep::Haptic { preset, intensity, .. } => {
                    self.visit_expr(preset);
                    if let Some(intensity) = intensity {
                        self.visit_expr(intensity);
                    }
                }
                ActionStep::Request { .. } | ActionStep::Clear { .. } | ActionStep::Refresh { .. } | ActionStep::Fire { .. } => {}
            }
            out.push(step);
        }
        *steps = out;
    }

    fn remap_matched_id(&mut self, id: &mut usize) -> bool {
        let old = *id;
        if let Some(&mapped) = self.matched_remap.get(&old) {
            *id = mapped;
            return mapped != old;
        }
        let Some(Some(subj)) = self.matched_exprs.get(old) else {
            return false;
        };
        let mut cloned = subj.clone();
        if !charge_expr_clone(self.meter, &cloned) {
            return false;
        }
        let new_id = self.matched_exprs.len();
        self.matched_exprs.push(None);
        if self.matched_extract.len() < new_id {
            self.meter.charge(new_id.saturating_sub(self.matched_extract.len()));
            self.matched_extract.resize(new_id, None);
        }
        let extract = self.matched_extract.get(old).cloned().flatten();
        self.matched_extract.push(extract);
        self.matched_remap.insert(old, new_id);
        self.visit_expr(&mut cloned);
        if let Some(slot) = self.matched_exprs.get_mut(new_id) {
            *slot = Some(cloned);
        }
        *id = new_id;
        true
    }
}

impl ExprMutVisitor for HasSlotFolder<'_> {
    fn visit_element_content(&mut self, el_span: Span, content: &mut Content) {
        let changed = match content {
            Content::Fixed(expr) | Content::Bound(expr) => self.visit_expr(expr),
        };
        if changed {
            let expr = match content {
                Content::Fixed(expr) | Content::Bound(expr) => expr,
            };
            if let ExprKind::Text(ref text) = expr.kind {
                self.meter.charge(text.len().saturating_add(1));
                self.folded_text.insert(el_span, text.clone());
                if let Content::Bound(bound) = content {
                    let moved = core::mem::replace(
                        bound,
                        Expr { span: bound.span, ty: Ty::Text, kind: ExprKind::None },
                    );
                    *content = Content::Fixed(moved);
                }
            }
        }
    }

    fn visit_content(&mut self, content: &mut Content) {
        match content {
            Content::Fixed(expr) | Content::Bound(expr) => {
                self.visit_expr(expr);
            }
        }
    }

    fn visit_shown(&mut self, shown: &mut Shown) {
        match shown {
            Shown::Fixed(expr) | Shown::Bound(expr) => {
                self.visit_expr(expr);
            }
            Shown::Chosen { condition, then, otherwise } => {
                let cond_folded = self.visit_expr(condition);
                self.visit_shown(then);
                self.visit_shown(otherwise);
                if cond_folded && let ExprKind::Boolean(b) = condition.kind {
                    let chosen = if b {
                        core::mem::replace(then.as_mut(), Shown::Keyword(String::new()))
                    } else {
                        core::mem::replace(otherwise.as_mut(), Shown::Keyword(String::new()))
                    };
                    *shown = chosen;
                }
            }
            _ => {}
        }
    }

    fn visit_press(&mut self, press: &mut Press) {
        match press {
            Press::Action { arguments, .. } | Press::Prop { arguments, .. } => {
                for arg in self.meter.each(arguments.iter_mut()) {
                    self.visit_expr(arg);
                }
            }
        }
    }

    fn visit_fill(&mut self, fill: &mut Fill) {
        match fill {
            Fill::Value(expr) => {
                self.visit_expr(expr);
            }
            Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
                for arg in self.meter.each(leading.iter_mut()) {
                    self.visit_expr(arg);
                }
            }
            Fill::Request { .. } => {}
        }
    }

    fn visit_expr(&mut self, expr: &mut Expr) -> bool {
        if !self.meter.charge(1) {
            return false;
        }
        // Consult the single shared slot evaluator (`checked::eval_slot_const`)
        // before mutating `expr`:
        // - `Some((val, true))` means `expr` reduces to a concrete constant AND
        //   `has_slot` actually participated -> fold directly.
        // - `Some((_, false))` means `expr` is constant WITHOUT `has_slot`
        //   participation (e.g. `true ? "no" : (has_slot(a) ? ...)`): still
        //   recurse so no `Call::HasSlot` survives in dead branches, but never
        //   fold THIS node and return `false`.
        let foldable = matches!(
            &expr.kind,
            ExprKind::Call(Call::HasSlot(_))
                | ExprKind::Not(_)
                | ExprKind::Binary {
                    operator: Operator::And | Operator::Or | Operator::Equal | Operator::NotEqual,
                    ..
                }
                | ExprKind::If { .. }
                | ExprKind::Template(_)
                | ExprKind::Match { .. }
        );
        let const_without_slot = if foldable {
            let lookup = |slot: &Option<String>| Some(self.filled.contains(slot));
            match eval_slot_const(expr, &lookup, Some(self.meter), 0) {
                Some((val, true)) => {
                    match val {
                        SlotConst::Bool(b) => expr.kind = ExprKind::Boolean(b),
                        SlotConst::Number(n) => expr.kind = ExprKind::Number(n),
                        SlotConst::Text(s) => expr.kind = ExprKind::Text(s),
                        SlotConst::None => expr.kind = ExprKind::None,
                        SlotConst::Enum(of, value) => {
                            expr.kind = ExprKind::Read(Read::Value { of, value });
                        }
                    }
                    return true;
                }
                Some((_, false)) => true,
                None => false,
            }
        } else {
            false
        };

        let mut changed = false;
        match &mut expr.kind {
            ExprKind::Call(Call::HasSlot(slot)) => {
                expr.kind = ExprKind::Boolean(self.filled.contains(slot));
                return true;
            }
            ExprKind::Read(Read::Matched(id)) => {
                self.remap_matched_id(id);
                return false;
            }
            ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::Text(_)
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::Read(_)
            | ExprKind::Refused => return false,
            ExprKind::Template(parts) => {
                for part in self.meter.each(parts.iter_mut()) {
                    if let Part::Value(v) = part {
                        changed |= self.visit_expr(v);
                    }
                }
            }
            ExprKind::List(items) => {
                for item in self.meter.each(items.iter_mut()) {
                    changed |= self.visit_expr(item);
                }
            }
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. }
            | ExprKind::As(of) => {
                changed |= self.visit_expr(of);
            }
            ExprKind::Index { of, index } => {
                changed |= self.visit_expr(of);
                changed |= self.visit_expr(index);
            }
            ExprKind::Binary { operator, left, right } => {
                let lc = self.visit_expr(left);
                let rc = self.visit_expr(right);
                changed = lc || rc;
                if !const_without_slot && changed {
                    match operator {
                        Operator::And => {
                            if (lc && matches!(left.kind, ExprKind::Boolean(false)))
                                || (rc && matches!(right.kind, ExprKind::Boolean(false)))
                            {
                                expr.kind = ExprKind::Boolean(false);
                            } else if lc && matches!(left.kind, ExprKind::Boolean(true)) {
                                let r = core::mem::replace(
                                    right.as_mut(),
                                    Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                                );
                                *expr = r;
                            } else if rc && matches!(right.kind, ExprKind::Boolean(true)) {
                                let l = core::mem::replace(
                                    left.as_mut(),
                                    Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                                );
                                *expr = l;
                            }
                        }
                        Operator::Or => {
                            if (lc && matches!(left.kind, ExprKind::Boolean(true)))
                                || (rc && matches!(right.kind, ExprKind::Boolean(true)))
                            {
                                expr.kind = ExprKind::Boolean(true);
                            } else if lc && matches!(left.kind, ExprKind::Boolean(false)) {
                                let r = core::mem::replace(
                                    right.as_mut(),
                                    Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                                );
                                *expr = r;
                            } else if rc && matches!(right.kind, ExprKind::Boolean(false)) {
                                let l = core::mem::replace(
                                    left.as_mut(),
                                    Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                                );
                                *expr = l;
                            }
                        }
                        _ => {}
                    }
                }
            }
            ExprKind::If { condition, then, otherwise } => {
                let cc = self.visit_expr(condition);
                let tc = self.visit_expr(then);
                let oc = self.visit_expr(otherwise);
                changed = cc || tc || oc;
                if !const_without_slot && cc && let ExprKind::Boolean(b) = condition.kind {
                    let chosen = if b {
                        core::mem::replace(
                            then.as_mut(),
                            Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                        )
                    } else {
                        core::mem::replace(
                            otherwise.as_mut(),
                            Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                        )
                    };
                    *expr = chosen;
                }
            }
            ExprKind::Match { value, cases } => {
                let vc = self.visit_expr(value);
                let mut case_changed = false;
                for case in self.meter.each(cases.iter_mut()) {
                    case_changed |= self.visit_expr(&mut case.value);
                }
                changed = vc || case_changed;
                if !const_without_slot
                    && vc
                    && let Some(val) = slot_const_of_literal(value)
                    && let Some(idx) = match_slot_case(cases, &val, Some(self.meter))
                    && let Some(case) = cases.get_mut(idx)
                {
                    let chosen = core::mem::replace(
                        &mut case.value,
                        Expr { span: expr.span, ty: expr.ty.clone(), kind: ExprKind::None },
                    );
                    *expr = chosen;
                }
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => {
                    for arg in self.meter.each(arguments.iter_mut()) {
                        changed |= self.visit_expr(&mut arg.value);
                    }
                }
                Call::Shape { spread, fields, .. } => {
                    if let Some(base) = spread.as_deref_mut() {
                        changed |= self.visit_expr(base);
                    }
                    for field in self.meter.each(fields.iter_mut()) {
                        if let crate::checked::ShapeField::Explicit(e) = field {
                            changed |= self.visit_expr(e);
                        }
                    }
                }
                Call::TaggedVariant { arguments, .. } => {
                    for arg in self.meter.each(arguments.iter_mut()) {
                        changed |= self.visit_expr(arg);
                    }
                }
                Call::Since(of)
                | Call::Valid { of, .. }
                | Call::Problem { of, .. }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => {
                    changed |= self.visit_expr(of);
                }
                Call::BuiltinParseDigits { text, width } => {
                    changed |= self.visit_expr(text);
                    changed |= self.visit_expr(width);
                }
                Call::BuiltinMap { list, body, .. }
                | Call::BuiltinFilter { list, body, .. }
                | Call::BuiltinFind { list, body, .. }
                | Call::BuiltinAny { list, body, .. }
                | Call::BuiltinAll { list, body, .. }
                | Call::BuiltinCount { list, body, .. } => {
                    changed |= self.visit_expr(list);
                    changed |= self.visit_expr(body);
                }
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    changed |= self.visit_expr(list);
                    changed |= self.visit_expr(value);
                }
                Call::Router(router) => match router {
                    RouterCall::New => {}
                    RouterCall::Path { values, .. } => {
                        for v in self.meter.each(values.iter_mut()) {
                            changed |= self.visit_expr(v);
                        }
                    }
                    RouterCall::Change { router, place, .. } => {
                        changed |= self.visit_expr(router);
                        if let Some(place) = place {
                            changed |= self.visit_expr(place);
                        }
                    }
                    RouterCall::Top { router } | RouterCall::Depth { router } => {
                        changed |= self.visit_expr(router);
                    }
                    RouterCall::Query { entry, .. } => {
                        changed |= self.visit_expr(entry);
                    }
                },
                Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => {}
            },
        }
        !const_without_slot && changed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ValueKey {
    Prop(usize),
    State(usize),
    Derive(usize),
    Parameter(usize),
    Matched(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ActionKey {
    Action(usize),
    Prop(usize),
}

struct Capture<'a> {
    meter: &'a Meter,
    caller: &'a ComponentDecl,
    prop_base: usize,
    props: Vec<FieldDecl>,
    fills: Vec<Fill>,
    values: BTreeMap<ValueKey, usize>,
    actions: BTreeMap<ActionKey, usize>,
    bound_matched: HashSet<usize>,
    /// `Read::Parameter(i)` indices strictly below this threshold belong to
    /// enclosing `for` loops captured by this synthetic component; indices at
    /// or above it belong to nested `for` loops inside the lowered subtree and
    /// shift down by this amount.
    capture_params_below: usize,
    has_children: bool,
}

impl<'a> Capture<'a> {
    fn capture_value(&mut self, key: ValueKey, span: Span, ty: &Ty, read: Read) -> usize {
        if let Some(&prop) = self.values.get(&key) {
            return prop;
        }
        let prop = self.prop_base.saturating_add(self.props.len());
        let name = format!("$v{prop}");
        self.meter.charge(name.len().saturating_add(1));
        self.props.push(FieldDecl {
            span,
            name: Name { span, text: name },
            ty: ty.clone(),
            label: None,
            rules: Vec::new(),
        });
        self.fills.push(Fill::Value(Expr {
            span,
            ty: ty.clone(),
            kind: ExprKind::Read(read),
        }));
        self.values.insert(key, prop);
        prop
    }

    fn capture_action(&mut self, key: ActionKey, span: Span) -> usize {
        if let Some(&prop) = self.actions.get(&key) {
            return prop;
        }
        let prop = self.prop_base.saturating_add(self.props.len());
        let name = format!("$a{prop}");
        self.meter.charge(name.len().saturating_add(1));
        let (ty, fill) = match key {
            ActionKey::Action(action) => {
                let takes = self
                    .caller
                    .actions
                    .get(action)
                    .map_or_else(Vec::new, |a| self.meter.each(&a.receives).map(|f| f.ty.clone()).collect());
                (
                    Ty::Action(takes),
                    Fill::Action {
                        span,
                        action,
                        leading: Vec::new(),
                    },
                )
            }
            ActionKey::Prop(caller_prop) => {
                let ty = self
                    .caller
                    .props
                    .get(caller_prop)
                    .map_or_else(|| Ty::Action(Vec::new()), |p| p.ty.clone());
                (
                    ty,
                    Fill::Prop {
                        span,
                        prop: caller_prop,
                        leading: Vec::new(),
                    },
                )
            }
        };
        self.props.push(FieldDecl {
            span,
            name: Name { span, text: name },
            ty,
            label: None,
            rules: Vec::new(),
        });
        self.fills.push(fill);
        self.actions.insert(key, prop);
        prop
    }

    fn rewrite_nodes(&mut self, nodes: &mut [ViewNode], matched_exprs: &mut [Option<Expr>]) {
        for node in self.meter.each(nodes.iter_mut()) {
            match node {
                ViewNode::Element(el) => self.rewrite_element(el, matched_exprs),
                ViewNode::Use(used) => self.rewrite_use(used, matched_exprs),
                ViewNode::For(ForDecl { list, row, body, inline, .. }) => {
                    self.rewrite_expr(list);
                    // A nested `for`'s `key` reads only its own item
                    // (`Parameter(0)`), never outer `for` variables.
                    if *inline {
                        self.rewrite_nodes(body, matched_exprs);
                    } else {
                        self.rewrite_use(row, matched_exprs);
                    }
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    self.rewrite_expr(condition);
                    self.rewrite_nodes(core::slice::from_mut(then.as_mut()), matched_exprs);
                    if let Some(otherwise) = otherwise {
                        self.rewrite_nodes(core::slice::from_mut(otherwise.as_mut()), matched_exprs);
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    // Rewrite the match's arm expression and any view-match
                    // subject expressions stored in `Checked::matched` for
                    // cases declared inside this `children` subtree.
                    self.rewrite_expr(arm);
                    let mut declared = Vec::new();
                    if let ExprKind::Match { cases: arm_cases, .. } = &arm.kind {
                        for case in self.meter.each(arm_cases) {
                            if let Some(id) = case.declares {
                                if let Some(Some(subject)) = matched_exprs.get_mut(id) {
                                    self.rewrite_expr(subject);
                                }
                                self.bound_matched.insert(id);
                                declared.push(id);
                            }
                            for &(id, _) in self.meter.each(&case.bindings) {
                                if let Some(Some(subject)) = matched_exprs.get_mut(id) {
                                    self.rewrite_expr(subject);
                                }
                                self.bound_matched.insert(id);
                                declared.push(id);
                            }
                        }
                    }
                    for case in self.meter.each(cases.iter_mut()) {
                        self.rewrite_nodes(core::slice::from_mut(case.shows.as_mut()), matched_exprs);
                    }
                    for id in declared {
                        self.bound_matched.remove(&id);
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    self.has_children = true;
                    self.rewrite_nodes(fallback, matched_exprs);
                }
            }
        }
    }

    fn rewrite_element(&mut self, el: &mut ElementDecl, matched_exprs: &mut [Option<Expr>]) {
        walk_element_fields_mut(self.meter, el, self);
        self.rewrite_nodes(&mut el.children, matched_exprs);
    }

    fn rewrite_use(&mut self, used: &mut UseDecl, matched_exprs: &mut [Option<Expr>]) {
        for fill in self.meter.each(used.fills.iter_mut()) {
            self.visit_fill(fill);
        }
        if let Some((_, slot_fills)) = &mut used.slot_fill {
            for fill in self.meter.each(slot_fills.iter_mut()) {
                self.visit_fill(fill);
            }
        }
        for attr in self.meter.each(used.attributes.iter_mut()) {
            self.visit_attribute(attr);
        }
        if let Some(shared) = &mut used.shared_element {
            self.visit_shown(shared);
        }
        self.rewrite_nodes(&mut used.children, matched_exprs);
        for sf in self.meter.each(used.named_slots.iter_mut()) {
            self.rewrite_nodes(&mut sf.nodes, matched_exprs);
        }
        for ov in self.meter.each(used.overrides.iter_mut()) {
            self.rewrite_override(ov);
        }
    }

    fn rewrite_override(&mut self, ov: &mut UseOverride) {
        for attr in self.meter.each(ov.attributes.iter_mut()) {
            self.visit_attribute(attr);
        }
        if let Some(press) = &mut ov.press {
            self.visit_press(press);
        }
    }

    fn rewrite_expr(&mut self, expr: &mut Expr) -> bool {
        self.visit_expr(expr)
    }
}

impl ExprMutVisitor for Capture<'_> {
    fn visit_content(&mut self, content: &mut Content) {
        match content {
            Content::Fixed(expr) => {
                if self.visit_expr(expr) {
                    let moved = core::mem::replace(
                        expr,
                        Expr {
                            span: expr.span,
                            ty: Ty::Text,
                            kind: ExprKind::None,
                        },
                    );
                    *content = Content::Bound(moved);
                }
            }
            Content::Bound(expr) => {
                self.visit_expr(expr);
            }
        }
    }

    fn visit_shown(&mut self, shown: &mut Shown) {
        match shown {
            Shown::Fixed(expr) => {
                if self.visit_expr(expr) {
                    let moved = core::mem::replace(
                        expr,
                        Expr {
                            span: expr.span,
                            ty: Ty::Text,
                            kind: ExprKind::None,
                        },
                    );
                    *shown = Shown::Bound(moved);
                }
            }
            Shown::Bound(expr) => {
                self.visit_expr(expr);
            }
            Shown::Chosen { condition, then, otherwise } => {
                self.visit_expr(condition);
                self.visit_shown(then);
                self.visit_shown(otherwise);
            }
            _ => {}
        }
    }

    fn visit_press(&mut self, press: &mut Press) {
        match press {
            Press::Action { span, action, arguments } => {
                for arg in self.meter.each(arguments.iter_mut()) {
                    self.visit_expr(arg);
                }
                let prop = self.capture_action(ActionKey::Action(*action), *span);
                let args = core::mem::take(arguments);
                *press = Press::Prop {
                    span: *span,
                    prop,
                    arguments: args,
                };
            }
            Press::Prop { span, prop, arguments } => {
                for arg in self.meter.each(arguments.iter_mut()) {
                    self.visit_expr(arg);
                }
                let new_prop = self.capture_action(ActionKey::Prop(*prop), *span);
                *prop = new_prop;
            }
        }
    }

    fn visit_fill(&mut self, fill: &mut Fill) {
        match fill {
            Fill::Value(expr) => {
                self.visit_expr(expr);
            }
            Fill::Action { span, action, leading } => {
                for arg in self.meter.each(leading.iter_mut()) {
                    self.visit_expr(arg);
                }
                let prop = self.capture_action(ActionKey::Action(*action), *span);
                let args = core::mem::take(leading);
                *fill = Fill::Prop {
                    span: *span,
                    prop,
                    leading: args,
                };
            }
            Fill::Prop { span, prop, leading } => {
                for arg in self.meter.each(leading.iter_mut()) {
                    self.visit_expr(arg);
                }
                let new_prop = self.capture_action(ActionKey::Prop(*prop), *span);
                *prop = new_prop;
            }
            Fill::Request { .. } => {}
        }
    }

    /// Rewrites free reads in `expr`, returning `true` if any read was captured.
    fn visit_expr(&mut self, expr: &mut Expr) -> bool {
        self.meter.charge(1);
        let span = expr.span;
        let ty = &expr.ty;
        match &mut expr.kind {
            ExprKind::Read(read) => {
                let key = match *read {
                    Read::Prop(i) => Some(ValueKey::Prop(i)),
                    Read::State(i) => Some(ValueKey::State(i)),
                    Read::Derive(i) => Some(ValueKey::Derive(i)),
                    Read::Parameter(i) => {
                        if i < self.capture_params_below {
                            Some(ValueKey::Parameter(i))
                        } else {
                            *read = Read::Parameter(i.saturating_sub(self.capture_params_below));
                            return false;
                        }
                    }
                    Read::Matched(i) if !self.bound_matched.contains(&i) => Some(ValueKey::Matched(i)),
                    _ => None,
                };
                if let Some(key) = key {
                    let orig = read.clone();
                    let prop = self.capture_value(key, span, ty, orig);
                    *read = Read::Prop(prop);
                    true
                } else {
                    false
                }
            }
            ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::Text(_)
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::Refused => false,
            ExprKind::Template(parts) => {
                let mut changed = false;
                for part in self.meter.each(parts.iter_mut()) {
                    if let Part::Value(value) = part {
                        changed |= self.rewrite_expr(value);
                    }
                }
                changed
            }
            ExprKind::List(items) => {
                let mut changed = false;
                for item in self.meter.each(items.iter_mut()) {
                    changed |= self.rewrite_expr(item);
                }
                changed
            }
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. }
            | ExprKind::As(of) => self.rewrite_expr(of),
            ExprKind::Index { of, index } => self.rewrite_expr(of) | self.rewrite_expr(index),
            ExprKind::Binary { left, right, .. } => self.rewrite_expr(left) | self.rewrite_expr(right),
            ExprKind::If { condition, then, otherwise } => {
                self.rewrite_expr(condition) | self.rewrite_expr(then) | self.rewrite_expr(otherwise)
            }
            ExprKind::Match { value, cases } => {
                let mut changed = self.rewrite_expr(value);
                for case in self.meter.each(cases.iter_mut()) {
                    let bound = case.declares.filter(|id| self.bound_matched.insert(*id));
                    let mut bound_tags = Vec::new();
                    for &(id, _) in self.meter.each(&case.bindings) {
                        if self.bound_matched.insert(id) {
                            bound_tags.push(id);
                        }
                    }
                    changed |= self.rewrite_expr(&mut case.value);
                    for id in self.meter.each(bound_tags) {
                        self.bound_matched.remove(&id);
                    }
                    if let Some(id) = bound {
                        self.bound_matched.remove(&id);
                    }
                }
                changed
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => {
                    let mut changed = false;
                    for arg in self.meter.each(arguments.iter_mut()) {
                        changed |= self.rewrite_expr(&mut arg.value);
                    }
                    changed
                }
                Call::Shape { spread, fields, .. } => {
                    let mut changed = false;
                    if let Some(base) = spread.as_deref_mut() {
                        changed |= self.rewrite_expr(base);
                    }
                    for field in self.meter.each(fields.iter_mut()) {
                        if let crate::checked::ShapeField::Explicit(expr) = field {
                            changed |= self.rewrite_expr(expr);
                        }
                    }
                    changed
                }
                Call::TaggedVariant { arguments, .. } => {
                    let mut changed = false;
                    for arg in self.meter.each(arguments.iter_mut()) {
                        changed |= self.rewrite_expr(arg);
                    }
                    changed
                }
                Call::Since(of)
                | Call::Valid { of, .. }
                | Call::Problem { of, .. }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => self.rewrite_expr(of),
                Call::BuiltinParseDigits { text, width } => {
                    let c1 = self.rewrite_expr(text);
                    let c2 = self.rewrite_expr(width);
                    c1 || c2
                }
                Call::BuiltinMap { list, item_id, body }
                | Call::BuiltinFilter { list, item_id, body }
                | Call::BuiltinFind { list, item_id, body }
                | Call::BuiltinAny { list, item_id, body }
                | Call::BuiltinAll { list, item_id, body }
                | Call::BuiltinCount { list, item_id, body } => {
                    let c1 = self.rewrite_expr(list);
                    let bound = self.bound_matched.insert(*item_id);
                    let c2 = self.rewrite_expr(body);
                    if bound {
                        self.bound_matched.remove(item_id);
                    }
                    c1 || c2
                }
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    let c1 = self.rewrite_expr(list);
                    let c2 = self.rewrite_expr(value);
                    c1 || c2
                }
                Call::Router(router) => match router {
                    RouterCall::New => false,
                    RouterCall::Path { values, .. } => {
                        let mut changed = false;
                        for value in self.meter.each(values.iter_mut()) {
                            changed |= self.rewrite_expr(value);
                        }
                        changed
                    }
                    RouterCall::Change { router, place, .. } => {
                        let mut changed = self.rewrite_expr(router);
                        if let Some(place) = place {
                            changed |= self.rewrite_expr(place);
                        }
                        changed
                    }
                    RouterCall::Top { router } | RouterCall::Depth { router } => self.rewrite_expr(router),
                    RouterCall::Query { entry, .. } => self.rewrite_expr(entry),
                },
                Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specialization_charges_receiver_clone_before_allocating() {
        let src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component BigCard
  slot
  props
    tint: string
  state a = 1
  state b = 2
  state c = 3
  state d = 4
  view
    column color=tint
      text "One"
      text "Two"
      text "Three"
      text "Four"
      children

component Page
  view
    column
      BigCard(tint="#ff0000")
        text "Fill 1"
      BigCard(tint="#00ff00")
        text "Fill 2"
"##;
        let files = [("main.pr", src)];
        let checked = crate::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {}", e.text(&files)));

        // Generous budget specializes both `BigCard` uses.
        let ample = Meter::new(100_000);
        let lowered = lower(&checked, &ample);
        let spec_count = lowered
            .components
            .iter()
            .filter(|c| c.name.text.starts_with("BigCard$spec_"))
            .count();
        assert_eq!(spec_count, 2, "ample budget should specialize both dynamically colored BigCard uses");

        // Tight budget exhausts the meter during `charge_component_clone` before cloning `BigCard`.
        let tight = Meter::new(10);
        let limited = lower(&checked, &tight);
        assert!(tight.out(), "tight budget must run out when charging receiver clone cost");
        let limited_specs = limited
            .components
            .iter()
            .filter(|c| c.name.text.starts_with("BigCard$spec_"))
            .count();
        assert_eq!(limited_specs, 0, "receiver cloning must not allocate specializations once meter is exhausted");
    }

    #[test]
    fn specialization_charges_large_string_literal_and_state_initializers() {
        let blob = "x".repeat(60_000);
        let src = format!(
            r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component HeavyCard
  slot
  props
    tint: string
  state payload = "{blob}"
  view
    column color=tint
      text "Header"
      children

component Page
  view
    column
      HeavyCard(tint="#ff0000")
        text "Fill 1"
      HeavyCard(tint="#00ff00")
        text "Fill 2"
"##
        );
        let files = [("main.pr", src.as_str())];
        let checked = crate::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {}", e.text(&files)));

        // A 50_000 budget is far larger than the component's shallow node count,
        // yet smaller than the 60 KiB string literal in `state payload = "..."`.
        // `charge_component_clone` must charge the literal's byte length and
        // stop BEFORE cloning `HeavyCard`.
        let budget = Meter::new(50_000);
        let lowered = lower(&checked, &budget);
        assert!(budget.out(), "60 KiB state string literal must exhaust a 50_000 clone budget");
        let spec_count = lowered
            .components
            .iter()
            .filter(|c| c.name.text.starts_with("HeavyCard$spec_"))
            .count();
        assert_eq!(spec_count, 0, "HeavyCard must not be cloned once string-literal payload exhausts meter");
    }
}
