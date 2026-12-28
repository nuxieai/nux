//! `web.checkout_slot.missing`: a `surface="web"` route triggers `purchase(...)`
//! while its rendered component tree lacks an embedded checkout slot
//! (`id="checkout_slot"`, `id="pr_checkout_slot"`, or `id="stripe_checkout"`).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{
    Call, Checked, ComponentDecl, ComponentId, EntryField, Expr, ExprKind, ExternId, Field, Fill,
    Read, RouterCall, Step, ViewNode,
};
use crate::library;
use crate::refusals::{File, Mark};
use crate::syntax::{Operator, RouteSurface, Side};

const CHECKOUT_SLOT_IDS: [&str; 3] = ["checkout_slot", "pr_checkout_slot", "stripe_checkout"];

const WARNED: &str = concat!(
    "\
use Product, Purchase, product, purchase from \"nux/store\"

routes nav
  checkout \"/checkout\"  surface=\"web\"

event web landed()

component App
  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\", web=\"price_yearly\")
  mutation bought: Purchase

  on landed
    start

  action start
    nav = push(nav, path(\"checkout\"))

  action buy
    send bought = purchase(annual)

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Checkout(plan=annual, buy=buy)

component Checkout
  props
    plan: Product
    buy: action

  view
    column
      text plan.title
      button press=buy
        text \"Subscribe\"
",
);

const QUIET: &str = concat!(
    "\
use Product, Purchase, product, purchase from \"nux/store\"

routes nav
  checkout \"/checkout\"  surface=\"web\"

event web landed()

component App
  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\", web=\"price_yearly\")
  mutation bought: Purchase

  on landed
    start

  action start
    nav = push(nav, path(\"checkout\"))

  action buy
    send bought = purchase(annual)

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Checkout(plan=annual, buy=buy)

component Checkout
  props
    plan: Product
    buy: action

  view
    column
      text plan.title
      column id=\"checkout_slot\"
      button press=buy
        text \"Subscribe\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "web.checkout_slot.missing",
    rule: "A `surface=\"web\"` route that triggers `purchase(...)` needs an embedded checkout container (`id=\"checkout_slot\"`, `id=\"pr_checkout_slot\"`, or `id=\"stripe_checkout\"`) in its view.",
    fix: "Add an element with `id=\"checkout_slot\"` (or `id=\"pr_checkout_slot\"` / `id=\"stripe_checkout\"`) to the component rendered by this `surface=\"web\"` route.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "checkout \"/checkout\"  surface=\"web\"",
            nth: 0,
        },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

fn is_store_purchase(program: &Checked, ext: ExternId) -> bool {
    let Some(decl) = program.externs.get(ext.0) else { return false };
    decl.name.text == "purchase"
        && program
            .files
            .get(decl.file.0)
            .is_some_and(|file| file.shipped && file.path == "nux/store")
}

fn is_checkout_slot_id(id: &str) -> bool {
    CHECKOUT_SLOT_IDS.contains(&id)
}

fn unwrap_trivial<'a>(mut expr: &'a Expr) -> &'a Expr {
    loop {
        match &expr.kind {
            ExprKind::As(inner) | ExprKind::Unwrap(inner) => expr = inner,
            _ => return expr,
        }
    }
}

fn literal_text<'a>(program: &'a Checked, expr: &'a Expr) -> Option<&'a str> {
    match &unwrap_trivial(expr).kind {
        ExprKind::Text(text) => Some(text.as_str()),
        ExprKind::Read(Read::Value { of, value }) => program
            .members(*of)
            .get(*value)
            .map(String::as_str),
        _ => None,
    }
}

fn is_platform_expr(program: &Checked, expr: &Expr) -> bool {
    match &unwrap_trivial(expr).kind {
        ExprKind::Call(Call::Env(primer_plan::EnvField::Platform)) => true,
        ExprKind::Field {
            of,
            field: Field::Shape { shape, index },
        } => {
            let field_is_platform = program
                .shapes
                .get(shape.0)
                .and_then(|decl| decl.fields.get(*index))
                .is_some_and(|field| field.name.text == library::DEVICE_PLATFORM);
            if !field_is_platform {
                return false;
            }
            match &unwrap_trivial(of).kind {
                ExprKind::Read(Read::Resource(res_id)) => program
                    .resources
                    .get(res_id.0)
                    .is_some_and(|res| {
                        res.name.text == library::CONNECTION.1
                            && program
                                .files
                                .get(res.file.0)
                                .is_some_and(|file| file.shipped && file.path == library::CONNECTION.0)
                    }),
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_route_name_expr(expr: &Expr) -> bool {
    matches!(
        &unwrap_trivial(expr).kind,
        ExprKind::Field {
            field: Field::Entry(EntryField::Name),
            ..
        }
    )
}

fn route_index_by_name(root: &ComponentDecl, name: &str) -> Option<(usize, RouteSurface)> {
    let router = root.router.as_ref()?;
    router
        .routes
        .iter()
        .enumerate()
        .find(|(_, route)| route.name.text == name)
        .map(|(idx, route)| (idx, route.surface))
}

fn expr_platform_check<'a>(program: &'a Checked, expr: &'a Expr) -> Option<(bool, &'a str)> {
    let ExprKind::Binary { operator, left, right } = &unwrap_trivial(expr).kind else {
        return None;
    };
    let equal = match operator {
        Operator::Equal => true,
        Operator::NotEqual => false,
        _ => return None,
    };
    if is_platform_expr(program, left)
        && let Some(text) = literal_text(program, right)
    {
        return Some((equal, text));
    }
    if is_platform_expr(program, right)
        && let Some(text) = literal_text(program, left)
    {
        return Some((equal, text));
    }
    None
}

/// Returns `true` when `cond` statically cannot hold on hosted web (for example
/// `device.platform == "ios"`, `env(platform) == "android"`, `device.platform != "web"`,
/// or a positive route-name check naming a `surface="default"` route).
pub(super) fn condition_excludes_web(
    program: &Checked,
    root: &ComponentDecl,
    cond: &Expr,
    meter: &Meter,
) -> bool {
    fn check(
        program: &Checked,
        root: &ComponentDecl,
        expr: &Expr,
        negated: bool,
        depth: u8,
        meter: &Meter,
    ) -> bool {
        if !meter.charge(1) || depth > 16 {
            return false;
        }
        let expr = unwrap_trivial(expr);
        match &expr.kind {
            ExprKind::Not(inner) => check(program, root, inner, !negated, depth.saturating_add(1), meter),
            ExprKind::Binary {
                operator: Operator::And,
                left,
                right,
            } => {
                if !negated {
                    check(program, root, left, false, depth.saturating_add(1), meter)
                        || check(program, root, right, false, depth.saturating_add(1), meter)
                } else {
                    check(program, root, left, true, depth.saturating_add(1), meter)
                        && check(program, root, right, true, depth.saturating_add(1), meter)
                }
            }
            ExprKind::Binary {
                operator: Operator::Or,
                left,
                right,
            } => {
                if !negated {
                    check(program, root, left, false, depth.saturating_add(1), meter)
                        && check(program, root, right, false, depth.saturating_add(1), meter)
                } else {
                    check(program, root, left, true, depth.saturating_add(1), meter)
                        || check(program, root, right, true, depth.saturating_add(1), meter)
                }
            }
            ExprKind::Read(Read::Derive(idx)) => root
                .derives
                .get(*idx)
                .is_some_and(|derive| check(program, root, &derive.value, negated, depth.saturating_add(1), meter)),
            ExprKind::Read(Read::Fact(fact_id)) => program
                .facts
                .get(fact_id.0)
                .is_some_and(|fact| check(program, root, &fact.value, negated, depth.saturating_add(1), meter)),
            _ => {
                if let Some((equal, value)) = expr_platform_check(program, expr) {
                    let effective_equal = equal ^ negated;
                    return if effective_equal { value != "web" } else { value == "web" };
                }
                if !negated
                    && let ExprKind::Binary {
                        operator: Operator::Equal,
                        left,
                        right,
                    } = &expr.kind
                {
                    let named = if is_route_name_expr(left) {
                        literal_text(program, right)
                    } else if is_route_name_expr(right) {
                        literal_text(program, left)
                    } else {
                        None
                    };
                    if let Some(name) = named
                        && let Some((_, surface)) = route_index_by_name(root, name)
                    {
                        return surface != RouteSurface::Web;
                    }
                }
                false
            }
        }
    }

    check(program, root, cond, false, 0, meter)
}

/// Returns `true` when `cond` statically requires hosted web (so its `else`
/// branch excludes web), e.g. `device.platform == "web"` or `env(platform) == "web"`.
pub(super) fn condition_requires_web(
    program: &Checked,
    root: &ComponentDecl,
    cond: &Expr,
    meter: &Meter,
) -> bool {
    fn check(
        program: &Checked,
        root: &ComponentDecl,
        expr: &Expr,
        negated: bool,
        depth: u8,
        meter: &Meter,
    ) -> bool {
        if !meter.charge(1) || depth > 16 {
            return false;
        }
        let expr = unwrap_trivial(expr);
        match &expr.kind {
            ExprKind::Not(inner) => check(program, root, inner, !negated, depth.saturating_add(1), meter),
            ExprKind::Binary {
                operator: Operator::And,
                left,
                right,
            } if !negated => {
                check(program, root, left, false, depth.saturating_add(1), meter)
                    || check(program, root, right, false, depth.saturating_add(1), meter)
            }
            ExprKind::Binary {
                operator: Operator::Or,
                left,
                right,
            } if !negated => {
                check(program, root, left, false, depth.saturating_add(1), meter)
                    && check(program, root, right, false, depth.saturating_add(1), meter)
            }
            ExprKind::Read(Read::Derive(idx)) => root
                .derives
                .get(*idx)
                .is_some_and(|derive| check(program, root, &derive.value, negated, depth.saturating_add(1), meter)),
            ExprKind::Read(Read::Fact(fact_id)) => program
                .facts
                .get(fact_id.0)
                .is_some_and(|fact| check(program, root, &fact.value, negated, depth.saturating_add(1), meter)),
            _ => {
                if let Some((equal, value)) = expr_platform_check(program, expr) {
                    let effective_equal = equal ^ negated;
                    return effective_equal && value == "web";
                }
                false
            }
        }
    }

    check(program, root, cond, false, 0, meter)
}

/// Collects indices of `surface="web"` routes specifically matched by `cond`
/// (e.g. `top(nav)?.name == "checkout"`).
fn condition_named_web_routes(
    program: &Checked,
    root: &ComponentDecl,
    cond: &Expr,
    meter: &Meter,
) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let mut seen_derives = vec![false; root.derives.len()]; // unmetered: one mark per root derive
    let mut seen_facts = vec![false; program.facts.len()]; // unmetered: one mark per fact
    let mut stack: Vec<&Expr> = vec![cond];
    while let Some(expr) = stack.pop() {
        if !meter.charge(1) {
            break;
        }
        let expr = unwrap_trivial(expr);
        match &expr.kind {
            ExprKind::Binary {
                operator: Operator::Equal,
                left,
                right,
            } => {
                let named = if is_route_name_expr(left) {
                    literal_text(program, right)
                } else if is_route_name_expr(right) {
                    literal_text(program, left)
                } else {
                    None
                };
                if let Some(name) = named
                    && let Some((idx, RouteSurface::Web)) = route_index_by_name(root, name)
                {
                    out.insert(idx);
                }
            }
            ExprKind::Read(Read::Derive(idx)) => {
                if let Some(flag) = seen_derives.get_mut(*idx)
                    && !*flag
                {
                    *flag = true;
                    if let Some(derive) = root.derives.get(*idx) {
                        stack.push(&derive.value);
                    }
                }
            }
            ExprKind::Read(Read::Fact(fact_id)) => {
                if let Some(flag) = seen_facts.get_mut(fact_id.0)
                    && !*flag
                {
                    *flag = true;
                    if let Some(fact) = program.facts.get(fact_id.0) {
                        stack.push(&fact.value);
                    }
                }
            }
            _ => {}
        }
        expr.each_part(&mut |part| stack.push(part));
    }
    out
}

/// Collects `surface="web"` route indices pushed/opened by router assignments
/// inside `start` and synchronously called root actions, following locals,
/// derives, and helper functions while skipping native-only `if` branches.
fn action_pushed_web_routes(
    program: &Checked,
    root: &ComponentDecl,
    start: usize,
    meter: &Meter,
) -> BTreeSet<usize> {
    let Some(router) = root.router.as_ref() else {
        return BTreeSet::new();
    };
    let router_state = router.state;
    let mut out = BTreeSet::new();
    let mut visited = vec![false; root.actions.len()]; // unmetered: one mark per root action
    let mut action_stack = vec![start];
    while let Some(action_idx) = action_stack.pop() {
        if !meter.charge(1) {
            break;
        }
        let Some(flag) = visited.get_mut(action_idx) else { continue };
        if *flag {
            continue;
        }
        *flag = true;
        let Some(action) = root.actions.get(action_idx) else { continue };
        let mut locals: BTreeMap<usize, &Expr> = BTreeMap::new();
        let mut router_writes: Vec<&Expr> = Vec::new();
        let mut step_stack: Vec<&Step> = action.steps.iter().rev().collect(); // unmetered: charged as popped
        while let Some(step) = step_stack.pop() {
            if !meter.charge(1) {
                break;
            }
            match step {
                Step::Let { local, value, .. } => {
                    locals.insert(*local, value);
                }
                Step::Assign { state, value, .. } if *state == router_state => {
                    router_writes.push(value);
                }
                Step::Action { action, .. } => action_stack.push(*action),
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
                Step::Assign { .. }
                | Step::Request { .. }
                | Step::SendInto { .. }
                | Step::Clear { .. }
                | Step::Send { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {}
            }
        }
        for write_expr in meter.each(&router_writes) {
            let mut seen_derives = vec![false; root.derives.len()]; // unmetered: one mark per root derive
            let mut expr_stack: Vec<(&Expr, u8)> = vec![(write_expr, 0)];
            while let Some((expr, depth)) = expr_stack.pop() {
                if !meter.charge(1) || depth > 16 {
                    break;
                }
                match &expr.kind {
                    ExprKind::Call(Call::Router(RouterCall::Path { route, .. })) => {
                        if router
                            .routes
                            .get(*route)
                            .is_some_and(|decl| decl.surface == RouteSurface::Web)
                        {
                            out.insert(*route);
                        }
                    }
                    ExprKind::Read(Read::Let(local)) => {
                        if let Some(bound) = locals.get(local).copied() {
                            expr_stack.push((bound, depth.saturating_add(1)));
                        }
                    }
                    ExprKind::Read(Read::Derive(idx)) => {
                        if let Some(flag) = seen_derives.get_mut(*idx)
                            && !*flag
                        {
                            *flag = true;
                            if let Some(derive) = root.derives.get(*idx) {
                                expr_stack.push((&derive.value, depth.saturating_add(1)));
                            }
                        }
                    }
                    ExprKind::Call(Call::Function { function, arguments }) => {
                        if let Some(func) = program.functions.get(function.0) {
                            expr_stack.push((&func.body, depth.saturating_add(1)));
                        }
                        for arg in meter.each(arguments) {
                            expr_stack.push((&arg.value, depth.saturating_add(1)));
                        }
                    }
                    _ => {
                        expr.each_part(&mut |part| expr_stack.push((part, depth)));
                    }
                }
            }
        }
    }
    out
}

fn component_has_checkout_slot(program: &Checked, start: ComponentId, meter: &Meter) -> bool {
    let mut visited_components = vec![false; program.components.len()]; // unmetered: one mark per component
    let mut comp_stack = vec![start];
    while let Some(comp_id) = comp_stack.pop() {
        if !meter.charge(1) {
            break;
        }
        let Some(flag) = visited_components.get_mut(comp_id.0) else { continue };
        if *flag {
            continue;
        }
        *flag = true;
        let Some(comp) = program.components.get(comp_id.0) else { continue };
        let mut nodes: Vec<&ViewNode> = comp.view.iter().rev().collect(); // unmetered: charged as popped
        while let Some(node) = nodes.pop() {
            if !meter.charge(1) {
                break;
            }
            match node {
                ViewNode::Element(el) => {
                    if el.id.as_ref().is_some_and(|id| is_checkout_slot_id(&id.text)) {
                        return true;
                    }
                    nodes.extend(el.children.iter().rev()); // unmetered: charged as popped
                }
                ViewNode::Use(used) => {
                    comp_stack.push(used.component);
                    nodes.extend(used.children.iter().rev()); // unmetered: charged as popped
                }
                ViewNode::If { then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise {
                        nodes.push(otherwise);
                    }
                    nodes.push(then);
                }
                ViewNode::Match { cases, .. } => {
                    for case in cases.iter().rev() { // unmetered: charged as popped
                        nodes.push(&case.shows);
                    }
                }
                ViewNode::For(rows) => {
                    if rows.inline {
                        nodes.extend(rows.body.iter().rev()); // unmetered: charged as popped
                    } else {
                        comp_stack.push(rows.row.component);
                        nodes.extend(rows.row.children.iter().rev()); // unmetered: charged as popped
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }
    false
}

fn action_reaches_purchase(program: &Checked, root: &ComponentDecl, start: usize, meter: &Meter) -> bool {
    let mut visited = vec![false; root.actions.len()]; // unmetered: one mark per root action
    let mut action_stack = vec![start];
    while let Some(action_idx) = action_stack.pop() {
        if !meter.charge(1) {
            break;
        }
        let Some(flag) = visited.get_mut(action_idx) else { continue };
        if *flag {
            continue;
        }
        *flag = true;
        let Some(action) = root.actions.get(action_idx) else { continue };
        let mut step_stack: Vec<&Step> = action.steps.iter().rev().collect(); // unmetered: charged as popped
        while let Some(step) = step_stack.pop() {
            if !meter.charge(1) {
                break;
            }
            match step {
                Step::SendInto { ext, .. } if is_store_purchase(program, *ext) => return true,
                Step::SendInto { mutation, .. } => {
                    if let Some(m) = root.mutations.get(*mutation) {
                        if let Some(then_action) = m.then {
                            action_stack.push(then_action);
                        }
                        if let Some(else_action) = m.else_action {
                            action_stack.push(else_action);
                        }
                    }
                }
                Step::Action { action, .. } => action_stack.push(*action),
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
                Step::Assign { .. }
                | Step::Request { .. }
                | Step::Clear { .. }
                | Step::Send { .. }
                | Step::Let { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {}
            }
        }
    }
    false
}

pub(super) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else { return Vec::new() };
    let Some(router) = root.router.as_ref() else { return Vec::new() };
    let web_routes: Vec<(usize, &crate::checked::StackRouteDecl)> = meter
        .each(&router.routes)
        .enumerate()
        .filter(|(_, route)| route.surface == RouteSurface::Web)
        .collect();
    if web_routes.is_empty() {
        return Vec::new();
    }

    let mut has_slot = vec![false; router.routes.len()]; // unmetered: one flag per route
    for &(route_idx, route) in meter.each(&web_routes) {
        if let Some(slot_flag) = has_slot.get_mut(route_idx) {
            *slot_flag = component_has_checkout_slot(program, route.component, meter);
        }
    }

    let mut out = Vec::new();
    let mut warned_routes = BTreeSet::new();
    let mut warn_route = |route_idx: usize, reason: &str| {
        if has_slot.get(route_idx).copied().unwrap_or(false) || !warned_routes.insert(route_idx) {
            return;
        }
        let Some(route) = router.routes.get(route_idx) else { return };
        out.push(Warned {
            file: root.file.0,
            at: route.span,
            kind: KIND,
            message: format!(
                "`surface=\"web\"` route `{}` {reason}, but its component has no `checkout_slot` element",
                route.name.text
            ),
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: Vec::new(),
        });
    };

    // 1. Direct route actions (`fills` and `moveend`) attached to a `surface="web"` route.
    for &(route_idx, route) in meter.each(&web_routes) {
        let via_fill = meter.each(&route.fills).any(|fill| match fill {
            Fill::Action { action, .. } => action_reaches_purchase(program, root, *action, meter),
            Fill::Value(_) | Fill::Prop { .. } | Fill::Request { .. } => false,
        });
        let via_moveend = route
            .presentationend
            .is_some_and(|action| action_reaches_purchase(program, root, action, meter));
        if via_fill || via_moveend {
            warn_route(route_idx, "triggers `purchase(...)`");
        }
    }

    // 2. `event web` entry actions that directly trigger `purchase(...)`.
    for hearing in meter.each(&root.hearings) {
        if hearing.side != Side::Web || !action_reaches_purchase(program, root, hearing.action, meter) {
            continue;
        }
        let targets = action_pushed_web_routes(program, root, hearing.action, meter);
        if !targets.is_empty() {
            for route_idx in meter.each(&targets) {
                warn_route(*route_idx, "is opened while `purchase(...)` is triggered");
            }
        } else {
            for &(route_idx, _) in meter.each(&web_routes) {
                warn_route(route_idx, "runs while `purchase(...)` is triggered");
            }
        }
    }

    // 3. Web-reachable root tasks that trigger `purchase(...)`.
    for task in meter.each(&root.tasks) {
        if condition_excludes_web(program, root, &task.when, meter)
            || !action_reaches_purchase(program, root, task.action, meter)
        {
            continue;
        }
        let mut targets = action_pushed_web_routes(program, root, task.action, meter);
        targets.extend(condition_named_web_routes(program, root, &task.when, meter));
        if !targets.is_empty() {
            for route_idx in meter.each(&targets) {
                warn_route(*route_idx, "runs while a task triggers `purchase(...)`");
            }
        } else {
            for &(route_idx, _) in meter.each(&web_routes) {
                warn_route(route_idx, "runs while a task triggers `purchase(...)`");
            }
        }
    }

    out
}
