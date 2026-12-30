//! `media.empty`: an `image`, `video` or `model3d` whose file is empty (`""`),
//! either written directly on the element (`image ""`, `video ""`,
//! `model3d ""`) or, for an `image` or `video`, passed as a
//! literal empty string through a component prop (`Card(photo="")` for
//! `image photo`), unless guarded by a non-empty check (`if photo != ""`).
//!
//! Walking the unlowered checked view tree from `program.root` handles
//! direct placeholders, prop forwarding across nested `use`s, inline `for`
//! bodies, and slotted `children` while skipping unreachable components and
//! editor-only previews/recordings.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{
    Checked, Chosen, ComponentDecl, ElementDecl, Expr, ExprKind, Fill, Model3dSource, Read, UseDecl,
    VideoSource, ViewNode,
};
use crate::refusals::{File, Mark, Seen};
use crate::syntax::{Operator, Span};
use crate::{Asset, AssetKind};

const WARNED: &str = concat!(
    "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action leave
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Home(close=leave)

component Home
  props
    close: action

  view
    column
      image \"\" width=40 height=40
      button press=close
        text \"Close\"
",
);

const QUIET: &str = concat!(
    "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action leave
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Home(close=leave)

component Home
  props
    close: action

  view
    column
      image \"hero.png\" width=40 height=40
      button press=close
        text \"Close\"
",
);

const EXAMPLE_ASSETS: &[Asset<'static>] = &[Asset {
    path: "hero.png",
    kind: AssetKind::Picture { width: 100, height: 100 },
    bytes: 128,
}];

pub(crate) const KIND: Kind = Kind {
    id: "media.empty",
    rule: "An `image`, `video` or `model3d` with an empty file (`\"\"`) draws an empty box until a file is chosen.",
    fix: "It will show as an empty box. Pick a file or remove it.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "image \"\" width=40 height=40", nth: 0 },
        assets: EXAMPLE_ASSETS,
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EmptyOrigin<'p> {
    caller_name: &'p str,
    file: usize,
    span: Span,
}

#[derive(Clone)]
struct SlotFrame<'p> {
    component_idx: usize,
    empty_props: Rc<BTreeMap<usize, EmptyOrigin<'p>>>,
    children: &'p [ViewNode],
}

type SpanKey = (u32, u32, u32, u32);
type VisitKey = (usize, Vec<(usize, usize, SpanKey)>);
type EmittedKey = (usize, SpanKey, Option<(usize, SpanKey)>);

const MAX_WALK_DEPTH: usize = 64;

fn span_key(span: Span) -> SpanKey {
    (span.start.line, span.start.column, span.end.line, span.end.column)
}

/// Finds every reachable `image`, `video` or `model3d` with an empty file (`""`), either
/// written directly on the element or passed through a prop chain from a call
/// site in the published view tree.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut walker = Walker {
        program,
        meter,
        visited: BTreeSet::new(),
        emitted: BTreeSet::new(),
        prop_warning_index: BTreeMap::new(),
        warned: Vec::new(),
    };
    walker.walk_component(program.root.0, Rc::new(BTreeMap::new()), &mut Vec::new());
    walker.warned
}

struct Walker<'p> {
    program: &'p Checked,
    meter: &'p Meter,
    visited: BTreeSet<VisitKey>,
    emitted: BTreeSet<EmittedKey>,
    prop_warning_index: BTreeMap<(usize, SpanKey), usize>,
    warned: Vec<Warned>,
}

impl<'p> Walker<'p> {
    fn walk_component(
        &mut self,
        component_idx: usize,
        empty_props: Rc<BTreeMap<usize, EmptyOrigin<'p>>>,
        slot_stack: &mut Vec<SlotFrame<'p>>,
    ) {
        if slot_stack.len() > MAX_WALK_DEPTH || !self.meter.charge(1) {
            return;
        }
        let Some(component) = self.program.components.get(component_idx) else {
            return;
        };
        if component.recording.is_some() {
            return;
        }
        // Only memoize when the active call supplied no slot children so the
        // same wrapper receiving different slotted children still inspects each
        // caller's children.
        let has_slot_children = slot_stack.last().is_some_and(|frame| !frame.children.is_empty());
        if !has_slot_children {
            let key: VisitKey = (
                component_idx,
                empty_props
                    .iter()
                    .map(|(&prop, origin)| (prop, origin.file, span_key(origin.span)))
                    .collect(),
            );
            if !self.visited.insert(key) {
                return;
            }
        }
        if let Some(router) = &component.router {
            for route in self.meter.each(&router.routes) {
                let mut callee_empty = BTreeMap::new();
                for (prop_idx, fill) in self.meter.each(route.fills.iter().enumerate()) {
                    let Fill::Value(expr) = fill else {
                        continue;
                    };
                    if let Some(origin) = self.empty_origin_of(component, expr, &empty_props, 0) {
                        callee_empty.insert(prop_idx, origin);
                    }
                }
                slot_stack.push(SlotFrame {
                    component_idx,
                    empty_props: Rc::clone(&empty_props),
                    children: &[],
                });
                self.walk_component(route.component.0, Rc::new(callee_empty), slot_stack);
                slot_stack.pop();
            }
        }
        self.walk_nodes(component_idx, component, &component.view, &empty_props, slot_stack);
    }

    fn walk_nodes(
        &mut self,
        component_idx: usize,
        component: &'p ComponentDecl,
        roots: &'p [ViewNode],
        empty_props: &Rc<BTreeMap<usize, EmptyOrigin<'p>>>,
        slot_stack: &mut Vec<SlotFrame<'p>>,
    ) {
        let mut work: Vec<(&'p ViewNode, Rc<BTreeMap<usize, EmptyOrigin<'p>>>)> = Vec::new();
        for node in roots.iter().rev() {
            work.push((node, Rc::clone(empty_props)));
        }
        while let Some((node, props)) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            match node {
                ViewNode::Element(element) => {
                    self.check_element(component, element, &props);
                    for child in element.children.iter().rev() {
                        work.push((child, Rc::clone(&props)));
                    }
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise
                        && !branch_contradicted(component, condition, false, &props, self.meter)
                    {
                        work.push((otherwise, Rc::clone(&props)));
                    }
                    if !branch_contradicted(component, condition, true, &props, self.meter) {
                        work.push((then, Rc::clone(&props)));
                    }
                }
                ViewNode::Match { chosen, arm, cases, .. } => match chosen {
                    Chosen::Conditions { otherwise } => {
                        let cond_count = cases.len().saturating_sub(usize::from(*otherwise));
                        let mut conditions: Vec<&'p Expr> = Vec::with_capacity(cond_count);
                        let mut cur = unwrap_transparent(arm);
                        while conditions.len() < cond_count {
                            let ExprKind::If { condition, otherwise: next, .. } = &cur.kind else {
                                break;
                            };
                            conditions.push(condition);
                            cur = unwrap_transparent(next);
                        }
                        let mut reachable: Vec<&'p ViewNode> = Vec::new();
                        let mut prior_can_fall_through = true;
                        for (idx, cond) in conditions.iter().enumerate() {
                            if !branch_contradicted(component, cond, true, &props, self.meter)
                                && let Some(case) = cases.get(idx)
                            {
                                reachable.push(&case.shows);
                            }
                            if branch_contradicted(component, cond, false, &props, self.meter) {
                                prior_can_fall_through = false;
                                break;
                            }
                        }
                        if *otherwise
                            && prior_can_fall_through
                            && let Some(last) = cases.last()
                        {
                            reachable.push(&last.shows);
                        }
                        for shows in reachable.into_iter().rev() {
                            work.push((shows, Rc::clone(&props)));
                        }
                    }
                    Chosen::Value(_) => {
                        for case in cases.iter().rev() {
                            work.push((&case.shows, Rc::clone(&props)));
                        }
                    }
                },
                ViewNode::Use(used) => {
                    self.walk_use(component_idx, component, used, &props, slot_stack);
                }
                ViewNode::For(row) => {
                    if row.inline {
                        for child in row.body.iter().rev() {
                            work.push((child, Rc::clone(&props)));
                        }
                    } else {
                        self.walk_use(component_idx, component, &row.row, &props, slot_stack);
                    }
                }
                ViewNode::Children { .. } => {
                    if let Some(frame) = slot_stack.pop() {
                        if let Some(caller_comp) = self.program.components.get(frame.component_idx) {
                            self.walk_nodes(
                                frame.component_idx,
                                caller_comp,
                                frame.children,
                                &frame.empty_props,
                                slot_stack,
                            );
                        }
                        slot_stack.push(frame);
                    }
                }
            }
        }
    }

    fn walk_use(
        &mut self,
        caller_idx: usize,
        caller: &'p ComponentDecl,
        used: &'p UseDecl,
        caller_empty_props: &Rc<BTreeMap<usize, EmptyOrigin<'p>>>,
        slot_stack: &mut Vec<SlotFrame<'p>>,
    ) {
        let mut callee_empty = BTreeMap::new();
        for (prop_idx, fill) in self.meter.each(used.fills.iter().enumerate()) {
            let Fill::Value(expr) = fill else {
                continue;
            };
            if let Some(origin) = self.empty_origin_of(caller, expr, caller_empty_props, 0) {
                callee_empty.insert(prop_idx, origin);
            }
        }
        // Always push a slot frame per component use (even with empty children)
        // so a callee with an optional `children` slot never inherits an outer
        // wrapper's slotted children.
        slot_stack.push(SlotFrame {
            component_idx: caller_idx,
            empty_props: Rc::clone(caller_empty_props),
            children: &used.children,
        });
        self.walk_component(used.component.0, Rc::new(callee_empty), slot_stack);
        slot_stack.pop();
    }

    fn check_element(
        &mut self,
        component: &'p ComponentDecl,
        element: &'p ElementDecl,
        empty_props: &BTreeMap<usize, EmptyOrigin<'p>>,
    ) {
        if element.picture_placeholder {
            self.push_direct(component, element, "an image");
        } else if let Some(runtime) = &element.runtime_picture
            && let Some(origin) = self.empty_origin_of(component, &runtime.expr, empty_props, 0)
        {
            self.push_prop(component, element, origin, "image", "draws this image");
        }

        if let Some(video) = &element.video {
            match &video.source {
                VideoSource::Empty => self.push_direct(component, element, "a video"),
                VideoSource::Runtime(expr) => {
                    if let Some(origin) = self.empty_origin_of(component, expr, empty_props, 0) {
                        self.push_prop(component, element, origin, "video", "plays this video");
                    }
                }
                VideoSource::One(_) | VideoSource::Choices(_, _) => {}
            }
        }

        if matches!(&element.model3d, Some(model) if matches!(model.source, Model3dSource::Empty)) {
            self.push_direct(component, element, "a 3D model");
        }
    }

    fn push_direct(&mut self, component: &'p ComponentDecl, element: &'p ElementDecl, what: &str) {
        if !self.emitted.insert((component.file.0, span_key(element.span), None)) {
            return;
        }
        let message = format!("{} has {what} with no file.", component.name.text);
        self.meter.charge(message.len());
        self.warned.push(Warned {
            file: component.file.0,
            at: element.span,
            kind: KIND,
            message,
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: Vec::new(),
        });
    }

    fn push_prop(
        &mut self,
        component: &'p ComponentDecl,
        element: &'p ElementDecl,
        origin: EmptyOrigin<'p>,
        media: &str,
        note_verb: &str,
    ) {
        let origin_key = (origin.file, span_key(origin.span));
        if !self.emitted.insert((
            origin.file,
            origin_key.1,
            Some((component.file.0, span_key(element.span))),
        )) {
            return;
        }
        let note = format!("{} {note_verb}", component.name.text);
        if let Some(&existing_idx) = self.prop_warning_index.get(&origin_key) {
            self.meter.charge(note.len());
            if let Some(existing) = self.warned.get_mut(existing_idx) {
                existing.also.push(Seen { file: component.file.0, at: element.span, note });
            }
            return;
        }
        let message = format!("{} passes no file to {}'s {media}.", origin.caller_name, component.name.text);
        self.meter.charge(message.len().saturating_add(note.len()));
        let idx = self.warned.len();
        self.prop_warning_index.insert(origin_key, idx);
        self.warned.push(Warned {
            file: origin.file,
            at: origin.span,
            kind: KIND,
            message,
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: vec![Seen { file: component.file.0, at: element.span, note }],
        });
    }

    fn empty_origin_of(
        &self,
        component: &'p ComponentDecl,
        expr: &'p Expr,
        empty_props: &BTreeMap<usize, EmptyOrigin<'p>>,
        depth: usize,
    ) -> Option<EmptyOrigin<'p>> {
        if depth > 8 || !self.meter.charge(1) {
            return None;
        }
        let expr = unwrap_transparent(expr);
        match &expr.kind {
            ExprKind::Text(text) if text.is_empty() => Some(EmptyOrigin {
                caller_name: component.name.text.as_str(),
                file: component.file.0,
                span: expr.span,
            }),
            ExprKind::Read(Read::Prop(prop)) => empty_props.get(prop).copied(),
            ExprKind::Read(Read::Derive(idx)) => {
                let derive = component.derives.get(*idx)?;
                self.empty_origin_of(component, &derive.value, empty_props, depth.saturating_add(1))
                    .map(|origin| {
                        // Anchor at the expression that supplied the empty derive
                        // unless it already originated from an outer caller prop.
                        if origin.file == component.file.0 && origin.span == derive.value.span {
                            EmptyOrigin {
                                caller_name: component.name.text.as_str(),
                                file: component.file.0,
                                span: expr.span,
                            }
                        } else {
                            origin
                        }
                    })
            }
            _ => None,
        }
    }
}

fn unwrap_transparent(mut expr: &Expr) -> &Expr {
    loop {
        match &expr.kind {
            ExprKind::As(inner) | ExprKind::Unwrap(inner) => expr = inner,
            _ => return expr,
        }
    }
}

/// Returns whether `condition == branch_is_true` is statically contradicted
/// given `empty_props` (either a constant boolean opposite to `branch_is_true`,
/// or a non-empty requirement on a prop that is known to be `""` in this call).
fn branch_contradicted(
    component: &ComponentDecl,
    condition: &Expr,
    branch_is_true: bool,
    empty_props: &BTreeMap<usize, EmptyOrigin<'_>>,
    meter: &Meter,
) -> bool {
    let mut stack: Vec<(&Expr, bool, usize)> = vec![(condition, branch_is_true, 0)];
    while let Some((node, truth, depth)) = stack.pop() {
        if depth > 8 || !meter.charge(1) {
            continue;
        }
        let expr = unwrap_transparent(node);
        match &expr.kind {
            ExprKind::Boolean(b) => {
                if *b != truth {
                    return true;
                }
            }
            ExprKind::Not(inner) => stack.push((inner, !truth, depth)),
            ExprKind::Read(Read::Derive(idx)) => {
                if let Some(derive) = component.derives.get(*idx) {
                    stack.push((&derive.value, truth, depth.saturating_add(1)));
                }
            }
            ExprKind::Binary { operator: Operator::And, left, right } if truth => {
                stack.push((right, true, depth));
                stack.push((left, true, depth));
            }
            ExprKind::Binary { operator: Operator::Or, left, right } if !truth => {
                stack.push((right, false, depth));
                stack.push((left, false, depth));
            }
            ExprKind::Binary { operator, left, right } => {
                let proves_not_empty = (truth && *operator == Operator::NotEqual)
                    || (!truth && *operator == Operator::Equal);
                if !proves_not_empty {
                    continue;
                }
                let l = unwrap_transparent(left);
                let r = unwrap_transparent(right);
                let guarded_prop = if matches!(&r.kind, ExprKind::Text(s) if s.is_empty()) {
                    resolve_prop_index(component, l, depth, meter)
                } else if matches!(&l.kind, ExprKind::Text(s) if s.is_empty()) {
                    resolve_prop_index(component, r, depth, meter)
                } else {
                    None
                };
                if let Some(prop) = guarded_prop
                    && empty_props.contains_key(&prop)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn resolve_prop_index<'a>(
    component: &'a ComponentDecl,
    mut expr: &'a Expr,
    mut depth: usize,
    meter: &Meter,
) -> Option<usize> {
    while depth <= 8 && meter.charge(1) {
        expr = unwrap_transparent(expr);
        match &expr.kind {
            ExprKind::Read(Read::Prop(prop)) => return Some(*prop),
            ExprKind::Read(Read::Derive(idx)) => {
                expr = &component.derives.get(*idx)?.value;
                depth = depth.saturating_add(1);
            }
            _ => return None,
        }
    }
    None
}
