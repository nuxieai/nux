//! `web.product.missing_web_id`: a `nux/store` `product(...)` resource rendered
//! or purchased on a `surface="web"` route omits `web="..."`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use primer_plan::Tables;

use super::web_checkout_slot_missing::{condition_excludes_web, condition_requires_web};
use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Call, Checked, ComponentDecl, Expr, ExprKind, ExternId, Fill, Read, Step, To};
use crate::refusals::{File, Mark};
use crate::syntax::{RouteSurface, Side};

const WARNED: &str = concat!(
    "\
use Product, product from \"nux/store\"

routes nav
  offer \"/offer\"  surface=\"web\"

event web landed()

component App
  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")

  on landed
    start

  action start
    nav = push(nav, path(\"offer\"))

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Offer(plan=annual)

component Offer
  props
    plan: Product

  view
    column
      text plan.title
",
);

const QUIET: &str = concat!(
    "\
use Product, product from \"nux/store\"

routes nav
  offer \"/offer\"  surface=\"web\"

event web landed()

component App
  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\", web=\"price_yearly\")

  on landed
    start

  action start
    nav = push(nav, path(\"offer\"))

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Offer(plan=annual)

component Offer
  props
    plan: Product

  view
    column
      text plan.title
",
);

pub(crate) const KIND: Kind = Kind {
    id: "web.product.missing_web_id",
    rule: "A `product(...)` resource rendered or purchased on a `surface=\"web\"` route must declare `web=\"...\"` so hosted web checkout can resolve its Stripe price.",
    fix: "Pass `web=\"price_...\"` to `product(...)` for products used on `surface=\"web\"` routes.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")",
            nth: 0,
        },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

fn is_store_extern(program: &Checked, ext: ExternId, name: &str) -> bool {
    let Some(decl) = program.externs.get(ext.0) else { return false };
    decl.name.text == name
        && program
            .files
            .get(decl.file.0)
            .is_some_and(|file| file.shipped && file.path == "nux/store")
}

fn product_omits_web_id(program: &Checked, read: &crate::checked::ReadDecl) -> bool {
    let Some(decl) = program.externs.get(read.source.0) else { return false };
    let Some(web_pos) = decl.parameters.iter().position(|p| p.name.text == "web") else { // unmetered: fixed 3 parameters of nux/store product
        return false;
    };
    match read.arguments.iter().find(|arg| matches!(arg.to, To::Parameter(pos) if pos == web_pos)) { // unmetered: at most 3 arguments of product()
        None => true,
        Some(arg) => matches!(arg.value.kind, ExprKind::None),
    }
}

/// Collects all root `Read::Asked` indices flowing into `seed`, following
/// root `derive` definitions, root `state` slots, action `let` locals,
/// forwarded action parameters, and helper function calls.
fn collect_reads_from_expr(
    program: &Checked,
    root: &ComponentDecl,
    seed: &Expr,
    locals: &BTreeMap<usize, BTreeSet<usize>>,
    params: &[BTreeSet<usize>],
    state_reads: &[BTreeSet<usize>],
    meter: &Meter,
    out: &mut BTreeSet<usize>,
) {
    let mut exprs: Vec<(&Expr, bool, u8)> = vec![(seed, true, 0)];
    let mut seen_derives: Vec<bool> = vec![false; root.derives.len()]; // unmetered: one mark per root derive
    while let Some((expr, in_action_scope, depth)) = exprs.pop() {
        if !meter.charge(1) || depth > 16 {
            break;
        }
        match &expr.kind {
            ExprKind::Read(Read::Asked(index)) => {
                out.insert(*index);
            }
            ExprKind::Read(Read::State(state_idx)) => {
                if let Some(reads) = state_reads.get(*state_idx) {
                    out.extend(reads.iter().copied());
                }
            }
            ExprKind::Read(Read::Let(local)) if in_action_scope => {
                if let Some(reads) = locals.get(local) {
                    out.extend(reads.iter().copied());
                }
            }
            ExprKind::Read(Read::Parameter(idx)) if in_action_scope => {
                if let Some(reads) = params.get(*idx) {
                    out.extend(reads.iter().copied());
                }
            }
            ExprKind::Read(Read::Derive(index)) => {
                if let Some(flag) = seen_derives.get_mut(*index)
                    && !*flag
                {
                    *flag = true;
                    if let Some(derive) = root.derives.get(*index) {
                        exprs.push((&derive.value, false, depth.saturating_add(1)));
                    }
                }
            }
            ExprKind::Call(Call::Function { function, arguments }) => {
                if let Some(func) = program.functions.get(function.0) {
                    exprs.push((&func.body, false, depth.saturating_add(1)));
                }
                for arg in meter.each(arguments) {
                    exprs.push((&arg.value, in_action_scope, depth.saturating_add(1)));
                }
            }
            _ => {
                expr.each_part(&mut |part| exprs.push((part, in_action_scope, depth)));
            }
        }
    }
}

/// Walks synchronously reachable root actions starting from `seeds` (each with
/// any statically known `Read::Asked` sets passed into its parameters),
/// propagates reads written into root `state` slots, and records any root reads
/// passed to `nux/store` `purchase(...)` along web-reachable branches. Returns
/// `true` when `state_reads` gained at least one entry.
fn collect_purchased_reads(
    program: &Checked,
    root: &ComponentDecl,
    seeds: &[(usize, Vec<BTreeSet<usize>>)],
    state_reads: &mut [BTreeSet<usize>],
    meter: &Meter,
    out: &mut BTreeSet<usize>,
) -> bool {
    let mut visited = vec![false; root.actions.len()]; // unmetered: one mark per root action
    let mut action_params: Vec<Vec<BTreeSet<usize>>> = root
        .actions
        .iter()
        .map(|action| vec![BTreeSet::new(); action.receives.len()])
        .collect(); // unmetered: one param vector per root action
    let mut worklist: Vec<usize> = Vec::new();
    let mut any_state_grew = false;

    for (action_idx, seed_params) in meter.each(seeds) {
        let Some(slot) = action_params.get_mut(*action_idx) else { continue };
        let mut grew = false;
        for (idx, reads) in meter.each(seed_params).enumerate() {
            if let Some(dst) = slot.get_mut(idx) {
                let before = dst.len();
                dst.extend(reads.iter().copied());
                grew |= dst.len() > before;
            }
        }
        if !visited.get(*action_idx).copied().unwrap_or(true) || grew {
            worklist.push(*action_idx);
        }
    }

    while let Some(action_idx) = worklist.pop() {
        if !meter.charge(1) {
            break;
        }
        if let Some(flag) = visited.get_mut(action_idx) {
            *flag = true;
        }
        let Some(action) = root.actions.get(action_idx) else { continue };
        let params = action_params.get(action_idx).cloned().unwrap_or_default();
        let mut locals: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        let mut step_stack: Vec<&Step> = action.steps.iter().rev().collect(); // unmetered: charged as popped
        while let Some(step) = step_stack.pop() {
            if !meter.charge(1) {
                break;
            }
            match step {
                Step::Let { local, value, .. } => {
                    let mut reads = BTreeSet::new();
                    collect_reads_from_expr(program, root, value, &locals, &params, state_reads, meter, &mut reads);
                    locals.entry(*local).or_default().extend(reads);
                }
                Step::Assign { state, value, .. } => {
                    let mut reads = BTreeSet::new();
                    collect_reads_from_expr(program, root, value, &locals, &params, state_reads, meter, &mut reads);
                    if let Some(dst) = state_reads.get_mut(*state) {
                        let before = dst.len();
                        dst.extend(reads);
                        if dst.len() > before {
                            any_state_grew = true;
                            for (idx, was_visited) in meter.each(&visited).enumerate() {
                                if *was_visited {
                                    worklist.push(idx);
                                }
                            }
                        }
                    }
                }
                Step::Action { action: callee, arguments, .. } => {
                    let mut arg_reads: Vec<BTreeSet<usize>> = Vec::with_capacity(arguments.len());
                    for arg in meter.each(arguments) {
                        let mut reads = BTreeSet::new();
                        collect_reads_from_expr(program, root, arg, &locals, &params, state_reads, meter, &mut reads);
                        arg_reads.push(reads);
                    }
                    let mut grew = false;
                    if let Some(dst_params) = action_params.get_mut(*callee) {
                        for (idx, reads) in meter.each(&arg_reads).enumerate() {
                            if let Some(dst) = dst_params.get_mut(idx) {
                                let before = dst.len();
                                dst.extend(reads.iter().copied());
                                grew |= dst.len() > before;
                            }
                        }
                    }
                    if !visited.get(*callee).copied().unwrap_or(true) || grew {
                        worklist.push(*callee);
                    }
                }
                Step::SendInto { mutation, ext, arguments, .. } => {
                    if is_store_extern(program, *ext, "purchase") {
                        for arg in meter.each(arguments) {
                            collect_reads_from_expr(program, root, &arg.value, &locals, &params, state_reads, meter, out);
                        }
                    }
                    if let Some(m) = root.mutations.get(*mutation) {
                        if let Some(then_action) = m.then
                            && !visited.get(then_action).copied().unwrap_or(true)
                        {
                            worklist.push(then_action);
                        }
                        if let Some(else_action) = m.else_action
                            && !visited.get(else_action).copied().unwrap_or(true)
                        {
                            worklist.push(else_action);
                        }
                    }
                }
                Step::If { condition, then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise
                        && !condition_requires_web(program, root, condition, meter)
                    {
                        step_stack.extend(otherwise.iter().rev()); // unmetered: charged as popped
                    }
                    if !condition_excludes_web(program, root, condition, meter) {
                        step_stack.extend(then.iter().rev()); // unmetered: charged as popped
                    }
                }
                Step::Match { cases, .. } => {
                    for case in cases.iter().rev() { // unmetered: charged as popped
                        step_stack.extend(case.steps.iter().rev()); // unmetered: charged as popped
                    }
                }
                Step::Request { .. }
                | Step::Clear { .. }
                | Step::Send { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {}
            }
        }
    }
    any_state_grew
}

pub(super) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else { return Vec::new() };
    let Some(router) = root.router.as_ref() else { return Vec::new() };
    if root.reads.is_empty() {
        return Vec::new();
    }
    let web_routes: Vec<&crate::checked::StackRouteDecl> = meter
        .each(&router.routes)
        .filter(|route| route.surface == RouteSurface::Web)
        .collect();
    if web_routes.is_empty() {
        return Vec::new();
    }

    let empty_locals = BTreeMap::new();
    let mut state_reads: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); root.states.len()]; // unmetered: one set per root state
    for (idx, state) in meter.each(&root.states).enumerate() {
        let mut init_reads = BTreeSet::new();
        collect_reads_from_expr(program, root, &state.value, &empty_locals, &[], &[], meter, &mut init_reads);
        if let Some(dst) = state_reads.get_mut(idx) {
            *dst = init_reads;
        }
    }

    let mut used_reads = BTreeSet::new();
    let mut base_seeds: Vec<(usize, Vec<BTreeSet<usize>>)> = Vec::new();
    for route in meter.each(&web_routes) {
        if let Some(presentationend) = route.presentationend {
            base_seeds.push((presentationend, Vec::new()));
        }
    }
    for hearing in meter.each(&root.hearings) {
        if hearing.side == Side::Web {
            base_seeds.push((hearing.action, Vec::new()));
        }
    }
    for task in meter.each(&root.tasks) {
        if !condition_excludes_web(program, root, &task.when, meter) {
            base_seeds.push((task.action, Vec::new()));
        }
    }

    // Iterate until `state_reads` stops growing so products written into a root
    // `state` slot flow both into subsequent `purchase(...)` calls and into
    // `surface="web"` route fills.
    loop {
        if !meter.charge(1) {
            break;
        }
        let mut web_action_seeds = base_seeds.clone();
        for route in meter.each(&web_routes) {
            for fill in meter.each(&route.fills) {
                match fill {
                    Fill::Value(expr) => {
                        collect_reads_from_expr(
                            program,
                            root,
                            expr,
                            &empty_locals,
                            &[],
                            &state_reads,
                            meter,
                            &mut used_reads,
                        );
                    }
                    Fill::Action { action, leading, .. } => {
                        let mut seed_params = Vec::with_capacity(leading.len());
                        for expr in meter.each(leading) {
                            let mut reads = BTreeSet::new();
                            collect_reads_from_expr(
                                program,
                                root,
                                expr,
                                &empty_locals,
                                &[],
                                &state_reads,
                                meter,
                                &mut reads,
                            );
                            used_reads.extend(reads.iter().copied());
                            seed_params.push(reads);
                        }
                        web_action_seeds.push((*action, seed_params));
                    }
                    Fill::Prop { leading, .. } => {
                        for expr in meter.each(leading) {
                            collect_reads_from_expr(
                                program,
                                root,
                                expr,
                                &empty_locals,
                                &[],
                                &state_reads,
                                meter,
                                &mut used_reads,
                            );
                        }
                    }
                    Fill::Request { .. } => {}
                }
            }
        }
        if !collect_purchased_reads(program, root, &web_action_seeds, &mut state_reads, meter, &mut used_reads) {
            break;
        }
    }

    let mut out = Vec::new();
    for &read_idx in meter.each(&used_reads) {
        let Some(read) = root.reads.get(read_idx) else { continue };
        if !is_store_extern(program, read.source, "product") {
            continue;
        }
        if product_omits_web_id(program, read) {
            out.push(Warned {
                file: root.file.0,
                at: read.span,
                kind: KIND,
                message: format!(
                    "product `{}` is used on a `surface=\"web\"` route without a `web=\"...\"` price id",
                    read.name.text
                ),
                fix: Cow::Borrowed(KIND.fix),
                write: None,
                also: Vec::new(),
            });
        }
    }
    out
}
