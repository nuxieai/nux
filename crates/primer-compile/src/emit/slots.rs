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
    ActionDecl, AttributeDecl, Call, Checked, Chosen, ComponentDecl, ComponentId, Content, ElementDecl, Environed, Expr, ExprKind,
    FaceDecl, FieldDecl, Fill, ForDecl, Home, Part, Press, Read, RouterCall, Scheme, Shown, ShownCase, Step as ActionStep, Ty, UseDecl,
    ViewNode,
};
use crate::syntax::{Name, Operator, Pos, Span};
use crate::words;

/// Metadata recorded during slot lowering for test path resolution in
/// [`super::test`]. Kept internal to `emit` so [`Checked`] stays untouched.
#[derive(Default)]
pub(super) struct LoweredInfo {
    /// Checked component ids (in the lowered program) that underwent
    /// enhanced-slot specialization or finalization, where compile-time
    /// `has_slot` folding or fallback replacement may prune elements/uses.
    pub(super) specialized: HashSet<ComponentId>,
    /// `(lowered_checked_comp, if_span) -> taken_arm` for every `ViewNode::If`
    /// or constant `ViewNode::Match` eliminated at compile time (`Some(arm)` =
    /// taken arm, `None` = all arms dropped).
    pub(super) folded_ifs: HashMap<(ComponentId, Span), Option<u32>>,
    /// `(lowered_checked_comp, if_span)` for every `ViewNode::If` whose empty
    /// `then` branch was dropped and `else` branch promoted to arm `0` under a
    /// negated condition.
    pub(super) flipped_ifs: HashSet<(ComponentId, Span)>,
    /// `(lowered_checked_comp, element_span) -> literal` for `text` elements
    /// whose `Content::Bound` folded to a static `Content::Fixed` string.
    pub(super) folded_text: HashMap<(ComponentId, Span), String>,
    /// `owner_checked_comp -> Vec<(fb_use_span, fb_checked_comp)>` for packed
    /// synthetic fallback components (`$fb_K`) introduced in place of multi-node
    /// or control-flow fallback arms.
    pub(super) fallback_uses: HashMap<ComponentId, Vec<(Span, ComponentId)>>,
}

#[derive(Clone, Copy, Default)]
struct CallerGuardHints<'a> {
    folded: &'a [(Span, Option<u32>)],
    flipped: &'a [Span],
    folded_text: &'a [(Span, String)],
}

impl<'a> CallerGuardHints<'a> {
    fn is_empty(&self) -> bool {
        self.folded.is_empty() && self.flipped.is_empty() && self.folded_text.is_empty()
    }

    fn copy_to(&self, meter: &Meter, info: &mut LoweredInfo, cid: ComponentId) {
        if self.is_empty() {
            return;
        }
        info.specialized.insert(cid);
        for &(span, arm) in meter.each(self.folded) {
            info.folded_ifs.insert((cid, span), arm);
        }
        for &span in meter.each(self.flipped) {
            info.flipped_ifs.insert((cid, span));
        }
        for (span, text) in meter.each(self.folded_text) {
            meter.charge(text.len());
            info.folded_text.insert((cid, *span), text.clone());
        }
    }
}

/// Lower all non-empty `UseDecl::children` in `program` into synthetic
/// wholly-made `ComponentDecl`s attached via `UseDecl::slot_fill` (or via a
/// specialized receiver clone when the receiver has dynamic `color=` around
/// `children` or multiple `children` placements with differing contexts).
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
    let empty_hints = CallerGuardHints::default();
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
            &mut info,
            empty_hints,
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
    // Finalize any unspecialized original NON-transferable components that
    // declare named slots, fallback `children`, `has_slot(...)`, or forward
    // into enhanced receivers (e.g. unplaced editor artboards): fold remaining
    // `has_slot(...)` to `false`, materialize fallback nodes, and lower inner uses.
    for comp_idx in meter.each(0..original_count) {
        if meter.out() {
            break;
        }
        if !receiver_uses_enhanced_slots(program, meter, comp_idx) {
            continue;
        }
        if program.components.get(comp_idx).is_some_and(|c| c.transferable.is_some()) {
            continue;
        }
        let Some(comp) = out.components.get_mut(comp_idx) else {
            continue;
        };
        let empty_filled: BTreeSet<Option<String>> = BTreeSet::new();
        let mut folded_text = Vec::new();
        fold_has_slot_in_component(comp, &empty_filled, &mut out.matched, &mut folded_text, meter);
        let mut view = core::mem::take(&mut comp.view);
        comp.uses_has_slot = false;
        comp.slots = Vec::new();
        let empty_slots: BTreeMap<Option<String>, SlotSpec> = BTreeMap::new();
        let mut direct_uses = Vec::new();
        let mut fwd_spans = Vec::new();
        let mut folded = Vec::new();
        let mut flipped = Vec::new();
        let mut fb_uses = Vec::new();
        specialize_slots_in_nodes(
            program,
            meter,
            comp,
            &empty_slots,
            original_count,
            &mut extra,
            &mut out.matched,
            &mut info,
            &folded_text,
            &mut view,
            false,
            0,
            0,
            &mut direct_uses,
            &mut fwd_spans,
            &mut folded,
            &mut flipped,
            &mut fb_uses,
        );
        let hints = CallerGuardHints {
            folded: &folded,
            flipped: &flipped,
            folded_text: &folded_text,
        };
        lower_nodes(
            program,
            meter,
            comp,
            original_count,
            &mut extra,
            &mut out.matched,
            &mut info,
            hints,
            &mut view,
            0,
            0,
        );
        comp.view = view;
        let cid = ComponentId(comp_idx);
        info.specialized.insert(cid);
        hints.copy_to(meter, &mut info, cid);
        if !fb_uses.is_empty() {
            info.fallback_uses.entry(cid).or_default().extend(meter.each(fb_uses));
        }
    }
    // Lower `transferable` enhanced receivers in-place (preserving their single
    // shared `ComponentId` and `transferable` flag so `moves::carry` keeps live
    // state across screen transitions).
    lower_transferable_enhanced_components(
        program,
        meter,
        original_count,
        &mut out,
        &mut extra,
        &mut info,
    );
    out.components.append(&mut extra);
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
                for slot_fill in meter.each(&used.named_slots) {
                    if nodes_have_children_placeholder(meter, &slot_fill.nodes) {
                        return true;
                    }
                }
                if nodes_have_children_placeholder(meter, &used.children)
                    && receiver_uses_enhanced_slots_rec(program, meter, used.component.0, visited)
                {
                    return true;
                }
                stack.extend(meter.each(&used.children));
                for slot_fill in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&slot_fill.nodes));
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    stack.extend(meter.each(&row.body));
                } else {
                    for slot_fill in meter.each(&row.row.named_slots) {
                        if nodes_have_children_placeholder(meter, &slot_fill.nodes) {
                            return true;
                        }
                    }
                    if nodes_have_children_placeholder(meter, &row.row.children)
                        && receiver_uses_enhanced_slots_rec(program, meter, row.row.component.0, visited)
                    {
                        return true;
                    }
                    stack.extend(meter.each(&row.row.children));
                    for slot_fill in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&slot_fill.nodes));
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
                if !used.children.is_empty() || !used.named_slots.is_empty() {
                    return true;
                }
            }
            ViewNode::For(row) => {
                if row.inline || !row.row.children.is_empty() || !row.row.named_slots.is_empty() {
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

#[allow(clippy::too_many_arguments)]
fn lower_nodes(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    info: &mut LoweredInfo,
    hints: CallerGuardHints<'_>,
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
                lower_nodes(program, meter, caller, base_components, extra, matched_exprs, info, hints, &mut el.children, in_for, spec_depth);
            }
            ViewNode::Use(used) => {
                lower_use(program, meter, caller, base_components, extra, matched_exprs, info, hints, used, in_for, spec_depth);
            }
            ViewNode::For(row) => {
                lower_for(
                    program,
                    meter,
                    caller,
                    base_components,
                    extra,
                    matched_exprs,
                    info,
                    hints,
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
                    info,
                    hints,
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
                        info,
                        hints,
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
                        info,
                        hints,
                        core::slice::from_mut(case.shows.as_mut()),
                        in_for,
                        spec_depth,
                    );
                }
            }
            ViewNode::Children { .. } => {}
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
    info: &mut LoweredInfo,
    hints: CallerGuardHints<'_>,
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
            info,
            hints,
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
    // Lower any nested inline `for`s and slotted `use`s inside `body` with the
    // synthetic row component as `caller`.
    lower_nodes(
        program,
        meter,
        &synth,
        base_components,
        extra,
        matched_exprs,
        info,
        hints,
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
    extra.push(synth);
    hints.copy_to(meter, info, ComponentId(synth_index));

    rows.row = UseDecl {
        span: rows.span,
        name: Name {
            span: rows.span,
            text: final_name,
        },
        component: ComponentId(synth_index),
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
            info,
            hints,
            &mut rows.row,
            in_for.saturating_add(1),
            spec_depth,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_use(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    info: &mut LoweredInfo,
    hints: CallerGuardHints<'_>,
    used: &mut UseDecl,
    in_for: u32,
    spec_depth: usize,
) {
    if meter.out() {
        return;
    }
    let receiver_opt = program.components.get(used.component.0);
    let enhanced = !used.named_slots.is_empty()
        || receiver_uses_enhanced_slots(program, meter, used.component.0);
    if used.children.is_empty() && used.named_slots.is_empty() && !enhanced {
        return;
    }
    if enhanced {
        // Defer `transferable` enhanced receivers to
        // `lower_transferable_enhanced_components` so all call sites share one
        // `ComponentId` and preserve live instance state across transitions.
        if receiver_opt.is_some_and(|r| r.transferable.is_some()) {
            return;
        }
        lower_enhanced_use(
            program,
            meter,
            caller,
            base_components,
            extra,
            matched_exprs,
            info,
            hints,
            used,
            in_for,
            spec_depth,
        );
        return;
    }
    let mut children = core::mem::take(&mut used.children);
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
    cap.rewrite_nodes(&mut children, matched_exprs);

    // Never specialize a `transferable` receiver: both ends of a `move` must
    // share the same `ComponentId` so `moves::carry` preserves live state.
    let wants_specialize = receiver_opt.is_some_and(|r| r.transferable.is_none())
        && spec_depth < program.max_view_depth() as usize
        && receiver_needs_specialization(program, meter, used.component.0);
    // Charge the full receiver clone cost before allocating `spec_comp` so
    // repeated specialization cannot bypass the compiler work budget.
    let specialize = wants_specialize
        && receiver_opt.is_some_and(|receiver| charge_component_clone(meter, receiver));

    let provisional_name = format!("{}$slot_{}", caller.name.text, extra.len());
    meter.charge(provisional_name.len().saturating_add(1));
    let spec_props = if specialize {
        meter.charge(cap.props.len());
        cap.props.clone()
    } else {
        Vec::new()
    };
    let mut synth = ComponentDecl {
        file: caller.file,
        span: used.span,
        name: Name {
            span: used.name.span,
            text: provisional_name,
        },
        root: false,
        explicitly_exported: false,
        transferable: None,
        slot: cap.has_children.then_some(used.span),
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: Some(if specialize { None } else { Some(used.component) }),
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
    // Lower nested inline `for`s and slotted `use`s inside `children` top-down
    // with `synth` as `caller` and `in_for = 0` so outer `for` parameters have
    // already been captured as `synth` props and inner `for` parameters shifted.
    lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, info, hints, &mut children, 0, spec_depth);
    let mut forwarded_uses = Vec::new();
    collect_slot_target_uses(meter, base_components, extra, &children, &mut forwarded_uses);

    let bare_forwarder = children.len() == 1 && matches!(children.first(), Some(ViewNode::Children { .. }));
    let (has_local_color, uniform_scheme, needs_carrier) = if cap.has_children && !bare_forwarder {
        slot_children_local_context(program, meter, &children)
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
    synth.view = children;
    let local_synth_idx = extra.len();
    extra.push(synth);
    hints.copy_to(meter, info, ComponentId(synth_index));
    if needs_carrier {
        let mut synth_view = core::mem::take(&mut extra[local_synth_idx].view);
        if nodes_have_children_placeholder(meter, &synth_view) {
            let mut carrier_uses = Vec::new();
            wrap_transferable_children(
                meter,
                caller.file,
                used.span,
                used.name.span,
                &synth_name,
                base_components,
                extra,
                &mut synth_view,
                &mut carrier_uses,
            );
            extra[local_synth_idx].slot_uses.extend(meter.each(carrier_uses));
        }
        extra[local_synth_idx].view = synth_view;
    }

    if !specialize {
        used.slot_fill = Some((ComponentId(synth_index), cap.fills));
        return;
    }

    let Some(receiver) = receiver_opt else {
        used.slot_fill = Some((ComponentId(synth_index), cap.fills));
        return;
    };
    let fill_id = ComponentId(synth_index);
    let mut spec_comp = receiver.clone();
    spec_comp.slot = cap.has_children.then_some(used.span);
    spec_comp.slot_fill = None;
    spec_comp.slot_uses = Vec::new();
    spec_comp.tests = Vec::new();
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
    used.fills.extend(meter.each(cap.fills));

    let mut direct_slot_uses: Vec<(Span, ComponentId)> = Vec::new();
    let mut forward_use_spans: Vec<Span> = Vec::new();
    replace_children_with_use(
        meter,
        &mut spec_comp.view,
        fill_id,
        &synth_name,
        &forward_fills,
        cap.has_children,
        false,
        &mut direct_slot_uses,
        &mut forward_use_spans,
    );

    let mut spec_view = core::mem::take(&mut spec_comp.view);
    lower_nodes(
        program,
        meter,
        &spec_comp,
        base_components,
        extra,
        matched_exprs,
        info,
        CallerGuardHints::default(),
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
    used.slot_target = Some(fill_id);
    if cap.has_children {
        // Forward the enclosing caller's `children` through `spec_comp` into
        // `fill_id` so non-specialized uses of `caller` still pass `children`
        // down while `fill_id` inherits `spec_comp`'s dynamic color/layout.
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
            slot_fill: Some(Some(ComponentId(spec_index))),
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
        used.slot_fill = Some((ComponentId(fwd_index), Vec::new()));
    } else {
        used.slot_fill = None;
    }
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
    info: &mut LoweredInfo,
    hints: CallerGuardHints<'_>,
    used: &mut UseDecl,
    in_for: u32,
    spec_depth: usize,
) {
    if meter.out() {
        return;
    }
    let Some(receiver) = program.components.get(used.component.0) else {
        used.children.clear();
        used.named_slots.clear();
        return;
    };
    if spec_depth >= program.max_view_depth() as usize || !charge_component_clone(meter, receiver) {
        used.children.clear();
        used.named_slots.clear();
        return;
    }

    let mut spec_comp = receiver.clone();
    spec_comp.transferable = None;
    spec_comp.slot_fill = None;
    spec_comp.slot_uses = Vec::new();
    spec_comp.tests = Vec::new();

    let mut slot_specs: BTreeMap<Option<String>, SlotSpec> = BTreeMap::new();
    let mut filled_slots: BTreeSet<Option<String>> = BTreeSet::new();
    let mut any_has_children = false;

    let mut lower_slot_body = |slot_key: Option<String>,
                               slot_span: Span,
                               mut body: Vec<ViewNode>,
                               extra: &mut Vec<ComponentDecl>,
                               matched_exprs: &mut Vec<Option<Expr>>,
                               info: &mut LoweredInfo,
                               spec_comp: &mut ComponentDecl,
                               used_fills: &mut Vec<Fill>|
     -> (ComponentId, bool) {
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
        meter.charge(cap.props.len());
        let spec_props = cap.props.clone();
        let mut synth = ComponentDecl {
            file: caller.file,
            span: slot_span,
            name: Name {
                span: used.name.span,
                text: provisional_name,
            },
            root: false,
            explicitly_exported: false,
            transferable: None,
            slot: cap.has_children.then_some(slot_span),
            slots: Vec::new(),
            uses_has_slot: false,
            slot_fill: Some(None),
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
        lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, info, hints, &mut body, 0, spec_depth);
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
        let local_synth_idx = extra.len();
        extra.push(synth);
        hints.copy_to(meter, info, ComponentId(synth_index));
        if needs_carrier {
            let mut synth_view = core::mem::take(&mut extra[local_synth_idx].view);
            if nodes_have_children_placeholder(meter, &synth_view) {
                let mut carrier_uses = Vec::new();
                wrap_transferable_children(
                    meter,
                    caller.file,
                    slot_span,
                    used.name.span,
                    &synth_name,
                    base_components,
                    extra,
                    &mut synth_view,
                    &mut carrier_uses,
                );
                extra[local_synth_idx].slot_uses.extend(meter.each(carrier_uses));
            }
            extra[local_synth_idx].view = synth_view;
        }

        let fill_id = ComponentId(synth_index);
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
        used_fills.extend(meter.each(cap.fills));
        slot_specs.insert(
            slot_key.clone(),
            SlotSpec {
                fill_id,
                fill_name: synth_name,
                forward_fills,
                has_children: cap.has_children,
            },
        );
        filled_slots.insert(slot_key);
        (fill_id, cap.has_children)
    };

    let default_children = core::mem::take(&mut used.children);
    if !default_children.is_empty() {
        let (fill_id, has_ch) = lower_slot_body(
            None,
            used.span,
            default_children,
            extra,
            matched_exprs,
            info,
            &mut spec_comp,
            &mut used.fills,
        );
        used.slot_target = Some(fill_id);
        any_has_children |= has_ch;
    }
    let named_slots = core::mem::take(&mut used.named_slots);
    for named in meter.each(named_slots) {
        if named.nodes.is_empty() {
            continue;
        }
        let slot_name = named.name.text.clone();
        let (fill_id, has_ch) = lower_slot_body(
            Some(slot_name.clone()),
            named.span,
            named.nodes,
            extra,
            matched_exprs,
            info,
            &mut spec_comp,
            &mut used.fills,
        );
        used.named_slot_targets.push((slot_name, fill_id));
        any_has_children |= has_ch;
    }

    let mut folded_text = Vec::new();
    fold_has_slot_in_component(&mut spec_comp, &filled_slots, matched_exprs, &mut folded_text, meter);
    spec_comp.slot = any_has_children.then_some(used.span);
    spec_comp.slots = Vec::new();
    spec_comp.uses_has_slot = false;

    let mut spec_view = core::mem::take(&mut spec_comp.view);
    let mut direct_slot_uses: Vec<(Span, ComponentId)> = Vec::new();
    let mut forward_use_spans: Vec<Span> = Vec::new();
    let mut folded = Vec::new();
    let mut flipped = Vec::new();
    let mut fb_uses = Vec::new();
    specialize_slots_in_nodes(
        program,
        meter,
        &spec_comp,
        &slot_specs,
        base_components,
        extra,
        matched_exprs,
        info,
        &folded_text,
        &mut spec_view,
        false,
        0,
        spec_depth.saturating_add(1),
        &mut direct_slot_uses,
        &mut forward_use_spans,
        &mut folded,
        &mut flipped,
        &mut fb_uses,
    );
    let spec_hints = CallerGuardHints {
        folded: &folded,
        flipped: &flipped,
        folded_text: &folded_text,
    };
    lower_nodes(
        program,
        meter,
        &spec_comp,
        base_components,
        extra,
        matched_exprs,
        info,
        spec_hints,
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
    let spec_cid = ComponentId(spec_index);
    info.specialized.insert(spec_cid);
    spec_hints.copy_to(meter, info, spec_cid);
    if !fb_uses.is_empty() {
        info.fallback_uses.entry(spec_cid).or_default().extend(meter.each(fb_uses));
    }

    used.component = spec_cid;
    if any_has_children {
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
            slot_fill: Some(Some(ComponentId(spec_index))),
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
        used.slot_fill = Some((ComponentId(fwd_index), Vec::new()));
    } else {
        used.slot_fill = None;
    }
}

fn fold_has_slot_in_component(
    comp: &mut ComponentDecl,
    filled: &BTreeSet<Option<String>>,
    matched_exprs: &mut Vec<Option<Expr>>,
    folded_text: &mut Vec<(Span, String)>,
    meter: &Meter,
) {
    if !comp.uses_has_slot {
        return;
    }
    for state in meter.each(comp.states.iter_mut()) {
        fold_expr(&mut state.value, filled, meter);
    }
    for derive in meter.each(comp.derives.iter_mut()) {
        fold_expr(&mut derive.value, filled, meter);
    }
    for action in meter.each(comp.actions.iter_mut()) {
        let steps = core::mem::take(&mut action.steps);
        action.steps = fold_steps(steps, filled, meter);
    }
    fold_nodes(&mut comp.view, filled, matched_exprs, folded_text, meter);
}

fn fold_steps(steps: Vec<ActionStep>, filled: &BTreeSet<Option<String>>, meter: &Meter) -> Vec<ActionStep> {
    let mut out = Vec::with_capacity(steps.len());
    for step in meter.each(steps) {
        match step {
            ActionStep::Assign { span, state, mut value } => {
                fold_expr(&mut value, filled, meter);
                out.push(ActionStep::Assign { span, state, value });
            }
            ActionStep::Let { span, local, mut value, ty } => {
                fold_expr(&mut value, filled, meter);
                out.push(ActionStep::Let { span, local, value, ty });
            }
            ActionStep::If { span, mut condition, then, otherwise } => {
                fold_expr(&mut condition, filled, meter);
                let then = fold_steps(then, filled, meter);
                let otherwise = otherwise.map(|o| fold_steps(o, filled, meter));
                match condition.kind {
                    ExprKind::Boolean(true) => out.extend(meter.each(then)),
                    ExprKind::Boolean(false) => {
                        if let Some(other) = otherwise {
                            out.extend(meter.each(other));
                        }
                    }
                    _ => out.push(ActionStep::If { span, condition, then, otherwise }),
                }
            }
            ActionStep::Match { span, mut subject, mut cases } => {
                fold_expr(&mut subject, filled, meter);
                for case in meter.each(cases.iter_mut()) {
                    let body = core::mem::take(&mut case.steps);
                    case.steps = fold_steps(body, filled, meter);
                }
                out.push(ActionStep::Match { span, subject, cases });
            }
            ActionStep::SendInto { span, mutation, ext, mut arguments } => {
                for arg in meter.each(arguments.iter_mut()) {
                    fold_expr(&mut arg.value, filled, meter);
                }
                out.push(ActionStep::SendInto { span, mutation, ext, arguments });
            }
            ActionStep::Send { span, send, mut arguments } => {
                for arg in meter.each(arguments.iter_mut()) {
                    fold_expr(&mut arg.value, filled, meter);
                }
                out.push(ActionStep::Send { span, send, arguments });
            }
            ActionStep::Action { span, action, mut arguments } => {
                for arg in meter.each(arguments.iter_mut()) {
                    fold_expr(arg, filled, meter);
                }
                out.push(ActionStep::Action { span, action, arguments });
            }
            ActionStep::Prop { span, prop, mut arguments } => {
                for arg in meter.each(arguments.iter_mut()) {
                    fold_expr(arg, filled, meter);
                }
                out.push(ActionStep::Prop { span, prop, arguments });
            }
            ActionStep::Haptic { span, mut preset, mut intensity } => {
                fold_expr(&mut preset, filled, meter);
                if let Some(intensity) = &mut intensity {
                    fold_expr(intensity, filled, meter);
                }
                out.push(ActionStep::Haptic { span, preset, intensity });
            }
            other @ (ActionStep::Request { .. }
            | ActionStep::Clear { .. }
            | ActionStep::Refresh { .. }
            | ActionStep::Fire { .. }) => out.push(other),
        }
    }
    out
}

fn fold_expr(expr: &mut Expr, filled: &BTreeSet<Option<String>>, meter: &Meter) -> bool {
    meter.charge(1);
    let span = expr.span;
    let ty = expr.ty.clone();
    match &mut expr.kind {
        ExprKind::Call(Call::HasSlot(slot)) => {
            let present = filled.contains(slot);
            expr.kind = ExprKind::Boolean(present);
            true
        }
        ExprKind::Not(inner) => {
            let changed = fold_expr(inner, filled, meter);
            if let ExprKind::Boolean(b) = inner.kind {
                expr.kind = ExprKind::Boolean(!b);
                return true;
            }
            changed
        }
        ExprKind::Binary { left, operator, right } => {
            let c1 = fold_expr(left, filled, meter);
            let c2 = fold_expr(right, filled, meter);
            let changed = c1 || c2;
            match operator {
                Operator::And => match (&left.kind, &right.kind) {
                    (ExprKind::Boolean(false), _) | (_, ExprKind::Boolean(false)) => {
                        expr.kind = ExprKind::Boolean(false);
                        return true;
                    }
                    (ExprKind::Boolean(true), _) => {
                        let moved = core::mem::replace(
                            right.as_mut(),
                            Expr { span, ty, kind: ExprKind::None },
                        );
                        *expr = moved;
                        return true;
                    }
                    (_, ExprKind::Boolean(true)) => {
                        let moved = core::mem::replace(
                            left.as_mut(),
                            Expr { span, ty, kind: ExprKind::None },
                        );
                        *expr = moved;
                        return true;
                    }
                    _ => {}
                },
                Operator::Or => match (&left.kind, &right.kind) {
                    (ExprKind::Boolean(true), _) | (_, ExprKind::Boolean(true)) => {
                        expr.kind = ExprKind::Boolean(true);
                        return true;
                    }
                    (ExprKind::Boolean(false), _) => {
                        let moved = core::mem::replace(
                            right.as_mut(),
                            Expr { span, ty, kind: ExprKind::None },
                        );
                        *expr = moved;
                        return true;
                    }
                    (_, ExprKind::Boolean(false)) => {
                        let moved = core::mem::replace(
                            left.as_mut(),
                            Expr { span, ty, kind: ExprKind::None },
                        );
                        *expr = moved;
                        return true;
                    }
                    _ => {}
                },
                Operator::Equal => {
                    if let (ExprKind::Boolean(a), ExprKind::Boolean(b)) = (&left.kind, &right.kind) {
                        expr.kind = ExprKind::Boolean(*a == *b);
                        return true;
                    }
                }
                Operator::NotEqual => {
                    if let (ExprKind::Boolean(a), ExprKind::Boolean(b)) = (&left.kind, &right.kind) {
                        expr.kind = ExprKind::Boolean(*a != *b);
                        return true;
                    }
                }
                _ => {}
            }
            changed
        }
        ExprKind::If { condition, then, otherwise } => {
            let c1 = fold_expr(condition, filled, meter);
            let c2 = fold_expr(then, filled, meter);
            let c3 = fold_expr(otherwise, filled, meter);
            match condition.kind {
                ExprKind::Boolean(true) => {
                    let moved = core::mem::replace(
                        then.as_mut(),
                        Expr { span, ty, kind: ExprKind::None },
                    );
                    *expr = moved;
                    true
                }
                ExprKind::Boolean(false) => {
                    let moved = core::mem::replace(
                        otherwise.as_mut(),
                        Expr { span, ty, kind: ExprKind::None },
                    );
                    *expr = moved;
                    true
                }
                _ => c1 || c2 || c3,
            }
        }
        ExprKind::Template(parts) => {
            let mut changed = false;
            for part in meter.each(parts.iter_mut()) {
                if let Part::Value(value) = part {
                    changed |= fold_expr(value, filled, meter);
                }
            }
            changed
        }
        ExprKind::List(items) => {
            let mut changed = false;
            for item in meter.each(items.iter_mut()) {
                changed |= fold_expr(item, filled, meter);
            }
            changed
        }
        ExprKind::Field { of, .. }
        | ExprKind::Unwrap(of)
        | ExprKind::Negative(of)
        | ExprKind::Given { value: of, .. }
        | ExprKind::As(of) => fold_expr(of, filled, meter),
        ExprKind::Index { of, index } => {
            let c1 = fold_expr(of, filled, meter);
            let c2 = fold_expr(index, filled, meter);
            c1 || c2
        }
        ExprKind::Match { value, cases } => {
            let mut changed = fold_expr(value, filled, meter);
            for case in meter.each(cases.iter_mut()) {
                changed |= fold_expr(&mut case.value, filled, meter);
            }
            changed
        }
        ExprKind::Call(call) => match call {
            Call::Function { arguments, .. } => {
                let mut changed = false;
                for arg in meter.each(arguments.iter_mut()) {
                    changed |= fold_expr(&mut arg.value, filled, meter);
                }
                changed
            }
            Call::Shape { fields, .. } => {
                let mut changed = false;
                for field in meter.each(fields.iter_mut()) {
                    changed |= fold_expr(field, filled, meter);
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
            | Call::BuiltinSortBy { list: of, .. } => fold_expr(of, filled, meter),
            Call::BuiltinParseDigits { text, width } => {
                let c1 = fold_expr(text, filled, meter);
                let c2 = fold_expr(width, filled, meter);
                c1 || c2
            }
            Call::BuiltinMap { list, body, .. } | Call::BuiltinFilter { list, body, .. } => {
                let c1 = fold_expr(list, filled, meter);
                let c2 = fold_expr(body, filled, meter);
                c1 || c2
            }
            Call::Router(router) => match router {
                RouterCall::New => false,
                RouterCall::Path { values, .. } => {
                    let mut changed = false;
                    for value in meter.each(values.iter_mut()) {
                        changed |= fold_expr(value, filled, meter);
                    }
                    changed
                }
                RouterCall::Change { router, place, .. } => {
                    let mut changed = fold_expr(router, filled, meter);
                    if let Some(place) = place {
                        changed |= fold_expr(place, filled, meter);
                    }
                    changed
                }
                RouterCall::Top { router } | RouterCall::Depth { router } => fold_expr(router, filled, meter),
                RouterCall::Query { entry, .. } => fold_expr(entry, filled, meter),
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
        ExprKind::Number(_)
        | ExprKind::Boolean(_)
        | ExprKind::Text(_)
        | ExprKind::None
        | ExprKind::Duration(_)
        | ExprKind::Read(_)
        | ExprKind::Refused => false,
    }
}

fn fold_shown(shown: &mut Shown, filled: &BTreeSet<Option<String>>, meter: &Meter) {
    match shown {
        Shown::Chosen { condition, then, otherwise } => {
            fold_expr(condition, filled, meter);
            fold_shown(then, filled, meter);
            fold_shown(otherwise, filled, meter);
            match condition.kind {
                ExprKind::Boolean(true) => {
                    let moved = core::mem::replace(then.as_mut(), Shown::Unset);
                    *shown = moved;
                }
                ExprKind::Boolean(false) => {
                    let moved = core::mem::replace(otherwise.as_mut(), Shown::Unset);
                    *shown = moved;
                }
                _ => {}
            }
        }
        Shown::Bound(expr) => {
            if fold_expr(expr, filled, meter)
                && matches!(
                    expr.kind,
                    ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_)
                )
            {
                let moved = core::mem::replace(
                    expr,
                    Expr { span: expr.span, ty: Ty::Text, kind: ExprKind::None },
                );
                *shown = Shown::Fixed(moved);
            }
        }
        Shown::Fixed(expr) => {
            fold_expr(expr, filled, meter);
        }
        Shown::Apart(items) => {
            for item in meter.each(items.iter_mut()) {
                fold_shown(item, filled, meter);
            }
        }
        _ => {}
    }
}

fn fold_content(content: &mut Content, filled: &BTreeSet<Option<String>>, meter: &Meter) -> Option<String> {
    match content {
        Content::Bound(expr) => {
            if fold_expr(expr, filled, meter)
                && let ExprKind::Text(ref s) = expr.kind
            {
                let literal = s.clone();
                let moved = core::mem::replace(
                    expr,
                    Expr { span: expr.span, ty: Ty::Text, kind: ExprKind::None },
                );
                *content = Content::Fixed(moved);
                return Some(literal);
            }
            None
        }
        Content::Fixed(expr) => {
            fold_expr(expr, filled, meter);
            None
        }
    }
}

fn fold_attribute(attr: &mut AttributeDecl, filled: &BTreeSet<Option<String>>, meter: &Meter) {
    fold_shown(&mut attr.value, filled, meter);
    if let Some(disabled) = &mut attr.disabled {
        fold_shown(disabled, filled, meter);
    }
}

fn fold_press(press: &mut Press, filled: &BTreeSet<Option<String>>, meter: &Meter) {
    let args = match press {
        Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
    };
    for arg in meter.each(args.iter_mut()) {
        fold_expr(arg, filled, meter);
    }
}

fn fold_fill(fill: &mut Fill, filled: &BTreeSet<Option<String>>, meter: &Meter) {
    match fill {
        Fill::Value(expr) => {
            fold_expr(expr, filled, meter);
        }
        Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
            for arg in meter.each(leading.iter_mut()) {
                fold_expr(arg, filled, meter);
            }
        }
        Fill::Request { .. } => {}
    }
}

fn fold_nodes(
    nodes: &mut [ViewNode],
    filled: &BTreeSet<Option<String>>,
    matched_exprs: &mut Vec<Option<Expr>>,
    folded_text: &mut Vec<(Span, String)>,
    meter: &Meter,
) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => fold_element(el, filled, matched_exprs, folded_text, meter),
            ViewNode::Use(used) => fold_use(used, filled, matched_exprs, folded_text, meter),
            ViewNode::For(row) => {
                fold_expr(&mut row.list, filled, meter);
                fold_expr(&mut row.key, filled, meter);
                if row.inline {
                    fold_nodes(&mut row.body, filled, matched_exprs, folded_text, meter);
                } else {
                    fold_use(&mut row.row, filled, matched_exprs, folded_text, meter);
                }
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                fold_expr(condition, filled, meter);
                fold_nodes(core::slice::from_mut(then.as_mut()), filled, matched_exprs, folded_text, meter);
                if let Some(otherwise) = otherwise {
                    fold_nodes(core::slice::from_mut(otherwise.as_mut()), filled, matched_exprs, folded_text, meter);
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                fold_expr(arm, filled, meter);
                let mut remaps: Vec<(usize, usize)> = Vec::new();
                if let ExprKind::Match { cases: arm_cases, .. } = &mut arm.kind {
                    for case in meter.each(arm_cases.iter_mut()) {
                        if let Some(old_id) = case.declares
                            && let Some(Some(subject)) = matched_exprs.get(old_id).cloned()
                        {
                            let mut cloned = subject;
                            if fold_expr(&mut cloned, filled, meter) {
                                let new_id = matched_exprs.len();
                                matched_exprs.push(Some(cloned));
                                case.declares = Some(new_id);
                                remaps.push((old_id, new_id));
                            }
                        }
                    }
                }
                for case in meter.each(cases.iter_mut()) {
                    fold_nodes(core::slice::from_mut(case.shows.as_mut()), filled, matched_exprs, folded_text, meter);
                    if !remaps.is_empty() {
                        remap_matched_in_node(&mut case.shows, &remaps, meter);
                    }
                }
            }
            ViewNode::Children { fallback, .. } => {
                fold_nodes(fallback, filled, matched_exprs, folded_text, meter);
            }
        }
    }
}

fn remap_matched_in_node(node: &mut ViewNode, remaps: &[(usize, usize)], meter: &Meter) {
    let mut f = |expr: &mut Expr| -> bool {
        remap_matched_in_expr(expr, remaps, meter);
        false
    };
    map_exprs_in_node(node, false, meter, &mut f);
}

/// Exhaustively visits every [`Expr`] inside `node` (elements, attributes,
/// content, event handlers, controls, media/canvas/shader/scene3d/model3d/app
/// fields, svg/part children, uses, fills, and `for` loops). When
/// `promote_to_bound` is true, any `Shown::Fixed` or `Content::Fixed` whose
/// expression callback returns `true` is promoted to `Bound`.
fn map_exprs_in_nodes<F: FnMut(&mut Expr) -> bool>(
    nodes: &mut [ViewNode],
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    for node in meter.each(nodes.iter_mut()) {
        map_exprs_in_node(node, promote_to_bound, meter, f);
    }
}

fn map_exprs_in_node<F: FnMut(&mut Expr) -> bool>(
    node: &mut ViewNode,
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    match node {
        ViewNode::Element(el) => map_exprs_in_element(el, promote_to_bound, meter, f),
        ViewNode::Use(used) => map_exprs_in_use(used, promote_to_bound, meter, f),
        ViewNode::For(row) => {
            f(&mut row.list);
            f(&mut row.key);
            if row.inline {
                map_exprs_in_nodes(&mut row.body, promote_to_bound, meter, f);
            } else {
                map_exprs_in_use(&mut row.row, promote_to_bound, meter, f);
            }
        }
        ViewNode::If { condition, then, otherwise, .. } => {
            f(condition);
            map_exprs_in_node(then, promote_to_bound, meter, f);
            if let Some(o) = otherwise {
                map_exprs_in_node(o, promote_to_bound, meter, f);
            }
        }
        ViewNode::Match { arm, cases, .. } => {
            f(arm);
            for case in meter.each(cases.iter_mut()) {
                map_exprs_in_node(&mut case.shows, promote_to_bound, meter, f);
            }
        }
        ViewNode::Children { fallback, .. } => {
            map_exprs_in_nodes(fallback, promote_to_bound, meter, f);
        }
    }
}

fn map_exprs_in_use<F: FnMut(&mut Expr) -> bool>(
    used: &mut UseDecl,
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    for fill in meter.each(used.fills.iter_mut()) {
        map_exprs_in_fill(fill, meter, f);
    }
    if let Some((_, slot_fills)) = &mut used.slot_fill {
        for fill in meter.each(slot_fills.iter_mut()) {
            map_exprs_in_fill(fill, meter, f);
        }
    }
    for attr in meter.each(used.attributes.iter_mut()) {
        map_exprs_in_attribute(attr, promote_to_bound, meter, f);
    }
    if let Some(shared) = &mut used.shared_element {
        map_exprs_in_shown(shared, promote_to_bound, meter, f);
    }
    map_exprs_in_nodes(&mut used.children, promote_to_bound, meter, f);
    for slot_fill in meter.each(used.named_slots.iter_mut()) {
        map_exprs_in_nodes(&mut slot_fill.nodes, promote_to_bound, meter, f);
    }
}

fn map_exprs_in_attribute<F: FnMut(&mut Expr) -> bool>(
    attr: &mut AttributeDecl,
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    map_exprs_in_shown(&mut attr.value, promote_to_bound, meter, f);
    if let Some(d) = &mut attr.disabled {
        map_exprs_in_shown(d, promote_to_bound, meter, f);
    }
}

fn map_exprs_in_shown<F: FnMut(&mut Expr) -> bool>(
    shown: &mut Shown,
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    match shown {
        Shown::Fixed(e) => {
            if f(e) && promote_to_bound {
                let moved = core::mem::replace(
                    e,
                    Expr { span: e.span, ty: Ty::Text, kind: ExprKind::None },
                );
                *shown = Shown::Bound(moved);
            }
        }
        Shown::Bound(e) => {
            f(e);
        }
        Shown::Chosen { condition, then, otherwise } => {
            f(condition);
            map_exprs_in_shown(then, promote_to_bound, meter, f);
            map_exprs_in_shown(otherwise, promote_to_bound, meter, f);
        }
        Shown::Apart(items) => {
            for item in meter.each(items.iter_mut()) {
                map_exprs_in_shown(item, promote_to_bound, meter, f);
            }
        }
        _ => {}
    }
}

fn map_exprs_in_content<F: FnMut(&mut Expr) -> bool>(
    content: &mut Content,
    promote_to_bound: bool,
    f: &mut F,
) {
    match content {
        Content::Fixed(e) => {
            if f(e) && promote_to_bound {
                let moved = core::mem::replace(
                    e,
                    Expr { span: e.span, ty: Ty::Text, kind: ExprKind::None },
                );
                *content = Content::Bound(moved);
            }
        }
        Content::Bound(e) => {
            f(e);
        }
    }
}

fn map_exprs_in_press<F: FnMut(&mut Expr) -> bool>(press: &mut Press, meter: &Meter, f: &mut F) {
    let args = match press {
        Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
    };
    for arg in meter.each(args.iter_mut()) {
        f(arg);
    }
}

fn map_exprs_in_fill<F: FnMut(&mut Expr) -> bool>(fill: &mut Fill, meter: &Meter, f: &mut F) {
    match fill {
        Fill::Value(e) => {
            f(e);
        }
        Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
            for arg in meter.each(leading.iter_mut()) {
                f(arg);
            }
        }
        Fill::Request { .. } => {}
    }
}

fn map_exprs_in_element<F: FnMut(&mut Expr) -> bool>(
    el: &mut ElementDecl,
    promote_to_bound: bool,
    meter: &Meter,
    f: &mut F,
) {
    if let Some(content) = &mut el.content {
        map_exprs_in_content(content, promote_to_bound, f);
    }
    for attr in meter.each(el.attributes.iter_mut()) {
        map_exprs_in_attribute(attr, promote_to_bound, meter, f);
    }
    if let FaceDecl::Running { slant: Some(slant), .. } = &mut el.face {
        map_exprs_in_attribute(slant, promote_to_bound, meter, f);
    }
    for attr in meter.each(el.face_from.iter_mut()) {
        map_exprs_in_attribute(attr, promote_to_bound, meter, f);
    }
    if let Some(disabled) = &mut el.disabled {
        map_exprs_in_shown(disabled, promote_to_bound, meter, f);
    }
    if let Some(shared) = &mut el.shared_element {
        map_exprs_in_shown(shared, promote_to_bound, meter, f);
    }
    if let Some(status_bar) = &mut el.status_bar {
        map_exprs_in_shown(status_bar, promote_to_bound, meter, f);
    }
    if let Some(home_bar) = &mut el.home_bar {
        map_exprs_in_shown(home_bar, promote_to_bound, meter, f);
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
    ] {
        if let Some(press) = press {
            map_exprs_in_press(press, meter, f);
        }
    }
    if let Some(focus) = &mut el.focus {
        map_exprs_in_content(focus, promote_to_bound, f);
    }
    if let Some(overlay) = &mut el.overlay
        && let Some(dismiss) = &mut overlay.dismiss
    {
        map_exprs_in_press(dismiss, meter, f);
    }
    if let Some(input) = &mut el.input {
        map_exprs_in_content(&mut input.value, promote_to_bound, f);
        if let Some(placeholder) = &mut input.placeholder {
            map_exprs_in_content(placeholder, promote_to_bound, f);
        }
        if let Some(change) = &mut input.change {
            map_exprs_in_press(change, meter, f);
        }
        if let Some(submit) = &mut input.submit {
            map_exprs_in_press(submit, meter, f);
        }
    }
    if let Some(scroll) = &mut el.scroll {
        if let Some(index) = &mut scroll.index {
            map_exprs_in_content(index, promote_to_bound, f);
        }
        if let Some(scroll_to) = &mut scroll.scroll_to {
            map_exprs_in_content(scroll_to, promote_to_bound, f);
        }
        if let Some(change) = &mut scroll.change {
            map_exprs_in_press(change, meter, f);
        }
    }
    if let Some(toggle) = &mut el.toggle {
        map_exprs_in_content(&mut toggle.checked, promote_to_bound, f);
        if let Some(change) = &mut toggle.change {
            map_exprs_in_press(change, meter, f);
        }
    }
    if let Some(slider) = &mut el.slider {
        map_exprs_in_content(&mut slider.value, promote_to_bound, f);
        map_exprs_in_content(&mut slider.min, promote_to_bound, f);
        map_exprs_in_content(&mut slider.max, promote_to_bound, f);
        if let Some(step) = &mut slider.step {
            map_exprs_in_content(step, promote_to_bound, f);
        }
        if let Some(change) = &mut slider.change {
            map_exprs_in_press(change, meter, f);
        }
    }
    if let Some(progress) = &mut el.progress {
        map_exprs_in_content(&mut progress.value, promote_to_bound, f);
        map_exprs_in_content(&mut progress.max, promote_to_bound, f);
    }
    if let Some(select) = &mut el.select {
        map_exprs_in_content(&mut select.value, promote_to_bound, f);
        if let Some(placeholder) = &mut select.placeholder {
            map_exprs_in_content(placeholder, promote_to_bound, f);
        }
        if let Some(change) = &mut select.change {
            map_exprs_in_press(change, meter, f);
        }
    }
    if let Some(option) = &mut el.option {
        map_exprs_in_content(&mut option.value, promote_to_bound, f);
        map_exprs_in_content(&mut option.label, promote_to_bound, f);
    }
    if let Some(choices) = &mut el.picture_choices {
        f(&mut choices.expr);
    }
    if let Some(runtime) = &mut el.runtime_picture {
        f(&mut runtime.expr);
    }
    if let Some(video) = &mut el.video {
        match &mut video.source {
            crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                f(expr);
            }
            crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
        }
        if let Some(crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr)) = &mut video.poster {
            f(expr);
        }
        for shown in [
            &mut video.paused,
            &mut video.muted,
            &mut video.looping,
            &mut video.volume,
            &mut video.playback_rate,
            &mut video.current_time,
        ] {
            if let Some(shown) = shown {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for press in [
            &mut video.ended,
            &mut video.pause,
            &mut video.playing,
            &mut video.timeupdate,
            &mut video.durationchange,
        ] {
            if let Some(press) = press {
                map_exprs_in_press(press, meter, f);
            }
        }
    }
    if let Some(canvas) = &mut el.canvas {
        for input in meter.each(canvas.inputs.iter_mut()) {
            if let crate::checked::CanvasInputValue::Value(shown) = &mut input.value {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for ev in meter.each(canvas.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                map_exprs_in_press(action, meter, f);
            }
        }
    }
    if let Some(shader) = &mut el.shader {
        for opt in [&mut shader.paused, &mut shader.time_scale, &mut shader.resolution_scale, &mut shader.depth] {
            if let Some(shown) = opt {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for input in meter.each(shader.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => map_exprs_in_shown(shown, promote_to_bound, meter, f),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    f(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    for effect in meter.each(el.shader_effects.iter_mut()) {
        for opt in [
            &mut effect.enabled,
            &mut effect.max_sample_offset,
            &mut effect.paused,
            &mut effect.time_scale,
            &mut effect.resolution_scale,
        ] {
            if let Some(shown) = opt {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for input in meter.each(effect.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => map_exprs_in_shown(shown, promote_to_bound, meter, f),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    f(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(paint) = &mut el.shader_paint {
        for opt in [&mut paint.opacity, &mut paint.paused, &mut paint.time_scale] {
            if let Some(shown) = opt {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for input in meter.each(paint.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => map_exprs_in_shown(shown, promote_to_bound, meter, f),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    f(expr);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(model) = &mut el.model3d {
        for opt in [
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
        ] {
            if let Some(shown) = opt {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
    }
    if let Some(scene3d) = &mut el.scene3d {
        for opt in [
            &mut scene3d.paused,
            &mut scene3d.time_scale,
            &mut scene3d.exposure,
            &mut scene3d.resolution_scale,
        ] {
            if let Some(shown) = opt {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &mut scene3d.environment {
            f(expr);
        }
        for input in meter.each(scene3d.inputs.iter_mut()) {
            if let crate::checked::Scene3dInputValue::Value(shown) = &mut input.value {
                map_exprs_in_shown(shown, promote_to_bound, meter, f);
            }
        }
        for ev in meter.each(scene3d.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                map_exprs_in_press(action, meter, f);
            }
        }
    }
    if let Some(app) = &mut el.app {
        for attr in meter.each(app.data_attrs.iter_mut()) {
            map_exprs_in_shown(&mut attr.value, promote_to_bound, meter, f);
        }
        for ev in meter.each(app.events.iter_mut()) {
            map_exprs_in_press(&mut ev.press, meter, f);
        }
    }
    if let Some(svg) = &mut el.svg {
        for part in meter.each(svg.parts.iter_mut()) {
            map_exprs_in_element(part, promote_to_bound, meter, f);
        }
    }
    if let Some(drawn) = &mut el.part {
        for part in meter.each(drawn.parts.iter_mut()) {
            map_exprs_in_element(part, promote_to_bound, meter, f);
        }
    }
    map_exprs_in_nodes(&mut el.children, promote_to_bound, meter, f);
}

fn remap_matched_in_expr(expr: &mut Expr, remaps: &[(usize, usize)], meter: &Meter) {
    meter.charge(1);
    match &mut expr.kind {
        ExprKind::Read(Read::Matched(id)) => {
            for &(old_id, new_id) in meter.each(remaps) {
                if *id == old_id {
                    *id = new_id;
                    break;
                }
            }
        }
        ExprKind::Template(parts) => {
            for part in meter.each(parts.iter_mut()) {
                if let Part::Value(v) = part {
                    remap_matched_in_expr(v, remaps, meter);
                }
            }
        }
        ExprKind::List(items) => {
            for item in meter.each(items.iter_mut()) {
                remap_matched_in_expr(item, remaps, meter);
            }
        }
        ExprKind::Field { of, .. }
        | ExprKind::Unwrap(of)
        | ExprKind::Not(of)
        | ExprKind::Negative(of)
        | ExprKind::Given { value: of, .. }
        | ExprKind::As(of) => remap_matched_in_expr(of, remaps, meter),
        ExprKind::Index { of, index } => {
            remap_matched_in_expr(of, remaps, meter);
            remap_matched_in_expr(index, remaps, meter);
        }
        ExprKind::Binary { left, right, .. } => {
            remap_matched_in_expr(left, remaps, meter);
            remap_matched_in_expr(right, remaps, meter);
        }
        ExprKind::If { condition, then, otherwise } => {
            remap_matched_in_expr(condition, remaps, meter);
            remap_matched_in_expr(then, remaps, meter);
            remap_matched_in_expr(otherwise, remaps, meter);
        }
        ExprKind::Match { value, cases } => {
            remap_matched_in_expr(value, remaps, meter);
            for case in meter.each(cases.iter_mut()) {
                remap_matched_in_expr(&mut case.value, remaps, meter);
            }
        }
        ExprKind::Call(call) => match call {
            Call::Function { arguments, .. } => {
                for arg in meter.each(arguments.iter_mut()) {
                    remap_matched_in_expr(&mut arg.value, remaps, meter);
                }
            }
            Call::Shape { fields, .. } => {
                for field in meter.each(fields.iter_mut()) {
                    remap_matched_in_expr(field, remaps, meter);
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
            | Call::BuiltinSortBy { list: of, .. } => remap_matched_in_expr(of, remaps, meter),
            Call::BuiltinParseDigits { text, width } => {
                remap_matched_in_expr(text, remaps, meter);
                remap_matched_in_expr(width, remaps, meter);
            }
            Call::BuiltinMap { list, body, .. } | Call::BuiltinFilter { list, body, .. } => {
                remap_matched_in_expr(list, remaps, meter);
                remap_matched_in_expr(body, remaps, meter);
            }
            Call::Router(RouterCall::Path { values, .. }) => {
                for v in meter.each(values.iter_mut()) {
                    remap_matched_in_expr(v, remaps, meter);
                }
            }
            Call::Router(RouterCall::Change { router, place, .. }) => {
                remap_matched_in_expr(router, remaps, meter);
                if let Some(p) = place {
                    remap_matched_in_expr(p, remaps, meter);
                }
            }
            Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => {
                remap_matched_in_expr(router, remaps, meter);
            }
            Call::Router(RouterCall::Query { entry, .. }) => remap_matched_in_expr(entry, remaps, meter),
            _ => {}
        },
        _ => {}
    }
}

fn fold_use(
    used: &mut UseDecl,
    filled: &BTreeSet<Option<String>>,
    matched_exprs: &mut Vec<Option<Expr>>,
    folded_text: &mut Vec<(Span, String)>,
    meter: &Meter,
) {
    for fill in meter.each(used.fills.iter_mut()) {
        fold_fill(fill, filled, meter);
    }
    if let Some((_, slot_fills)) = &mut used.slot_fill {
        for fill in meter.each(slot_fills.iter_mut()) {
            fold_fill(fill, filled, meter);
        }
    }
    for attr in meter.each(used.attributes.iter_mut()) {
        fold_attribute(attr, filled, meter);
    }
    if let Some(shared) = &mut used.shared_element {
        fold_shown(shared, filled, meter);
    }
    fold_nodes(&mut used.children, filled, matched_exprs, folded_text, meter);
    for slot_fill in meter.each(used.named_slots.iter_mut()) {
        fold_nodes(&mut slot_fill.nodes, filled, matched_exprs, folded_text, meter);
    }
}

fn fold_element(
    el: &mut ElementDecl,
    filled: &BTreeSet<Option<String>>,
    matched_exprs: &mut Vec<Option<Expr>>,
    folded_text: &mut Vec<(Span, String)>,
    meter: &Meter,
) {
    if let Some(content) = &mut el.content
        && let Some(literal) = fold_content(content, filled, meter)
    {
        folded_text.push((el.span, literal));
    }
    for attr in meter.each(el.attributes.iter_mut()) {
        fold_attribute(attr, filled, meter);
    }
    if let FaceDecl::Running { slant: Some(slant), .. } = &mut el.face {
        fold_attribute(slant, filled, meter);
    }
    for attr in meter.each(el.face_from.iter_mut()) {
        fold_attribute(attr, filled, meter);
    }
    if let Some(disabled) = &mut el.disabled {
        fold_shown(disabled, filled, meter);
    }
    if let Some(shared) = &mut el.shared_element {
        fold_shown(shared, filled, meter);
    }
    if let Some(status_bar) = &mut el.status_bar {
        fold_shown(status_bar, filled, meter);
    }
    if let Some(home_bar) = &mut el.home_bar {
        fold_shown(home_bar, filled, meter);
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
    ] {
        if let Some(press) = press {
            fold_press(press, filled, meter);
        }
    }
    if let Some(focus) = &mut el.focus {
        fold_content(focus, filled, meter);
    }
    if let Some(overlay) = &mut el.overlay
        && let Some(dismiss) = &mut overlay.dismiss
    {
        fold_press(dismiss, filled, meter);
    }
    if let Some(input) = &mut el.input {
        fold_content(&mut input.value, filled, meter);
        if let Some(placeholder) = &mut input.placeholder {
            fold_content(placeholder, filled, meter);
        }
        if let Some(change) = &mut input.change {
            fold_press(change, filled, meter);
        }
        if let Some(submit) = &mut input.submit {
            fold_press(submit, filled, meter);
        }
    }
    if let Some(scroll) = &mut el.scroll {
        if let Some(index) = &mut scroll.index {
            fold_content(index, filled, meter);
        }
        if let Some(scroll_to) = &mut scroll.scroll_to {
            fold_content(scroll_to, filled, meter);
        }
        if let Some(change) = &mut scroll.change {
            fold_press(change, filled, meter);
        }
    }
    if let Some(toggle) = &mut el.toggle {
        fold_content(&mut toggle.checked, filled, meter);
        if let Some(change) = &mut toggle.change {
            fold_press(change, filled, meter);
        }
    }
    if let Some(slider) = &mut el.slider {
        fold_content(&mut slider.value, filled, meter);
        fold_content(&mut slider.min, filled, meter);
        fold_content(&mut slider.max, filled, meter);
        if let Some(step) = &mut slider.step {
            fold_content(step, filled, meter);
        }
        if let Some(change) = &mut slider.change {
            fold_press(change, filled, meter);
        }
    }
    if let Some(progress) = &mut el.progress {
        fold_content(&mut progress.value, filled, meter);
        fold_content(&mut progress.max, filled, meter);
    }
    if let Some(select) = &mut el.select {
        fold_content(&mut select.value, filled, meter);
        if let Some(placeholder) = &mut select.placeholder {
            fold_content(placeholder, filled, meter);
        }
        if let Some(change) = &mut select.change {
            fold_press(change, filled, meter);
        }
    }
    if let Some(option) = &mut el.option {
        fold_content(&mut option.value, filled, meter);
        fold_content(&mut option.label, filled, meter);
    }
    if let Some(choices) = &mut el.picture_choices {
        fold_expr(&mut choices.expr, filled, meter);
    }
    if let Some(runtime) = &mut el.runtime_picture {
        fold_expr(&mut runtime.expr, filled, meter);
    }
    if let Some(video) = &mut el.video {
        match &mut video.source {
            crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                fold_expr(expr, filled, meter);
            }
            crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
        }
        if let Some(crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr)) = &mut video.poster {
            fold_expr(expr, filled, meter);
        }
        for shown in [
            &mut video.paused,
            &mut video.muted,
            &mut video.looping,
            &mut video.volume,
            &mut video.playback_rate,
            &mut video.current_time,
        ] {
            if let Some(shown) = shown {
                fold_shown(shown, filled, meter);
            }
        }
        for press in [
            &mut video.ended,
            &mut video.pause,
            &mut video.playing,
            &mut video.timeupdate,
            &mut video.durationchange,
        ] {
            if let Some(press) = press {
                fold_press(press, filled, meter);
            }
        }
    }
    if let Some(canvas) = &mut el.canvas {
        for input in meter.each(canvas.inputs.iter_mut()) {
            if let crate::checked::CanvasInputValue::Value(shown) = &mut input.value {
                fold_shown(shown, filled, meter);
            }
        }
        for ev in meter.each(canvas.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                fold_press(action, filled, meter);
            }
        }
    }
    if let Some(shader) = &mut el.shader {
        for opt in [&mut shader.paused, &mut shader.time_scale, &mut shader.resolution_scale, &mut shader.depth] {
            if let Some(shown) = opt {
                fold_shown(shown, filled, meter);
            }
        }
        for input in meter.each(shader.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => fold_shown(shown, filled, meter),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    fold_expr(expr, filled, meter);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    for effect in meter.each(el.shader_effects.iter_mut()) {
        for opt in [
            &mut effect.enabled,
            &mut effect.max_sample_offset,
            &mut effect.paused,
            &mut effect.time_scale,
            &mut effect.resolution_scale,
        ] {
            if let Some(shown) = opt {
                fold_shown(shown, filled, meter);
            }
        }
        for input in meter.each(effect.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => fold_shown(shown, filled, meter),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    fold_expr(expr, filled, meter);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(paint) = &mut el.shader_paint {
        for opt in [&mut paint.opacity, &mut paint.paused, &mut paint.time_scale] {
            if let Some(shown) = opt {
                fold_shown(shown, filled, meter);
            }
        }
        for input in meter.each(paint.inputs.iter_mut()) {
            match &mut input.value {
                crate::checked::ShaderInputValue::Value(shown) => fold_shown(shown, filled, meter),
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    fold_expr(expr, filled, meter);
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(model) = &mut el.model3d {
        for opt in [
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
        ] {
            if let Some(shown) = opt {
                fold_shown(shown, filled, meter);
            }
        }
    }
    if let Some(scene3d) = &mut el.scene3d {
        for opt in [
            &mut scene3d.paused,
            &mut scene3d.time_scale,
            &mut scene3d.exposure,
            &mut scene3d.resolution_scale,
        ] {
            if let Some(shown) = opt {
                fold_shown(shown, filled, meter);
            }
        }
        if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &mut scene3d.environment {
            fold_expr(expr, filled, meter);
        }
        for input in meter.each(scene3d.inputs.iter_mut()) {
            if let crate::checked::Scene3dInputValue::Value(shown) = &mut input.value {
                fold_shown(shown, filled, meter);
            }
        }
        for ev in meter.each(scene3d.events.iter_mut()) {
            if let Some(action) = &mut ev.action {
                fold_press(action, filled, meter);
            }
        }
    }
    if let Some(app) = &mut el.app {
        for attr in meter.each(app.data_attrs.iter_mut()) {
            fold_shown(&mut attr.value, filled, meter);
        }
        for ev in meter.each(app.events.iter_mut()) {
            fold_press(&mut ev.press, filled, meter);
        }
    }
    if let Some(svg) = &mut el.svg {
        for part in meter.each(svg.parts.iter_mut()) {
            fold_element(part, filled, matched_exprs, folded_text, meter);
        }
    }
    if let Some(drawn) = &mut el.part {
        for part in meter.each(drawn.parts.iter_mut()) {
            fold_element(part, filled, matched_exprs, folded_text, meter);
        }
    }
    fold_nodes(&mut el.children, filled, matched_exprs, folded_text, meter);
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
    info: &mut LoweredInfo,
    owner_folded_text: &[(Span, String)],
    nodes: &mut Vec<ViewNode>,
    in_use_children: bool,
    in_for: u32,
    spec_depth: usize,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
    folded_ifs: &mut Vec<(Span, Option<u32>)>,
    flipped_ifs: &mut Vec<Span>,
    fb_uses: &mut Vec<(Span, ComponentId)>,
) -> bool {
    let mut replaced = false;
    let input = core::mem::take(nodes);
    let mut out = Vec::with_capacity(input.len());
    for node in meter.each(input) {
        match node {
            ViewNode::Children { span, slot, mut fallback } => {
                let slot_key = slot.as_ref().map(|n| n.text.clone());
                if let Some(spec) = slot_specs.get(&slot_key) {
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
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut fallback,
                        in_use_children,
                        in_for,
                        spec_depth,
                        direct_slot_uses,
                        forward_use_spans,
                        folded_ifs,
                        flipped_ifs,
                        fb_uses,
                    ) {
                        replaced = true;
                    }
                    out.extend(meter.each(fallback));
                }
            }
            ViewNode::Element(mut el) => {
                if specialize_slots_in_nodes(
                    program,
                    meter,
                    owner,
                    slot_specs,
                    base_components,
                    extra,
                    matched_exprs,
                    info,
                    owner_folded_text,
                    &mut el.children,
                    in_use_children,
                    in_for,
                    spec_depth,
                    direct_slot_uses,
                    forward_use_spans,
                    folded_ifs,
                    flipped_ifs,
                    fb_uses,
                ) {
                    replaced = true;
                }
                out.push(ViewNode::Element(el));
            }
            ViewNode::Use(mut used) => {
                let mut had = specialize_slots_in_nodes(
                    program,
                    meter,
                    owner,
                    slot_specs,
                    base_components,
                    extra,
                    matched_exprs,
                    info,
                    owner_folded_text,
                    &mut used.children,
                    true,
                    in_for,
                    spec_depth,
                    direct_slot_uses,
                    forward_use_spans,
                    folded_ifs,
                    flipped_ifs,
                    fb_uses,
                );
                let mut kept_named = Vec::new();
                for mut sf in meter.each(core::mem::take(&mut used.named_slots)) {
                    if specialize_slots_in_nodes(
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut sf.nodes,
                        true,
                        in_for,
                        spec_depth,
                        direct_slot_uses,
                        forward_use_spans,
                        folded_ifs,
                        flipped_ifs,
                        fb_uses,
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
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut row.body,
                        true,
                        in_for.saturating_add(1),
                        spec_depth,
                        direct_slot_uses,
                        forward_use_spans,
                        folded_ifs,
                        flipped_ifs,
                        fb_uses,
                    )
                } else {
                    let mut h = specialize_slots_in_nodes(
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut row.row.children,
                        true,
                        in_for,
                        spec_depth,
                        direct_slot_uses,
                        forward_use_spans,
                        folded_ifs,
                        flipped_ifs,
                        fb_uses,
                    );
                    let mut kept_named = Vec::new();
                    for mut sf in meter.each(core::mem::take(&mut row.row.named_slots)) {
                        if specialize_slots_in_nodes(
                            program,
                            meter,
                            owner,
                            slot_specs,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            &mut sf.nodes,
                            true,
                            in_for,
                            spec_depth,
                            direct_slot_uses,
                            forward_use_spans,
                            folded_ifs,
                            flipped_ifs,
                            fb_uses,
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
            ViewNode::If { span, keep, written, condition, then, otherwise } => match condition.kind {
                ExprKind::Boolean(true) => {
                    folded_ifs.push((span, Some(0)));
                    let mut branch = vec![*then];
                    if specialize_slots_in_nodes(
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut branch,
                        in_use_children,
                        in_for,
                        spec_depth,
                        direct_slot_uses,
                        forward_use_spans,
                        folded_ifs,
                        flipped_ifs,
                        fb_uses,
                    ) {
                        replaced = true;
                    }
                    out.extend(meter.each(branch));
                }
                ExprKind::Boolean(false) => {
                    if let Some(other) = otherwise {
                        folded_ifs.push((span, Some(1)));
                        let mut branch = vec![*other];
                        if specialize_slots_in_nodes(
                            program,
                            meter,
                            owner,
                            slot_specs,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            &mut branch,
                            in_use_children,
                            in_for,
                            spec_depth,
                            direct_slot_uses,
                            forward_use_spans,
                            folded_ifs,
                            flipped_ifs,
                            fb_uses,
                        ) {
                            replaced = true;
                        }
                        out.extend(meter.each(branch));
                    } else {
                        folded_ifs.push((span, None));
                    }
                }
                _ => {
                    let mut then_nodes = vec![*then];
                    let mut then_direct = Vec::new();
                    let mut then_fwd = Vec::new();
                    let mut then_folded = Vec::new();
                    let mut then_flipped = Vec::new();
                    let mut then_fb = Vec::new();
                    let then_rep = specialize_slots_in_nodes(
                        program,
                        meter,
                        owner,
                        slot_specs,
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        owner_folded_text,
                        &mut then_nodes,
                        in_use_children,
                        in_for,
                        spec_depth,
                        &mut then_direct,
                        &mut then_fwd,
                        &mut then_folded,
                        &mut then_flipped,
                        &mut then_fb,
                    );
                    let mut else_nodes = otherwise.map(|o| vec![*o]).unwrap_or_default();
                    let mut else_direct = Vec::new();
                    let mut else_fwd = Vec::new();
                    let mut else_folded = Vec::new();
                    let mut else_flipped = Vec::new();
                    let mut else_fb = Vec::new();
                    let else_rep = if !else_nodes.is_empty() {
                        specialize_slots_in_nodes(
                            program,
                            meter,
                            owner,
                            slot_specs,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            &mut else_nodes,
                            in_use_children,
                            in_for,
                            spec_depth,
                            &mut else_direct,
                            &mut else_fwd,
                            &mut else_folded,
                            &mut else_flipped,
                            &mut else_fb,
                        )
                    } else {
                        false
                    };
                    replaced |= then_rep || else_rep;
                    let else_span = Span {
                        start: Pos {
                            line: span.start.line,
                            column: span.start.column.saturating_add(1),
                        },
                        end: span.end,
                    };
                    match (then_nodes.is_empty(), else_nodes.is_empty()) {
                        (true, true) => {
                            folded_ifs.push((span, None));
                        }
                        (true, false) => {
                            flipped_ifs.push(span);
                            let packed = pack_branch_node(
                                program,
                                meter,
                                owner,
                                else_span,
                                base_components,
                                extra,
                                matched_exprs,
                                info,
                                owner_folded_text,
                                else_nodes,
                                in_use_children,
                                in_for,
                                spec_depth,
                                else_direct,
                                else_fwd,
                                else_folded,
                                else_flipped,
                                else_fb,
                                direct_slot_uses,
                                forward_use_spans,
                                folded_ifs,
                                flipped_ifs,
                                fb_uses,
                            );
                            let negated = Expr {
                                span: condition.span,
                                ty: Ty::Boolean,
                                kind: ExprKind::Not(Box::new(condition)),
                            };
                            out.push(ViewNode::If {
                                span,
                                keep,
                                written,
                                condition: negated,
                                then: Box::new(packed),
                                otherwise: None,
                            });
                        }
                        (false, true) => {
                            let packed = pack_branch_node(
                                program,
                                meter,
                                owner,
                                span,
                                base_components,
                                extra,
                                matched_exprs,
                                info,
                                owner_folded_text,
                                then_nodes,
                                in_use_children,
                                in_for,
                                spec_depth,
                                then_direct,
                                then_fwd,
                                then_folded,
                                then_flipped,
                                then_fb,
                                direct_slot_uses,
                                forward_use_spans,
                                folded_ifs,
                                flipped_ifs,
                                fb_uses,
                            );
                            out.push(ViewNode::If {
                                span,
                                keep,
                                written,
                                condition,
                                then: Box::new(packed),
                                otherwise: None,
                            });
                        }
                        (false, false) => {
                            let packed_then = pack_branch_node(
                                program,
                                meter,
                                owner,
                                span,
                                base_components,
                                extra,
                                matched_exprs,
                                info,
                                owner_folded_text,
                                then_nodes,
                                in_use_children,
                                in_for,
                                spec_depth,
                                then_direct,
                                then_fwd,
                                then_folded,
                                then_flipped,
                                then_fb,
                                direct_slot_uses,
                                forward_use_spans,
                                folded_ifs,
                                flipped_ifs,
                                fb_uses,
                            );
                            let packed_else = pack_branch_node(
                                program,
                                meter,
                                owner,
                                else_span,
                                base_components,
                                extra,
                                matched_exprs,
                                info,
                                owner_folded_text,
                                else_nodes,
                                in_use_children,
                                in_for,
                                spec_depth,
                                else_direct,
                                else_fwd,
                                else_folded,
                                else_flipped,
                                else_fb,
                                direct_slot_uses,
                                forward_use_spans,
                                folded_ifs,
                                flipped_ifs,
                                fb_uses,
                            );
                            out.push(ViewNode::If {
                                span,
                                keep,
                                written,
                                condition,
                                then: Box::new(packed_then),
                                otherwise: Some(Box::new(packed_else)),
                            });
                        }
                    }
                }
            },
            ViewNode::Match { span, arm, chosen, mut cases } => {
                // Fold constant `if` / `else if` chains (`Chosen::Conditions`)
                // whose arm index simplified to a literal number after `has_slot`
                // folding, dropping inactive arms before forwarded slot fills
                // check emptiness.
                if matches!(chosen, Chosen::Conditions { .. })
                    && let ExprKind::Number(n) = arm.kind
                    && n >= 0.0
                    && n.fract() == 0.0
                {
                    let idx = n as usize;
                    if idx < cases.len() {
                        folded_ifs.push((span, Some(u32::try_from(idx).unwrap_or(u32::MAX))));
                        let orig = *cases.swap_remove(idx).shows;
                        let mut branch = vec![orig];
                        if specialize_slots_in_nodes(
                            program,
                            meter,
                            owner,
                            slot_specs,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            &mut branch,
                            in_use_children,
                            in_for,
                            spec_depth,
                            direct_slot_uses,
                            forward_use_spans,
                            folded_ifs,
                            flipped_ifs,
                            fb_uses,
                        ) {
                            replaced = true;
                        }
                        out.extend(meter.each(branch));
                    } else {
                        folded_ifs.push((span, None));
                    }
                } else {
                    for case in meter.each(cases.iter_mut()) {
                        let placeholder = Box::new(ViewNode::Children { span: case.span, slot: None, fallback: Vec::new() });
                        let orig = *core::mem::replace(&mut case.shows, placeholder);
                        let mut case_nodes = vec![orig];
                        let mut case_direct = Vec::new();
                        let mut case_fwd = Vec::new();
                        let mut case_folded = Vec::new();
                        let mut case_flipped = Vec::new();
                        let mut case_fb = Vec::new();
                        if specialize_slots_in_nodes(
                            program,
                            meter,
                            owner,
                            slot_specs,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            &mut case_nodes,
                            in_use_children,
                            in_for,
                            spec_depth,
                            &mut case_direct,
                            &mut case_fwd,
                            &mut case_folded,
                            &mut case_flipped,
                            &mut case_fb,
                        ) {
                            replaced = true;
                        }
                        case.shows = Box::new(pack_branch_node(
                            program,
                            meter,
                            owner,
                            case.span,
                            base_components,
                            extra,
                            matched_exprs,
                            info,
                            owner_folded_text,
                            case_nodes,
                            in_use_children,
                            in_for,
                            spec_depth,
                            case_direct,
                            case_fwd,
                            case_folded,
                            case_flipped,
                            case_fb,
                            direct_slot_uses,
                            forward_use_spans,
                            folded_ifs,
                            flipped_ifs,
                            fb_uses,
                        ));
                    }
                    out.push(ViewNode::Match { span, arm, chosen, cases });
                }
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
    info: &mut LoweredInfo,
    owner_folded_text: &[(Span, String)],
    mut nodes: Vec<ViewNode>,
    in_use_children: bool,
    in_for: u32,
    spec_depth: usize,
    sub_direct: Vec<(Span, ComponentId)>,
    sub_fwd: Vec<Span>,
    sub_folded: Vec<(Span, Option<u32>)>,
    sub_flipped: Vec<Span>,
    sub_fb: Vec<(Span, ComponentId)>,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
    folded_ifs: &mut Vec<(Span, Option<u32>)>,
    flipped_ifs: &mut Vec<Span>,
    fb_uses: &mut Vec<(Span, ComponentId)>,
) -> ViewNode {
    // Only return a single node directly when it is a valid conditional arm
    // (`Element`, `Use`, or bare `Children`). Control-flow nodes (`If`, `Match`,
    // `For`) and 0/>=2 node fragments must be wrapped in a synthetic component
    // so `emit/view.rs` never sees an `If`/`Match`/`For` directly as an arm.
    if nodes.len() == 1
        && matches!(
            nodes.first(),
            Some(ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::Children { .. })
        )
    {
        direct_slot_uses.extend(meter.each(sub_direct));
        forward_use_spans.extend(meter.each(sub_fwd));
        folded_ifs.extend(meter.each(sub_folded));
        flipped_ifs.extend(meter.each(sub_flipped));
        fb_uses.extend(meter.each(sub_fb));
        return nodes.pop().unwrap();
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
    let fb_hints = CallerGuardHints {
        folded: &sub_folded,
        flipped: &sub_flipped,
        folded_text: owner_folded_text,
    };
    lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, info, fb_hints, &mut nodes, 0, spec_depth);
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
    extra.push(synth);
    let fb_id = ComponentId(synth_index);
    info.specialized.insert(fb_id);
    fb_hints.copy_to(meter, info, fb_id);
    if !sub_fb.is_empty() {
        info.fallback_uses.entry(fb_id).or_default().extend(meter.each(sub_fb));
    }
    if !in_use_children {
        fb_uses.push((span, fb_id));
        if has_slot_uses {
            direct_slot_uses.push((span, fb_id));
        }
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
        slot_fill: None,
        slot_target: None,
        named_slot_targets: Vec::new(),
        placement_carrier: false,
    })
}

/// Lowers `transferable` enhanced receivers in-place (preserving their single
/// shared `ComponentId` and `transferable` mark so `moves::carry` carries one
/// living instance with live state across transitions). Each call site supplies
/// a synthetic `$site` discriminator, per-slot `$has_slot_*` booleans, and
/// optional/no-op-padded captured slot props; inside the receiver, each
/// `children [name]` dispatches on `$site` (`ViewNode::If` / `ViewNode::Match`
/// `Chosen::Conditions`) and each `has_slot(...)` reads its `$has_slot_*` prop.
fn lower_transferable_enhanced_components(
    program: &Checked,
    meter: &Meter,
    original_count: usize,
    out: &mut Checked,
    extra: &mut Vec<ComponentDecl>,
    info: &mut LoweredInfo,
) {
    let mut transferable_indices = Vec::new();
    for comp_idx in meter.each(0..original_count) {
        if program.components.get(comp_idx).is_some_and(|c| c.transferable.is_some())
            && receiver_uses_enhanced_slots(program, meter, comp_idx)
        {
            transferable_indices.push(comp_idx);
        }
    }
    if transferable_indices.is_empty() {
        return;
    }
    for t_idx in meter.each(transferable_indices) {
        if meter.out() {
            break;
        }
        lower_one_transferable_enhanced(program, meter, original_count, t_idx, out, extra, info);
    }
}

struct TransferSiteFill {
    site_k: usize,
    slot_key: Option<String>,
    fill_id: ComponentId,
    fill_name: String,
    forward_fills: Vec<Fill>,
    has_children: bool,
}

struct TransferCapturedProp {
    owner_site: usize,
    ty: Ty,
    already_optional: bool,
    fill_at_owner: Fill,
}

fn lower_one_transferable_enhanced(
    program: &Checked,
    meter: &Meter,
    original_count: usize,
    t_idx: usize,
    out: &mut Checked,
    extra: &mut Vec<ComponentDecl>,
    info: &mut LoweredInfo,
) {
    let target_cid = ComponentId(t_idx);
    // Compute the exact list of declared slots on `t_comp` so `$has_slot_*`
    // prop order is deterministic.
    let (base_props_len, declared_slots, t_span, t_uses_has_slot) = {
        let Some(t_comp) = out.components.get(t_idx) else { return };
        let mut slots: Vec<Option<String>> = Vec::new();
        if t_comp.slot.is_some() {
            slots.push(None);
        }
        for s in meter.each(&t_comp.slots) {
            if !slots.contains(&s.name) {
                slots.push(s.name.clone());
            }
        }
        (t_comp.props.len(), slots, t_comp.span, t_comp.uses_has_slot)
    };

    let site_prop_idx = base_props_len;
    let mut has_slot_props: BTreeMap<Option<String>, usize> = BTreeMap::new();
    let mut next_prop_idx = site_prop_idx.saturating_add(1);
    for slot_key in meter.each(&declared_slots) {
        has_slot_props.insert(slot_key.clone(), next_prop_idx);
        next_prop_idx = next_prop_idx.saturating_add(1);
    }

    let mut site_fills: Vec<TransferSiteFill> = Vec::new();
    let mut captured_props: Vec<TransferCapturedProp> = Vec::new();
    let mut site_filled_sets: Vec<BTreeSet<Option<String>>> = Vec::new();
    let mut site_count: usize = 0;

    // Pass A: collect all call sites targeting `target_cid` across `out.components`
    // and `extra`, lowering each site's passed slot bodies into synthetic fill
    // components and reserving captured prop slots on `t_comp`.
    let total_callers = original_count.saturating_add(extra.len());
    for caller_pos in meter.each(0..total_callers) {
        if caller_pos == t_idx || meter.out() {
            continue;
        }
        let caller_snapshot = if caller_pos < original_count {
            out.components.get(caller_pos).cloned()
        } else {
            extra.get(caller_pos.saturating_sub(original_count)).cloned()
        };
        let Some(caller_comp) = caller_snapshot else { continue };
        let mut view = if caller_pos < original_count {
            core::mem::take(&mut out.components[caller_pos].view)
        } else {
            core::mem::take(&mut extra[caller_pos.saturating_sub(original_count)].view)
        };
        collect_transferable_sites_in_nodes(
            program,
            meter,
            &caller_comp,
            target_cid,
            original_count,
            extra,
            &mut out.matched,
            info,
            &mut view,
            0,
            &mut next_prop_idx,
            &mut site_count,
            &mut site_fills,
            &mut captured_props,
            &mut site_filled_sets,
        );
        if caller_pos < original_count {
            out.components[caller_pos].view = view;
        } else {
            extra[caller_pos.saturating_sub(original_count)].view = view;
        }
    }

    // If unplaced (0 call sites), finalize like a normal unplaced enhanced
    // component so its editor artboard renders its fallback cleanly.
    if site_count == 0 {
        let Some(t_comp) = out.components.get_mut(t_idx) else { return };
        let empty_filled: BTreeSet<Option<String>> = BTreeSet::new();
        let mut folded_text = Vec::new();
        fold_has_slot_in_component(t_comp, &empty_filled, &mut out.matched, &mut folded_text, meter);
        let mut view = core::mem::take(&mut t_comp.view);
        t_comp.uses_has_slot = false;
        t_comp.slots = Vec::new();
        let empty_slots: BTreeMap<Option<String>, SlotSpec> = BTreeMap::new();
        let mut direct_uses = Vec::new();
        let mut fwd_spans = Vec::new();
        let mut folded = Vec::new();
        let mut flipped = Vec::new();
        let mut fb_uses = Vec::new();
        specialize_slots_in_nodes(
            program,
            meter,
            t_comp,
            &empty_slots,
            original_count,
            extra,
            &mut out.matched,
            info,
            &folded_text,
            &mut view,
            false,
            0,
            0,
            &mut direct_uses,
            &mut fwd_spans,
            &mut folded,
            &mut flipped,
            &mut fb_uses,
        );
        let hints = CallerGuardHints {
            folded: &folded,
            flipped: &flipped,
            folded_text: &folded_text,
        };
        lower_nodes(program, meter, t_comp, original_count, extra, &mut out.matched, info, hints, &mut view, 0, 0);
        t_comp.view = view;
        info.specialized.insert(target_cid);
        hints.copy_to(meter, info, target_cid);
        if !fb_uses.is_empty() {
            info.fallback_uses.entry(target_cid).or_default().extend(meter.each(fb_uses));
        }
        return;
    }

    // Append synthetic `$site`, `$has_slot_*`, and captured props onto `t_comp`.
    if let Some(t_comp) = out.components.get_mut(t_idx) {
        t_comp.props.push(FieldDecl {
            span: t_span,
            name: Name { span: t_span, text: "$site".to_owned() },
            ty: Ty::Number,
            label: None,
            rules: Vec::new(),
        });
        for (idx, _) in meter.each(declared_slots.iter().enumerate()) {
            let name = format!("$has_slot_{idx}");
            meter.charge(name.len().saturating_add(1));
            t_comp.props.push(FieldDecl {
                span: t_span,
                name: Name { span: t_span, text: name },
                ty: Ty::Boolean,
                label: None,
                rules: Vec::new(),
            });
        }
        for (idx, cap_prop) in meter.each(captured_props.iter().enumerate()) {
            let name = format!("$ts_{idx}");
            meter.charge(name.len().saturating_add(1));
            let prop_ty = if matches!(cap_prop.ty, Ty::Action(_)) || cap_prop.already_optional {
                cap_prop.ty.clone()
            } else {
                Ty::Optional(Box::new(cap_prop.ty.clone()))
            };
            t_comp.props.push(FieldDecl {
                span: t_span,
                name: Name { span: t_span, text: name },
                ty: prop_ty,
                label: None,
                rules: Vec::new(),
            });
        }
    }

    // Pass B: append `$site`, `$has_slot_*`, and captured fills to every call
    // site targeting `target_cid`, using the exact same traversal order.
    let mut cursor_site: usize = 0;
    for caller_pos in meter.each(0..total_callers) {
        if caller_pos == t_idx || meter.out() {
            continue;
        }
        let caller_mut = if caller_pos < original_count {
            out.components.get_mut(caller_pos)
        } else {
            extra.get_mut(caller_pos.saturating_sub(original_count))
        };
        let Some(caller_comp) = caller_mut else { continue };
        let mut view = core::mem::take(&mut caller_comp.view);
        let mut actions = core::mem::take(&mut caller_comp.actions);
        let mut noop_actions: Vec<(Vec<Ty>, usize)> = Vec::new();
        append_transferable_fills_in_nodes(
            meter,
            target_cid,
            &declared_slots,
            &site_filled_sets,
            &captured_props,
            &mut actions,
            &mut noop_actions,
            &mut view,
            &mut cursor_site,
        );
        caller_comp.actions = actions;
        caller_comp.view = view;
    }

    // Pass C: rewrite `t_comp` in-place (preserving `ComponentId(t_idx)` and
    // `t_comp.transferable`).
    let Some(t_comp) = out.components.get_mut(t_idx) else { return };
    if t_uses_has_slot {
        replace_has_slot_with_props_in_component(t_comp, &has_slot_props, &mut out.matched, meter);
    }
    let mut view = core::mem::take(&mut t_comp.view);
    t_comp.uses_has_slot = false;
    t_comp.slots = Vec::new();
    let mut direct_uses = Vec::new();
    let mut fwd_spans = Vec::new();
    let mut fb_uses = Vec::new();
    replace_transferable_children_in_nodes(
        program,
        meter,
        t_comp,
        site_prop_idx,
        &site_fills,
        original_count,
        extra,
        &mut out.matched,
        info,
        &mut view,
        false,
        0,
        &mut direct_uses,
        &mut fwd_spans,
        &mut fb_uses,
    );
    lower_nodes(
        program,
        meter,
        t_comp,
        original_count,
        extra,
        &mut out.matched,
        info,
        CallerGuardHints::default(),
        &mut view,
        0,
        0,
    );
    t_comp.view = view;
    t_comp.slot_uses.extend(meter.each(direct_uses));
    if !fwd_spans.is_empty() {
        collect_forwarded_slot_uses(meter, &t_comp.view, &fwd_spans, &mut t_comp.slot_uses);
    }
    info.specialized.insert(target_cid);
    if !fb_uses.is_empty() {
        info.fallback_uses.entry(target_cid).or_default().extend(meter.each(fb_uses));
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_transferable_sites_in_nodes(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    target_cid: ComponentId,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    info: &mut LoweredInfo,
    nodes: &mut [ViewNode],
    in_for: u32,
    next_prop_idx: &mut usize,
    site_count: &mut usize,
    site_fills: &mut Vec<TransferSiteFill>,
    captured_props: &mut Vec<TransferCapturedProp>,
    site_filled_sets: &mut Vec<BTreeSet<Option<String>>>,
) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => {
                collect_transferable_sites_in_nodes(
                    program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                    &mut el.children, in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                );
            }
            ViewNode::Use(used) => {
                if used.component == target_cid {
                    collect_one_transferable_site(
                        program, meter, caller, base_components, extra, matched_exprs, info, used, in_for,
                        next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                } else {
                    collect_transferable_sites_in_nodes(
                        program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                        &mut used.children, in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                    for sf in meter.each(used.named_slots.iter_mut()) {
                        collect_transferable_sites_in_nodes(
                            program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                            &mut sf.nodes, in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                        );
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    collect_transferable_sites_in_nodes(
                        program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                        &mut row.body, in_for.saturating_add(1), next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                } else if row.row.component == target_cid {
                    collect_one_transferable_site(
                        program, meter, caller, base_components, extra, matched_exprs, info, &mut row.row,
                        in_for.saturating_add(1), next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                } else {
                    collect_transferable_sites_in_nodes(
                        program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                        &mut row.row.children, in_for.saturating_add(1), next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                    for sf in meter.each(row.row.named_slots.iter_mut()) {
                        collect_transferable_sites_in_nodes(
                            program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                            &mut sf.nodes, in_for.saturating_add(1), next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                        );
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                collect_transferable_sites_in_nodes(
                    program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                    core::slice::from_mut(then.as_mut()), in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                );
                if let Some(o) = otherwise {
                    collect_transferable_sites_in_nodes(
                        program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                        core::slice::from_mut(o.as_mut()), in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    collect_transferable_sites_in_nodes(
                        program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                        core::slice::from_mut(case.shows.as_mut()), in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                    );
                }
            }
            ViewNode::Children { fallback, .. } => {
                collect_transferable_sites_in_nodes(
                    program, meter, caller, target_cid, base_components, extra, matched_exprs, info,
                    fallback, in_for, next_prop_idx, site_count, site_fills, captured_props, site_filled_sets,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_one_transferable_site(
    program: &Checked,
    meter: &Meter,
    caller: &ComponentDecl,
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    info: &mut LoweredInfo,
    used: &mut UseDecl,
    in_for: u32,
    next_prop_idx: &mut usize,
    site_count: &mut usize,
    site_fills: &mut Vec<TransferSiteFill>,
    captured_props: &mut Vec<TransferCapturedProp>,
    site_filled_sets: &mut Vec<BTreeSet<Option<String>>>,
) {
    let site_k = *site_count;
    *site_count = site_count.saturating_add(1);
    let mut filled_set: BTreeSet<Option<String>> = BTreeSet::new();

    let mut lower_body = |slot_key: Option<String>,
                          slot_span: Span,
                          mut body: Vec<ViewNode>,
                          extra: &mut Vec<ComponentDecl>,
                          matched_exprs: &mut Vec<Option<Expr>>,
                          info: &mut LoweredInfo|
     -> ComponentId {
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
        let cap_props_clone = cap.props.clone();
        let mut synth = ComponentDecl {
            file: caller.file,
            span: slot_span,
            name: Name { span: used.name.span, text: provisional_name },
            root: false,
            explicitly_exported: false,
            transferable: None,
            slot: cap.has_children.then_some(slot_span),
            slots: Vec::new(),
            uses_has_slot: false,
            slot_fill: Some(None),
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
        lower_nodes(program, meter, &synth, base_components, extra, matched_exprs, info, CallerGuardHints::default(), &mut body, 0, 0);
        let mut forwarded_uses = Vec::new();
        collect_slot_target_uses(meter, base_components, extra, &body, &mut forwarded_uses);
        let synth_index = base_components.saturating_add(extra.len());
        let synth_name = format!("{}$slot_{}", caller.name.text, extra.len());
        meter.charge(synth_name.len().saturating_add(1));
        synth.name.text = synth_name.clone();
        synth.slot_uses = forwarded_uses;
        synth.view = body;
        extra.push(synth);

        let mut forward_fills = Vec::new();
        for (prop, fill) in meter.each(cap_props_clone.into_iter().zip(cap.fills)) {
            let prop_idx = *next_prop_idx;
            *next_prop_idx = next_prop_idx.saturating_add(1);
            let already_optional = matches!(prop.ty, Ty::Optional(_));
            if matches!(prop.ty, Ty::Action(_)) {
                forward_fills.push(Fill::Prop {
                    span: prop.span,
                    prop: prop_idx,
                    leading: Vec::new(),
                });
            } else if already_optional {
                forward_fills.push(Fill::Value(Expr {
                    span: prop.span,
                    ty: prop.ty.clone(),
                    kind: ExprKind::Read(Read::Prop(prop_idx)),
                }));
            } else {
                let opt_ty = Ty::Optional(Box::new(prop.ty.clone()));
                forward_fills.push(Fill::Value(Expr {
                    span: prop.span,
                    ty: prop.ty.clone(),
                    kind: ExprKind::Unwrap(Box::new(Expr {
                        span: prop.span,
                        ty: opt_ty,
                        kind: ExprKind::Read(Read::Prop(prop_idx)),
                    })),
                }));
            }
            captured_props.push(TransferCapturedProp {
                owner_site: site_k,
                ty: prop.ty,
                already_optional,
                fill_at_owner: fill,
            });
        }

        let fill_id = ComponentId(synth_index);
        site_fills.push(TransferSiteFill {
            site_k,
            slot_key: slot_key.clone(),
            fill_id,
            fill_name: synth_name,
            forward_fills,
            has_children: cap.has_children,
        });
        filled_set.insert(slot_key);
        fill_id
    };

    let default_children = core::mem::take(&mut used.children);
    if !default_children.is_empty() {
        let fill_id = lower_body(None, used.span, default_children, extra, matched_exprs, info);
        used.slot_target = Some(fill_id);
    }
    let named_slots = core::mem::take(&mut used.named_slots);
    for named in meter.each(named_slots) {
        if named.nodes.is_empty() {
            continue;
        }
        let slot_name = named.name.text.clone();
        let fill_id = lower_body(Some(slot_name.clone()), named.span, named.nodes, extra, matched_exprs, info);
        used.named_slot_targets.push((slot_name, fill_id));
    }
    site_filled_sets.push(filled_set);
}

#[allow(clippy::too_many_arguments)]
fn append_transferable_fills_in_nodes(
    meter: &Meter,
    target_cid: ComponentId,
    declared_slots: &[Option<String>],
    site_filled_sets: &[BTreeSet<Option<String>>],
    captured_props: &[TransferCapturedProp],
    caller_actions: &mut Vec<ActionDecl>,
    noop_actions: &mut Vec<(Vec<Ty>, usize)>,
    nodes: &mut [ViewNode],
    cursor_site: &mut usize,
) {
    for node in meter.each(nodes.iter_mut()) {
        match node {
            ViewNode::Element(el) => {
                append_transferable_fills_in_nodes(
                    meter, target_cid, declared_slots, site_filled_sets, captured_props,
                    caller_actions, noop_actions, &mut el.children, cursor_site,
                );
            }
            ViewNode::Use(used) => {
                if used.component == target_cid {
                    append_one_transferable_fill(
                        meter, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, used, cursor_site,
                    );
                } else {
                    append_transferable_fills_in_nodes(
                        meter, target_cid, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, &mut used.children, cursor_site,
                    );
                    for sf in meter.each(used.named_slots.iter_mut()) {
                        append_transferable_fills_in_nodes(
                            meter, target_cid, declared_slots, site_filled_sets, captured_props,
                            caller_actions, noop_actions, &mut sf.nodes, cursor_site,
                        );
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    append_transferable_fills_in_nodes(
                        meter, target_cid, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, &mut row.body, cursor_site,
                    );
                } else if row.row.component == target_cid {
                    append_one_transferable_fill(
                        meter, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, &mut row.row, cursor_site,
                    );
                } else {
                    append_transferable_fills_in_nodes(
                        meter, target_cid, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, &mut row.row.children, cursor_site,
                    );
                    for sf in meter.each(row.row.named_slots.iter_mut()) {
                        append_transferable_fills_in_nodes(
                            meter, target_cid, declared_slots, site_filled_sets, captured_props,
                            caller_actions, noop_actions, &mut sf.nodes, cursor_site,
                        );
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                append_transferable_fills_in_nodes(
                    meter, target_cid, declared_slots, site_filled_sets, captured_props,
                    caller_actions, noop_actions, core::slice::from_mut(then.as_mut()), cursor_site,
                );
                if let Some(o) = otherwise {
                    append_transferable_fills_in_nodes(
                        meter, target_cid, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, core::slice::from_mut(o.as_mut()), cursor_site,
                    );
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter_mut()) {
                    append_transferable_fills_in_nodes(
                        meter, target_cid, declared_slots, site_filled_sets, captured_props,
                        caller_actions, noop_actions, core::slice::from_mut(case.shows.as_mut()), cursor_site,
                    );
                }
            }
            ViewNode::Children { fallback, .. } => {
                append_transferable_fills_in_nodes(
                    meter, target_cid, declared_slots, site_filled_sets, captured_props,
                    caller_actions, noop_actions, fallback, cursor_site,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_one_transferable_fill(
    meter: &Meter,
    declared_slots: &[Option<String>],
    site_filled_sets: &[BTreeSet<Option<String>>],
    captured_props: &[TransferCapturedProp],
    caller_actions: &mut Vec<ActionDecl>,
    noop_actions: &mut Vec<(Vec<Ty>, usize)>,
    used: &mut UseDecl,
    cursor_site: &mut usize,
) {
    let site_k = *cursor_site;
    *cursor_site = cursor_site.saturating_add(1);
    let filled = site_filled_sets.get(site_k);
    used.fills.push(Fill::Value(Expr {
        span: used.span,
        ty: Ty::Number,
        kind: ExprKind::Number(site_k as f64),
    }));
    for slot_key in meter.each(declared_slots) {
        let present = filled.is_some_and(|set| set.contains(slot_key));
        used.fills.push(Fill::Value(Expr {
            span: used.span,
            ty: Ty::Boolean,
            kind: ExprKind::Boolean(present),
        }));
    }
    for cap in meter.each(captured_props) {
        if cap.owner_site == site_k {
            if matches!(cap.ty, Ty::Action(_)) || cap.already_optional {
                used.fills.push(cap.fill_at_owner.clone());
            } else if let Fill::Value(expr) = &cap.fill_at_owner {
                used.fills.push(Fill::Value(Expr {
                    span: expr.span,
                    ty: Ty::Optional(Box::new(cap.ty.clone())),
                    kind: ExprKind::As(Box::new(expr.clone())),
                }));
            } else {
                used.fills.push(cap.fill_at_owner.clone());
            }
        } else if let Ty::Action(takes) = &cap.ty {
            let noop_idx = if let Some((_, idx)) = meter.each(noop_actions.iter()).find(|(t, _)| t == takes) {
                *idx
            } else {
                let idx = caller_actions.len();
                let name = format!("$slot_noop_{idx}");
                meter.charge(name.len().saturating_add(takes.len()).saturating_add(1));
                let receives = meter
                    .each(takes.iter().enumerate())
                    .map(|(i, ty)| FieldDecl {
                        span: used.span,
                        name: Name { span: used.span, text: format!("$p{i}") },
                        ty: ty.clone(),
                        label: None,
                        rules: Vec::new(),
                    })
                    .collect();
                caller_actions.push(ActionDecl {
                    span: used.span,
                    name: Name { span: used.span, text: name },
                    receives,
                    steps: Vec::new(),
                    writes: Vec::new(),
                    home: Home::Either,
                    needs: Vec::new(),
                });
                noop_actions.push((takes.clone(), idx));
                idx
            };
            used.fills.push(Fill::Action {
                span: used.span,
                action: noop_idx,
                leading: Vec::new(),
            });
        } else {
            let opt_ty = if cap.already_optional {
                cap.ty.clone()
            } else {
                Ty::Optional(Box::new(cap.ty.clone()))
            };
            used.fills.push(Fill::Value(Expr {
                span: used.span,
                ty: opt_ty,
                kind: ExprKind::None,
            }));
        }
    }
}

fn replace_has_slot_with_props_in_component(
    comp: &mut ComponentDecl,
    has_slot_props: &BTreeMap<Option<String>, usize>,
    matched_exprs: &mut Vec<Option<Expr>>,
    meter: &Meter,
) {
    let mut replace_expr = |expr: &mut Expr| replace_has_slot_in_expr(expr, has_slot_props, meter);
    for state in meter.each(comp.states.iter_mut()) {
        replace_expr(&mut state.value);
    }
    for derive in meter.each(comp.derives.iter_mut()) {
        replace_expr(&mut derive.value);
    }
    for action in meter.each(comp.actions.iter_mut()) {
        replace_has_slot_in_steps(&mut action.steps, has_slot_props, meter);
    }
    for subject in meter.each(matched_exprs.iter_mut()) {
        if let Some(expr) = subject {
            replace_expr(expr);
        }
    }
    map_exprs_in_nodes(&mut comp.view, true, meter, &mut replace_expr);
}

fn replace_has_slot_in_steps(
    steps: &mut [ActionStep],
    has_slot_props: &BTreeMap<Option<String>, usize>,
    meter: &Meter,
) {
    for step in meter.each(steps.iter_mut()) {
        match step {
            ActionStep::Assign { value, .. } | ActionStep::Let { value, .. } => {
                replace_has_slot_in_expr(value, has_slot_props, meter);
            }
            ActionStep::If { condition, then, otherwise, .. } => {
                replace_has_slot_in_expr(condition, has_slot_props, meter);
                replace_has_slot_in_steps(then, has_slot_props, meter);
                if let Some(o) = otherwise {
                    replace_has_slot_in_steps(o, has_slot_props, meter);
                }
            }
            ActionStep::Match { subject, cases, .. } => {
                replace_has_slot_in_expr(subject, has_slot_props, meter);
                for case in meter.each(cases.iter_mut()) {
                    replace_has_slot_in_steps(&mut case.steps, has_slot_props, meter);
                }
            }
            ActionStep::SendInto { arguments, .. } | ActionStep::Send { arguments, .. } => {
                for arg in meter.each(arguments.iter_mut()) {
                    replace_has_slot_in_expr(&mut arg.value, has_slot_props, meter);
                }
            }
            ActionStep::Action { arguments, .. } | ActionStep::Prop { arguments, .. } => {
                for arg in meter.each(arguments.iter_mut()) {
                    replace_has_slot_in_expr(arg, has_slot_props, meter);
                }
            }
            ActionStep::Haptic { preset, intensity, .. } => {
                replace_has_slot_in_expr(preset, has_slot_props, meter);
                if let Some(i) = intensity {
                    replace_has_slot_in_expr(i, has_slot_props, meter);
                }
            }
            ActionStep::Request { .. } | ActionStep::Clear { .. } | ActionStep::Refresh { .. } | ActionStep::Fire { .. } => {}
        }
    }
}

fn replace_has_slot_in_expr(
    expr: &mut Expr,
    has_slot_props: &BTreeMap<Option<String>, usize>,
    meter: &Meter,
) -> bool {
    meter.charge(1);
    match &mut expr.kind {
        ExprKind::Call(Call::HasSlot(slot)) => {
            if let Some(&prop_idx) = has_slot_props.get(slot) {
                expr.kind = ExprKind::Read(Read::Prop(prop_idx));
            } else {
                expr.kind = ExprKind::Boolean(false);
            }
            true
        }
        ExprKind::Template(parts) => {
            let mut changed = false;
            for part in meter.each(parts.iter_mut()) {
                if let Part::Value(v) = part {
                    changed |= replace_has_slot_in_expr(v, has_slot_props, meter);
                }
            }
            changed
        }
        ExprKind::List(items) => {
            let mut changed = false;
            for item in meter.each(items.iter_mut()) {
                changed |= replace_has_slot_in_expr(item, has_slot_props, meter);
            }
            changed
        }
        ExprKind::Field { of, .. }
        | ExprKind::Unwrap(of)
        | ExprKind::Not(of)
        | ExprKind::Negative(of)
        | ExprKind::Given { value: of, .. }
        | ExprKind::As(of) => replace_has_slot_in_expr(of, has_slot_props, meter),
        ExprKind::Index { of, index } => {
            let c1 = replace_has_slot_in_expr(of, has_slot_props, meter);
            let c2 = replace_has_slot_in_expr(index, has_slot_props, meter);
            c1 || c2
        }
        ExprKind::Binary { left, right, .. } => {
            let c1 = replace_has_slot_in_expr(left, has_slot_props, meter);
            let c2 = replace_has_slot_in_expr(right, has_slot_props, meter);
            c1 || c2
        }
        ExprKind::If { condition, then, otherwise } => {
            let c1 = replace_has_slot_in_expr(condition, has_slot_props, meter);
            let c2 = replace_has_slot_in_expr(then, has_slot_props, meter);
            let c3 = replace_has_slot_in_expr(otherwise, has_slot_props, meter);
            c1 || c2 || c3
        }
        ExprKind::Match { value, cases } => {
            let mut changed = replace_has_slot_in_expr(value, has_slot_props, meter);
            for case in meter.each(cases.iter_mut()) {
                changed |= replace_has_slot_in_expr(&mut case.value, has_slot_props, meter);
            }
            changed
        }
        ExprKind::Call(call) => match call {
            Call::Function { arguments, .. } => {
                let mut changed = false;
                for arg in meter.each(arguments.iter_mut()) {
                    changed |= replace_has_slot_in_expr(&mut arg.value, has_slot_props, meter);
                }
                changed
            }
            Call::Shape { fields, .. } => {
                let mut changed = false;
                for field in meter.each(fields.iter_mut()) {
                    changed |= replace_has_slot_in_expr(field, has_slot_props, meter);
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
            | Call::BuiltinSortBy { list: of, .. } => replace_has_slot_in_expr(of, has_slot_props, meter),
            Call::BuiltinParseDigits { text, width } => {
                let c1 = replace_has_slot_in_expr(text, has_slot_props, meter);
                let c2 = replace_has_slot_in_expr(width, has_slot_props, meter);
                c1 || c2
            }
            Call::BuiltinMap { list, body, .. } | Call::BuiltinFilter { list, body, .. } => {
                let c1 = replace_has_slot_in_expr(list, has_slot_props, meter);
                let c2 = replace_has_slot_in_expr(body, has_slot_props, meter);
                c1 || c2
            }
            Call::Router(RouterCall::Path { values, .. }) => {
                let mut changed = false;
                for v in meter.each(values.iter_mut()) {
                    changed |= replace_has_slot_in_expr(v, has_slot_props, meter);
                }
                changed
            }
            Call::Router(RouterCall::Change { router, place, .. }) => {
                let mut changed = replace_has_slot_in_expr(router, has_slot_props, meter);
                if let Some(p) = place {
                    changed |= replace_has_slot_in_expr(p, has_slot_props, meter);
                }
                changed
            }
            Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => {
                replace_has_slot_in_expr(router, has_slot_props, meter)
            }
            Call::Router(RouterCall::Query { entry, .. }) => replace_has_slot_in_expr(entry, has_slot_props, meter),
            _ => false,
        },
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn replace_transferable_children_in_nodes(
    program: &Checked,
    meter: &Meter,
    owner: &ComponentDecl,
    site_prop_idx: usize,
    site_fills: &[TransferSiteFill],
    base_components: usize,
    extra: &mut Vec<ComponentDecl>,
    matched_exprs: &mut Vec<Option<Expr>>,
    info: &mut LoweredInfo,
    nodes: &mut Vec<ViewNode>,
    in_use_children: bool,
    in_for: u32,
    direct_slot_uses: &mut Vec<(Span, ComponentId)>,
    forward_use_spans: &mut Vec<Span>,
    fb_uses: &mut Vec<(Span, ComponentId)>,
) -> bool {
    let mut replaced = false;
    let input = core::mem::take(nodes);
    let mut out = Vec::with_capacity(input.len());
    for node in meter.each(input) {
        match node {
            ViewNode::Children { span, slot, mut fallback } => {
                let slot_key = slot.as_ref().map(|n| n.text.clone());
                if !fallback.is_empty() {
                    replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut fallback, in_use_children, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                    );
                }
                let matching: Vec<&TransferSiteFill> = meter
                    .each(site_fills)
                    .filter(|sf| sf.slot_key == slot_key)
                    .collect();
                if matching.is_empty() {
                    out.extend(meter.each(fallback));
                    continue;
                }
                replaced = true;
                let make_site_use = |sf: &TransferSiteFill, arm_idx: usize, direct_slot_uses: &mut Vec<(Span, ComponentId)>| {
                    let use_span = Span {
                        start: Pos {
                            line: span.start.line,
                            column: span.start.column.saturating_add(u32::try_from(arm_idx.saturating_add(1)).unwrap_or(1)),
                        },
                        end: span.end,
                    };
                    if !in_use_children {
                        direct_slot_uses.push((use_span, sf.fill_id));
                    }
                    ViewNode::Use(UseDecl {
                        span: use_span,
                        name: Name { span: use_span, text: sf.fill_name.clone() },
                        component: sf.fill_id,
                        id: None,
                        shared_element: None,
                        fills: sf.forward_fills.clone(),
                        attributes: Vec::new(),
                        scheme: None,
                        server: false,
                        children: if sf.has_children {
                            vec![ViewNode::Children { span: use_span, slot: None, fallback: Vec::new() }]
                        } else {
                            Vec::new()
                        },
                        named_slots: Vec::new(),
                        slot_fill: None,
                        slot_target: Some(sf.fill_id),
                        named_slot_targets: Vec::new(),
                        placement_carrier: false,
                    })
                };
                let site_eq = |site_k: usize| Expr {
                    span,
                    ty: Ty::Boolean,
                    kind: ExprKind::Binary {
                        left: Box::new(Expr {
                            span,
                            ty: Ty::Number,
                            kind: ExprKind::Read(Read::Prop(site_prop_idx)),
                        }),
                        operator: Operator::Equal,
                        right: Box::new(Expr {
                            span,
                            ty: Ty::Number,
                            kind: ExprKind::Number(site_k as f64),
                        }),
                    },
                };
                let fallback_node = if fallback.is_empty() {
                    None
                } else {
                    let mut dummy_folded = Vec::new();
                    let mut dummy_flipped = Vec::new();
                    Some(pack_branch_node(
                        program,
                        meter,
                        owner,
                        Span {
                            start: Pos { line: span.start.line, column: span.start.column.saturating_add(1000) },
                            end: span.end,
                        },
                        base_components,
                        extra,
                        matched_exprs,
                        info,
                        &[],
                        fallback,
                        in_use_children,
                        in_for,
                        0,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        direct_slot_uses,
                        forward_use_spans,
                        &mut dummy_folded,
                        &mut dummy_flipped,
                        fb_uses,
                    ))
                };
                if matching.len() == 1 {
                    let sf = matching[0];
                    let use_node = make_site_use(sf, 0, direct_slot_uses);
                    out.push(ViewNode::If {
                        span,
                        keep: false,
                        written: format!("$site == {}", sf.site_k),
                        condition: site_eq(sf.site_k),
                        then: Box::new(use_node),
                        otherwise: fallback_node.map(Box::new),
                    });
                } else {
                    // Build a `ViewNode::Match { chosen: Chosen::Conditions }`
                    // dispatching `$site == k` -> arm `i`, with optional fallback
                    // arm at the end (no nested `ViewNode::If` arms).
                    let has_else = fallback_node.is_some();
                    let mut cases = Vec::with_capacity(matching.len().saturating_add(usize::from(has_else)));
                    let mut arm_expr = Expr {
                        span,
                        ty: Ty::Number,
                        kind: ExprKind::Number(matching.len() as f64),
                    };
                    for (arm_idx, &sf) in meter.each(matching.iter().enumerate().rev()) {
                        arm_expr = Expr {
                            span,
                            ty: Ty::Number,
                            kind: ExprKind::If {
                                condition: Box::new(site_eq(sf.site_k)),
                                then: Box::new(Expr {
                                    span,
                                    ty: Ty::Number,
                                    kind: ExprKind::Number(arm_idx as f64),
                                }),
                                otherwise: Box::new(arm_expr),
                            },
                        };
                    }
                    for (arm_idx, &sf) in meter.each(matching.iter().enumerate()) {
                        let use_node = make_site_use(sf, arm_idx, direct_slot_uses);
                        cases.push(ShownCase {
                            span,
                            written: format!("$site == {}", sf.site_k),
                            shows: Box::new(use_node),
                        });
                    }
                    if let Some(fb) = fallback_node {
                        cases.push(ShownCase {
                            span,
                            written: String::new(),
                            shows: Box::new(fb),
                        });
                    }
                    out.push(ViewNode::Match {
                        span,
                        chosen: Chosen::Conditions { otherwise: has_else },
                        arm: arm_expr,
                        cases,
                    });
                }
            }
            ViewNode::Element(mut el) => {
                if replace_transferable_children_in_nodes(
                    program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                    &mut el.children, in_use_children, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                ) {
                    replaced = true;
                }
                out.push(ViewNode::Element(el));
            }
            ViewNode::Use(mut used) => {
                let mut had = replace_transferable_children_in_nodes(
                    program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                    &mut used.children, true, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                );
                for sf in meter.each(used.named_slots.iter_mut()) {
                    if replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut sf.nodes, true, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                    ) {
                        had = true;
                    }
                }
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
                    replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut row.body, true, in_for.saturating_add(1), direct_slot_uses, forward_use_spans, fb_uses,
                    )
                } else {
                    let mut h = replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut row.row.children, true, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                    );
                    for sf in meter.each(row.row.named_slots.iter_mut()) {
                        if replace_transferable_children_in_nodes(
                            program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                            &mut sf.nodes, true, in_for, direct_slot_uses, forward_use_spans, fb_uses,
                        ) {
                            h = true;
                        }
                    }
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
            ViewNode::If { span, keep, written, condition, then, otherwise } => {
                let mut then_nodes = vec![*then];
                let mut then_direct = Vec::new();
                let mut then_fwd = Vec::new();
                let mut then_fb = Vec::new();
                let r1 = replace_transferable_children_in_nodes(
                    program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                    &mut then_nodes, in_use_children, in_for, &mut then_direct, &mut then_fwd, &mut then_fb,
                );
                let mut else_nodes = otherwise.map(|o| vec![*o]).unwrap_or_default();
                let mut else_direct = Vec::new();
                let mut else_fwd = Vec::new();
                let mut else_fb = Vec::new();
                let r2 = if !else_nodes.is_empty() {
                    replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut else_nodes, in_use_children, in_for, &mut else_direct, &mut else_fwd, &mut else_fb,
                    )
                } else {
                    false
                };
                replaced |= r1 || r2;
                let mut df = Vec::new();
                let mut dfl = Vec::new();
                let packed_then = pack_branch_node(
                    program, meter, owner, span, base_components, extra, matched_exprs, info, &[],
                    then_nodes, in_use_children, in_for, 0, then_direct, then_fwd, Vec::new(), Vec::new(), then_fb,
                    direct_slot_uses, forward_use_spans, &mut df, &mut dfl, fb_uses,
                );
                let packed_else = if else_nodes.is_empty() {
                    None
                } else {
                    Some(Box::new(pack_branch_node(
                        program,
                        meter,
                        owner,
                        Span { start: Pos { line: span.start.line, column: span.start.column.saturating_add(1) }, end: span.end },
                        base_components, extra, matched_exprs, info, &[],
                        else_nodes, in_use_children, in_for, 0, else_direct, else_fwd, Vec::new(), Vec::new(), else_fb,
                        direct_slot_uses, forward_use_spans, &mut df, &mut dfl, fb_uses,
                    )))
                };
                out.push(ViewNode::If {
                    span,
                    keep,
                    written,
                    condition,
                    then: Box::new(packed_then),
                    otherwise: packed_else,
                });
            }
            ViewNode::Match { span, arm, chosen, mut cases } => {
                let mut df = Vec::new();
                let mut dfl = Vec::new();
                for case in meter.each(cases.iter_mut()) {
                    let placeholder = Box::new(ViewNode::Children { span: case.span, slot: None, fallback: Vec::new() });
                    let orig = *core::mem::replace(&mut case.shows, placeholder);
                    let mut case_nodes = vec![orig];
                    let mut case_direct = Vec::new();
                    let mut case_fwd = Vec::new();
                    let mut case_fb = Vec::new();
                    if replace_transferable_children_in_nodes(
                        program, meter, owner, site_prop_idx, site_fills, base_components, extra, matched_exprs, info,
                        &mut case_nodes, in_use_children, in_for, &mut case_direct, &mut case_fwd, &mut case_fb,
                    ) {
                        replaced = true;
                    }
                    case.shows = Box::new(pack_branch_node(
                        program, meter, owner, case.span, base_components, extra, matched_exprs, info, &[],
                        case_nodes, in_use_children, in_for, 0, case_direct, case_fwd, Vec::new(), Vec::new(), case_fb,
                        direct_slot_uses, forward_use_spans, &mut df, &mut dfl, fb_uses,
                    ));
                }
                out.push(ViewNode::Match { span, arm, chosen, cases });
            }
        }
    }
    *nodes = out;
    replaced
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
                Call::Shape { fields, .. } => {
                    stack.extend(meter.each(fields));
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
                Call::BuiltinMap { list, body, .. } | Call::BuiltinFilter { list, body, .. } => {
                    stack.push(list);
                    stack.push(body);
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
                for slot_fill in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&slot_fill.nodes));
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
                    for slot_fill in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&slot_fill.nodes));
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
    if receiver_uses_enhanced_slots(program, meter, receiver) {
        return true;
    }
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
                for slot_fill in meter.each(&used.named_slots) {
                    stack.extend(meter.each(&slot_fill.nodes));
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    stack.extend(meter.each(&row.body));
                } else {
                    stack.extend(meter.each(&row.row.children));
                    for slot_fill in meter.each(&row.row.named_slots) {
                        stack.extend(meter.each(&slot_fill.nodes));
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
                let mut had = replace_children_with_use(meter, &mut used.children, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans);
                for slot_fill in meter.each(used.named_slots.iter_mut()) {
                    if replace_children_with_use(meter, &mut slot_fill.nodes, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans) {
                        had = true;
                    }
                }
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
                    let mut h = replace_children_with_use(meter, &mut row.row.children, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans);
                    for slot_fill in meter.each(row.row.named_slots.iter_mut()) {
                        if replace_children_with_use(meter, &mut slot_fill.nodes, fill_id, fill_name, forward_fills, forward_children, true, direct_slot_uses, forward_use_spans) {
                            h = true;
                        }
                    }
                    h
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
                    if !fallback.is_empty() {
                        self.rewrite_nodes(fallback, matched_exprs);
                    }
                }
            }
        }
    }

    fn rewrite_element(&mut self, el: &mut ElementDecl, matched_exprs: &mut [Option<Expr>]) {
        if let Some(content) = &mut el.content {
            self.rewrite_content(content);
        }
        for attr in self.meter.each(el.attributes.iter_mut()) {
            self.rewrite_attribute(attr);
        }
        if let FaceDecl::Running { slant: Some(slant), .. } = &mut el.face {
            self.rewrite_attribute(slant);
        }
        for attr in self.meter.each(el.face_from.iter_mut()) {
            self.rewrite_attribute(attr);
        }
        if let Some(disabled) = &mut el.disabled {
            self.rewrite_shown(disabled);
        }
        if let Some(shared) = &mut el.shared_element {
            self.rewrite_shown(shared);
        }
        for press in [&mut el.press, &mut el.swiperight, &mut el.swipeleft, &mut el.swipeup, &mut el.swipedown, &mut el.animationend, &mut el.animationcue, &mut el.transitionend, &mut el.blur] {
            if let Some(press) = press {
                self.rewrite_press(press);
            }
        }
        if let Some(focus) = &mut el.focus {
            self.rewrite_content(focus);
        }
        if let Some(overlay) = &mut el.overlay
            && let Some(dismiss) = &mut overlay.dismiss
        {
            self.rewrite_press(dismiss);
        }
        if let Some(input) = &mut el.input {
            self.rewrite_content(&mut input.value);
            if let Some(placeholder) = &mut input.placeholder {
                self.rewrite_content(placeholder);
            }
            if let Some(change) = &mut input.change {
                self.rewrite_press(change);
            }
            if let Some(submit) = &mut input.submit {
                self.rewrite_press(submit);
            }
        }
        if let Some(scroll) = &mut el.scroll {
            if let Some(index) = &mut scroll.index {
                self.rewrite_content(index);
            }
            if let Some(scroll_to) = &mut scroll.scroll_to {
                self.rewrite_content(scroll_to);
            }
            if let Some(change) = &mut scroll.change {
                self.rewrite_press(change);
            }
        }
        if let Some(toggle) = &mut el.toggle {
            self.rewrite_content(&mut toggle.checked);
            if let Some(change) = &mut toggle.change {
                self.rewrite_press(change);
            }
        }
        if let Some(slider) = &mut el.slider {
            self.rewrite_content(&mut slider.value);
            self.rewrite_content(&mut slider.min);
            self.rewrite_content(&mut slider.max);
            if let Some(step) = &mut slider.step {
                self.rewrite_content(step);
            }
            if let Some(change) = &mut slider.change {
                self.rewrite_press(change);
            }
        }
        if let Some(progress) = &mut el.progress {
            self.rewrite_content(&mut progress.value);
            self.rewrite_content(&mut progress.max);
        }
        if let Some(select) = &mut el.select {
            self.rewrite_content(&mut select.value);
            if let Some(placeholder) = &mut select.placeholder {
                self.rewrite_content(placeholder);
            }
            if let Some(change) = &mut select.change {
                self.rewrite_press(change);
            }
        }
        if let Some(option) = &mut el.option {
            self.rewrite_content(&mut option.value);
            self.rewrite_content(&mut option.label);
        }
        if let Some(choices) = &mut el.picture_choices {
            self.rewrite_expr(&mut choices.expr);
        }
        if let Some(runtime) = &mut el.runtime_picture {
            self.rewrite_expr(&mut runtime.expr);
        }
        if let Some(video) = &mut el.video {
            match &mut video.source {
                crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                    self.rewrite_expr(expr);
                }
                crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
            }
            if let Some(crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr)) = &mut video.poster {
                self.rewrite_expr(expr);
            }
            for shown in [
                &mut video.paused,
                &mut video.muted,
                &mut video.looping,
                &mut video.volume,
                &mut video.playback_rate,
                &mut video.current_time,
            ] {
                if let Some(shown) = shown {
                    self.rewrite_shown(shown);
                }
            }
            for press in [
                &mut video.ended,
                &mut video.pause,
                &mut video.playing,
                &mut video.timeupdate,
                &mut video.durationchange,
            ] {
                if let Some(press) = press {
                    self.rewrite_press(press);
                }
            }
        }
        if let Some(canvas) = &mut el.canvas {
            for input in self.meter.each(canvas.inputs.iter_mut()) {
                if let crate::checked::CanvasInputValue::Value(shown) = &mut input.value {
                    self.rewrite_shown(shown);
                }
            }
            for ev in self.meter.each(canvas.events.iter_mut()) {
                if let Some(action) = &mut ev.action {
                    self.rewrite_press(action);
                }
            }
        }
        if let Some(shader) = &mut el.shader {
            for opt in [&mut shader.paused, &mut shader.time_scale, &mut shader.resolution_scale, &mut shader.depth] {
                if let Some(shown) = opt {
                    self.rewrite_shown(shown);
                }
            }
            for input in self.meter.each(shader.inputs.iter_mut()) {
                match &mut input.value {
                    crate::checked::ShaderInputValue::Value(shown) => self.rewrite_shown(shown),
                    crate::checked::ShaderInputValue::ImageChoices(expr, _)
                    | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                        self.rewrite_expr(expr);
                    }
                    crate::checked::ShaderInputValue::Vec(_)
                    | crate::checked::ShaderInputValue::Image(_)
                    | crate::checked::ShaderInputValue::Video(_) => {}
                }
            }
        }
        for effect in self.meter.each(el.shader_effects.iter_mut()) {
            for opt in [
                &mut effect.enabled,
                &mut effect.max_sample_offset,
                &mut effect.paused,
                &mut effect.time_scale,
                &mut effect.resolution_scale,
            ] {
                if let Some(shown) = opt {
                    self.rewrite_shown(shown);
                }
            }
            for input in self.meter.each(effect.inputs.iter_mut()) {
                match &mut input.value {
                    crate::checked::ShaderInputValue::Value(shown) => self.rewrite_shown(shown),
                    crate::checked::ShaderInputValue::ImageChoices(expr, _)
                    | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                        self.rewrite_expr(expr);
                    }
                    crate::checked::ShaderInputValue::Vec(_)
                    | crate::checked::ShaderInputValue::Image(_)
                    | crate::checked::ShaderInputValue::Video(_) => {}
                }
            }
        }
        if let Some(paint) = &mut el.shader_paint {
            for opt in [&mut paint.opacity, &mut paint.paused, &mut paint.time_scale] {
                if let Some(shown) = opt {
                    self.rewrite_shown(shown);
                }
            }
            for input in self.meter.each(paint.inputs.iter_mut()) {
                match &mut input.value {
                    crate::checked::ShaderInputValue::Value(shown) => self.rewrite_shown(shown),
                    crate::checked::ShaderInputValue::ImageChoices(expr, _)
                    | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                        self.rewrite_expr(expr);
                    }
                    crate::checked::ShaderInputValue::Vec(_)
                    | crate::checked::ShaderInputValue::Image(_)
                    | crate::checked::ShaderInputValue::Video(_) => {}
                }
            }
        }
        if let Some(model) = &mut el.model3d {
            for opt in [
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
            ] {
                if let Some(shown) = opt {
                    self.rewrite_shown(shown);
                }
            }
        }
        if let Some(scene3d) = &mut el.scene3d {
            for opt in [
                &mut scene3d.paused,
                &mut scene3d.time_scale,
                &mut scene3d.exposure,
                &mut scene3d.resolution_scale,
            ] {
                if let Some(shown) = opt {
                    self.rewrite_shown(shown);
                }
            }
            if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &mut scene3d.environment {
                self.rewrite_expr(expr);
            }
            for input in self.meter.each(scene3d.inputs.iter_mut()) {
                if let crate::checked::Scene3dInputValue::Value(shown) = &mut input.value {
                    self.rewrite_shown(shown);
                }
            }
            for ev in self.meter.each(scene3d.events.iter_mut()) {
                if let Some(action) = &mut ev.action {
                    self.rewrite_press(action);
                }
            }
        }
        if let Some(app) = &mut el.app {
            for attr in self.meter.each(app.data_attrs.iter_mut()) {
                self.rewrite_shown(&mut attr.value);
            }
            for ev in self.meter.each(app.events.iter_mut()) {
                self.rewrite_press(&mut ev.press);
            }
        }
        if let Some(svg) = &mut el.svg {
            for part in self.meter.each(svg.parts.iter_mut()) {
                self.rewrite_element(part, matched_exprs);
            }
        }
        if let Some(drawn) = &mut el.part {
            for part in self.meter.each(drawn.parts.iter_mut()) {
                self.rewrite_element(part, matched_exprs);
            }
        }
        self.rewrite_nodes(&mut el.children, matched_exprs);
    }

    fn rewrite_use(&mut self, used: &mut UseDecl, matched_exprs: &mut [Option<Expr>]) {
        for fill in self.meter.each(used.fills.iter_mut()) {
            self.rewrite_fill(fill);
        }
        if let Some((_, slot_fills)) = &mut used.slot_fill {
            for fill in self.meter.each(slot_fills.iter_mut()) {
                self.rewrite_fill(fill);
            }
        }
        for attr in self.meter.each(used.attributes.iter_mut()) {
            self.rewrite_attribute(attr);
        }
        if let Some(shared) = &mut used.shared_element {
            self.rewrite_shown(shared);
        }
        self.rewrite_nodes(&mut used.children, matched_exprs);
        for slot_fill in self.meter.each(used.named_slots.iter_mut()) {
            self.rewrite_nodes(&mut slot_fill.nodes, matched_exprs);
        }
    }

    fn rewrite_attribute(&mut self, attr: &mut AttributeDecl) {
        self.rewrite_shown(&mut attr.value);
        if let Some(disabled) = &mut attr.disabled {
            self.rewrite_shown(disabled);
        }
    }

    fn rewrite_content(&mut self, content: &mut Content) {
        match content {
            Content::Fixed(expr) => {
                if self.rewrite_expr(expr) {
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
                self.rewrite_expr(expr);
            }
        }
    }

    fn rewrite_shown(&mut self, shown: &mut Shown) {
        match shown {
            Shown::Fixed(expr) => {
                if self.rewrite_expr(expr) {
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
                self.rewrite_expr(expr);
            }
            Shown::Chosen { condition, then, otherwise } => {
                self.rewrite_expr(condition);
                self.rewrite_shown(then);
                self.rewrite_shown(otherwise);
            }
            _ => {}
        }
    }

    fn rewrite_press(&mut self, press: &mut Press) {
        match press {
            Press::Action { span, action, arguments } => {
                for arg in self.meter.each(arguments.iter_mut()) {
                    self.rewrite_expr(arg);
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
                    self.rewrite_expr(arg);
                }
                let new_prop = self.capture_action(ActionKey::Prop(*prop), *span);
                *prop = new_prop;
            }
        }
    }

    fn rewrite_fill(&mut self, fill: &mut Fill) {
        match fill {
            Fill::Value(expr) => {
                self.rewrite_expr(expr);
            }
            Fill::Action { span, action, leading } => {
                for arg in self.meter.each(leading.iter_mut()) {
                    self.rewrite_expr(arg);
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
                    self.rewrite_expr(arg);
                }
                let new_prop = self.capture_action(ActionKey::Prop(*prop), *span);
                *prop = new_prop;
            }
            Fill::Request { .. } => {}
        }
    }

    /// Rewrites free reads in `expr`, returning `true` if any read was captured.
    fn rewrite_expr(&mut self, expr: &mut Expr) -> bool {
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
                    changed |= self.rewrite_expr(&mut case.value);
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
                Call::Shape { fields, .. } => {
                    let mut changed = false;
                    for field in self.meter.each(fields.iter_mut()) {
                        changed |= self.rewrite_expr(field);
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
                Call::BuiltinMap { list, item_id, body } | Call::BuiltinFilter { list, item_id, body } => {
                    let c1 = self.rewrite_expr(list);
                    let bound = self.bound_matched.insert(*item_id);
                    let c2 = self.rewrite_expr(body);
                    if bound {
                        self.bound_matched.remove(item_id);
                    }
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
